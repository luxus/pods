//! End-to-end automatic audio switching through the built daemon, fake BlueZ, fake audio server, CLI, D-Bus and settings.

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

    use pods_fake::Profile;
    use pods_proto::control::{ControlCommand, ControlId};
    use pods_samples::Placed;
    use pods_samples::advert::HEADER_LEN;
    use serde_json::Value;
    use zbus::OwnedVariant;

    use super::support::advert::{HEADER, PAYLOAD, keyed, ours};
    use super::support::audio::Asked;
    use super::support::audio::wire::sink_named;
    use super::support::bluez::{Call, DeviceMethod};
    use super::support::bus::{BUS_NAME, INTERFACE, Listener, OBJECT_PATH, changes_rule};
    use super::support::players::PROPERTIES;
    use super::support::rig::{Device, Rig};
    use super::support::settings::{set, status};
    use super::support::{HANG_LIMIT, pause, wait_for};

    const SPEAKERS: &str = "alsa_output.speakers";
    const PAST_DEBOUNCE: Duration = Duration::from_millis(700);
    const FOCUS_ON: [u8; 11] = ControlCommand::switch(ControlId::SENSOR_FOCUS, true).frame();

    fn wear_pods(rig: &mut Rig, profile: Profile) -> Device {
        let device = rig.add_pods(profile);
        rig.session().store_sample_keys(Some(device.address));
        device
    }

    fn worn_header(connection: u8) -> [u8; HEADER_LEN] {
        let mut header = HEADER;
        header[10] = connection;
        header
    }

    fn wait_intake(rig: &Rig, word: &str) {
        rig.wait_status(&format!("advert_intake {word}"), |status| {
            status["advert_intake"] == word
        });
    }

    fn connect_calls(rig: &Rig) -> Vec<Call> {
        rig.bluez()
            .calls()
            .into_iter()
            .filter(|call| call.method == DeviceMethod::Connect)
            .collect()
    }

    #[test]
    fn disconnected_worn_playback_connects_claims_focus_and_routes_streams() {
        let mut rig = keyed();
        let audio = rig.start_audio();
        audio.add_sink(SPEAKERS, 70);
        audio.set_default_sink(SPEAKERS);
        let device = wear_pods(&mut rig, Profile::default());
        let pods_sink = sink_named(device.address);

        rig.start();
        wait_intake(&rig, "listening");

        let advert = ours(worn_header(0x04), PAYLOAD);
        let _advertiser = rig.bluez().advertise(&advert.address, &advert.data);
        rig.wait_status("worn advert from another host", |status| {
            status["right"]["in_ear"] == true
        });
        // Let PlaybackWatcher connect and seed its empty baseline before starting media playback.
        audio.wait_requests(4, HANG_LIMIT);
        assert_eq!(connect_calls(&rig), Vec::<Call>::new());

        let stream = audio.add_playback(SPEAKERS, Some("music"));
        let connect = wait_for("BlueZ Connect on sustained playback", || {
            connect_calls(&rig).into_iter().next()
        });
        assert_eq!(connect.object, device.path.0);

        rig.wait_filled();
        device.pods.wait_heard(&FOCUS_ON, 1, HANG_LIMIT).unwrap();
        audio.add_sink(&pods_sink, 50);

        wait_for("default sink switched to AirPods", || {
            (audio.default_sink_name().as_deref() == Some(pods_sink.as_str())).then_some(())
        });
        wait_for("playback stream moved to AirPods", || {
            (audio.playback_sink(stream).as_deref() == Some(pods_sink.as_str())).then_some(())
        });
        assert!(
            !audio
                .requests()
                .iter()
                .any(|asked| matches!(asked, Asked::Profile { .. })),
            "daemon must never call SetCardProfile"
        );
        rig.finish();
    }

    #[test]
    fn disconnected_call_advert_blocks_auto_switch() {
        let mut rig = keyed();
        let audio = rig.start_audio();
        audio.add_sink(SPEAKERS, 70);
        audio.set_default_sink(SPEAKERS);
        let _device = wear_pods(&mut rig, Profile::default());

        rig.start();
        wait_intake(&rig, "listening");

        let advert = ours(worn_header(0x06), PAYLOAD);
        let _advertiser = rig.bluez().advertise(&advert.address, &advert.data);
        rig.wait_status("call advert while worn", |status| {
            status["right"]["in_ear"] == true
        });

        audio.add_playback(SPEAKERS, Some("music"));
        pause(PAST_DEBOUNCE);
        assert_eq!(
            connect_calls(&rig),
            Vec::<Call>::new(),
            "must never interrupt a phone call"
        );
        rig.finish();
    }

    #[test]
    fn auto_switch_setting_persists_mirrors_dbus_and_suppresses_takeover() {
        let mut rig = keyed();
        let audio = rig.start_audio();
        audio.add_sink(SPEAKERS, 70);
        audio.set_default_sink(SPEAKERS);
        let _device = wear_pods(&mut rig, Profile::default());

        rig.start();
        wait_intake(&rig, "listening");

        let initial = status(rig.session());
        assert_eq!(initial["auto_switch"], true);
        set(rig.session(), "auto_switch", "false");
        rig.wait_status("auto_switch disabled", |current| {
            current["auto_switch"] == false
        });

        let settings: Value = wait_for("settings.json with auto_switch false", || {
            let text = fs::read_to_string(rig.session().settings_file()).ok()?;
            let parsed: Value = serde_json::from_str(&text).ok()?;
            (parsed["auto_switch"] == false).then_some(parsed)
        });
        assert_eq!(settings["auto_switch"], false);

        let bus = Listener::subscribe(rig.session_bus(), &changes_rule());
        let prop: OwnedVariant = bus
            .call(
                BUS_NAME,
                OBJECT_PATH,
                PROPERTIES,
                "Get",
                &(INTERFACE, "AutoSwitch"),
            )
            .unwrap()
            .body()
            .deserialize()
            .unwrap();
        assert!(!bool::try_from(prop).unwrap());

        assert!(rig.stop(Duration::from_secs(5)).success());
        rig.start();
        wait_intake(&rig, "listening");
        assert_eq!(status(rig.session())["auto_switch"], false);

        let advert = ours(worn_header(0x04), PAYLOAD);
        let _advertiser = rig.bluez().advertise(&advert.address, &advert.data);
        rig.wait_status("worn advert with auto_switch off", |status| {
            status["right"]["in_ear"] == true
        });
        audio.add_playback(SPEAKERS, Some("music"));
        pause(PAST_DEBOUNCE);
        assert_eq!(
            connect_calls(&rig),
            Vec::<Call>::new(),
            "auto_switch false must suppress playback connect"
        );
        rig.finish();
    }

    #[test]
    fn connected_multipoint_playback_claims_focus_and_moves_stream() {
        let mut rig = Rig::new();
        let audio = rig.start_audio();
        audio.add_sink(SPEAKERS, 70);
        audio.set_default_sink(SPEAKERS);
        let device = rig.add_pods(Profile {
            primary: Placed::InEar,
            secondary: Placed::InEar,
            ..Profile::default()
        });
        let pods_sink = sink_named(device.address);
        audio.add_sink(&pods_sink, 50);

        rig.start();
        rig.link_up(&device);
        rig.wait_filled();
        rig.wait_audio_server("up");
        assert_eq!(audio.default_sink_name().as_deref(), Some(SPEAKERS));

        // Let Follower complete its initial PlaybackList baseline before starting a new stream.
        wait_for("initial playback list read", || {
            audio
                .requests()
                .iter()
                .any(|asked| matches!(asked, Asked::PlaybackList))
                .then_some(())
        });
        pause(Duration::from_millis(50));
        let stream = audio.add_playback(SPEAKERS, Some("video"));

        device.pods.wait_heard(&FOCUS_ON, 1, HANG_LIMIT).unwrap();
        wait_for("default sink switched to AirPods", || {
            (audio.default_sink_name().as_deref() == Some(pods_sink.as_str())).then_some(())
        });
        wait_for("video stream moved to AirPods", || {
            (audio.playback_sink(stream).as_deref() == Some(pods_sink.as_str())).then_some(())
        });
        assert!(
            !audio
                .requests()
                .iter()
                .any(|asked| matches!(asked, Asked::Profile { .. })),
            "daemon must never call SetCardProfile"
        );
        rig.finish();
    }

    #[test]
    fn external_disconnect_while_worn_does_not_immediately_reconnect_existing_playback() {
        let mut rig = keyed();
        let audio = rig.start_audio();
        audio.add_sink(SPEAKERS, 70);
        audio.set_default_sink(SPEAKERS);
        let device = wear_pods(
            &mut rig,
            Profile {
                primary: Placed::InEar,
                secondary: Placed::InEar,
                ..Profile::default()
            },
        );
        rig.start();
        rig.link_up(&device);
        rig.wait_filled();
        let _stream = audio.add_playback(SPEAKERS, Some("music"));
        pause(Duration::from_millis(100));

        // Simulate iPhone taking the AirPods away while worn.
        rig.bluez()
            .set(&device.path, "Connected", OwnedVariant::from(false));
        wait_intake(&rig, "listening");

        let advert = ours(worn_header(0x05), PAYLOAD);
        let _advertiser = rig.bluez().advertise(&advert.address, &advert.data);
        rig.wait_status("worn music advert on peer", |status| {
            status["right"]["in_ear"] == true
        });
        pause(PAST_DEBOUNCE);
        assert_eq!(
            connect_calls(&rig),
            Vec::<Call>::new(),
            "must not immediately steal back after external disconnect"
        );
        rig.finish();
    }
}
