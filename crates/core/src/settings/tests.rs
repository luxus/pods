//! Every key, value and action protocol 1 documents, and the refusals around them.

use pods_proto::noise::NoiseMode;
use proptest::prelude::*;

use super::*;
use crate::command::NoiseTarget;
use crate::command::tests::level;
use crate::legacy::{VERBS, Verb};
use crate::state::EarDetectionBehavior;

const PROTOCOL_DOCUMENT: &str = include_str!("../../../../docs/protocol-1.md");

const DBUS_DOCUMENT: &str = include_str!("../../../../docs/dbus-api.md");

fn noise(mode: NoiseMode) -> Command {
    Command::SetNoise(NoiseTarget::Mode(mode))
}

#[test]
fn every_documented_value_sets_its_command() {
    for (key, value, command) in [
        ("noise", "off", noise(NoiseMode::Off)),
        ("noise", "anc", noise(NoiseMode::Anc)),
        ("noise", "transparency", noise(NoiseMode::Transparency)),
        ("noise", "adaptive", noise(NoiseMode::Adaptive)),
        ("noise", "cycle", Command::SetNoise(NoiseTarget::Cycle)),
        (
            "ear_detection",
            "off",
            Command::SetEarDetection(EarDetectionBehavior::Disabled),
        ),
        (
            "ear_detection",
            "one",
            Command::SetEarDetection(EarDetectionBehavior::PauseWhenOneRemoved),
        ),
        (
            "ear_detection",
            "both",
            Command::SetEarDetection(EarDetectionBehavior::PauseWhenBothRemoved),
        ),
        (
            "conversational_awareness",
            "true",
            Command::SetConversationalAwareness(true),
        ),
        (
            "conversational_awareness",
            "false",
            Command::SetConversationalAwareness(false),
        ),
        ("one_bud_anc", "true", Command::SetOneBudAnc(true)),
        ("one_bud_anc", "false", Command::SetOneBudAnc(false)),
        ("notifications", "true", Command::SetNotifications(true)),
        ("notifications", "false", Command::SetNotifications(false)),
        ("auto_switch", "true", Command::SetAutoSwitch(true)),
        ("auto_switch", "false", Command::SetAutoSwitch(false)),
        ("microphone", "auto", Command::SetMicrophone(MicPref::Auto)),
        (
            "microphone",
            "always",
            Command::SetMicrophone(MicPref::Always),
        ),
        ("microphone", "off", Command::SetMicrophone(MicPref::Off)),
        ("heart_rate", "true", Command::SetHeartRate(true)),
        ("heart_rate", "false", Command::SetHeartRate(false)),
        ("head_tracking", "true", Command::SetHeadTracking(true)),
        ("head_tracking", "false", Command::SetHeadTracking(false)),
        ("adaptive_level", "0", Command::SetAdaptiveLevel(level(0))),
        ("adaptive_level", "37", Command::SetAdaptiveLevel(level(37))),
        (
            "adaptive_level",
            "100",
            Command::SetAdaptiveLevel(level(100)),
        ),
        (
            "adaptive_level",
            "+37",
            Command::SetAdaptiveLevel(level(37)),
        ),
        ("adaptive_level", "-0", Command::SetAdaptiveLevel(level(0))),
        (
            "adaptive_level",
            "37 \t\n",
            Command::SetAdaptiveLevel(level(37)),
        ),
    ] {
        assert_eq!(setting(key, value), Ok(command), "{key} {value}");
    }
}

#[test]
fn a_key_that_is_not_a_setting_is_unknown_key() {
    for key in [
        "volume", "", "Noise", "noise ", "ear", "ca", "onebud", "adaptive",
    ] {
        assert_eq!(
            setting(key, "off"),
            Err(CommandError::UnknownKey),
            "{key:?}"
        );
    }
}

#[test]
fn a_word_the_key_does_not_take_is_bad_value() {
    for (key, value) in [
        ("noise", "loud"),
        ("noise", "ANC"),
        ("noise", ""),
        ("noise", "anc\n"),
        ("ear_detection", "on"),
        ("ear_detection", "two"),
        ("conversational_awareness", "on"),
        ("conversational_awareness", "1"),
        ("one_bud_anc", "off"),
        ("one_bud_anc", "True"),
        ("notifications", "on"),
        ("notifications", "maybe"),
        ("notifications", ""),
        ("microphone", "loud"),
        ("microphone", "Off"),
        ("microphone", "true"),
        ("microphone", ""),
        ("adaptive_level", ""),
        ("adaptive_level", "high"),
        ("adaptive_level", " 50"),
        ("adaptive_level", "37x"),
        ("adaptive_level", "++37"),
        ("adaptive_level", "37.0"),
        ("adaptive_level", "1e1"),
    ] {
        assert_eq!(
            setting(key, value),
            Err(CommandError::BadValue),
            "{key} {value:?}"
        );
    }
}

#[test]
fn values_lists_every_word_each_key_takes() {
    let table: [(&str, Option<&[&str]>); 11] = [
        (
            NOISE,
            Some(&["off", "anc", "transparency", "adaptive", "cycle"]),
        ),
        (EAR_DETECTION, Some(&["off", "one", "both"])),
        (CONVERSATIONAL_AWARENESS, Some(&["true", "false"])),
        (ONE_BUD_ANC, Some(&["true", "false"])),
        (ADAPTIVE_LEVEL, None),
        (NOTIFICATIONS, Some(&["true", "false"])),
        (AUTO_SWITCH, Some(&["true", "false"])),
        (MICROPHONE, Some(&["auto", "always", "off"])),
        (HEART_RATE, Some(&["true", "false"])),
        (HEAD_TRACKING, Some(&["true", "false"])),
        ("volume", None),
    ];
    for (key, _) in KEYS {
        assert!(table.iter().any(|&(row, _)| row == key), "{key}");
    }
    for (key, words) in table {
        assert_eq!(values(key), words, "{key}");
        for word in words.unwrap_or_default() {
            assert!(setting(key, word).is_ok(), "{key} {word}");
        }
    }
}

#[test]
fn every_legacy_word_of_a_family_is_a_value_of_its_key() {
    for (key, family) in KEYS {
        let Family::Words(prefix, words) = family else {
            continue;
        };
        for &(verb, _) in &VERBS {
            if let Verb::Family(at, word) = verb
                && at == prefix
            {
                assert!(words.contains(&word), "{key} {word}");
            }
        }
    }
}

#[test]
fn an_adaptive_level_outside_0_to_100_is_out_of_range() {
    for value in [
        "101",
        "-1",
        "255",
        "256",
        "2147483647",
        "-2147483648",
        "2147483648",
        "-2147483649",
        "99999999999999999999999",
    ] {
        assert_eq!(
            setting("adaptive_level", value),
            Err(CommandError::OutOfRange),
            "{value}"
        );
    }
}

#[test]
fn actions_are_connect_disconnect_and_forget_only() {
    assert_eq!(action("connect"), Ok(Command::Connect));
    assert_eq!(action("disconnect"), Ok(Command::Disconnect));
    assert_eq!(action("forget"), Ok(Command::Forget));
    for name in [
        "reopen",
        "status",
        "noise:off",
        "ear:one",
        "",
        "Connect",
        "connect ",
    ] {
        assert_eq!(action(name), Err(CommandError::BadRequest), "{name:?}");
    }
    for &(verb, _) in &VERBS {
        let name = match verb {
            Verb::Whole(word) => word.to_owned(),
            Verb::Family(family, word) => format!("{family}:{word}"),
        };
        assert_eq!(
            action(&name).is_ok(),
            ACTIONS.contains(&name.as_str()),
            "{name}"
        );
    }
}

#[test]
fn the_protocol_document_names_every_key_value_and_action() {
    for (key, _) in KEYS {
        let row_start = format!("| `{key}` | ");
        let row = PROTOCOL_DOCUMENT
            .lines()
            .find(|line| line.starts_with(&row_start))
            .unwrap_or_else(|| panic!("docs/protocol-1.md has no row for `{key}`"));
        let phrases: Vec<String> = match values(key) {
            Some(words) => words.iter().map(|word| format!("`{word}`")).collect(),
            None => vec!["from 0 to 100".to_owned()],
        };
        for phrase in phrases {
            assert!(
                row.contains(&phrase),
                "the `{key}` row does not name {phrase}: {row}"
            );
        }
    }
    // Sample input: "### `do`" on a line of its own; the section runs to the next line that starts with "#".
    let (_, do_section) = PROTOCOL_DOCUMENT
        .split_once("\n### `do`\n")
        .expect("docs/protocol-1.md has no do section");
    let do_lines = do_section.lines().take_while(|line| !line.starts_with('#'));
    // Sample input: Asks for one action, named by `action`: `connect`, `disconnect` or `forget`.
    let names = do_lines
        .clone()
        .find_map(|line| line.strip_prefix("Asks for one action, named by `action`: "))
        .and_then(|line| line.strip_suffix('.'))
        .expect("docs/protocol-1.md has no line naming the actions");
    let listed: Vec<_> = names
        .split(", ")
        .flat_map(|part| part.split(" or "))
        .map(|name| {
            name.strip_prefix('`')
                .and_then(|name| name.strip_suffix('`'))
                .expect("the action name must be inline code")
        })
        .collect();
    assert_eq!(listed.as_slice(), ACTIONS.as_slice());
    // Sample input: - `connect` replies `confirmed` when the link is already up. When BlueZ holds
    let described: Vec<_> = do_lines
        .filter_map(|line| line.trim_start().split_once(char::is_whitespace))
        .filter(|(marker, _)| matches!(*marker, "-" | "+" | "*"))
        .map(|(_, bullet)| {
            bullet
                .trim_start()
                .strip_prefix('`')
                .and_then(|bullet| bullet.split_once('`'))
                .unwrap_or_else(|| {
                    panic!("docs/protocol-1.md action bullet has no inline code name: {bullet}")
                })
                .0
        })
        .collect();
    assert_eq!(described.as_slice(), ACTIONS.as_slice());

    // Sample input: "  `Actions: connect, disconnect, forget`.", a bullet's continuation line under Command line.
    let examples: Vec<_> = PROTOCOL_DOCUMENT
        .lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with("`Actions: "))
        .collect();
    let expected = format!("`Actions: {}`.", ACTIONS.join(", "));
    assert_eq!(examples.as_slice(), &[expected.as_str()]);

    for name in ACTIONS {
        assert!(action(name).is_ok(), "{name}");
    }
}

#[test]
fn the_dbus_document_has_one_set_method_for_every_key() {
    for (key, _) in KEYS {
        // Sample input: the row `| `SetNoiseMode` | `s` | `noise` | `off`, `anc` |` counts for `noise`.
        let key_cell = format!(" | `{key}` | ");
        let rows = DBUS_DOCUMENT
            .lines()
            .filter(|line| line.starts_with("| `Set") && line.contains(&key_cell))
            .count();
        assert_eq!(
            rows, 1,
            "docs/dbus-api.md has {rows} Set methods for `{key}`"
        );
    }
}

proptest! {
    #[test]
    fn any_key_and_value_give_a_command_or_a_refusal(key in ".{0,32}", value in ".{0,32}") {
        match setting(&key, &value) {
            Ok(_) | Err(CommandError::BadValue | CommandError::OutOfRange) => {
                prop_assert!(KEYS.iter().any(|(name, _)| *name == key));
            }
            Err(CommandError::UnknownKey) => {
                prop_assert!(KEYS.iter().all(|(name, _)| *name != key));
            }
            Err(other) => prop_assert!(false, "{key:?} {value:?} gave {other:?}"),
        }
    }

    #[test]
    fn any_value_of_a_real_key_gives_a_command_or_a_refusal(
        key in proptest::sample::select(KEYS.iter().map(|(key, _)| *key).collect::<Vec<_>>()),
        value in ".{0,32}",
    ) {
        let result = setting(key, &value);
        prop_assert!(
            matches!(result, Ok(_) | Err(CommandError::BadValue | CommandError::OutOfRange)),
            "{key} {value:?} gave {result:?}"
        );
    }

    #[test]
    fn any_action_name_is_an_action_or_bad_request(name in ".{0,32}") {
        let result = action(&name);
        prop_assert!(
            matches!(result, Ok(Command::Connect | Command::Disconnect | Command::Forget) | Err(CommandError::BadRequest)),
            "{name:?} gave {result:?}"
        );
    }
}

#[test]
fn every_mode_and_behavior_has_the_word_that_sets_it() {
    for mode in [
        NoiseMode::Off,
        NoiseMode::Anc,
        NoiseMode::Transparency,
        NoiseMode::Adaptive,
    ] {
        let shown = NoiseTarget::Mode(mode).word();
        assert_eq!(setting(NOISE, shown), Ok(noise(mode)), "{mode:?}");
    }
    for behavior in [
        EarDetectionBehavior::PauseWhenOneRemoved,
        EarDetectionBehavior::PauseWhenBothRemoved,
        EarDetectionBehavior::Disabled,
    ] {
        let command = Command::SetEarDetection(behavior);
        assert_eq!(
            setting(EAR_DETECTION, behavior.word()),
            Ok(command),
            "{behavior:?}"
        );
    }
    for preference in MicPref::ALL {
        let command = Command::SetMicrophone(preference);
        assert_eq!(setting(MICROPHONE, preference.word()), Ok(command));
    }
}
