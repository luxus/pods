//! The pods' adverts while no link is up: when the advert monitor is wanted, and what an advert from our own pods sets.

use std::time::Duration;

use pods_proto::addr::BdAddr;
use pods_proto::battery::{BatteryReport, Charge};
use pods_proto::keys::ProximityKeys;
use pods_proto::model::{Product, product};
use pods_proto::proximity::{self, ADVERT_LEN, ConnectionState, Lid};

use super::Effect;
use crate::case_memory;
use crate::link::{SavedKeys, Signal};
use crate::state::{AdvertIntake, LidState, State};

const CONNECT_COOLDOWN_MS: u64 = 30_000;
const MANUAL_HOLD_CLEAR_MS: u64 = 10_000;
const ADVERT_FRESH_MS: u64 = 25_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Hold {
    #[default]
    None,
    Explicit,
    External,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AdvertObservation {
    device: BdAddr,
    worn: bool,
    connection: ConnectionState,
    at: Duration,
}

/// The log line of a wear edge that dials nothing, followed by its reason: `link: worn, no connect: cooldown`.
pub const WORN_NO_CONNECT_LINE: &str = "link: worn, no connect";

/// An advert as BlueZ reported it: where it came from, and the first `ADVERT_LEN` bytes after Apple's company identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sighting {
    pub address: BdAddr,
    pub data: [u8; ADVERT_LEN],
}

/// What BlueZ made of the monitor's registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonitorFact {
    Registered,
    /// Observation stopped while the monitor registers again.
    Interrupted,
    /// No adapter offers advert monitors, or each registration was refused.
    Unavailable,
}

impl MonitorFact {
    pub(super) const fn intake(self) -> AdvertIntake {
        match self {
            Self::Registered => AdvertIntake::Listening,
            Self::Interrupted => AdvertIntake::Paused,
            Self::Unavailable => AdvertIntake::Unavailable,
        }
    }
}

/// The monitor is wanted while keys are held and the link is not up.
#[derive(Debug, Default)]
pub(super) struct Adverts {
    keys: Option<SavedKeys>,
    /// From `Signal::Up` to `Signal::Down`, so a channel retry with the device still connected reads adverts.
    link_up: bool,
    was_worn: Option<bool>,
    last_connect: Option<Duration>,
    hold: Hold,
    out_since: Option<Duration>,
    last_seen: Option<AdvertObservation>,
    /// The case percent the last advert decrypted, until the driver takes it.
    case_reading: Option<Charge>,
    /// Why the last wear edge dialed nothing, until the policy logs it.
    skipped: Option<&'static str>,
}

impl Adverts {
    pub(super) fn new(keys: Option<SavedKeys>) -> Self {
        Self {
            keys,
            ..Self::default()
        }
    }

    /// The device the saved keys were bound to, when they record one.
    pub(super) fn device(&self) -> Option<BdAddr> {
        self.keys.as_ref().and_then(|saved| saved.device)
    }

    pub(super) const fn take_case_reading(&mut self) -> Option<Charge> {
        self.case_reading.take()
    }

    pub(super) const fn wanted(&self) -> bool {
        self.keys.is_some() && !self.link_up
    }

    pub(super) fn read(
        &mut self,
        state: &mut State,
        sighting: &Sighting,
        active_device: Option<BdAddr>,
        now: Duration,
    ) -> Option<BdAddr> {
        let saved = self.keys.as_ref().filter(|_| !self.link_up)?;
        // Legacy keys without an address can supply readings only while no device holds the link.
        if active_device.is_some_and(|device| saved.device != Some(device)) {
            return None;
        }
        let (in_case, connection, case_reading) = read(state, &saved.keys, sighting)?;
        self.case_reading = case_reading;
        state.advert_device = saved.device;
        if state.connected || state.advert_intake != AdvertIntake::Listening {
            return None;
        }
        let device = saved.device?;
        let worn = state.ear.any_in_ear();
        self.last_seen = Some(AdvertObservation {
            device,
            worn,
            connection,
            at: now,
        });
        let edge = self.was_worn.replace(worn) == Some(false) && worn;
        self.clear_hold(worn, in_case, now);
        let cooled = self.last_connect.is_none_or(|last| {
            now.saturating_sub(last) >= Duration::from_millis(CONNECT_COOLDOWN_MS)
        });
        let skipped = if connection != ConnectionState::Disconnected {
            Some("the advert does not report disconnection")
        } else if self.hold != Hold::None {
            Some("held after a disconnect")
        } else if !cooled {
            Some("cooldown")
        } else {
            None
        };
        if edge {
            self.skipped = skipped;
        }
        (edge && skipped.is_none()).then_some(device)
    }

    /// Why the last wear edge dialed nothing, once.
    pub(super) const fn take_skipped(&mut self) -> Option<&'static str> {
        self.skipped.take()
    }

    pub(super) fn connect_attempted(&mut self, now: Duration) {
        self.last_connect = Some(now);
    }

    pub(super) fn manual_disconnect(&mut self) {
        self.hold = Hold::Explicit;
        self.interrupt_wear_observation();
    }

    pub(super) fn external_disconnect(&mut self) {
        if self.hold != Hold::Explicit {
            self.hold = Hold::External;
        }
        self.interrupt_wear_observation();
    }

    pub(super) const fn manual_disconnect_held(&self) -> bool {
        !matches!(self.hold, Hold::None)
    }

    pub(super) fn interrupt_wear_observation(&mut self) {
        self.was_worn = None;
        self.out_since = None;
    }

    pub(super) fn clear_observation(&mut self) {
        self.last_seen = None;
    }

    pub(super) fn prune(&mut self, now: Duration) {
        if self
            .last_seen
            .is_some_and(|obs| now.saturating_sub(obs.at) >= Duration::from_millis(ADVERT_FRESH_MS))
        {
            self.last_seen = None;
        }
    }

    pub(super) fn switch_candidate(&self, now: Duration) -> Option<BdAddr> {
        let obs = self.last_seen?;
        if self.link_up || self.hold == Hold::Explicit || !obs.worn {
            return None;
        }
        if now.saturating_sub(obs.at) >= Duration::from_millis(ADVERT_FRESH_MS) {
            return None;
        }
        matches!(
            obs.connection,
            ConnectionState::Disconnected | ConnectionState::Idle | ConnectionState::Music
        )
        .then_some(obs.device)
    }

    pub(super) fn switch_deadline(&self) -> Option<Duration> {
        let obs = self.last_seen?;
        if self.link_up || self.hold == Hold::Explicit || !obs.worn {
            return None;
        }
        matches!(
            obs.connection,
            ConnectionState::Disconnected | ConnectionState::Idle | ConnectionState::Music
        )
        .then(|| {
            obs.at
                .saturating_add(Duration::from_millis(ADVERT_FRESH_MS))
        })
    }

    fn clear_hold(&mut self, worn: bool, in_case: bool, now: Duration) {
        if self.hold == Hold::None {
            return;
        }
        if !worn {
            self.out_since.get_or_insert(now);
        }
        if (!worn && in_case)
            || self.out_since.is_some_and(|since| {
                now.saturating_sub(since) >= Duration::from_millis(MANUAL_HOLD_CLEAR_MS)
            })
        {
            self.hold = Hold::None;
            self.out_since = None;
        } else if worn {
            self.out_since = None;
        }
    }

    /// `Effect::Monitor` exactly when the signal changes whether the monitor is wanted.
    pub(super) fn follow(&mut self, signal: &Signal) -> Option<Effect> {
        let was = self.wanted();
        match signal {
            Signal::Up { .. } => {
                self.link_up = true;
                self.hold = Hold::None;
                self.last_seen = None;
                self.interrupt_wear_observation();
            }
            Signal::Down => self.link_up = false,
            Signal::Lost { .. }
            | Signal::Uplink(_)
            | Signal::Awareness(_)
            | Signal::Sensor(_)
            | Signal::AudioSource(_) => {}
            Signal::Keys(keys) => {
                if self.keys.as_ref() != Some(keys) {
                    self.interrupt_wear_observation();
                }
                self.keys = Some(keys.clone());
            }
        }
        let now = self.wanted();
        (now != was).then_some(Effect::Monitor(now))
    }
}

/// Updates status from a resolved proximity advert and returns case evidence, the connection state and the decrypted case.
fn read(
    state: &mut State,
    keys: &ProximityKeys,
    sighting: &Sighting,
) -> Option<(bool, ConnectionState, Option<Charge>)> {
    if !proximity::resolves(sighting.address, &keys.identity) {
        return None;
    }
    let advert = proximity::parse(&sighting.data).ok()?;
    if let Product::AirPods(model) = product(advert.product) {
        state.model = model;
    }
    let headset = state.model.capabilities().is_headset;
    let opened = proximity::open(&advert.sealed, &keys.payload);
    let decrypted = BatteryReport::parse_decrypted(
        &opened,
        advert.primary_left,
        advert.this_pod_in_case,
        headset,
    );
    let mut both_charging = false;
    let mut exact_case = None;
    if let Ok(report) = decrypted {
        both_charging = [report.batteries.left, report.batteries.right]
            .into_iter()
            .all(|charge| charge.is_some_and(|charge| charge.charging));
        exact_case = report.batteries.case;
        state.batteries.apply(&report);
        state.primary = report.primary.or(state.primary);
    }
    // A headset has no case, and its nibble reads 0 rather than the unknown 15.
    if !headset
        && exact_case.is_none()
        && let Some(tenths) = advert.case
    {
        state.batteries.case = Some(coarse_case(state.batteries.case, tenths));
    }
    state.ear = advert.ear;
    state.lid_state = match advert.lid {
        Lid::Open => LidState::Open,
        Lid::Closed => LidState::Closed,
        Lid::Unknown => LidState::Unknown,
    };
    let in_case = advert.this_pod_in_case && (advert.lid == Lid::Closed || both_charging);
    Some((in_case, advert.connection, exact_case))
}

/// Assumes the clear nibble is the percent's tens digit, so a held reading in the same ten keeps its level and takes only the charging flag.
fn coarse_case(held: Option<Charge>, tenths: Charge) -> Charge {
    match held {
        Some(held) if case_memory::same_ten(held.level, tenths.level) => Charge {
            charging: tenths.charging,
            ..held
        },
        Some(_) | None => tenths,
    }
}

#[cfg(test)]
mod tests;
