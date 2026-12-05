//! Automatic AirPods audio switching when desktop media playback starts while buds are worn.

use std::mem;
use std::time::Duration;

use pods_proto::addr::BdAddr;
use pods_proto::control::{ControlCommand, ControlId};

use super::audio::{AudioFact, AudioRequest, PlaybackStream, SinkFact};
use super::{Effect, Fact};
use crate::link::Signal;
use crate::state::State;

const PLAYBACK_DEBOUNCE_MS: u64 = 400;
const TAKEOVER_COOLDOWN_MS: u64 = 5_000;
const SWITCH_ROUTE_WINDOW_MS: u64 = 12_000;
const SWITCH_AUDIO_ASK_MS: u64 = 2_000;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum WatchState {
    #[default]
    Off,
    WaitingBaseline,
    Watching,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum AudioProfile {
    #[default]
    Normal,
    Headset,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum PeerCall {
    #[default]
    Clear,
    Active,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum AdapterWatch {
    #[default]
    Idle,
    Active,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingTrigger {
    streams: Vec<u32>,
    fire_at: Duration,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
enum RoutingState {
    #[default]
    Idle,
    Connecting {
        streams: Vec<u32>,
        until: Duration,
    },
    WaitingCard {
        streams: Vec<u32>,
        since: Duration,
        until: Duration,
        audio_asked: bool,
    },
}

#[derive(Debug, Default)]
pub(super) struct AutoSwitch {
    watch: WatchState,
    adapter_watch: AdapterWatch,
    active_streams: Vec<PlaybackStream>,
    pending: Option<PendingTrigger>,
    routing: RoutingState,
    sink: Option<SinkFact>,
    audio_profile: AudioProfile,
    peer_call: PeerCall,
    last_trigger: Option<Duration>,
    external_drop_at: Option<Duration>,
}

impl AutoSwitch {
    pub(super) fn manual_disconnect(&mut self) {
        self.pending = None;
        self.routing = RoutingState::Idle;
    }

    pub(super) fn external_disconnect(&mut self, now: Duration) {
        self.pending = None;
        self.routing = RoutingState::Idle;
        self.external_drop_at = Some(now);
    }

    pub(super) fn deadline(&self) -> Option<Duration> {
        let routing_due = match self.routing {
            RoutingState::Idle => None,
            RoutingState::Connecting { until, .. }
            | RoutingState::WaitingCard {
                until,
                audio_asked: true,
                ..
            } => Some(until),
            RoutingState::WaitingCard {
                since,
                until,
                audio_asked: false,
                ..
            } => Some(until.min(since.saturating_add(Duration::from_millis(SWITCH_AUDIO_ASK_MS)))),
        };
        self.pending
            .as_ref()
            .map(|pending| pending.fire_at)
            .into_iter()
            .chain(routing_due)
            .min()
    }

    pub(super) fn step(
        &mut self,
        state: &State,
        fact: &Fact,
        advert_candidate: Option<BdAddr>,
        now: Duration,
    ) -> Vec<Effect> {
        let mut effects = Vec::new();
        self.apply_fact(state, fact, advert_candidate, now, &mut effects);
        self.advance_timers(state, advert_candidate, now, &mut effects);
        self.reconcile_watch(state, advert_candidate, &mut effects);
        effects
    }

    fn apply_fact(
        &mut self,
        state: &State,
        fact: &Fact,
        advert_candidate: Option<BdAddr>,
        now: Duration,
        effects: &mut Vec<Effect>,
    ) {
        match fact {
            Fact::Link(Signal::Up { .. }) => self.on_link_up(now, effects),
            Fact::Link(Signal::Down | Signal::Lost { .. }) => {
                self.sink = None;
                self.audio_profile = AudioProfile::Normal;
                self.peer_call = PeerCall::Clear;
                self.routing = RoutingState::Idle;
            }
            Fact::Link(Signal::AudioSource(source)) => {
                self.peer_call = if self.audio_profile == AudioProfile::Normal
                    && source.is_call()
                    && !source.is_zero()
                {
                    PeerCall::Active
                } else {
                    PeerCall::Clear
                };
                if self.peer_call == PeerCall::Active {
                    self.pending = None;
                    self.routing = RoutingState::Idle;
                }
            }
            Fact::Audio(AudioFact::Headset(headset)) => {
                self.audio_profile = if *headset {
                    self.pending = None;
                    self.routing = RoutingState::Idle;
                    AudioProfile::Headset
                } else {
                    AudioProfile::Normal
                };
            }
            Fact::Audio(AudioFact::Down) => self.sink = None,
            Fact::Audio(AudioFact::Sink(sink)) => self.on_sink(state, *sink, effects),
            Fact::Audio(AudioFact::Playback(next)) => {
                self.on_playback(state, next, advert_candidate, now);
            }
            Fact::Changed => {
                if !state.auto_switch {
                    self.pending = None;
                    self.routing = RoutingState::Idle;
                } else if state.connected && !state.ear.any_in_ear() {
                    self.pending = None;
                }
            }
            Fact::Exit => {
                self.pending = None;
                self.routing = RoutingState::Idle;
                self.watch = WatchState::Off;
                self.active_streams.clear();
            }
            Fact::Link(
                Signal::Keys(_) | Signal::Uplink(_) | Signal::Awareness(_) | Signal::Sensor(_),
            )
            | Fact::Audio(_)
            | Fact::Sleep(_)
            | Fact::Tick
            | Fact::Paused(..)
            | Fact::PauseCut(_)
            | Fact::Advert(_)
            | Fact::Monitor(_)
            | Fact::Mic(_)
            | Fact::Dictation(_) => {}
        }
    }

    fn on_link_up(&mut self, now: Duration, effects: &mut Vec<Effect>) {
        self.sink = None;
        self.audio_profile = AudioProfile::Normal;
        self.peer_call = PeerCall::Clear;
        if self.watch == WatchState::Off {
            self.watch = WatchState::WaitingBaseline;
        }
        if let RoutingState::Connecting { streams, until } = mem::take(&mut self.routing) {
            effects.push(Effect::LinkSend(
                ControlCommand::switch(ControlId::SENSOR_FOCUS, true).encode(),
            ));
            self.routing = RoutingState::WaitingCard {
                streams,
                since: now,
                until,
                audio_asked: false,
            };
        }
    }

    fn on_sink(&mut self, state: &State, sink: Option<SinkFact>, effects: &mut Vec<Effect>) {
        self.sink = sink;
        if sink.is_some()
            && let RoutingState::WaitingCard { streams, .. } = mem::take(&mut self.routing)
        {
            let live = self.live_streams(&streams);
            if !live.is_empty()
                && state.auto_switch
                && state.connected
                && state.ear.any_in_ear()
                && self.audio_profile == AudioProfile::Normal
                && self.peer_call == PeerCall::Clear
            {
                effects.push(Effect::Audio(AudioRequest::RoutePlayback { streams: live }));
            }
        }
    }

    fn on_playback(
        &mut self,
        state: &State,
        next: &[PlaybackStream],
        advert_candidate: Option<BdAddr>,
        now: Duration,
    ) {
        let prev = mem::replace(&mut self.active_streams, next.to_vec());
        if self.watch == WatchState::WaitingBaseline {
            self.watch = WatchState::Watching;
            self.pending = None;
            return;
        }
        self.watch = WatchState::Watching;
        if let Some(pending) = &mut self.pending {
            pending
                .streams
                .retain(|id| self.active_streams.iter().any(|stream| stream.index == *id));
            if pending.streams.is_empty() {
                self.pending = None;
            }
        }
        let eligible = state.auto_switch
            && self.audio_profile == AudioProfile::Normal
            && self.peer_call == PeerCall::Clear
            && if state.connected {
                state.ear.any_in_ear()
            } else {
                advert_candidate.is_some()
            };
        if !eligible {
            return;
        }
        let new_ids: Vec<u32> = self
            .active_streams
            .iter()
            .filter(|stream| !prev.iter().any(|old| old.index == stream.index))
            .filter(|stream| {
                !state.connected
                    || !self
                        .sink
                        .is_some_and(|sink| sink.is_default && sink.index == stream.sink_index)
            })
            .map(|stream| stream.index)
            .collect();
        if new_ids.is_empty() {
            return;
        }
        if let Some(pending) = &mut self.pending {
            for id in new_ids {
                if !pending.streams.contains(&id) {
                    pending.streams.push(id);
                }
            }
        } else {
            self.pending = Some(PendingTrigger {
                streams: new_ids,
                fire_at: now.saturating_add(Duration::from_millis(PLAYBACK_DEBOUNCE_MS)),
            });
        }
    }

    fn advance_timers(
        &mut self,
        state: &State,
        advert_candidate: Option<BdAddr>,
        now: Duration,
        effects: &mut Vec<Effect>,
    ) {
        match &mut self.routing {
            RoutingState::Idle => {}
            RoutingState::Connecting { until, .. } => {
                if now >= *until {
                    self.routing = RoutingState::Idle;
                }
            }
            RoutingState::WaitingCard {
                since,
                until,
                audio_asked,
                ..
            } => {
                if now >= *until {
                    self.routing = RoutingState::Idle;
                } else if self.sink.is_none()
                    && !*audio_asked
                    && now >= since.saturating_add(Duration::from_millis(SWITCH_AUDIO_ASK_MS))
                {
                    *audio_asked = true;
                    effects.push(Effect::SwitchAudio);
                }
            }
        }

        if self
            .pending
            .as_ref()
            .is_none_or(|pending| now < pending.fire_at)
        {
            return;
        }
        let Some(pending) = self.pending.take() else {
            return;
        };
        let live = self.live_streams(&pending.streams);
        let cooled = |since: Option<Duration>| {
            since.is_none_or(|at| {
                now.saturating_sub(at) >= Duration::from_millis(TAKEOVER_COOLDOWN_MS)
            })
        };
        if live.is_empty()
            || !state.auto_switch
            || self.audio_profile != AudioProfile::Normal
            || self.peer_call != PeerCall::Clear
            || !cooled(self.last_trigger)
            || !cooled(self.external_drop_at)
        {
            return;
        }
        if !state.connected {
            let Some(device) = advert_candidate else {
                return;
            };
            self.last_trigger = Some(now);
            self.routing = RoutingState::Connecting {
                streams: live,
                until: now.saturating_add(Duration::from_millis(SWITCH_ROUTE_WINDOW_MS)),
            };
            effects.push(Effect::SwitchConnect(device));
            effects.push(Effect::Log(
                "auto-switch: connecting AirPods for playback".to_owned(),
            ));
            return;
        }
        if !state.ear.any_in_ear() {
            return;
        }
        self.last_trigger = Some(now);
        effects.push(Effect::LinkSend(
            ControlCommand::switch(ControlId::SENSOR_FOCUS, true).encode(),
        ));
        if let Some(sink) = self.sink {
            let needs_route = !sink.is_default
                || live.iter().any(|id| {
                    self.active_streams
                        .iter()
                        .any(|stream| stream.index == *id && stream.sink_index != sink.index)
                });
            if needs_route {
                effects.push(Effect::Audio(AudioRequest::RoutePlayback { streams: live }));
            }
        } else {
            self.routing = RoutingState::WaitingCard {
                streams: live,
                since: now,
                until: now.saturating_add(Duration::from_millis(SWITCH_ROUTE_WINDOW_MS)),
                audio_asked: true,
            };
            effects.push(Effect::SwitchAudio);
            effects.push(Effect::Log(
                "auto-switch: claiming audio on linked AirPods".to_owned(),
            ));
        }
    }

    fn live_streams(&self, ids: &[u32]) -> Vec<u32> {
        ids.iter()
            .copied()
            .filter(|id| self.active_streams.iter().any(|stream| stream.index == *id))
            .collect()
    }

    fn reconcile_watch(
        &mut self,
        state: &State,
        advert_candidate: Option<BdAddr>,
        effects: &mut Vec<Effect>,
    ) {
        let want_adapter = state.auto_switch && !state.connected && advert_candidate.is_some();
        let next_adapter = if want_adapter {
            AdapterWatch::Active
        } else {
            AdapterWatch::Idle
        };
        if next_adapter != self.adapter_watch {
            self.adapter_watch = next_adapter;
            if want_adapter {
                self.watch = WatchState::WaitingBaseline;
                self.active_streams.clear();
                self.pending = None;
            } else if !state.connected {
                self.watch = WatchState::Off;
                self.active_streams.clear();
                self.pending = None;
            }
            effects.push(Effect::Audio(AudioRequest::WatchPlayback(want_adapter)));
        }
    }
}

#[cfg(test)]
mod tests;
