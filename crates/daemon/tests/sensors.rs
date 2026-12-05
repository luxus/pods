//! Heart rate and head tracking sensors end-to-end through the built daemon, control protocol, status JSON, CLI and D-Bus.

#[cfg(test)]
#[expect(
    dead_code,
    reason = "each suite uses part of the shared support, so the rest goes unused here"
)]
mod support;

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use pods_fake::{Heard, Profile};
    use pods_proto::control::{ControlCommand, ControlId};
    use pods_proto::sensor::{
        HEAD_TRACKING_INTERVAL_US, HEART_RATE_INTERVAL_US, HEART_RATE_LOG_TYPE, MotionSample,
        OPEN_SERVICES, Orientation, SERVICE_DEVMOTION6, SERVICE_HEARTRATE,
        SERVICE_HEARTRATE_COMMAND, encode_request_all_descriptors, encode_sensor_data_wx,
        encode_service_setting,
    };
    use pods_samples::Placed;
    use serde_json::Value;
    use zbus::OwnedVariant;

    use super::support::bus::{BUS_NAME, INTERFACE, Listener, OBJECT_PATH, changes_rule};
    use super::support::players::PROPERTIES;
    use super::support::rig::{Device, Rig};
    use super::support::settings::{set, status, stop};
    use super::support::{HANG_LIMIT, pause, wait_for};

    const HEART_RATE_ON: [u8; 11] =
        ControlCommand::switch(ControlId::HEART_RATE_MONITOR, true).frame();
    const HEART_RATE_OFF: [u8; 11] =
        ControlCommand::switch(ControlId::HEART_RATE_MONITOR, false).frame();

    fn write_varint(out: &mut Vec<u8>, mut value: u64) {
        loop {
            let byte = u8::try_from(value & 0x7f).unwrap();
            value >>= 7;
            if value == 0 {
                out.push(byte);
                break;
            }
            out.push(byte | 0x80);
        }
    }

    fn write_bytes_field(out: &mut Vec<u8>, field: u64, data: &[u8]) {
        write_varint(out, (field << 3) | 2);
        write_varint(out, u64::try_from(data.len()).unwrap());
        out.extend_from_slice(data);
    }

    fn write_varint_field(out: &mut Vec<u8>, field: u64, value: u64) {
        write_varint(out, field << 3);
        write_varint(out, value);
    }

    fn sensor_command_sdu(log_type: u32, service: u8, payload: &[u8]) -> Vec<u8> {
        let mut command = Vec::new();
        write_varint_field(&mut command, 1, u64::from(service));
        write_bytes_field(&mut command, 3, payload);

        let mut proto = Vec::new();
        write_varint_field(&mut proto, 1, 1);
        write_varint_field(&mut proto, 2, u64::from(log_type));
        write_bytes_field(&mut proto, 7, &command);
        encode_sensor_data_wx(&proto)
    }

    fn heart_rate_sdu(bpm: u8, confidence: u8) -> Vec<u8> {
        let mut payload = vec![0_u8; 18];
        payload[1] = bpm;
        payload[2] = confidence;
        payload[15] = 0x20;
        sensor_command_sdu(1, SERVICE_HEARTRATE, &payload)
    }

    fn motion_payload(quaternion: [i16; 3], seq: u16) -> Vec<u8> {
        let mut payload = vec![0_u8; 9 + 47];
        payload[9] = 4;
        payload[20..22].copy_from_slice(&quaternion[0].to_le_bytes());
        payload[22..24].copy_from_slice(&quaternion[1].to_le_bytes());
        payload[24..26].copy_from_slice(&quaternion[2].to_le_bytes());
        payload[54..56].copy_from_slice(&seq.to_le_bytes());
        payload
    }

    fn motion_sdu(quaternion: [i16; 3], seq: u16) -> Vec<u8> {
        let payload = motion_payload(quaternion, seq);
        sensor_command_sdu(1, SERVICE_DEVMOTION6, &payload)
    }

    fn wait_heard_matching(
        device: &Device,
        what: &str,
        predicate: impl Fn(&[Heard]) -> bool,
    ) -> Vec<Heard> {
        wait_for(what, || {
            let heard = device.pods.heard();
            predicate(&heard).then_some(heard)
        })
    }

    fn dbus_get(bus: &Listener, property: &str) -> OwnedVariant {
        bus.call(
            BUS_NAME,
            OBJECT_PATH,
            PROPERTIES,
            "Get",
            &(INTERFACE, property),
        )
        .unwrap()
        .body()
        .deserialize()
        .unwrap()
    }

    fn pro3_profile() -> Profile {
        Profile {
            name: "AirPods Pro 3".to_owned(),
            model_number: "A3064".to_owned(),
            primary: Placed::InEar,
            secondary: Placed::InEar,
            ..Profile::default()
        }
    }

    fn has_service_setting(
        heard: &[Heard],
        service: u8,
        interval_us: u32,
        log_type: Option<u32>,
    ) -> bool {
        (0..=20).any(|seq| {
            let candidate = encode_service_setting(seq, service, 1, interval_us, log_type);
            heard.iter().any(|entry| entry.sdu == candidate)
        })
    }

    #[test]
    fn airpods_pro_3_heart_rate_lifecycle_dbus_and_persistence() {
        let mut rig = Rig::new();
        let device = rig.add_pods(pro3_profile());
        rig.start();
        rig.link_up(&device);

        let initial = rig.wait_filled();
        assert_eq!(initial["supports_heart_rate"], true);
        assert_eq!(initial["supports_head_tracking"], true);
        assert_eq!(initial["heart_rate_enabled"], false);
        assert_eq!(initial["heart_rate_state"], "off");
        assert!(initial["heart_rate_bpm"].is_null());

        set(rig.session(), "heart_rate", "true");
        rig.wait_status("heart_rate enabled and waiting", |current| {
            current["heart_rate_enabled"] == true && current["heart_rate_state"] == "waiting"
        });

        drop(wait_heard_matching(
            &device,
            "heart rate open sequence",
            |frames| {
                let requested = frames
                    .iter()
                    .any(|entry| entry.sdu == encode_request_all_descriptors(0));
                let opened = OPEN_SERVICES
                    .iter()
                    .all(|(frame, _)| frames.iter().any(|entry| entry.sdu == *frame));
                let hrm = frames.iter().any(|entry| entry.sdu == HEART_RATE_ON);
                let started = has_service_setting(
                    frames,
                    SERVICE_HEARTRATE_COMMAND,
                    HEART_RATE_INTERVAL_US,
                    Some(HEART_RATE_LOG_TYPE),
                ) && has_service_setting(
                    frames,
                    SERVICE_HEARTRATE,
                    HEART_RATE_INTERVAL_US,
                    Some(HEART_RATE_LOG_TYPE),
                );
                requested && opened && hrm && started
            },
        ));

        device.pods.send(&heart_rate_sdu(72, 0x90));
        let active = rig.wait_status("heart_rate active 72 bpm", |current| {
            current["heart_rate_state"] == "active" && current["heart_rate_bpm"] == 72
        });
        assert_eq!(active["heart_rate_enabled"], true);

        let on_disk = wait_for("status.json heart_rate active 72 bpm", || {
            let text = fs::read_to_string(rig.session().state_file()).ok()?;
            let parsed: Value = serde_json::from_str(&text).ok()?;
            (parsed["heart_rate_state"] == "active" && parsed["heart_rate_bpm"] == 72)
                .then_some(parsed)
        });
        assert_eq!(on_disk["heart_rate_bpm"], 72);

        let bus = Listener::subscribe(rig.session_bus(), &changes_rule());
        wait_for("D-Bus HeartRate properties active", || {
            let enabled = bool::try_from(dbus_get(&bus, "HeartRateEnabled")).ok()?;
            let state = String::try_from(dbus_get(&bus, "HeartRateState")).ok()?;
            let bpm = u8::try_from(dbus_get(&bus, "HeartRateBpm")).ok()?;
            (enabled && state == "active" && bpm == 72).then_some(())
        });

        device.pods.set_ear(Placed::OutOfEar, Placed::OutOfEar);
        rig.wait_status("heart_rate paused when not worn", |current| {
            current["heart_rate_enabled"] == true
                && current["heart_rate_state"] == "not_worn"
                && current["heart_rate_bpm"].is_null()
        });
        device
            .pods
            .wait_heard(&HEART_RATE_OFF, 1, HANG_LIMIT)
            .unwrap();

        let settings = wait_for("settings.json with heart_rate true", || {
            let text = fs::read_to_string(rig.session().settings_file()).ok()?;
            let parsed: Value = serde_json::from_str(&text).ok()?;
            (parsed["heart_rate"] == true).then_some(parsed)
        });
        assert_eq!(settings["heart_rate"], true);

        let exit = rig.stop(HANG_LIMIT);
        assert!(exit.success(), "daemon exited with {exit}");

        let mut restarted = rig.session().start();
        let reloaded = wait_for("restarted daemon status with heart_rate true", || {
            let current = status(rig.session());
            (current["heart_rate_enabled"] == true).then_some(current)
        });
        assert_eq!(reloaded["heart_rate_enabled"], true);
        set(rig.session(), "heart_rate", "false");
        wait_for("restarted daemon disables heart_rate", || {
            let current = status(rig.session());
            (current["heart_rate_enabled"] == false && current["heart_rate_state"] == "off")
                .then_some(())
        });
        stop(&mut restarted);

        rig.finish();
    }

    #[test]
    fn airpods_pro_3_head_tracking_relative_orientation_and_stop() {
        let mut rig = Rig::new();
        let device = rig.add_pods(pro3_profile());
        rig.start();
        rig.link_up(&device);
        rig.wait_filled();

        set(rig.session(), "head_tracking", "true");
        rig.wait_status("head_tracking waiting", |current| {
            current["head_tracking_enabled"] == true && current["head_tracking_state"] == "waiting"
        });

        wait_heard_matching(&device, "motion start interval", |frames| {
            has_service_setting(frames, SERVICE_DEVMOTION6, HEAD_TRACKING_INTERVAL_US, None)
        });

        let ref_q = [1_000_i16, 0, 0];
        let rot_q = [1_000_i16, 8_481, 0];
        let expected: Orientation = MotionSample::parse(&motion_payload(rot_q, 2))
            .unwrap()
            .relative_orientation(Some(ref_q))
            .unwrap()
            .1;
        assert_ne!(
            (expected.pitch, expected.yaw, expected.roll),
            (0, 0, 0),
            "rotated test pose must produce non-zero relative degrees"
        );

        device.pods.send(&motion_sdu(ref_q, 1));
        rig.wait_status("head_tracking reference captured", |current| {
            current["head_tracking_state"] == "active" && current["head_tracking_pitch"] == 0
        });

        device.pods.send(&motion_sdu(rot_q, 2));
        let moved = rig.wait_status("head_tracking moved", |current| {
            current["head_tracking_state"] == "active"
                && current["head_tracking_pitch"] == i64::from(expected.pitch)
                && current["head_tracking_yaw"] == i64::from(expected.yaw)
                && current["head_tracking_roll"] == i64::from(expected.roll)
        });
        assert_eq!(moved["head_tracking_enabled"], true);

        let bus = Listener::subscribe(rig.session_bus(), &changes_rule());
        let orientation = wait_for("D-Bus HeadTracking properties active", || {
            let enabled = bool::try_from(dbus_get(&bus, "HeadTrackingEnabled")).ok()?;
            let state = String::try_from(dbus_get(&bus, "HeadTrackingState")).ok()?;
            let orient =
                <(bool, i16, i16, i16)>::try_from(dbus_get(&bus, "HeadTrackingOrientation"))
                    .ok()?;
            (enabled && state == "active" && orient.0).then_some(orient)
        });
        assert_eq!(
            orientation,
            (true, expected.pitch, expected.yaw, expected.roll)
        );

        set(rig.session(), "head_tracking", "false");
        rig.wait_status("head_tracking disabled", |current| {
            current["head_tracking_enabled"] == false
                && current["head_tracking_state"] == "off"
                && current["head_tracking_pitch"].is_null()
                && current["head_tracking_yaw"].is_null()
                && current["head_tracking_roll"].is_null()
        });

        wait_heard_matching(&device, "motion stop interval", |frames| {
            has_service_setting(frames, SERVICE_DEVMOTION6, 0, None)
        });

        rig.finish();
    }

    #[test]
    fn airpods_pro_2_reports_heart_rate_unsupported_and_supports_head_tracking() {
        let mut rig = Rig::new();
        let device = rig.add_pods(Profile {
            name: "AirPods Pro 2".to_owned(),
            model_number: "A3048".to_owned(),
            primary: Placed::InEar,
            secondary: Placed::InEar,
            ..Profile::default()
        });
        rig.start();
        rig.link_up(&device);

        let initial = rig.wait_filled();
        assert_eq!(initial["supports_heart_rate"], false);
        assert_eq!(initial["supports_head_tracking"], true);

        set(rig.session(), "heart_rate", "true");
        rig.wait_status("heart_rate unsupported on Pro 2", |current| {
            current["heart_rate_enabled"] == true && current["heart_rate_state"] == "unsupported"
        });

        pause(Duration::from_millis(150));
        assert!(
            !device
                .pods
                .heard()
                .iter()
                .any(|entry| entry.sdu == HEART_RATE_ON),
            "daemon must not send heart rate enable control on unsupported AirPods Pro 2"
        );

        rig.finish();
    }
}
