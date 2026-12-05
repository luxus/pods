use std::collections::HashMap;

use pods_core::command::{AdaptiveLevel, Command, NoiseTarget};
use pods_core::state::{EarDetectionBehavior, State};
use pods_proto::noise::NoiseMode;
use zbus::object_server::SignalEmitter;
use zbus::{OwnedVariant, Result, Variant, fdo, interface};

use super::Commands;
use super::labels::{
    ADAPTIVE_NOISE, AUTO_SWITCH, CONVERSATION_AWARENESS, EAR_DETECTION, HEAD_TRACKING, HEART_RATE,
    NOT_CONNECTED, ONE_BUD_ANC, Part, battery_rows, device_label, ear_choices,
    head_tracking_menu_label, heart_rate_menu_label, mnemonic_safe, mode_label, offered_modes,
};

pub(super) const MENU_PATH: &str = "/MenuBar";
const MENU_VERSION: u32 = 3;
const ROOT: i32 = 0;
const NOT_CONNECTED_ROW: i32 = 2;
const ADAPTIVE_MENU: i32 = 8;
const EAR_MENU: i32 = 11;
const ERROR_ROW: i32 = 21;
const ERROR_ICON: &str = "dialog-warning-symbolic";
/// Each mode's row and mnemonic key; O, T, A, N, C, B and E never collide.
const MODES: [(i32, char, NoiseMode); 4] = [
    (4, 'O', NoiseMode::Off),
    (6, 'T', NoiseMode::Transparency),
    (7, 'A', NoiseMode::Adaptive),
    (5, 'N', NoiseMode::Anc),
];
const PRESETS: [(i32, u8); 5] = [(13, 0), (14, 25), (15, 50), (16, 75), (17, 100)];

type Properties = HashMap<String, OwnedVariant>;
type Layout = (i32, Properties, Vec<OwnedVariant>);
type ItemProperties = Vec<(i32, Properties)>;
type RemovedProperties = Vec<(i32, Vec<String>)>;
type Event = (i32, String, OwnedVariant, u32);

#[derive(Debug, PartialEq)]
struct Row {
    id: i32,
    parent: i32,
    properties: HashMap<String, Variant<'static>>,
    command: Option<Command>,
}

impl Row {
    fn new<const N: usize>(id: i32, parent: i32, fields: [(&str, Variant<'static>); N]) -> Self {
        let properties = fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect();
        Self {
            id,
            parent,
            properties,
            command: None,
        }
    }

    fn text(id: i32, label: String) -> Self {
        Self::new(
            id,
            ROOT,
            [("label", label.into()), ("enabled", false.into())],
        )
    }

    /// Enabled with no command, so hosts draw it at full contrast and a click only closes the menu.
    fn info(id: i32, label: String, icon: String) -> Self {
        Self::new(
            id,
            ROOT,
            [
                ("label", label.into()),
                ("icon-name", icon.into()),
                ("enabled", true.into()),
            ],
        )
    }

    fn separator(id: i32) -> Self {
        Self::new(id, ROOT, [("type", "separator".into())])
    }

    fn toggle(
        id: i32,
        parent: i32,
        label: String,
        kind: &str,
        selected: bool,
        command: Command,
    ) -> Self {
        let mut row = Self::new(
            id,
            parent,
            [
                ("label", label.into()),
                ("toggle-type", kind.to_owned().into()),
                ("toggle-state", i32::from(selected).into()),
            ],
        );
        row.command = Some(command);
        row
    }

    fn properties(&self, names: &[String]) -> Result<Properties> {
        self.properties
            .iter()
            .filter(|(name, _)| names.is_empty() || names.contains(name))
            .map(|(name, value)| Ok((name.clone(), value.try_to_owned()?)))
            .collect()
    }
}

/// Marks the first `key` in a shared label as the `DBusMenu` mnemonic.
fn mnemonic(label: &str, key: char) -> String {
    label.split_once(key).map_or_else(
        || label.to_owned(),
        |(before, after)| format!("{before}_{key}{after}"),
    )
}

/// One row per behavior, so a headset's two choices keep the ids of the buds' first and last.
fn ear_id(behavior: EarDetectionBehavior) -> i32 {
    match behavior {
        EarDetectionBehavior::PauseWhenOneRemoved => 18,
        EarDetectionBehavior::PauseWhenBothRemoved => 19,
        EarDetectionBehavior::Disabled => 20,
    }
}

fn battery_id(part: Part) -> i32 {
    match part {
        Part::Left => 22,
        Part::Right => 23,
        Part::Case => 24,
        Part::Headphones => 25,
    }
}

fn rows(state: &State, error: Option<&str>) -> Vec<Row> {
    let mut rows = vec![
        Row::new(ROOT, ROOT, [("children-display", "submenu".into())]),
        Row::text(1, mnemonic_safe(&device_label(state))),
    ];
    if !state.connected {
        rows.push(Row::text(NOT_CONNECTED_ROW, NOT_CONNECTED.to_owned()));
    }
    if let Some(message) = error {
        rows.push(Row::info(
            ERROR_ROW,
            mnemonic_safe(message),
            ERROR_ICON.to_owned(),
        ));
    }
    for battery in battery_rows(state) {
        rows.push(Row::info(
            battery_id(battery.part),
            battery.label,
            battery.icon,
        ));
    }
    if !state.connected {
        return rows;
    }
    let caps = state.capabilities();
    let modes = offered_modes(state);
    if !modes.is_empty() {
        rows.push(Row::separator(3));
        for (id, key, mode) in MODES {
            if modes.contains(&mode) {
                rows.push(Row::toggle(
                    id,
                    ROOT,
                    mnemonic(mode_label(mode), key),
                    "radio",
                    state.noise_mode == mode,
                    Command::SetNoise(NoiseTarget::Mode(mode)),
                ));
                if mode == NoiseMode::Adaptive
                    && caps.adaptive
                    && state.noise_mode == NoiseMode::Adaptive
                {
                    let level = state.adaptive_noise_level.percent();
                    rows.push(Row::new(
                        ADAPTIVE_MENU,
                        ROOT,
                        [
                            ("label", format!("{ADAPTIVE_NOISE} ({level}%)").into()),
                            ("children-display", "submenu".into()),
                        ],
                    ));
                    for (preset_id, percent) in PRESETS {
                        if let Ok(preset) = AdaptiveLevel::new(percent) {
                            rows.push(Row::toggle(
                                preset_id,
                                ADAPTIVE_MENU,
                                format!("{percent}%"),
                                "radio",
                                level == percent,
                                Command::SetAdaptiveLevel(preset),
                            ));
                        }
                    }
                }
            }
        }
    }
    add_switches(&mut rows, state);
    rows
}

fn add_switches(rows: &mut Vec<Row>, state: &State) {
    let caps = state.capabilities();
    rows.push(Row::separator(9));
    for (id, label, available, selected, command) in [
        (
            10,
            mnemonic(CONVERSATION_AWARENESS, 'C'),
            caps.conversational_awareness,
            state.conversational_awareness,
            Command::SetConversationalAwareness(!state.conversational_awareness),
        ),
        (
            12,
            mnemonic(ONE_BUD_ANC, 'B'),
            caps.one_bud_anc,
            state.one_bud_anc_mode,
            Command::SetOneBudAnc(!state.one_bud_anc_mode),
        ),
        (
            26,
            heart_rate_menu_label(state, &mnemonic(HEART_RATE, 'H')),
            caps.heart_rate,
            state.heart_rate.enabled,
            Command::SetHeartRate(!state.heart_rate.enabled),
        ),
        (
            27,
            head_tracking_menu_label(state, &mnemonic(HEAD_TRACKING, 'k')),
            caps.head_tracking,
            state.head_tracking.enabled,
            Command::SetHeadTracking(!state.head_tracking.enabled),
        ),
        (
            28,
            mnemonic(AUTO_SWITCH, 'u'),
            true,
            state.auto_switch,
            Command::SetAutoSwitch(!state.auto_switch),
        ),
    ] {
        if available {
            rows.push(Row::toggle(id, ROOT, label, "checkmark", selected, command));
        }
    }
    if caps.ear_detection {
        let choices = ear_choices(state);
        let ear_title = choices
            .iter()
            .find(|choice| choice.selected(state.ear_detection_behavior))
            .map_or_else(
                || mnemonic(EAR_DETECTION, 'E'),
                |choice| format!("{} ({})", mnemonic(EAR_DETECTION, 'E'), choice.label),
            );
        rows.push(Row::new(
            EAR_MENU,
            ROOT,
            [
                ("label", ear_title.into()),
                ("children-display", "submenu".into()),
            ],
        ));
        for choice in choices {
            rows.push(Row::toggle(
                ear_id(choice.sets),
                EAR_MENU,
                choice.label.to_owned(),
                "radio",
                choice.selected(state.ear_detection_behavior),
                Command::SetEarDetection(choice.sets),
            ));
        }
    }
}

#[derive(Debug)]
pub(super) struct Menu {
    commands: Commands,
    revision: u32,
    state: State,
    /// The last refusal, until the next command succeeds or the row times out.
    error: Option<&'static str>,
    rows: Vec<Row>,
}

impl Menu {
    pub(super) fn new(commands: Commands, state: &State) -> Self {
        Self {
            commands,
            revision: 1,
            state: state.clone(),
            error: None,
            rows: rows(state, None),
        }
    }

    pub(super) fn update(&mut self, state: &State) -> Option<u32> {
        self.state.clone_from(state);
        self.refresh()
    }

    pub(super) fn set_error(&mut self, error: Option<&'static str>) -> Option<u32> {
        self.error = error;
        self.refresh()
    }

    fn refresh(&mut self) -> Option<u32> {
        let rows = rows(&self.state, self.error);
        if self.rows == rows {
            return None;
        }
        self.rows = rows;
        self.revision = self.revision.wrapping_add(1);
        Some(self.revision)
    }

    fn row(&self, id: i32) -> Option<&Row> {
        self.rows.iter().find(|row| row.id == id)
    }

    fn layout(&self, row: &Row, depth: i32, names: &[String]) -> Result<Layout> {
        let mut children = Vec::new();
        if depth != 0 {
            for child in self
                .rows
                .iter()
                .filter(|child| child.parent == row.id && child.id != ROOT)
            {
                let layout = self.layout(child, depth.saturating_sub(1), names)?;
                children.push(Variant::from(layout).try_to_owned()?);
            }
        }
        Ok((row.id, row.properties(names)?, children))
    }

    fn dispatch(&self, id: i32, event: &str) -> bool {
        let Some(row) = self.row(id) else {
            return false;
        };
        if event == "clicked"
            && let Some(command) = row.command
        {
            self.commands.submit(command);
        }
        true
    }
}

#[interface(name = "com.canonical.dbusmenu")]
#[expect(
    clippy::unused_self,
    reason = "D-Bus exposes constants and no-ops as instance members"
)]
impl Menu {
    #[zbus(property(emits_changed_signal = "const"))]
    fn version(&self) -> u32 {
        MENU_VERSION
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn text_direction(&self) -> &'static str {
        "ltr"
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn status(&self) -> &'static str {
        "normal"
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "D-Bus arrays deserialize into owned vectors"
    )]
    #[zbus(out_args("revision", "layout"))]
    fn get_layout(
        &self,
        parent_id: i32,
        recursion_depth: i32,
        property_names: Vec<String>,
    ) -> fdo::Result<(u32, Layout)> {
        let row = self
            .row(parent_id)
            .ok_or_else(|| fdo::Error::InvalidArgs(format!("unknown menu item {parent_id}")))?;
        self.layout(row, recursion_depth, &property_names)
            .map(|layout| (self.revision, layout))
            .map_err(|error| fdo::Error::Failed(error.to_string()))
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "D-Bus arrays deserialize into owned vectors"
    )]
    fn get_group_properties(
        &self,
        ids: Vec<i32>,
        property_names: Vec<String>,
    ) -> fdo::Result<ItemProperties> {
        let ids = if ids.is_empty() {
            self.rows.iter().map(|row| row.id).collect()
        } else {
            ids
        };
        ids.into_iter()
            .filter_map(|id| self.row(id))
            .map(|row| {
                row.properties(&property_names)
                    .map(|properties| (row.id, properties))
                    .map_err(|error| fdo::Error::Failed(error.to_string()))
            })
            .collect()
    }

    fn get_property(&self, id: i32, name: &str) -> fdo::Result<OwnedVariant> {
        let row = self
            .row(id)
            .ok_or_else(|| fdo::Error::InvalidArgs(format!("unknown menu item {id}")))?;
        let default = match name {
            "type" => Some(Variant::from("standard")),
            "label" => Some(Variant::from("")),
            "enabled" | "visible" => Some(Variant::from(true)),
            _ => None,
        };
        row.properties
            .get(name)
            .or(default.as_ref())
            .ok_or_else(|| fdo::Error::InvalidArgs(format!("unknown menu property {name}")))?
            .try_to_owned()
            .map_err(|error| fdo::Error::Failed(error.to_string()))
    }

    fn event(&self, id: i32, event_id: &str, data: Variant<'_>, timestamp: u32) {
        drop((data, timestamp));
        self.dispatch(id, event_id);
    }

    fn event_group(&self, events: Vec<Event>) -> Vec<i32> {
        events
            .into_iter()
            .filter_map(|(id, event, _, _)| (!self.dispatch(id, &event)).then_some(id))
            .collect()
    }

    fn about_to_show(&self, id: i32) -> bool {
        let _ = id;
        false
    }

    #[zbus(out_args("updates_needed", "id_errors"))]
    fn about_to_show_group(&self, ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (
            Vec::new(),
            ids.into_iter()
                .filter(|&id| self.row(id).is_none())
                .collect(),
        )
    }

    #[zbus(signal)]
    pub(super) async fn layout_updated(
        emitter: &SignalEmitter<'_>,
        revision: u32,
        parent: i32,
    ) -> Result<()>;

    #[zbus(signal)]
    async fn items_properties_updated(
        emitter: &SignalEmitter<'_>,
        updated: ItemProperties,
        removed: RemovedProperties,
    ) -> Result<()>;
}

#[cfg(test)]
mod tests {
    use pods_proto::model::Model;

    use super::*;

    fn ear_rows(state: &State) -> Vec<(i32, String, i32, Option<Command>)> {
        rows(state, None)
            .into_iter()
            .filter(|row| row.parent == EAR_MENU && row.id != ROOT)
            .map(|row| {
                let label = <&str>::try_from(&row.properties["label"])
                    .unwrap()
                    .to_owned();
                let selected = i32::try_from(&row.properties["toggle-state"]).unwrap();
                (row.id, label, selected, row.command)
            })
            .collect()
    }

    #[test]
    fn a_headset_offers_two_ear_choices_and_buds_keep_three() {
        let mut state = State {
            connected: true,
            model: Model::AirPodsMax2,
            ear_detection_behavior: EarDetectionBehavior::PauseWhenBothRemoved,
            ..State::default()
        };
        let pause = EarDetectionBehavior::PauseWhenOneRemoved;
        let never = EarDetectionBehavior::Disabled;
        assert_eq!(
            ear_rows(&state),
            [
                (
                    18,
                    "Pause when removed".to_owned(),
                    1,
                    Some(Command::SetEarDetection(pause)),
                ),
                (
                    20,
                    "Never pause".to_owned(),
                    0,
                    Some(Command::SetEarDetection(never)),
                ),
            ],
            "both-out pauses a headset like one-out"
        );
        state.ear_detection_behavior = never;
        assert_eq!(
            ear_rows(&state).iter().map(|row| row.2).collect::<Vec<_>>(),
            [0, 1]
        );
        state.model = Model::AirPodsPro2USBC;
        state.ear_detection_behavior = EarDetectionBehavior::PauseWhenBothRemoved;
        let labels: Vec<_> = ear_rows(&state)
            .into_iter()
            .map(|(id, label, selected, _)| (id, label, selected))
            .collect();
        assert_eq!(
            labels,
            [
                (18, "Pause when one is out".to_owned(), 0),
                (19, "Pause when both are out".to_owned(), 1),
                (20, "Never pause".to_owned(), 0),
            ]
        );
    }

    #[test]
    fn mnemonics_mark_the_shared_labels() {
        assert_eq!(mnemonic(ONE_BUD_ANC, 'B'), "One-_Bud ANC");
        assert_eq!(mnemonic(mode_label(NoiseMode::Off), 'O'), "_Off");
        assert_eq!(
            mnemonic(mode_label(NoiseMode::Anc), 'N'),
            "_Noise Cancellation"
        );
        assert_eq!(mnemonic(EAR_DETECTION, 'E'), "_Ear detection");
        assert_eq!(mnemonic("Off", 'Q'), "Off", "no key leaves the label alone");
    }
}
