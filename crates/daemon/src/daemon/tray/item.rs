use pods_core::command::{Command, NoiseTarget};
use pods_core::state::State;
use zbus::ObjectPath;
use zbus::object_server::SignalEmitter;
use zbus::{Result, interface};

use super::Commands;
use super::labels::{
    battery_summary, device_label, escape_markup, heart_rate_tooltip_part, needs_attention,
    next_mode, scrolled_level,
};
use super::menu::MENU_PATH;

pub(super) const ITEM_PATH: &str = "/StatusNotifierItem";
/// Each `*.argb` file holds these squares in this order, network-order ARGB32, not premultiplied.
const PIXMAP_SIZES: [i32; 5] = [16, 22, 24, 32, 48];
const ARGB_BYTES: usize = 4;
const ATTENTION_ICON: &str = "battery-caution-symbolic";
type Pixmaps = Vec<(i32, i32, Vec<u8>)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Icon {
    Buds,
    Pro,
    Max,
}

impl Icon {
    fn name(self) -> &'static str {
        match self {
            Self::Buds => "pods-buds-symbolic",
            Self::Pro => "pods-pro-symbolic",
            Self::Max => "pods-max-symbolic",
        }
    }

    fn pixmaps(self) -> Pixmaps {
        // Rasterized from packaging/icons with an ink height of 18/22 of each square.
        let mut rest: &[u8] = match self {
            Self::Buds => include_bytes!("buds.argb"),
            Self::Pro => include_bytes!("pro.argb"),
            Self::Max => include_bytes!("max.argb"),
        };
        let mut pixmaps = Vec::with_capacity(PIXMAP_SIZES.len());
        for size in PIXMAP_SIZES {
            let side = usize::try_from(size).unwrap_or(0);
            let length = side.saturating_mul(side).saturating_mul(ARGB_BYTES);
            let Some((image, tail)) = rest.split_at_checked(length) else {
                break;
            };
            pixmaps.push((size, size, image.to_vec()));
            rest = tail;
        }
        pixmaps
    }
}

#[derive(Debug, Clone)]
pub(super) struct Presentation {
    status: &'static str,
    icon: Icon,
    title: String,
    battery: String,
}

impl From<&State> for Presentation {
    fn from(state: &State) -> Self {
        let mut battery = battery_summary(state);
        if let Some(heart_rate) = heart_rate_tooltip_part(state) {
            if battery.is_empty() {
                battery = heart_rate;
            } else {
                battery = format!("{battery} · {heart_rate}");
            }
        }
        let capabilities = state.capabilities();
        let icon = if capabilities.is_headset {
            Icon::Max
        } else if capabilities.is_pro_series {
            Icon::Pro
        } else {
            Icon::Buds
        };
        let status = if !state.connected && battery.is_empty() {
            "Passive"
        } else if needs_attention(state) {
            "NeedsAttention"
        } else {
            "Active"
        };
        Self {
            status,
            icon,
            title: escape_markup(&device_label(state)),
            battery,
        }
    }
}

impl Presentation {
    pub(super) async fn announce(
        &self,
        emitter: &SignalEmitter<'_>,
        previous: &Self,
    ) -> Result<()> {
        if self.status != previous.status {
            Item::new_status(emitter, self.status).await?;
        }
        if self.icon != previous.icon {
            Item::new_icon(emitter).await?;
        }
        if self.icon != previous.icon
            || self.title != previous.title
            || self.battery != previous.battery
        {
            Item::new_tool_tip(emitter).await?;
        }
        Ok(())
    }
}

#[derive(Debug)]
pub(super) struct Item {
    presentation: Presentation,
    commands: Commands,
}

impl Item {
    pub(super) fn new(commands: Commands, state: &State) -> Self {
        Self {
            presentation: Presentation::from(state),
            commands,
        }
    }

    pub(super) fn replace(&mut self, next: Presentation) -> Presentation {
        std::mem::replace(&mut self.presentation, next)
    }
}

#[interface(name = "org.kde.StatusNotifierItem")]
#[expect(
    clippy::unused_self,
    reason = "D-Bus exposes constants and no-ops as instance members"
)]
impl Item {
    #[zbus(property(emits_changed_signal = "const"))]
    fn category(&self) -> &'static str {
        "Hardware"
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn id(&self) -> &'static str {
        "superwhisper-pods"
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn title(&self) -> &'static str {
        "Pods"
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn status(&self) -> &'static str {
        self.presentation.status
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn item_is_menu(&self) -> bool {
        true
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn menu(&self) -> Result<ObjectPath<'static>> {
        ObjectPath::try_from(MENU_PATH)
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn icon_name(&self) -> &'static str {
        self.presentation.icon.name()
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn icon_pixmap(&self) -> Pixmaps {
        self.presentation.icon.pixmaps()
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn attention_icon_name(&self) -> &'static str {
        ATTENTION_ICON
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn tool_tip(&self) -> (&str, Pixmaps, &str, &str) {
        (
            self.presentation.icon.name(),
            Vec::new(),
            &self.presentation.title,
            &self.presentation.battery,
        )
    }

    fn activate(&self, x: i32, y: i32) {
        let _ = (x, y);
    }

    /// Middle click on KDE and Waybar, cycling the listening mode as the Omarchy right click does.
    fn secondary_activate(&self, x: i32, y: i32) {
        let _ = (x, y);
        if let Some(mode) = next_mode(&self.commands.state()) {
            self.commands
                .submit(Command::SetNoise(NoiseTarget::Mode(mode)));
        }
    }

    fn context_menu(&self, x: i32, y: i32) {
        let _ = (x, y);
    }

    fn scroll(&self, delta: i32, orientation: &str) {
        if let Some(level) = scrolled_level(&self.commands.state(), delta, orientation) {
            self.commands.submit(Command::SetAdaptiveLevel(level));
        }
    }

    #[zbus(signal)]
    async fn new_status(emitter: &SignalEmitter<'_>, status: &str) -> Result<()>;

    #[zbus(signal)]
    async fn new_icon(emitter: &SignalEmitter<'_>) -> Result<()>;

    #[zbus(signal)]
    async fn new_tool_tip(emitter: &SignalEmitter<'_>) -> Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mark_ships_every_size_with_nothing_left_over() {
        for (icon, bytes) in [
            (Icon::Buds, include_bytes!("buds.argb").len()),
            (Icon::Pro, include_bytes!("pro.argb").len()),
            (Icon::Max, include_bytes!("max.argb").len()),
        ] {
            let pixmaps = icon.pixmaps();
            let sizes: Vec<_> = pixmaps.iter().map(|(w, h, _)| (*w, *h)).collect();
            assert_eq!(sizes, [(16, 16), (22, 22), (24, 24), (32, 32), (48, 48)]);
            let total: usize = pixmaps.iter().map(|(_, _, data)| data.len()).sum();
            assert_eq!(total, bytes, "{icon:?} file holds exactly the listed sizes");
            for (size, _, data) in &pixmaps {
                let side = usize::try_from(*size).unwrap();
                assert_eq!(data.len(), side * side * ARGB_BYTES);
                let rows: Vec<bool> = data
                    .chunks(side * ARGB_BYTES)
                    .map(|row| row.chunks(ARGB_BYTES).any(|argb| argb[0] > 0))
                    .collect();
                assert!(
                    !rows[0] && !rows[side - 1],
                    "{icon:?} {size} px ink never touches the top or bottom edge"
                );
            }
        }
    }
}
