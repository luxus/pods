//! The tray's words and pure rules, kept in step with the GNOME extension and the Omarchy panel.

use pods_core::command::AdaptiveLevel;
use pods_core::state::{EarDetectionBehavior, LidState, SensorState, State};
use pods_core::status::in_ear;
use pods_proto::battery::{Charge, Component};
use pods_proto::noise::NoiseMode;

/// The same threshold as the GNOME extension's red meter.
const LOW_BATTERY_PERCENT: u8 = 20;
const ADAPTIVE_STEP: u8 = 5;
const ADAPTIVE_MAX: u8 = 100;
const ICON_LEVEL_STEP: u8 = 10;
const DEFAULT_NAME: &str = "AirPods";
/// The words `docs/ui-labels.md` lists, which `tests/ui_labels.test.js` holds to the other surfaces.
pub(super) const CONVERSATION_AWARENESS: &str = "Conversation Awareness";
pub(super) const ONE_BUD_ANC: &str = "One-Bud ANC";
pub(super) const HEART_RATE: &str = "Heart rate";
pub(super) const HEAD_TRACKING: &str = "Head tracking";
pub(super) const AUTO_SWITCH: &str = "Auto-switch audio";
pub(super) const EAR_DETECTION: &str = "Ear detection";
pub(super) const ADAPTIVE_NOISE: &str = "Adaptive noise";
pub(super) const NOT_CONNECTED: &str = "Not connected";

/// One ear detection row: the behavior it sets, and a second one it also stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct EarChoice {
    pub(super) label: &'static str,
    pub(super) sets: EarDetectionBehavior,
    also: Option<EarDetectionBehavior>,
}

impl EarChoice {
    pub(super) fn selected(self, behavior: EarDetectionBehavior) -> bool {
        self.sets == behavior || self.also == Some(behavior)
    }
}

const BUD_EAR_CHOICES: [EarChoice; 3] = [
    EarChoice {
        label: "Pause when one is out",
        sets: EarDetectionBehavior::PauseWhenOneRemoved,
        also: None,
    },
    EarChoice {
        label: "Pause when both are out",
        sets: EarDetectionBehavior::PauseWhenBothRemoved,
        also: None,
    },
    EarChoice {
        label: "Never pause",
        sets: EarDetectionBehavior::Disabled,
        also: None,
    },
];

/// A headset is taken off whole, so both pause settings pause it the same way.
const HEADSET_EAR_CHOICES: [EarChoice; 2] = [
    EarChoice {
        label: "Pause when removed",
        sets: EarDetectionBehavior::PauseWhenOneRemoved,
        also: Some(EarDetectionBehavior::PauseWhenBothRemoved),
    },
    EarChoice {
        label: "Never pause",
        sets: EarDetectionBehavior::Disabled,
        also: None,
    },
];

pub(super) fn ear_choices(state: &State) -> &'static [EarChoice] {
    if state.capabilities().is_headset {
        &HEADSET_EAR_CHOICES
    } else {
        &BUD_EAR_CHOICES
    }
}

pub(super) const fn mode_label(mode: NoiseMode) -> &'static str {
    match mode {
        NoiseMode::Off => "Off",
        NoiseMode::Transparency => "Transparency",
        NoiseMode::Adaptive => "Adaptive",
        NoiseMode::Anc => "Noise Cancellation",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Left,
    Right,
    Case,
    Headphones,
}

/// One menu row per battery reading, spelled out, with a freedesktop battery icon.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct BatteryRow {
    pub(super) part: Part,
    pub(super) label: String,
    pub(super) icon: String,
}

/// Strips control characters from a peer-supplied name and falls back to `"AirPods"`.
pub(super) fn plain_label(name: &str) -> String {
    let mut cleaned = String::with_capacity(name.len());
    let mut pending_space = false;
    for ch in name.chars() {
        if ch.is_control() {
            pending_space = !cleaned.is_empty();
        } else {
            if pending_space && !ch.is_whitespace() && !cleaned.ends_with(char::is_whitespace) {
                cleaned.push(' ');
            }
            pending_space = false;
            cleaned.push(ch);
        }
    }
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        DEFAULT_NAME.to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// The model's name first, then the name the pods report, as the GNOME extension does.
pub(super) fn device_label(state: &State) -> String {
    let model = state.model.display_name();
    plain_label(if model.is_empty() {
        &state.device_name
    } else {
        model
    })
}

/// `DBusMenu` reads one underscore as a mnemonic, so a literal one is doubled.
pub(super) fn mnemonic_safe(text: &str) -> String {
    text.replace('_', "__")
}

/// Escapes Pango/Qt rich-text delimiters for SNI tooltips.
pub(super) fn escape_markup(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

fn readings(state: &State) -> [(Part, &'static str, Option<Charge>); 4] {
    let batteries = &state.batteries;
    [
        (Part::Left, "Left", batteries.left),
        (Part::Right, "Right", batteries.right),
        (Part::Case, "Case", batteries.case),
        (Part::Headphones, "Headphones", batteries.headset),
    ]
}

/// The compact form the tooltip keeps, for example `L 65% · R 82%+ · Case 91%`.
pub(super) fn battery_summary(state: &State) -> String {
    readings(state)
        .into_iter()
        .filter_map(|(part, name, reading)| {
            reading.map(|charge| {
                let short = match part {
                    Part::Left => "L",
                    Part::Right => "R",
                    Part::Case | Part::Headphones => name,
                };
                let charging = if charge.charging { "+" } else { "" };
                format!("{short} {}%{charging}", charge.level)
            })
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(super) fn battery_rows(state: &State) -> Vec<BatteryRow> {
    readings(state)
        .into_iter()
        .filter_map(|(part, name, reading)| {
            reading.map(|charge| {
                let label = match detail(state, part, charge) {
                    Some(detail) => format!("{name} {}%, {detail}", charge.level),
                    None => format!("{name} {}%", charge.level),
                };
                BatteryRow {
                    part,
                    label,
                    icon: battery_icon(charge),
                }
            })
        })
        .collect()
}

/// The GNOME extension's status column: the lid for the case, else charging, else in ear.
fn detail(state: &State, part: Part, charge: Charge) -> Option<&'static str> {
    let side = match part {
        Part::Case => {
            return match state.lid_state {
                LidState::Open => Some("open"),
                LidState::Closed => Some("closed"),
                LidState::Unknown => charge.charging.then_some("charging"),
            };
        }
        Part::Headphones => return charge.charging.then_some("charging"),
        Part::Left => Component::Left,
        Part::Right => Component::Right,
    };
    if charge.charging {
        Some("charging")
    } else {
        in_ear(state, side).then_some("in ear")
    }
}

/// Floored to a step of 10 as GNOME's power indicator does, which names a full charge `charged`.
fn battery_icon(charge: Charge) -> String {
    let level = (charge.level.min(ADAPTIVE_MAX) / ICON_LEVEL_STEP).saturating_mul(ICON_LEVEL_STEP);
    match (charge.charging, level) {
        (true, ADAPTIVE_MAX) => "battery-level-100-charged-symbolic".to_owned(),
        (true, _) => format!("battery-level-{level}-charging-symbolic"),
        (false, _) => format!("battery-level-{level}-symbolic"),
    }
}

/// A bud or the headphones at 20 percent or below and not charging; the case never asks.
pub(super) fn needs_attention(state: &State) -> bool {
    let batteries = &state.batteries;
    [batteries.left, batteries.right, batteries.headset]
        .into_iter()
        .flatten()
        .any(|charge| charge.level <= LOW_BATTERY_PERCENT && !charge.charging)
}

/// The Omarchy panel's `availableModes` order, which the menu draws too.
pub(super) fn offered_modes(state: &State) -> Vec<NoiseMode> {
    let caps = state.capabilities();
    if !caps.noise_control {
        return Vec::new();
    }
    [
        (NoiseMode::Off, caps.noise_off),
        (NoiseMode::Transparency, true),
        (NoiseMode::Adaptive, caps.adaptive),
        (NoiseMode::Anc, true),
    ]
    .into_iter()
    .filter_map(|(mode, offered)| offered.then_some(mode))
    .collect()
}

/// The mode after the current one, wrapping, or the first when the current one is not offered.
pub(super) fn next_mode(state: &State) -> Option<NoiseMode> {
    if !state.connected {
        return None;
    }
    let modes = offered_modes(state);
    let next = modes
        .iter()
        .position(|&mode| mode == state.noise_mode)
        .and_then(|at| at.checked_add(1))
        .and_then(|at| modes.get(at))
        .or_else(|| modes.first());
    next.copied()
}

/// One 5 percent step from the nearest step, up for a positive delta, only in Adaptive.
pub(super) fn scrolled_level(
    state: &State,
    delta: i32,
    orientation: &str,
) -> Option<AdaptiveLevel> {
    let adaptive =
        state.connected && state.capabilities().adaptive && state.noise_mode == NoiseMode::Adaptive;
    if !adaptive || delta == 0 || !orientation.eq_ignore_ascii_case("vertical") {
        return None;
    }
    let current = state.adaptive_noise_level.percent();
    let nearest =
        (current.saturating_add(ADAPTIVE_STEP / 2) / ADAPTIVE_STEP).saturating_mul(ADAPTIVE_STEP);
    // corner: KDE sends a positive delta for wheel up; hosts disagree and the spec names no sign.
    let next = if delta > 0 {
        nearest.saturating_add(ADAPTIVE_STEP).min(ADAPTIVE_MAX)
    } else {
        nearest.saturating_sub(ADAPTIVE_STEP)
    };
    if next == current {
        return None;
    }
    AdaptiveLevel::new(next).ok()
}

pub(super) fn heart_rate_menu_label(state: &State, base: &str) -> String {
    if state.heart_rate.state == SensorState::Active
        && let Some(bpm) = state.heart_rate.bpm
    {
        format!("{base} ({bpm} bpm)")
    } else {
        base.to_owned()
    }
}

pub(super) fn head_tracking_menu_label(state: &State, base: &str) -> String {
    if state.head_tracking.state == SensorState::Active
        && let (Some(pitch), Some(yaw), Some(roll)) = (
            state.head_tracking.pitch,
            state.head_tracking.yaw,
            state.head_tracking.roll,
        )
    {
        format!("{base} (P {pitch}° Y {yaw}° R {roll}°)")
    } else {
        base.to_owned()
    }
}

pub(super) fn heart_rate_tooltip_part(state: &State) -> Option<String> {
    if state.connected
        && state.heart_rate.state == SensorState::Active
        && let Some(bpm) = state.heart_rate.bpm
    {
        Some(format!("{bpm} bpm"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
