//! Sensor policy for AirPods Pro 3 heart rate and IMU head tracking over `RTBuddy` (`0x0017`).

use std::time::Duration;

use pods_proto::control::{ControlCommand, ControlId};
use pods_proto::model::Model;
use pods_proto::sensor::{
    HEAD_TRACKING_INTERVAL_US, HEART_RATE_INTERVAL_US, HEART_RATE_LOG_TYPE, HeartRateSample,
    LEGACY_HEART_RATE_SERVICES, LEGACY_MOTION_SERVICES, MotionSample, OPEN_SERVICES, Orientation,
    REPORT_INTERVAL_ID, SERVICE_CMA_COMMAND, SERVICE_DEVMOTION6, SERVICE_HEARTRATE,
    SERVICE_HEARTRATE_COMMAND, SERVICE_HEARTRATE_V2, SensorKind, SensorPacket,
    encode_request_all_descriptors, encode_service_setting,
};

use super::{Effect, Fact};
use crate::link::Signal;
use crate::state::{SensorState, State};

/// Pause after sending `HRM_STATE = 1` before sending the `SensorDataWX` interval setting.
const HEART_SETTING_DELAY_MS: u64 = 120;
/// Watchdog ceiling waiting for a sample before restarting the stream once.
const WATCHDOG_MS: u64 = 12_000;
/// Maximum start attempts per wear/enable cycle before waiting quietly until the next edge.
const MAX_ATTEMPTS: u8 = 2;

#[derive(Debug, Default)]
enum HeartStream {
    #[default]
    Idle,
    Opening {
        step: usize,
        next_at: Duration,
        attempts: u8,
    },
    Waiting {
        watchdog_at: Option<Duration>,
        attempts: u8,
        started_services: Vec<u8>,
    },
    Active {
        bpm: u8,
        watchdog_at: Duration,
        started_services: Vec<u8>,
    },
}

#[derive(Debug, Default)]
enum MotionStream {
    #[default]
    Idle,
    Waiting {
        watchdog_at: Option<Duration>,
        attempts: u8,
        started_service: u8,
    },
    Active {
        reference: Option<[i16; 3]>,
        orientation: Option<Orientation>,
        watchdog_at: Duration,
        started_service: u8,
    },
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum LinkProbe {
    #[default]
    Idle,
    Requested,
    FocusClaimed,
    Opened,
}

#[derive(Debug, Default)]
pub(super) struct Sensors {
    seq: u32,
    probe: LinkProbe,
    announced_heart: Option<u8>,
    announced_motion: Option<u8>,
    heart_descriptor_seen: bool,
    motion_descriptor_seen: bool,
    last_descriptor_seq: Option<u32>,
    heart: HeartStream,
    motion: MotionStream,
}

impl Sensors {
    pub(super) fn step(&mut self, state: &State, fact: &Fact, now: Duration) -> Vec<Effect> {
        let mut effects = Vec::new();
        match fact {
            Fact::Link(Signal::Up { .. }) => {
                self.reset_link();
                self.maybe_request_descriptors(state, &mut effects);
                self.reconcile_heart(state, now, &mut effects);
                self.reconcile_motion(state, now, &mut effects);
            }
            Fact::Link(Signal::Down | Signal::Lost { .. }) => {
                self.reset_link();
            }
            Fact::Link(Signal::Sensor(packet)) => {
                self.maybe_request_descriptors(state, &mut effects);
                self.on_sensor_packet(state, packet, now, &mut effects);
                self.reconcile_heart(state, now, &mut effects);
                self.reconcile_motion(state, now, &mut effects);
            }
            Fact::Changed => {
                self.maybe_request_descriptors(state, &mut effects);
                self.reconcile_heart(state, now, &mut effects);
                self.reconcile_motion(state, now, &mut effects);
            }
            Fact::Tick => {
                self.tick_heart(state, now, &mut effects);
                self.tick_motion(state, now, &mut effects);
            }
            Fact::Exit => {
                self.stop_heart(state.connected, &mut effects);
                self.stop_motion(state.connected, &mut effects);
            }
            Fact::Link(
                Signal::Keys(_) | Signal::Uplink(_) | Signal::Awareness(_) | Signal::AudioSource(_),
            )
            | Fact::Sleep(_)
            | Fact::Audio(_)
            | Fact::Paused(..)
            | Fact::PauseCut(_)
            | Fact::Advert(_)
            | Fact::Monitor(_)
            | Fact::Mic(_)
            | Fact::Dictation(_) => {}
        }
        effects
    }

    #[must_use]
    pub(super) fn deadline(&self) -> Option<Duration> {
        let heart = match &self.heart {
            HeartStream::Idle => None,
            HeartStream::Opening { next_at, .. }
            | HeartStream::Active {
                watchdog_at: next_at,
                ..
            } => Some(*next_at),
            HeartStream::Waiting { watchdog_at, .. } => *watchdog_at,
        };
        let motion = match &self.motion {
            MotionStream::Idle => None,
            MotionStream::Waiting { watchdog_at, .. } => *watchdog_at,
            MotionStream::Active { watchdog_at, .. } => Some(*watchdog_at),
        };
        heart.into_iter().chain(motion).min()
    }

    pub(super) fn show(&self, state: &mut State) {
        self.show_heart(state);
        self.show_motion(state);
    }

    fn show_heart(&self, state: &mut State) {
        let caps = state.capabilities();
        if !state.heart_rate.enabled || !state.connected || state.model == Model::Unknown {
            state.heart_rate.clear_reading();
            return;
        }
        if !caps.heart_rate {
            state.heart_rate.state = SensorState::Unsupported;
            state.heart_rate.bpm = None;
            return;
        }
        if !state.ear.any_in_ear() {
            state.heart_rate.state = SensorState::NotWorn;
            state.heart_rate.bpm = None;
            return;
        }
        match &self.heart {
            HeartStream::Active { bpm, .. } => {
                state.heart_rate.state = SensorState::Active;
                state.heart_rate.bpm = Some(*bpm);
            }
            HeartStream::Idle | HeartStream::Opening { .. } | HeartStream::Waiting { .. } => {
                state.heart_rate.state = SensorState::Waiting;
                state.heart_rate.bpm = None;
            }
        }
    }

    fn show_motion(&self, state: &mut State) {
        let caps = state.capabilities();
        if !state.head_tracking.enabled || !state.connected || state.model == Model::Unknown {
            state.head_tracking.clear_reading();
            return;
        }
        if !caps.head_tracking {
            state.head_tracking.state = SensorState::Unsupported;
            state.head_tracking.pitch = None;
            state.head_tracking.yaw = None;
            state.head_tracking.roll = None;
            return;
        }
        if !state.ear.any_in_ear() && !caps.is_headset {
            state.head_tracking.state = SensorState::NotWorn;
            state.head_tracking.pitch = None;
            state.head_tracking.yaw = None;
            state.head_tracking.roll = None;
            return;
        }
        match &self.motion {
            MotionStream::Active {
                orientation: Some(orientation),
                ..
            } => {
                state.head_tracking.state = SensorState::Active;
                state.head_tracking.pitch = Some(orientation.pitch);
                state.head_tracking.yaw = Some(orientation.yaw);
                state.head_tracking.roll = Some(orientation.roll);
            }
            MotionStream::Idle
            | MotionStream::Waiting { .. }
            | MotionStream::Active {
                orientation: None, ..
            } => {
                state.head_tracking.state = SensorState::Waiting;
                state.head_tracking.pitch = None;
                state.head_tracking.yaw = None;
                state.head_tracking.roll = None;
            }
        }
    }

    fn next_seq(&mut self) -> u32 {
        let seq = self.seq;
        self.seq = self.seq.wrapping_add(1) & 0x7fff_ffff;
        seq
    }

    fn reset_link(&mut self) {
        self.seq = 0;
        self.probe = LinkProbe::Idle;
        self.announced_heart = None;
        self.announced_motion = None;
        self.heart_descriptor_seen = false;
        self.motion_descriptor_seen = false;
        self.last_descriptor_seq = None;
        self.heart = HeartStream::Idle;
        self.motion = MotionStream::Idle;
    }

    fn maybe_request_descriptors(&mut self, state: &State, effects: &mut Vec<Effect>) {
        if self.probe != LinkProbe::Idle || !state.connected || state.model == Model::Unknown {
            return;
        }
        let caps = state.capabilities();
        if !caps.heart_rate && !caps.head_tracking {
            return;
        }
        self.probe = LinkProbe::Requested;
        let seq = self.next_seq();
        effects.push(Effect::LinkSend(encode_request_all_descriptors(seq)));
    }

    fn on_sensor_packet(
        &mut self,
        state: &State,
        packet: &SensorPacket,
        now: Duration,
        effects: &mut Vec<Effect>,
    ) {
        if !matches!(packet.log_type, 1 | 3) {
            return;
        }
        if !packet.descriptors.is_empty() {
            let (heart_changed, motion_changed) = self.discover_descriptors(packet);
            if heart_changed
                && matches!(
                    self.heart,
                    HeartStream::Waiting { .. } | HeartStream::Active { .. }
                )
            {
                self.stop_heart(state.connected, effects);
                self.reconcile_heart(state, now, effects);
            }
            if motion_changed && !matches!(self.motion, MotionStream::Idle) {
                self.stop_motion(state.connected, effects);
                self.reconcile_motion(state, now, effects);
            }
        }
        for command in &packet.commands {
            if self.accepts_heart_service(command.service)
                && !matches!(self.heart, HeartStream::Idle)
                && let Some(sample) = HeartRateSample::parse(&command.payload)
            {
                let started_services = match &self.heart {
                    HeartStream::Waiting {
                        started_services, ..
                    }
                    | HeartStream::Active {
                        started_services, ..
                    } => started_services.clone(),
                    HeartStream::Idle | HeartStream::Opening { .. } => self.heart_services(),
                };
                self.heart = HeartStream::Active {
                    bpm: sample.bpm,
                    watchdog_at: after(now, WATCHDOG_MS),
                    started_services,
                };
            }
            if self.accepts_motion_service(command.service)
                && !matches!(self.motion, MotionStream::Idle)
                && let Some(sample) = MotionSample::parse(&command.payload)
            {
                let (existing_ref, existing_orient, started_service) = match &self.motion {
                    MotionStream::Waiting {
                        started_service, ..
                    } => (None, None, *started_service),
                    MotionStream::Active {
                        reference,
                        orientation,
                        started_service,
                        ..
                    } => (*reference, *orientation, *started_service),
                    MotionStream::Idle => (None, None, self.motion_service(state.model)),
                };
                let (reference, orientation) = match sample.relative_orientation(existing_ref) {
                    Some((reference, orientation)) => (Some(reference), Some(orientation)),
                    None => (existing_ref, existing_orient),
                };
                self.motion = MotionStream::Active {
                    reference,
                    orientation,
                    watchdog_at: after(now, WATCHDOG_MS),
                    started_service,
                };
            }
        }
    }

    fn discover_descriptors(&mut self, packet: &SensorPacket) -> (bool, bool) {
        let mut consistent = true;
        for (i, a) in packet.descriptors.iter().enumerate() {
            for b in packet.descriptors.iter().skip(i.saturating_add(1)) {
                if (a.service == b.service) != (a.kind == b.kind) {
                    consistent = false;
                }
            }
        }
        if !consistent {
            return (false, false);
        }
        // seq restarting at 1 means the buds re-announced from scratch.
        let restart = packet.seq == 1 && self.last_descriptor_seq.is_some_and(|prev| prev > 1);
        let mut motion = if restart { None } else { self.announced_motion };
        let mut heart = if restart { None } else { self.announced_heart };
        for entry in &packet.descriptors {
            match entry.kind {
                SensorKind::Motion => {
                    if heart == Some(entry.service) {
                        return (false, false);
                    }
                    motion = Some(entry.service);
                }
                SensorKind::HeartRate => {
                    if motion == Some(entry.service) {
                        return (false, false);
                    }
                    heart = Some(entry.service);
                }
            }
        }
        let heart_changed = heart != self.announced_heart;
        let motion_changed = motion != self.announced_motion;
        self.announced_heart = heart;
        self.announced_motion = motion;
        self.heart_descriptor_seen |= heart.is_some();
        self.motion_descriptor_seen |= motion.is_some();
        self.last_descriptor_seq = Some(packet.seq);
        (heart_changed, motion_changed)
    }

    fn accepts_heart_service(&self, service: u8) -> bool {
        if let Some(announced) = self.announced_heart {
            service == announced
        } else {
            !self.heart_descriptor_seen
                && LEGACY_HEART_RATE_SERVICES.contains(&service)
                && self.announced_motion != Some(service)
        }
    }

    fn accepts_motion_service(&self, service: u8) -> bool {
        if let Some(announced) = self.announced_motion {
            service == announced
        } else {
            !self.motion_descriptor_seen
                && LEGACY_MOTION_SERVICES.contains(&service)
                && self.announced_heart != Some(service)
        }
    }

    fn heart_services(&self) -> Vec<u8> {
        self.announced_heart.map_or_else(
            || {
                vec![
                    SERVICE_HEARTRATE_COMMAND,
                    SERVICE_HEARTRATE_V2,
                    SERVICE_HEARTRATE,
                ]
            },
            |service| vec![service],
        )
    }

    fn motion_service(&self, model: Model) -> u8 {
        self.announced_motion.unwrap_or(match model {
            Model::AirPods5 | Model::AirPods5WirelessCase => SERVICE_CMA_COMMAND,
            Model::Unknown
            | Model::AirPods1
            | Model::AirPods2
            | Model::AirPods3
            | Model::AirPodsPro
            | Model::AirPodsPro2Lightning
            | Model::AirPodsPro2USBC
            | Model::AirPodsMaxLightning
            | Model::AirPodsMaxUSBC
            | Model::AirPods4
            | Model::AirPods4ANC
            | Model::AirPodsPro3
            | Model::AirPodsMax2 => SERVICE_DEVMOTION6,
        })
    }

    fn ensure_sensor_focus(&mut self, effects: &mut Vec<Effect>) {
        if !self.heart_descriptor_seen
            && !self.motion_descriptor_seen
            && matches!(self.probe, LinkProbe::Idle | LinkProbe::Requested)
        {
            effects.push(Effect::LinkSend(
                ControlCommand::switch(ControlId::SENSOR_FOCUS, true).encode(),
            ));
            self.probe = LinkProbe::FocusClaimed;
        }
    }

    fn reconcile_heart(&mut self, state: &State, now: Duration, effects: &mut Vec<Effect>) {
        let want = state.connected
            && state.heart_rate.enabled
            && state.capabilities().heart_rate
            && state.ear.any_in_ear();
        if !want {
            self.stop_heart(state.connected, effects);
            return;
        }
        if matches!(self.heart, HeartStream::Idle) {
            self.ensure_sensor_focus(effects);
            self.start_heart_opening(now, 0, effects);
        }
    }

    fn start_heart_opening(&mut self, now: Duration, attempts: u8, effects: &mut Vec<Effect>) {
        if self.probe == LinkProbe::Opened {
            effects.push(Effect::LinkSend(
                ControlCommand::switch(ControlId::HEART_RATE_MONITOR, true).encode(),
            ));
            self.heart = HeartStream::Opening {
                step: OPEN_SERVICES.len().saturating_add(1),
                next_at: after(now, HEART_SETTING_DELAY_MS),
                attempts,
            };
            return;
        }
        if let Some(&(packet, pause_ms)) = OPEN_SERVICES.first() {
            effects.push(Effect::LinkSend(packet.to_vec()));
            self.heart = HeartStream::Opening {
                step: 1,
                next_at: after(now, pause_ms),
                attempts,
            };
        }
    }

    fn tick_heart(&mut self, state: &State, now: Duration, effects: &mut Vec<Effect>) {
        match &self.heart {
            HeartStream::Opening {
                step,
                next_at,
                attempts,
            } if now >= *next_at => {
                let step = *step;
                let attempts = *attempts;
                if let Some(&(packet, pause_ms)) = OPEN_SERVICES.get(step) {
                    effects.push(Effect::LinkSend(packet.to_vec()));
                    self.heart = HeartStream::Opening {
                        step: step.saturating_add(1),
                        next_at: after(now, pause_ms),
                        attempts,
                    };
                } else if step == OPEN_SERVICES.len() {
                    self.probe = LinkProbe::Opened;
                    if !self.heart_descriptor_seen && !self.motion_descriptor_seen {
                        let seq = self.next_seq();
                        effects.push(Effect::LinkSend(encode_request_all_descriptors(seq)));
                    }
                    effects.push(Effect::LinkSend(
                        ControlCommand::switch(ControlId::HEART_RATE_MONITOR, true).encode(),
                    ));
                    self.heart = HeartStream::Opening {
                        step: step.saturating_add(1),
                        next_at: after(now, HEART_SETTING_DELAY_MS),
                        attempts,
                    };
                    self.reconcile_motion(state, now, effects);
                } else {
                    let services = self.heart_services();
                    for &service in &services {
                        let seq = self.next_seq();
                        effects.push(Effect::LinkSend(encode_service_setting(
                            seq,
                            service,
                            REPORT_INTERVAL_ID,
                            HEART_RATE_INTERVAL_US,
                            Some(HEART_RATE_LOG_TYPE),
                        )));
                    }
                    self.heart = HeartStream::Waiting {
                        watchdog_at: Some(after(now, WATCHDOG_MS)),
                        attempts,
                        started_services: services,
                    };
                }
            }
            HeartStream::Waiting {
                watchdog_at: Some(at),
                attempts,
                ..
            } if now >= *at => {
                let next_attempt = attempts.saturating_add(1);
                self.stop_heart(state.connected, effects);
                if next_attempt < MAX_ATTEMPTS && state.connected && state.heart_rate.enabled {
                    if !self.heart_descriptor_seen && !self.motion_descriptor_seen {
                        effects.push(Effect::LinkSend(
                            ControlCommand::switch(ControlId::SENSOR_FOCUS, true).encode(),
                        ));
                        let seq = self.next_seq();
                        effects.push(Effect::LinkSend(encode_request_all_descriptors(seq)));
                    }
                    self.start_heart_opening(now, next_attempt, effects);
                } else {
                    self.heart = HeartStream::Waiting {
                        watchdog_at: None,
                        attempts: MAX_ATTEMPTS,
                        started_services: Vec::new(),
                    };
                }
            }
            HeartStream::Active { watchdog_at, .. } if now >= *watchdog_at => {
                self.stop_heart(state.connected, effects);
                if state.connected && state.heart_rate.enabled {
                    self.start_heart_opening(now, 1, effects);
                }
            }
            HeartStream::Idle
            | HeartStream::Opening { .. }
            | HeartStream::Waiting { .. }
            | HeartStream::Active { .. } => {}
        }
    }

    fn stop_heart(&mut self, connected: bool, effects: &mut Vec<Effect>) {
        let was = std::mem::replace(&mut self.heart, HeartStream::Idle);
        if !connected {
            return;
        }
        match was {
            HeartStream::Idle => {}
            HeartStream::Opening { step, .. } => {
                if step > OPEN_SERVICES.len() {
                    effects.push(Effect::LinkSend(
                        ControlCommand::switch(ControlId::HEART_RATE_MONITOR, false).encode(),
                    ));
                }
            }
            HeartStream::Waiting {
                started_services, ..
            }
            | HeartStream::Active {
                started_services, ..
            } => {
                for service in &started_services {
                    let seq = self.next_seq();
                    effects.push(Effect::LinkSend(encode_service_setting(
                        seq,
                        *service,
                        REPORT_INTERVAL_ID,
                        0,
                        Some(HEART_RATE_LOG_TYPE),
                    )));
                }
                if !started_services.is_empty() {
                    effects.push(Effect::LinkSend(
                        ControlCommand::switch(ControlId::HEART_RATE_MONITOR, false).encode(),
                    ));
                }
            }
        }
    }

    fn reconcile_motion(&mut self, state: &State, now: Duration, effects: &mut Vec<Effect>) {
        let caps = state.capabilities();
        let want = state.connected
            && state.head_tracking.enabled
            && caps.head_tracking
            && (state.ear.any_in_ear() || caps.is_headset);
        if !want {
            self.stop_motion(state.connected, effects);
            return;
        }
        if matches!(
            self.heart,
            HeartStream::Opening { step, .. } if step <= OPEN_SERVICES.len()
        ) {
            return;
        }
        if matches!(self.motion, MotionStream::Idle) {
            self.ensure_sensor_focus(effects);
            self.start_motion(state.model, now, 0, effects);
        }
    }

    fn start_motion(
        &mut self,
        model: Model,
        now: Duration,
        attempts: u8,
        effects: &mut Vec<Effect>,
    ) {
        let service = self.motion_service(model);
        let seq = self.next_seq();
        effects.push(Effect::LinkSend(encode_service_setting(
            seq,
            service,
            REPORT_INTERVAL_ID,
            HEAD_TRACKING_INTERVAL_US,
            None,
        )));
        self.motion = MotionStream::Waiting {
            watchdog_at: Some(after(now, WATCHDOG_MS)),
            attempts,
            started_service: service,
        };
    }

    fn tick_motion(&mut self, state: &State, now: Duration, effects: &mut Vec<Effect>) {
        match &self.motion {
            MotionStream::Waiting {
                watchdog_at: Some(at),
                attempts,
                ..
            } if now >= *at => {
                let next_attempt = attempts.saturating_add(1);
                self.stop_motion(state.connected, effects);
                if next_attempt < MAX_ATTEMPTS && state.connected && state.head_tracking.enabled {
                    if !self.heart_descriptor_seen && !self.motion_descriptor_seen {
                        effects.push(Effect::LinkSend(
                            ControlCommand::switch(ControlId::SENSOR_FOCUS, true).encode(),
                        ));
                        let seq = self.next_seq();
                        effects.push(Effect::LinkSend(encode_request_all_descriptors(seq)));
                    }
                    self.start_motion(state.model, now, next_attempt, effects);
                } else {
                    self.motion = MotionStream::Waiting {
                        watchdog_at: None,
                        attempts: MAX_ATTEMPTS,
                        started_service: 0,
                    };
                }
            }
            MotionStream::Active { watchdog_at, .. } if now >= *watchdog_at => {
                self.stop_motion(state.connected, effects);
                if state.connected && state.head_tracking.enabled {
                    self.start_motion(state.model, now, 1, effects);
                }
            }
            MotionStream::Idle | MotionStream::Waiting { .. } | MotionStream::Active { .. } => {}
        }
    }

    fn stop_motion(&mut self, connected: bool, effects: &mut Vec<Effect>) {
        let was = std::mem::replace(&mut self.motion, MotionStream::Idle);
        if !connected {
            return;
        }
        match was {
            MotionStream::Waiting {
                started_service, ..
            }
            | MotionStream::Active {
                started_service, ..
            } if started_service != 0 => {
                let seq = self.next_seq();
                effects.push(Effect::LinkSend(encode_service_setting(
                    seq,
                    started_service,
                    REPORT_INTERVAL_ID,
                    0,
                    None,
                )));
            }
            MotionStream::Idle | MotionStream::Waiting { .. } | MotionStream::Active { .. } => {}
        }
    }
}

fn after(now: Duration, millis: u64) -> Duration {
    now.saturating_add(Duration::from_millis(millis))
}

#[cfg(test)]
mod tests;
