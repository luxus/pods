use std::time::Duration;

use pods_proto::control::{ControlCommand, ControlId};
use pods_proto::ear::{EarPlacement, EarReport};
use pods_proto::model::Model;
use pods_proto::sensor::{
    AnnouncedService, HEAD_TRACKING_INTERVAL_US, HEART_RATE_INTERVAL_US, HEART_RATE_LOG_TYPE,
    OPEN_SERVICES, REPORT_INTERVAL_ID, SERVICE_DEVMOTION6, SERVICE_HEARTRATE,
    SERVICE_HEARTRATE_COMMAND, SERVICE_HEARTRATE_V2, SensorCommand, SensorKind, SensorPacket,
    encode_request_all_descriptors, encode_service_setting, parse,
};

use super::*;
use crate::state::SensorState;

fn pro3_worn(heart: bool, motion: bool) -> State {
    let mut state = State {
        connected: true,
        model: Model::AirPodsPro3,
        ear: EarReport {
            primary: EarPlacement::InEar,
            secondary: EarPlacement::InEar,
        },
        ..State::default()
    };
    state.heart_rate.enabled = heart;
    state.head_tracking.enabled = motion;
    state
}

fn sdu_of(effects: &[Effect]) -> Vec<&[u8]> {
    effects
        .iter()
        .filter_map(|effect| {
            let Effect::LinkSend(sdu) = effect else {
                return None;
            };
            Some(sdu.as_slice())
        })
        .collect()
}

fn heart_sample_packet(service: u8, bpm: u8) -> SensorPacket {
    let mut payload = vec![0_u8; 18];
    payload[1] = bpm;
    payload[2] = 0xc0;
    payload[15] = 0x20;
    SensorPacket {
        seq: 3,
        log_type: 3,
        descriptors: Vec::new(),
        commands: vec![SensorCommand { service, payload }],
    }
}

fn motion_sample_packet(service: u8, qx: i16, qy: i16, qz: i16, seq: u16) -> SensorPacket {
    let mut payload = vec![0_u8; 9 + 47];
    payload[9] = 4;
    payload[9 + 11..9 + 13].copy_from_slice(&qx.to_le_bytes());
    payload[9 + 13..9 + 15].copy_from_slice(&qy.to_le_bytes());
    payload[9 + 15..9 + 17].copy_from_slice(&qz.to_le_bytes());
    payload[9 + 45..9 + 47].copy_from_slice(&seq.to_le_bytes());
    SensorPacket {
        seq: 4,
        log_type: 3,
        descriptors: Vec::new(),
        commands: vec![SensorCommand { service, payload }],
    }
}

#[test]
fn heart_rate_opens_services_enables_hrm_and_streams_samples() {
    let mut sensors = Sensors::default();
    let mut state = pro3_worn(true, false);
    let mut now = Duration::from_secs(1);

    // Link comes up -> RequestAllDescriptors + SENSOR_FOCUS + OPEN_SERVICES[0].
    let effects = sensors.step(
        &state,
        &Fact::Link(Signal::Up {
            device: "02:00:00:00:00:01".parse().unwrap(),
        }),
        now,
    );
    let sent = sdu_of(&effects);
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[0], encode_request_all_descriptors(0).as_slice());
    assert_eq!(
        sent[1],
        ControlCommand::switch(ControlId::SENSOR_FOCUS, true)
            .encode()
            .as_slice()
    );
    assert_eq!(sent[2], OPEN_SERVICES[0].0);

    // Advance through the 4 OPEN_SERVICES pauses, then HRM_ON, then 120 ms to settings.
    for &(expected, _) in OPEN_SERVICES.iter().skip(1) {
        now = sensors.deadline().unwrap();
        let tick = sensors.step(&state, &Fact::Tick, now);
        assert_eq!(sdu_of(&tick), [expected]);
    }

    now = sensors.deadline().unwrap();
    let hrm = sensors.step(&state, &Fact::Tick, now);
    assert_eq!(
        sdu_of(&hrm),
        [
            encode_request_all_descriptors(1).as_slice(),
            ControlCommand::switch(ControlId::HEART_RATE_MONITOR, true)
                .encode()
                .as_slice(),
        ]
    );

    now = sensors.deadline().unwrap();
    let settings = sensors.step(&state, &Fact::Tick, now);
    assert_eq!(
        sdu_of(&settings),
        [
            encode_service_setting(
                2,
                SERVICE_HEARTRATE_COMMAND,
                REPORT_INTERVAL_ID,
                HEART_RATE_INTERVAL_US,
                Some(HEART_RATE_LOG_TYPE)
            )
            .as_slice(),
            encode_service_setting(
                3,
                SERVICE_HEARTRATE_V2,
                REPORT_INTERVAL_ID,
                HEART_RATE_INTERVAL_US,
                Some(HEART_RATE_LOG_TYPE)
            )
            .as_slice(),
            encode_service_setting(
                4,
                SERVICE_HEARTRATE,
                REPORT_INTERVAL_ID,
                HEART_RATE_INTERVAL_US,
                Some(HEART_RATE_LOG_TYPE)
            )
            .as_slice(),
        ]
    );

    sensors.show(&mut state);
    assert_eq!(state.heart_rate.state, SensorState::Waiting);
    assert_eq!(state.heart_rate.bpm, None);

    // Sample arrives.
    sensors.step(
        &state,
        &Fact::Link(Signal::Sensor(heart_sample_packet(SERVICE_HEARTRATE, 72))),
        now + Duration::from_millis(500),
    );
    sensors.show(&mut state);
    assert_eq!(state.heart_rate.state, SensorState::Active);
    assert_eq!(state.heart_rate.bpm, Some(72));

    // Take buds out -> stops wire and reports not_worn.
    state.ear = EarReport {
        primary: EarPlacement::NotInEar,
        secondary: EarPlacement::NotInEar,
    };
    let stopped = sensors.step(&state, &Fact::Changed, now + Duration::from_secs(1));
    let sent = sdu_of(&stopped);
    assert_eq!(sent.len(), 4);
    assert!(parse(sent[0]).is_ok());
    assert!(parse(sent[1]).is_ok());
    assert!(parse(sent[2]).is_ok());
    assert_eq!(
        sent[3],
        ControlCommand::switch(ControlId::HEART_RATE_MONITOR, false)
            .encode()
            .as_slice()
    );
    sensors.show(&mut state);
    assert_eq!(state.heart_rate.state, SensorState::NotWorn);
    assert_eq!(state.heart_rate.bpm, None);
    assert_eq!(sensors.deadline(), None);
}

#[test]
fn descriptor_announcement_remaps_heart_rate_service() {
    let mut sensors = Sensors::default();
    let mut state = pro3_worn(true, false);
    let mut now = Duration::ZERO;

    sensors.step(&state, &Fact::Changed, now);
    while !matches!(sensors.heart, HeartStream::Waiting { .. }) {
        now = sensors.deadline().unwrap();
        sensors.step(&state, &Fact::Tick, now);
    }

    // Firmware announces service 33 for HeartRate; sensor restarts on 33 only.
    let announce = SensorPacket {
        seq: 1,
        log_type: 3,
        descriptors: vec![AnnouncedService {
            service: 33,
            kind: SensorKind::HeartRate,
        }],
        commands: Vec::new(),
    };
    let restart = sensors.step(&state, &Fact::Link(Signal::Sensor(announce)), now);
    // Stop packets sent for 84, 20 and 19 + HRM_OFF, then HRM_ON skipping OPEN_SERVICES.
    assert_eq!(sdu_of(&restart).len(), 5);

    while !matches!(sensors.heart, HeartStream::Waiting { .. }) {
        now = sensors.deadline().unwrap();
        let effects = sensors.step(&state, &Fact::Tick, now);
        if matches!(sensors.heart, HeartStream::Waiting { .. }) {
            let sent = sdu_of(&effects);
            assert_eq!(sent.len(), 1);
            let parsed = parse(sent[0]).unwrap().unwrap();
            assert_eq!(parsed.log_type, HEART_RATE_LOG_TYPE);
        }
    }

    // Legacy service 19 is now ignored; 33 is accepted.
    sensors.step(
        &state,
        &Fact::Link(Signal::Sensor(heart_sample_packet(SERVICE_HEARTRATE, 65))),
        now,
    );
    sensors.show(&mut state);
    assert_eq!(state.heart_rate.state, SensorState::Waiting);

    sensors.step(
        &state,
        &Fact::Link(Signal::Sensor(heart_sample_packet(33, 68))),
        now,
    );
    sensors.show(&mut state);
    assert_eq!(state.heart_rate.state, SensorState::Active);
    assert_eq!(state.heart_rate.bpm, Some(68));
}

#[test]
fn watchdog_retries_once_and_gives_up_cleanly() {
    let mut sensors = Sensors::default();
    let state = pro3_worn(true, false);
    let mut now = Duration::ZERO;
    sensors.step(&state, &Fact::Changed, now);
    while !matches!(sensors.heart, HeartStream::Waiting { .. }) {
        now = sensors.deadline().unwrap();
        sensors.step(&state, &Fact::Tick, now);
    }
    // First 12s watchdog triggers one restart.
    now = sensors.deadline().unwrap();
    sensors.step(&state, &Fact::Tick, now);
    assert!(matches!(
        sensors.heart,
        HeartStream::Opening { attempts: 1, .. }
    ));

    while !matches!(sensors.heart, HeartStream::Waiting { .. }) {
        now = sensors.deadline().unwrap();
        sensors.step(&state, &Fact::Tick, now);
    }
    // Second 12s watchdog gives up and leaves no pending deadline.
    now = sensors.deadline().unwrap();
    sensors.step(&state, &Fact::Tick, now);
    assert_eq!(sensors.deadline(), None);
}

#[test]
fn head_tracking_captures_reference_and_stops_when_disabled() {
    let mut sensors = Sensors::default();
    let mut state = pro3_worn(false, true);
    let now = Duration::from_secs(2);

    let start = sensors.step(&state, &Fact::Changed, now);
    assert_eq!(
        sdu_of(&start),
        [
            encode_request_all_descriptors(0).as_slice(),
            ControlCommand::switch(ControlId::SENSOR_FOCUS, true)
                .encode()
                .as_slice(),
            encode_service_setting(
                1,
                SERVICE_DEVMOTION6,
                REPORT_INTERVAL_ID,
                HEAD_TRACKING_INTERVAL_US,
                None
            )
            .as_slice(),
        ]
    );
    sensors.show(&mut state);
    assert_eq!(state.head_tracking.state, SensorState::Waiting);

    // First non-identity sample becomes reference (0, 0, 0).
    sensors.step(
        &state,
        &Fact::Link(Signal::Sensor(motion_sample_packet(
            SERVICE_DEVMOTION6,
            4000,
            -2000,
            1000,
            1,
        ))),
        now + Duration::from_millis(100),
    );
    sensors.show(&mut state);
    assert_eq!(state.head_tracking.state, SensorState::Active);
    assert_eq!(state.head_tracking.pitch, Some(0));
    assert_eq!(state.head_tracking.yaw, Some(0));
    assert_eq!(state.head_tracking.roll, Some(0));

    // Rotated sample updates orientation.
    sensors.step(
        &state,
        &Fact::Link(Signal::Sensor(motion_sample_packet(
            SERVICE_DEVMOTION6,
            4000,
            -2000,
            -6000,
            2,
        ))),
        now + Duration::from_millis(200),
    );
    sensors.show(&mut state);
    assert_ne!(
        (
            state.head_tracking.pitch,
            state.head_tracking.yaw,
            state.head_tracking.roll
        ),
        (Some(0), Some(0), Some(0))
    );

    // Disabling sends interval 0 and clears readings.
    state.head_tracking.enabled = false;
    let stopped = sensors.step(&state, &Fact::Changed, now + Duration::from_secs(1));
    assert_eq!(
        sdu_of(&stopped),
        [encode_service_setting(2, SERVICE_DEVMOTION6, REPORT_INTERVAL_ID, 0, None).as_slice()]
    );
    sensors.show(&mut state);
    assert_eq!(state.head_tracking.state, SensorState::Off);
    assert_eq!(state.head_tracking.pitch, None);
    assert_eq!(sensors.deadline(), None);
}

#[test]
fn both_sensors_on_reconnect_defer_motion_past_open_services_and_include_hr_v2() {
    let mut sensors = Sensors::default();
    let mut state = pro3_worn(true, true);
    let mut now = Duration::from_secs(1);

    // Link comes up with both sensors enabled -> REQ_ALL_DESC_0 + SENSOR_FOCUS + OPEN_SERVICES[0], motion deferred.
    let up = sensors.step(
        &state,
        &Fact::Link(Signal::Up {
            device: "02:00:00:00:00:01".parse().unwrap(),
        }),
        now,
    );
    assert_eq!(
        sdu_of(&up),
        [
            encode_request_all_descriptors(0).as_slice(),
            ControlCommand::switch(ControlId::SENSOR_FOCUS, true)
                .encode()
                .as_slice(),
            OPEN_SERVICES[0].0,
        ]
    );

    for &(expected, _) in OPEN_SERVICES.iter().skip(1) {
        now = sensors.deadline().unwrap();
        let tick = sensors.step(&state, &Fact::Tick, now);
        assert_eq!(sdu_of(&tick), [expected]);
    }

    // Finishing OPEN_SERVICES sends REQ_ALL_DESC again + HRM_ON + deferred motion start.
    now = sensors.deadline().unwrap();
    let hrm_and_motion = sensors.step(&state, &Fact::Tick, now);
    assert_eq!(
        sdu_of(&hrm_and_motion),
        [
            encode_request_all_descriptors(1).as_slice(),
            ControlCommand::switch(ControlId::HEART_RATE_MONITOR, true)
                .encode()
                .as_slice(),
            encode_service_setting(
                2,
                SERVICE_DEVMOTION6,
                REPORT_INTERVAL_ID,
                HEAD_TRACKING_INTERVAL_US,
                None
            )
            .as_slice(),
        ]
    );

    // Heart rate settings start next and include SERVICE_HEARTRATE_V2 (20).
    now = sensors.deadline().unwrap();
    let hr_settings = sensors.step(&state, &Fact::Tick, now);
    let hr_sent = sdu_of(&hr_settings);
    assert_eq!(hr_sent.len(), 3);
    assert_eq!(
        hr_sent[1],
        encode_service_setting(
            4,
            SERVICE_HEARTRATE_V2,
            REPORT_INTERVAL_ID,
            HEART_RATE_INTERVAL_US,
            Some(HEART_RATE_LOG_TYPE)
        )
        .as_slice()
    );

    // Sample on service 20 activates Heart Rate without descriptor announcements.
    sensors.step(
        &state,
        &Fact::Link(Signal::Sensor(heart_sample_packet(
            SERVICE_HEARTRATE_V2,
            69,
        ))),
        now + Duration::from_secs(2),
    );
    sensors.show(&mut state);
    assert_eq!(state.heart_rate.state, SensorState::Active);
    assert_eq!(state.heart_rate.bpm, Some(69));

    // A later watchdog restart skips OPEN_SERVICES and goes straight to HRM_ON.
    let HeartStream::Active { watchdog_at, .. } = sensors.heart else {
        panic!("expected active heart stream");
    };
    now = watchdog_at;
    let retry = sensors.step(&state, &Fact::Tick, now);
    let retry_sdus = sdu_of(&retry);
    let hrm_on = ControlCommand::switch(ControlId::HEART_RATE_MONITOR, true).encode();
    assert!(retry_sdus.contains(&hrm_on.as_slice()));
    for (frame, _) in OPEN_SERVICES {
        assert!(!retry_sdus.contains(&frame));
    }
}

#[test]
fn multi_command_packet_updates_heart_rate_and_head_tracking_together() {
    let mut sensors = Sensors::default();
    let mut state = pro3_worn(true, true);
    let mut now = Duration::from_secs(1);

    sensors.step(
        &state,
        &Fact::Link(Signal::Up {
            device: "02:00:00:00:00:01".parse().unwrap(),
        }),
        now,
    );
    for _ in 0..=OPEN_SERVICES.len() {
        now = sensors.deadline().unwrap();
        sensors.step(&state, &Fact::Tick, now);
    }

    let hr_cmd = heart_sample_packet(SERVICE_HEARTRATE_V2, 100)
        .commands
        .into_iter()
        .next()
        .unwrap();
    let ref_cmd = motion_sample_packet(SERVICE_DEVMOTION6, 1000, 0, 0, 1)
        .commands
        .into_iter()
        .next()
        .unwrap();
    let moved_cmd = motion_sample_packet(SERVICE_DEVMOTION6, 1000, 8481, 0, 2)
        .commands
        .into_iter()
        .next()
        .unwrap();

    sensors.step(
        &state,
        &Fact::Link(Signal::Sensor(SensorPacket {
            seq: 10,
            log_type: 1,
            descriptors: Vec::new(),
            commands: vec![hr_cmd, ref_cmd],
        })),
        now + Duration::from_millis(500),
    );
    let hr_cmd_2 = heart_sample_packet(SERVICE_HEARTRATE_V2, 98)
        .commands
        .into_iter()
        .next()
        .unwrap();
    sensors.step(
        &state,
        &Fact::Link(Signal::Sensor(SensorPacket {
            seq: 11,
            log_type: 1,
            descriptors: Vec::new(),
            commands: vec![hr_cmd_2, moved_cmd],
        })),
        now + Duration::from_millis(600),
    );

    sensors.show(&mut state);
    assert_eq!(state.heart_rate.state, SensorState::Active);
    assert_eq!(state.heart_rate.bpm, Some(98));
    assert_eq!(state.head_tracking.state, SensorState::Active);
    assert_ne!(
        (
            state.head_tracking.pitch,
            state.head_tracking.yaw,
            state.head_tracking.roll
        ),
        (Some(0), Some(0), Some(0))
    );
}
