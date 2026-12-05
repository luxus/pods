use std::time::Duration;

use pods_proto::addr::BdAddr;
use pods_proto::control::{ControlCommand, ControlId};
use pods_proto::ear::EarReport;
use pods_proto::uplink::state::AudioSource;

use super::super::audio::{
    AudioFact, AudioRequest, PlaybackStream, SinkFact, SinkState, VolumeStamp,
};
use super::{AutoSwitch, PLAYBACK_DEBOUNCE_MS, SWITCH_AUDIO_ASK_MS, TAKEOVER_COOLDOWN_MS};
use crate::link::Signal;
use crate::policy::{Effect, Fact};
use crate::state::State;

fn device(last: u8) -> BdAddr {
    BdAddr::from([0x74, 0x77, 0x86, 0x44, 0x6E, last])
}

fn sink(index: u32, is_default: bool) -> SinkFact {
    SinkFact {
        index,
        is_default,
        volume: super::super::audio::Percent::FULL,
        state: SinkState::Idle,
        volume_stamp: VolumeStamp::default(),
    }
}

#[test]
fn disconnected_worn_playback_debounces_and_connects_then_routes_when_sink_arrives() {
    let mut autoswitch = AutoSwitch::default();
    let mut state = State {
        ear: EarReport::from_in_ear(true, false),
        ..State::default()
    };
    let dev = device(0x33);
    let t0 = Duration::from_secs(1);

    let fx = autoswitch.step(&state, &Fact::Tick, Some(dev), t0);
    assert_eq!(fx, [Effect::Audio(AudioRequest::WatchPlayback(true))]);

    // Existing stream on speakers becomes baseline and must not switch immediately.
    let s0 = PlaybackStream {
        index: 10,
        sink_index: 1,
    };
    let fx = autoswitch.step(
        &state,
        &Fact::Audio(AudioFact::Playback(vec![s0])),
        Some(dev),
        t0 + Duration::from_millis(50),
    );
    assert_eq!(fx, []);
    assert_eq!(autoswitch.deadline(), None);

    // New video stream starts while baseline is already active.
    let s1 = PlaybackStream {
        index: 11,
        sink_index: 1,
    };
    let t1 = t0 + Duration::from_millis(200);
    let fx = autoswitch.step(
        &state,
        &Fact::Audio(AudioFact::Playback(vec![s0, s1])),
        Some(dev),
        t1,
    );
    assert_eq!(fx, []);
    let fire = t1 + Duration::from_millis(PLAYBACK_DEBOUNCE_MS);
    assert_eq!(autoswitch.deadline(), Some(fire));

    let fx = autoswitch.step(&state, &Fact::Tick, Some(dev), fire);
    assert!(fx.contains(&Effect::SwitchConnect(dev)));

    // Link comes up and later A2DP sink appears.
    state.connected = true;
    let fx = autoswitch.step(
        &state,
        &Fact::Link(Signal::Up { device: dev }),
        None,
        fire + Duration::from_millis(500),
    );
    assert!(fx.contains(&Effect::LinkSend(
        ControlCommand::switch(ControlId::SENSOR_FOCUS, true).encode()
    )));
    assert!(fx.contains(&Effect::Audio(AudioRequest::WatchPlayback(false))));

    let fx = autoswitch.step(
        &state,
        &Fact::Audio(AudioFact::Sink(Some(sink(99, false)))),
        None,
        fire + Duration::from_millis(800),
    );
    assert_eq!(
        fx,
        [Effect::Audio(AudioRequest::RoutePlayback {
            streams: vec![11]
        })]
    );
}

#[test]
fn short_notification_stopped_before_debounce_triggers_nothing() {
    let mut autoswitch = AutoSwitch::default();
    let state = State::default();
    let dev = device(0x33);
    let t0 = Duration::from_secs(1);

    autoswitch.step(&state, &Fact::Tick, Some(dev), t0);
    autoswitch.step(
        &state,
        &Fact::Audio(AudioFact::Playback(Vec::new())),
        Some(dev),
        t0 + Duration::from_millis(10),
    );
    let ping = PlaybackStream {
        index: 20,
        sink_index: 1,
    };
    let t1 = t0 + Duration::from_millis(100);
    autoswitch.step(
        &state,
        &Fact::Audio(AudioFact::Playback(vec![ping])),
        Some(dev),
        t1,
    );
    assert!(autoswitch.deadline().is_some());

    // Stream ends before 400 ms.
    let t2 = t1 + Duration::from_millis(200);
    autoswitch.step(
        &state,
        &Fact::Audio(AudioFact::Playback(Vec::new())),
        Some(dev),
        t2,
    );
    assert_eq!(autoswitch.deadline(), None);

    let fx = autoswitch.step(
        &state,
        &Fact::Tick,
        Some(dev),
        t1 + Duration::from_millis(PLAYBACK_DEBOUNCE_MS),
    );
    assert_eq!(fx, []);
}

#[test]
fn active_call_on_peer_blocks_switch_even_after_debounce() {
    let mut autoswitch = AutoSwitch::default();
    let state = State {
        connected: true,
        ear: EarReport::from_in_ear(true, true),
        ..State::default()
    };
    let t0 = Duration::from_secs(1);
    autoswitch.step(
        &state,
        &Fact::Link(Signal::Up {
            device: device(0x33),
        }),
        None,
        t0,
    );
    autoswitch.step(
        &state,
        &Fact::Audio(AudioFact::Playback(Vec::new())),
        None,
        t0 + Duration::from_millis(20),
    );
    autoswitch.step(
        &state,
        &Fact::Link(Signal::AudioSource(AudioSource {
            peer: device(0x99),
            kind: 0x01,
        })),
        None,
        t0 + Duration::from_millis(50),
    );

    let s = PlaybackStream {
        index: 30,
        sink_index: 1,
    };
    let fx = autoswitch.step(
        &state,
        &Fact::Audio(AudioFact::Playback(vec![s])),
        None,
        t0 + Duration::from_millis(100),
    );
    assert_eq!(fx, []);
    assert_eq!(autoswitch.deadline(), None);
}

#[test]
fn connected_without_sink_claims_focus_and_asks_audio_then_routes_when_sink_arrives() {
    let mut autoswitch = AutoSwitch::default();
    let state = State {
        connected: true,
        ear: EarReport::from_in_ear(true, true),
        ..State::default()
    };
    let dev = device(0x33);
    let t0 = Duration::from_secs(1);

    autoswitch.step(&state, &Fact::Link(Signal::Up { device: dev }), None, t0);
    autoswitch.step(
        &state,
        &Fact::Audio(AudioFact::Playback(Vec::new())),
        None,
        t0 + Duration::from_millis(10),
    );
    let s = PlaybackStream {
        index: 41,
        sink_index: 2,
    };
    let t1 = t0 + Duration::from_millis(100);
    autoswitch.step(&state, &Fact::Audio(AudioFact::Playback(vec![s])), None, t1);
    let fire = t1 + Duration::from_millis(PLAYBACK_DEBOUNCE_MS);
    let fx = autoswitch.step(&state, &Fact::Tick, None, fire);
    assert!(fx.contains(&Effect::LinkSend(
        ControlCommand::switch(ControlId::SENSOR_FOCUS, true).encode()
    )));
    assert!(fx.contains(&Effect::SwitchAudio));

    let fx = autoswitch.step(
        &state,
        &Fact::Audio(AudioFact::Sink(Some(sink(7, false)))),
        None,
        fire + Duration::from_millis(SWITCH_AUDIO_ASK_MS),
    );
    assert_eq!(
        fx,
        [Effect::Audio(AudioRequest::RoutePlayback {
            streams: vec![41]
        })]
    );
}

#[test]
fn external_disconnect_cooldown_prevents_immediate_re_takeover() {
    let mut autoswitch = AutoSwitch::default();
    let state = State {
        ear: EarReport::from_in_ear(true, true),
        ..State::default()
    };
    let dev = device(0x33);
    let t0 = Duration::from_secs(10);

    autoswitch.external_disconnect(t0);
    autoswitch.step(&state, &Fact::Tick, Some(dev), t0);
    autoswitch.step(
        &state,
        &Fact::Audio(AudioFact::Playback(Vec::new())),
        Some(dev),
        t0 + Duration::from_millis(10),
    );
    let s = PlaybackStream {
        index: 50,
        sink_index: 1,
    };
    let t1 = t0 + Duration::from_secs(1);
    autoswitch.step(
        &state,
        &Fact::Audio(AudioFact::Playback(vec![s])),
        Some(dev),
        t1,
    );
    let fx = autoswitch.step(
        &state,
        &Fact::Tick,
        Some(dev),
        t1 + Duration::from_millis(PLAYBACK_DEBOUNCE_MS),
    );
    assert!(
        !fx.iter().any(|e| matches!(e, Effect::SwitchConnect(_))),
        "must not fight back within cooldown: {fx:?}"
    );

    // After cooldown expires, a fresh stream triggers takeover.
    let t2 = t0 + Duration::from_millis(TAKEOVER_COOLDOWN_MS + 100);
    let s2 = PlaybackStream {
        index: 51,
        sink_index: 1,
    };
    autoswitch.step(
        &state,
        &Fact::Audio(AudioFact::Playback(vec![s, s2])),
        Some(dev),
        t2,
    );
    let fx = autoswitch.step(
        &state,
        &Fact::Tick,
        Some(dev),
        t2 + Duration::from_millis(PLAYBACK_DEBOUNCE_MS),
    );
    assert!(fx.contains(&Effect::SwitchConnect(dev)));
}
