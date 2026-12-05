//! Support tests: the follow request each link signal makes, and what `audio_server` reads after each fact.

use std::time::Duration;

use pods_proto::addr::BdAddr;
use pods_proto::ear::EarReport;
use pods_proto::uplink::UplinkState;

use super::{
    AUDIO_ASK_GRACE_MS, AudioFact, AudioRequest, Card, Percent, SinkFact, SinkState, VolumeStamp,
    card_name, server_after, sink_prefix,
};
use crate::link::Signal;
use crate::policy::{Effect, Fact, Policy, SleepEdge};
use crate::state::{AudioServer, State};

/// A synthetic address, never a real one.
const DEVICE: &str = "02:00:00:00:00:01";

fn device() -> BdAddr {
    DEVICE.parse().unwrap()
}

fn up() -> Fact {
    Fact::Link(Signal::Up { device: device() })
}

fn lost() -> Fact {
    Fact::Link(Signal::Lost {
        device: device(),
        down_at: None,
        worn_on_link: false,
    })
}

fn sink() -> Fact {
    let volume = Percent::new(40).unwrap();
    let is_default = true;
    let state = SinkState::Running;
    Fact::Audio(AudioFact::Sink(Some(SinkFact {
        index: 0,
        is_default,
        volume,
        state,
        volume_stamp: VolumeStamp::default(),
    })))
}

const SERVERS: [AudioServer; 3] = [AudioServer::Idle, AudioServer::Up, AudioServer::Down];

#[test]
fn the_link_up_follows_its_device_and_the_loss_follows_none() {
    let mut policy = Policy::default();
    let state = State::default();
    let follow = |device| Effect::Audio(AudioRequest::Follow(device));
    assert_eq!(
        policy.step(&state, up(), Duration::ZERO),
        [follow(Some(device()))]
    );
    assert_eq!(policy.step(&state, lost(), Duration::ZERO), [follow(None)]);
    assert_eq!(policy.step(&state, sink(), Duration::ZERO), []);
    assert_eq!(
        policy.step(&state, Fact::Audio(AudioFact::Up), Duration::ZERO),
        []
    );
}

#[test]
fn the_link_sets_down_then_idle_whatever_was_read() {
    for was in SERVERS {
        assert_eq!(server_after(was, &up()), AudioServer::Down, "{was:?}");
        assert_eq!(server_after(was, &lost()), AudioServer::Idle, "{was:?}");
    }
}

#[test]
fn the_adapter_is_heard_only_while_a_device_is_followed() {
    let reported = [
        (AudioFact::Up, AudioServer::Up),
        (AudioFact::Down, AudioServer::Down),
    ];
    for (fact, reads) in reported {
        assert_eq!(
            server_after(AudioServer::Down, &Fact::Audio(fact.clone())),
            reads
        );
        assert_eq!(
            server_after(AudioServer::Up, &Fact::Audio(fact.clone())),
            reads
        );
        let late = server_after(AudioServer::Idle, &Fact::Audio(fact.clone()));
        assert_eq!(late, AudioServer::Idle, "{fact:?}");
    }
}

#[test]
fn a_sink_or_a_state_change_leaves_the_reading() {
    for was in SERVERS {
        assert_eq!(server_after(was, &sink()), was, "{was:?}");
        assert_eq!(server_after(was, &Fact::Changed), was, "{was:?}");
    }
}

#[test]
fn an_uplink_marker_asks_nothing_and_leaves_the_reading() {
    for said in [UplinkState::Running, UplinkState::Stopped] {
        let marker = || Fact::Link(Signal::Uplink(said));
        let effects = Policy::default().step(&State::default(), marker(), Duration::ZERO);
        let asked = effects
            .iter()
            .any(|effect| matches!(effect, Effect::Audio(_)));
        assert!(!asked, "{said:?}: {effects:?}");
        for was in SERVERS {
            assert_eq!(server_after(was, &marker()), was, "{said:?} {was:?}");
        }
    }
}

#[test]
fn a_suspend_or_a_tick_leaves_the_reading() {
    for was in SERVERS {
        for edge in [SleepEdge::Sleeping, SleepEdge::Woke] {
            assert_eq!(
                server_after(was, &Fact::Sleep(edge)),
                was,
                "{was:?} {edge:?}"
            );
        }
        assert_eq!(server_after(was, &Fact::Tick), was, "{was:?}");
    }
}

#[test]
fn a_percent_is_0_to_100() {
    assert_eq!(Percent::new(0).map(Percent::get), Some(0));
    assert_eq!(Percent::new(100), Some(Percent::FULL));
    assert_eq!(Percent::FULL.get(), 100);
    assert_eq!(Percent::new(101), None);
}

#[test]
fn the_prefix_is_the_address_in_capitals_with_underscores() {
    let device = "02:00:00:00:00:0a".parse().unwrap();
    assert_eq!(sink_prefix(device), "bluez_output.02_00_00_00_00_0A");
}

#[test]
fn the_card_uses_the_same_device_suffix_as_the_sink() {
    let suffix = DEVICE.replace(':', "_");
    assert_eq!(card_name(device()), format!("bluez_card.{suffix}"));
    assert_eq!(sink_prefix(device()), format!("bluez_output.{suffix}"));
}

const GRACE: Duration = Duration::from_millis(AUDIO_ASK_GRACE_MS);

/// When the card was first read missing in these tests.
const MISSING_AT: Duration = Duration::from_secs(1);

const GRACE_END: Duration = MISSING_AT.saturating_add(GRACE);

fn listed(listed: bool) -> Fact {
    Fact::Audio(AudioFact::Card(listed))
}

/// The server the driver passes with `fact` when it was up before.
fn folded(fact: &Fact) -> AudioServer {
    server_after(AudioServer::Up, fact)
}

/// A link up and its card read missing at `MISSING_AT`.
fn missing() -> Card {
    let mut card = Card::default();
    card.step(&up(), AudioServer::Up, Duration::ZERO);
    card.step(&listed(false), AudioServer::Up, MISSING_AT);
    card
}

#[test]
fn a_card_missing_for_the_whole_grace_is_overdue_and_waits_on_no_clock() {
    let mut card = missing();
    assert_eq!(card.deadline(), Some(GRACE_END));
    card.step(
        &Fact::Tick,
        AudioServer::Up,
        GRACE_END.saturating_sub(Duration::from_millis(1)),
    );
    assert_eq!(card, Card::Missing { since: MISSING_AT });
    card.step(&Fact::Tick, AudioServer::Up, GRACE_END);
    assert_eq!(card, Card::Overdue);
    assert_eq!(card.deadline(), None);
}

#[test]
fn a_card_listed_or_unread_waits_on_no_clock_and_is_never_overdue() {
    let late = GRACE_END.saturating_add(GRACE);
    let cases: [&[Fact]; 3] = [
        &[listed(true)],
        &[listed(false), Fact::Audio(AudioFact::Down)],
        &[Fact::Audio(AudioFact::Up), sink()],
    ];
    for facts in cases {
        let mut card = Card::default();
        card.step(&up(), AudioServer::Up, Duration::ZERO);
        for fact in facts {
            card.step(fact, folded(fact), MISSING_AT);
        }
        assert_eq!(card.deadline(), None, "{facts:?}");
        card.step(&Fact::Tick, AudioServer::Up, late);
        assert_ne!(card, Card::Overdue, "{facts:?}");
    }
}

#[test]
fn the_grace_starts_again_after_any_break_in_the_absence() {
    let again = MISSING_AT.saturating_add(GRACE / 2);
    for gap in [listed(true), Fact::Audio(AudioFact::Down)] {
        let mut card = missing();
        card.step(&gap, folded(&gap), again);
        card.step(&listed(false), AudioServer::Up, again);
        assert_eq!(
            card.deadline(),
            Some(again.saturating_add(GRACE)),
            "{gap:?}"
        );
        card.step(&Fact::Tick, AudioServer::Up, GRACE_END);
        assert_eq!(card, Card::Missing { since: again }, "{gap:?}");
    }
}

#[test]
fn a_second_missing_reading_keeps_the_grace_where_it_started() {
    let mut card = missing();
    card.step(
        &listed(false),
        AudioServer::Up,
        MISSING_AT.saturating_add(GRACE / 2),
    );
    assert_eq!(card.deadline(), Some(GRACE_END));
}

#[test]
fn an_overdue_card_listed_or_unread_again_is_no_longer_overdue() {
    for back in [listed(true), Fact::Audio(AudioFact::Down)] {
        let mut card = missing();
        card.step(&Fact::Tick, AudioServer::Up, GRACE_END);
        card.step(&back, folded(&back), GRACE_END);
        assert_ne!(card, Card::Overdue, "{back:?}");
    }
}

#[test]
fn an_ask_holds_for_the_link_session_and_the_next_link_up_starts_over() {
    let mut card = Card::Asked;
    let readings = [
        listed(false),
        Fact::Audio(AudioFact::Down),
        listed(true),
        listed(false),
        Fact::Tick,
    ];
    for fact in &readings {
        card.step(fact, folded(fact), GRACE_END.saturating_add(GRACE));
        assert_eq!(card, Card::Asked, "{fact:?}");
    }
    card.step(&up(), AudioServer::Up, GRACE_END);
    assert_eq!(card, Card::Unknown);
}

#[test]
fn the_policy_asks_only_for_an_overdue_card_with_the_link_up_and_a_bud_worn() {
    let worn = State {
        connected: true,
        ear: EarReport::from_in_ear(true, false),
        audio_server: AudioServer::Up,
        ..State::default()
    };
    let out = State {
        ear: EarReport::from_in_ear(false, false),
        ..worn.clone()
    };
    let down = State {
        connected: false,
        ..worn.clone()
    };
    let mut policy = Policy::default();
    drop(policy.step(&worn, up(), Duration::ZERO));
    drop(policy.step(&worn, listed(false), MISSING_AT));
    assert!(!policy.audio_ask_due(&worn), "inside the grace");
    drop(policy.step(&worn, Fact::Tick, GRACE_END));
    assert!(policy.audio_ask_due(&worn));
    assert!(!policy.audio_ask_due(&out), "no bud worn");
    assert!(!policy.audio_ask_due(&down), "the link not up");
    policy.audio_asked();
    assert!(!policy.audio_ask_due(&worn), "asked in this link session");
}

#[test]
fn the_policy_asks_nothing_while_a_manual_disconnect_holds() {
    let worn = State {
        connected: true,
        ear: EarReport::from_in_ear(true, false),
        audio_server: AudioServer::Up,
        ..State::default()
    };
    let mut policy = Policy::default();
    drop(policy.step(&worn, up(), Duration::ZERO));
    drop(policy.step(&worn, listed(false), MISSING_AT));
    drop(policy.step(&worn, Fact::Tick, GRACE_END));
    policy.manual_disconnect();
    assert!(!policy.audio_ask_due(&worn), "held");
    drop(policy.step(&worn, up(), GRACE_END));
    drop(policy.step(&worn, listed(false), GRACE_END));
    drop(policy.step(&worn, Fact::Tick, GRACE_END.saturating_add(GRACE)));
    assert!(
        policy.audio_ask_due(&worn),
        "the next link up ends the hold"
    );
}

#[test]
fn a_card_read_before_the_server_answers_starts_no_grace() {
    let state = State {
        connected: true,
        ear: EarReport::from_in_ear(true, false),
        audio_server: AudioServer::Down,
        ..State::default()
    };
    let mut policy = Policy::default();
    drop(policy.step(&state, up(), Duration::ZERO));
    drop(policy.step(&state, listed(false), MISSING_AT));
    drop(policy.step(&state, Fact::Tick, GRACE_END));
    assert_eq!(policy.card, Card::Unknown);
    assert!(!policy.audio_ask_due(&state));
}

#[test]
fn the_link_lost_ends_the_grace() {
    let linked = State {
        connected: true,
        ear: EarReport::from_in_ear(true, false),
        audio_server: AudioServer::Up,
        ..State::default()
    };
    let unlinked = State {
        connected: false,
        audio_server: AudioServer::Idle,
        ..linked.clone()
    };
    let mut policy = Policy::default();
    drop(policy.step(&linked, up(), Duration::ZERO));
    drop(policy.step(&linked, listed(false), MISSING_AT));
    assert_eq!(policy.card.deadline(), Some(GRACE_END));
    drop(policy.step(&unlinked, lost(), MISSING_AT));
    assert_eq!(policy.card, Card::Unknown);
    assert_eq!(policy.card.deadline(), None);
}
