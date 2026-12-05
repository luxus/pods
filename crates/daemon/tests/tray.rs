//! Exercises the real daemon's tray and menu on a private session bus.

#[cfg(test)]
#[expect(dead_code, reason = "each suite uses only part of the shared fixture")]
mod support;

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::fs;
    use std::future::poll_fn;
    use std::pin::Pin;
    use std::time::Duration;

    use pods_fake::Profile;
    use pods_samples::{ADAPTIVE_LEVEL, CONVERSATION_AWARENESS, Cell, NOISE, Placed, setting};
    use tokio::runtime::Builder as Runtime;
    use zbus::export::futures_core::Stream;
    use zbus::export::serde::Serialize;
    use zbus::{
        Connection, DynamicType, Message, MessageStream, ObjectPath, OwnedVariant, Variant,
    };

    use super::support::bus::{BUS_NAME, INTERFACE, OBJECT_PATH, owned_connection};
    use super::support::rig::{ADAPTIVE, ANC, OFF, Rig, TRANSPARENCY};
    use super::support::tray::{ITEM, ITEM_PATH, call, property, registered, watcher};
    use super::support::{HANG_LIMIT, wait_for};

    const MENU: &str = "com.canonical.dbusmenu";
    const MENU_PATH: &str = "/MenuBar";
    const QUIET_WINDOW: Duration = Duration::from_millis(100);
    const PRO_NAME: &str = "AirPods Pro 2 (USB-C)";
    const SUMMARY: &str = "L 99%+ · R 100% · Case 50%";
    const LEFT_ROW: &str = "Left 99%, charging";
    const POLL: Duration = Duration::from_millis(10);

    type Properties = HashMap<String, OwnedVariant>;
    type Layout = (i32, Properties, Vec<OwnedVariant>);
    type Pixmaps = Vec<(i32, i32, Vec<u8>)>;
    type ToolTip = (String, Pixmaps, String, String);

    async fn layout(bus: &Connection) -> (u32, Layout) {
        call(
            bus,
            MENU_PATH,
            MENU,
            "GetLayout",
            &(0_i32, -1_i32, Vec::<String>::new()),
        )
        .await
        .body()
        .deserialize()
        .unwrap()
    }

    fn children(children: Vec<OwnedVariant>) -> Vec<Layout> {
        children
            .into_iter()
            .map(|child| Layout::try_from(child).unwrap())
            .collect()
    }

    fn label(properties: &Properties) -> &str {
        properties
            .get("label")
            .map_or("", |item| <&str>::try_from(&**item).unwrap())
    }

    fn row_at(layout: &[Layout], text: &str) -> i32 {
        layout
            .iter()
            .find(|(_, props, _)| label(props) == text)
            .unwrap()
            .0
    }

    async fn item_call(bus: &Connection, member: &str, body: &(impl Serialize + DynamicType)) {
        call(bus, ITEM_PATH, ITEM, member, body).await;
    }

    async fn click(bus: &Connection, id: i32) {
        call(
            bus,
            MENU_PATH,
            MENU,
            "Event",
            &(id, "clicked", Variant::from(0_i32), 0_u32),
        )
        .await;
    }

    async fn signal(bus: &Connection, path: &str, interface: &str, member: &str) -> MessageStream {
        let rule = format!(
            "type='signal',sender='{BUS_NAME}',interface='{interface}',member='{member}',path='{path}'"
        );
        MessageStream::for_match_rule(rule.as_str(), bus, None)
            .await
            .unwrap()
    }

    async fn next_signal(stream: &mut MessageStream) -> Message {
        tokio::time::timeout(
            HANG_LIMIT,
            poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx)),
        )
        .await
        .expect("tray signal timed out")
        .unwrap()
        .unwrap()
    }

    async fn menu_without(bus: &Connection, text: &str) -> Vec<Layout> {
        tokio::time::timeout(HANG_LIMIT, async {
            loop {
                let (_, (_, _, menu)) = layout(bus).await;
                let rows = children(menu);
                if !rows.iter().any(|(_, props, _)| label(props) == text) {
                    return rows;
                }
                tokio::time::sleep(POLL).await;
            }
        })
        .await
        .expect("menu kept the row")
    }

    async fn menu_with_battery(bus: &Connection, text: &str) -> (u32, Vec<Layout>) {
        tokio::time::timeout(HANG_LIMIT, async {
            loop {
                let (revision, (_, _, menu)) = layout(bus).await;
                let rows = children(menu);
                if rows.iter().any(|(_, props, _)| label(props) == text) {
                    return (revision, rows);
                }
                tokio::time::sleep(POLL).await;
            }
        })
        .await
        .expect("menu never displayed the batteries")
    }

    async fn assert_pro_item(bus: &Connection, name: &str, summary: &str) {
        let icon = property(bus, ITEM_PATH, ITEM, "IconName").await;
        assert_eq!(String::try_from(icon).unwrap(), "pods-pro-symbolic");
        let pixmaps = property(bus, ITEM_PATH, ITEM, "IconPixmap").await;
        let pixmaps = Pixmaps::try_from(pixmaps).unwrap();
        let sizes: Vec<_> = pixmaps
            .iter()
            .map(|(width, height, _)| (*width, *height))
            .collect();
        assert_eq!(sizes, [(16, 16), (22, 22), (24, 24), (32, 32), (48, 48)]);
        for (width, height, data) in &pixmaps {
            let pixels = usize::try_from(width.checked_mul(*height).unwrap()).unwrap();
            assert_eq!(Some(data.len()), pixels.checked_mul(4));
            assert!(data.as_chunks::<4>().0.iter().any(|argb| argb[0] == 0));
            assert!(
                data.as_chunks::<4>()
                    .0
                    .iter()
                    .any(|argb| argb[0] == u8::MAX)
            );
        }
        let attention = property(bus, ITEM_PATH, ITEM, "AttentionIconName").await;
        assert_eq!(
            String::try_from(attention).unwrap(),
            "battery-caution-symbolic"
        );
        let tooltip = property(bus, ITEM_PATH, ITEM, "ToolTip").await;
        assert_eq!(
            ToolTip::try_from(tooltip).unwrap(),
            (
                "pods-pro-symbolic".to_owned(),
                vec![],
                name.to_owned(),
                summary.to_owned()
            )
        );
        let menu = property(bus, ITEM_PATH, ITEM, "Menu").await;
        assert_eq!(ObjectPath::try_from(menu).unwrap().as_str(), MENU_PATH);
    }

    async fn assert_menu_actions(
        rig: &Rig,
        device: &super::support::rig::Device,
        bus: &Connection,
        menu: &[Layout],
    ) {
        assert!(
            !menu
                .iter()
                .any(|(_, props, _)| label(props).starts_with("Adaptive noise")),
            "Adaptive noise submenu must stay hidden outside Adaptive mode"
        );
        click(bus, row_at(menu, "_Adaptive")).await;
        device
            .pods
            .wait_heard(&setting(NOISE, ADAPTIVE.wire), 1, HANG_LIMIT)
            .unwrap();
        rig.wait_status("noise_mode", |state| {
            state["noise_mode"] == serde_json::json!(ADAPTIVE.status)
        });
        let adaptive_menu = wait_for_adaptive_menu(bus).await;
        let adaptive_pos = adaptive_menu
            .iter()
            .position(|(_, props, _)| label(props) == "_Adaptive")
            .unwrap();
        let adaptive_sub_pos = adaptive_menu
            .iter()
            .position(|(_, props, _)| label(props) == "Adaptive noise (50%)")
            .unwrap();
        assert_eq!(
            Some(adaptive_sub_pos),
            adaptive_pos.checked_add(1),
            "Adaptive noise submenu sits directly under Adaptive"
        );
        let adaptive = &adaptive_menu[adaptive_sub_pos];
        let presets = children(
            adaptive
                .2
                .iter()
                .map(|value| value.try_clone().unwrap())
                .collect(),
        );
        let labels: Vec<_> = presets.iter().map(|(_, props, _)| label(props)).collect();
        assert_eq!(labels, ["0%", "25%", "50%", "75%", "100%"]);
        for (items, text, field, value, identifier, wire) in [
            (
                &presets[..],
                "75%",
                "adaptive_noise_level",
                serde_json::json!(75),
                ADAPTIVE_LEVEL,
                75,
            ),
            (
                &adaptive_menu[..],
                "_Conversation Awareness",
                "conversational_awareness",
                serde_json::json!(true),
                CONVERSATION_AWARENESS,
                1,
            ),
        ] {
            click(bus, row_at(items, text)).await;
            device
                .pods
                .wait_heard(&setting(identifier, wire), 1, HANG_LIMIT)
                .unwrap();
            rig.wait_status(field, |state| state[field] == value);
            let json = property(bus, OBJECT_PATH, INTERFACE, "StatusJson").await;
            // Sample input: {"noise_mode":3,"adaptive_noise_level":75,"conversational_awareness":true}.
            let actual: serde_json::Value =
                serde_json::from_str(&String::try_from(json).unwrap()).unwrap();
            assert_eq!(actual[field], value);
            wait_for(field, || {
                let file: serde_json::Value =
                    serde_json::from_slice(&fs::read(rig.session().state_file()).ok()?).ok()?;
                (file[field] == value).then_some(())
            });
        }
        assert_ear_detection_submenu(rig, bus, &adaptive_menu).await;
        click(bus, i32::MAX).await;
        assert_pointer_gestures(rig, device, bus).await;
    }

    /// Scroll steps the Adaptive level by 5, then middle click cycles Adaptive on to Noise Cancellation.
    async fn assert_pointer_gestures(
        rig: &Rig,
        device: &super::support::rig::Device,
        bus: &Connection,
    ) {
        item_call(bus, "Scroll", &(120_i32, "vertical")).await;
        device
            .pods
            .wait_heard(&setting(ADAPTIVE_LEVEL, 80), 1, HANG_LIMIT)
            .unwrap();
        rig.wait_status("adaptive_noise_level", |state| {
            state["adaptive_noise_level"] == serde_json::json!(80)
        });
        item_call(bus, "Scroll", &(120_i32, "horizontal")).await;
        item_call(bus, "SecondaryActivate", &(0_i32, 0_i32)).await;
        device
            .pods
            .wait_heard(&setting(NOISE, ANC.wire), 1, HANG_LIMIT)
            .unwrap();
        rig.wait_status("noise_mode", |state| {
            state["noise_mode"] == serde_json::json!(ANC.status)
        });
        item_call(bus, "Scroll", &(-120_i32, "vertical")).await;
        tokio::time::sleep(QUIET_WINDOW).await;
        let times = |sdu: Vec<u8>| {
            device
                .pods
                .heard()
                .iter()
                .filter(|heard| heard.sdu == sdu)
                .count()
        };
        assert_eq!(
            times(setting(ADAPTIVE_LEVEL, 85)),
            0,
            "horizontal scroll is ignored"
        );
        assert_eq!(
            times(setting(ADAPTIVE_LEVEL, 75)),
            1,
            "scroll outside Adaptive sends nothing"
        );
    }

    async fn assert_ear_detection_submenu(rig: &Rig, bus: &Connection, menu: &[Layout]) {
        let ear = menu
            .iter()
            .find(|(_, props, _)| label(props) == "_Ear detection (Pause when one is out)")
            .unwrap();
        let ear_choices = children(
            ear.2
                .iter()
                .map(|value| value.try_clone().unwrap())
                .collect(),
        );
        let ear_labels: Vec<_> = ear_choices
            .iter()
            .map(|(_, props, _)| label(props))
            .collect();
        assert_eq!(
            ear_labels,
            [
                "Pause when one is out",
                "Pause when both are out",
                "Never pause",
            ]
        );
        for (_, props, _) in &ear_choices {
            assert_eq!(<&str>::try_from(&*props["toggle-type"]).unwrap(), "radio");
        }
        for (choice, expected) in [
            ("Pause when both are out", 1_u64),
            ("Never pause", 2_u64),
            ("Pause when one is out", 0_u64),
        ] {
            let value = serde_json::json!(expected);
            click(bus, row_at(&ear_choices, choice)).await;
            rig.wait_status("ear_detection_behavior", |state| {
                state["ear_detection_behavior"] == value
            });
            let json = property(bus, OBJECT_PATH, INTERFACE, "StatusJson").await;
            let actual: serde_json::Value =
                serde_json::from_str(&String::try_from(json).unwrap()).unwrap();
            assert_eq!(actual["ear_detection_behavior"], value);
            wait_for("ear_detection_behavior", || {
                let file: serde_json::Value =
                    serde_json::from_slice(&fs::read(rig.session().state_file()).ok()?).ok()?;
                (file["ear_detection_behavior"] == value).then_some(())
            });
            let updated_ear = wait_for_ear_selection(bus, choice).await;
            let states: Vec<_> = updated_ear
                .iter()
                .map(|(_, props, _)| {
                    (
                        label(props),
                        i32::try_from(&*props["toggle-state"]).unwrap(),
                    )
                })
                .collect();
            for (name, toggle_state) in states {
                assert_eq!(toggle_state, i32::from(name == choice));
            }
        }
    }

    async fn wait_for_ear_selection(bus: &Connection, selected: &str) -> Vec<Layout> {
        tokio::time::timeout(HANG_LIMIT, async {
            loop {
                let (_, (_, _, items)) = layout(bus).await;
                let entries = children(items);
                if let Some(ear) = entries
                    .iter()
                    .find(|(_, props, _)| label(props) == format!("_Ear detection ({selected})"))
                {
                    let choices = children(
                        ear.2
                            .iter()
                            .map(|value| value.try_clone().unwrap())
                            .collect(),
                    );
                    if choices.iter().any(|(_, props, _)| {
                        label(props) == selected
                            && i32::try_from(&*props["toggle-state"]).unwrap() == 1
                    }) {
                        return choices;
                    }
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("Ear detection radio state did not update after click")
    }

    async fn wait_for_adaptive_menu(bus: &Connection) -> Vec<Layout> {
        tokio::time::timeout(HANG_LIMIT, async {
            loop {
                let (_, (_, _, items)) = layout(bus).await;
                let entries = children(items);
                if entries
                    .iter()
                    .any(|(_, props, _)| label(props) == "Adaptive noise (50%)")
                {
                    return entries;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("Adaptive noise submenu did not appear after switching to Adaptive mode")
    }

    #[test]
    fn watcher_restart_state_and_menu_actions() {
        let runtime = Runtime::new_current_thread().enable_all().build().unwrap();
        let mut rig = Rig::new();
        let profile = Profile {
            name: "AirPods Pro".to_owned(),
            model_number: "A3047".to_owned(),
            ..Profile::default()
        };
        let device = rig.add_pods(profile);
        let address = rig.session_bus().to_owned();
        let (first, mut requests) = runtime.block_on(watcher(&address));
        rig.start();
        let bus = runtime.block_on(owned_connection(&address, rig.daemon()));
        let (passive, mut status, mut updates, _second) = runtime.block_on(async {
            registered(&mut requests).await;
            let status = property(&bus, ITEM_PATH, ITEM, "Status").await;
            assert_eq!(String::try_from(status).unwrap(), "Passive");
            let (passive, (_, _, menu)) = layout(&bus).await;
            let labels: Vec<_> = children(menu)
                .iter()
                .map(|(_, props, _)| label(props).to_owned())
                .collect();
            assert_eq!(labels, ["AirPods", "Not connected"]);

            first.close().await.unwrap();
            let (second, mut requests) = watcher(&address).await;
            registered(&mut requests).await;
            let status = signal(&bus, ITEM_PATH, ITEM, "NewStatus").await;
            let updates = signal(&bus, MENU_PATH, MENU, "LayoutUpdated").await;
            (passive, status, updates, second)
        });
        rig.link_up(&device);
        rig.wait_filled();
        runtime.block_on(async {
            let active: String = next_signal(&mut status).await.body().deserialize().unwrap();
            assert_eq!(active, "Active");
            let (revision, parent): (u32, i32) = next_signal(&mut updates)
                .await
                .body()
                .deserialize()
                .unwrap();
            assert!(revision > passive);
            assert_eq!(parent, 0);
            let (revision, menu) = menu_with_battery(&bus, LEFT_ROW).await;
            assert!(revision > passive);
            assert_pro_item(&bus, PRO_NAME, SUMMARY).await;
            let labels: Vec<_> = menu.iter().map(|(_, props, _)| label(props)).collect();
            assert_eq!(
                labels,
                [
                    PRO_NAME,
                    LEFT_ROW,
                    "Right 100%, in ear",
                    "Case 50%",
                    "",
                    "_Off",
                    "_Transparency",
                    "_Adaptive",
                    "_Noise Cancellation",
                    "",
                    "_Conversation Awareness",
                    "One-_Bud ANC",
                    "Head trac_king",
                    "A_uto-switch audio",
                    "_Ear detection (Pause when one is out)"
                ]
            );
            assert!(!bool::try_from(&*menu[0].1["enabled"]).unwrap());
            for (row, icon) in [
                (1, "battery-level-90-charging-symbolic"),
                (2, "battery-level-100-symbolic"),
                (3, "battery-level-50-symbolic"),
            ] {
                let props = &menu[row].1;
                assert!(
                    bool::try_from(&*props["enabled"]).unwrap(),
                    "battery rows draw at full contrast"
                );
                assert_eq!(<&str>::try_from(&*props["icon-name"]).unwrap(), icon);
                assert!(!props.contains_key("toggle-type"));
            }
            for (text, kind) in [("_Off", "radio"), ("_Conversation Awareness", "checkmark")] {
                let (_, props, _) = menu
                    .iter()
                    .find(|(_, props, _)| label(props) == text)
                    .unwrap();
                assert_eq!(<&str>::try_from(&*props["toggle-type"]).unwrap(), kind);
            }
            assert_menu_actions(&rig, &device, &bus, &menu).await;
        });
        rig.link_down(&device);
        runtime.block_on(async {
            let passive: String = next_signal(&mut status).await.body().deserialize().unwrap();
            assert_eq!(passive, "Passive");
        });
        rig.finish();
    }

    #[test]
    fn plain_buds_hide_noise_controls_and_escape_device_name() {
        let runtime = Runtime::new_current_thread().enable_all().build().unwrap();
        let mut rig = Rig::new();
        let profile = Profile {
            name: "Tom & <Jerry>\n_Pods\r\x07".to_owned(),
            model_number: "A2031".to_owned(),
            primary: Placed::OutOfEar,
            ..Profile::default()
        };
        let device = rig.add_pods(profile);
        let address = rig.session_bus().to_owned();
        let (_watcher, mut requests) = runtime.block_on(watcher(&address));
        rig.start();
        let bus = runtime.block_on(owned_connection(&address, rig.daemon()));
        runtime.block_on(registered(&mut requests));
        rig.link_up(&device);
        rig.wait_filled();
        runtime.block_on(async {
            let (_, menu) = menu_with_battery(&bus, LEFT_ROW).await;
            let labels: Vec<_> = menu.iter().map(|(_, props, _)| label(props)).collect();
            assert_eq!(
                labels,
                [
                    "AirPods (2nd generation)",
                    LEFT_ROW,
                    "Right 100%",
                    "Case 50%",
                    "",
                    "A_uto-switch audio",
                    "_Ear detection (Pause when one is out)"
                ]
            );
            let icon = property(&bus, ITEM_PATH, ITEM, "IconName").await;
            assert_eq!(String::try_from(icon).unwrap(), "pods-buds-symbolic");
            let tip = property(&bus, ITEM_PATH, ITEM, "ToolTip").await;
            let (tip_icon, _, tip_title, tip_body): (String, Pixmaps, String, String) =
                tip.try_into().unwrap();
            assert_eq!(tip_icon, "pods-buds-symbolic");
            assert_eq!(tip_title, "AirPods (2nd generation)");
            assert_eq!(tip_body, SUMMARY);
            // Plain AirPods offer no listening modes, so middle click and scroll send nothing.
            item_call(&bus, "SecondaryActivate", &(0_i32, 0_i32)).await;
            item_call(&bus, "Scroll", &(120_i32, "vertical")).await;
            tokio::time::sleep(QUIET_WINDOW).await;
        });
        for heard in device.pods.heard() {
            for wire in [OFF.wire, ANC.wire, TRANSPARENCY.wire, ADAPTIVE.wire] {
                assert_ne!(
                    heard.sdu,
                    setting(NOISE, wire),
                    "plain AirPods heard a noise write"
                );
            }
        }
        rig.finish();
    }

    #[test]
    fn unknown_model_escapes_the_reported_name() {
        let runtime = Runtime::new_current_thread().enable_all().build().unwrap();
        let mut rig = Rig::new();
        let profile = Profile {
            name: "Tom & <Jerry>\n_Pods\r\x07".to_owned(),
            model_number: "A0001".to_owned(),
            ..Profile::default()
        };
        let device = rig.add_pods(profile);
        let address = rig.session_bus().to_owned();
        let (_watcher, mut requests) = runtime.block_on(watcher(&address));
        rig.start();
        let bus = runtime.block_on(owned_connection(&address, rig.daemon()));
        runtime.block_on(registered(&mut requests));
        rig.link_up(&device);
        rig.wait_filled();
        runtime.block_on(async {
            let (_, menu) = menu_with_battery(&bus, LEFT_ROW).await;
            assert_eq!(label(&menu[0].1), "Tom & <Jerry> __Pods");
            let tip = property(&bus, ITEM_PATH, ITEM, "ToolTip").await;
            let (_, _, tip_title, _): (String, Pixmaps, String, String) = tip.try_into().unwrap();
            assert_eq!(tip_title, "Tom &amp; &lt;Jerry&gt; _Pods");
        });
        rig.finish();
    }

    #[test]
    fn low_bud_asks_for_attention_and_a_refusal_shows_until_a_command_succeeds() {
        const REFUSAL: &str = "The AirPods are not in an ear.";
        let runtime = Runtime::new_current_thread().enable_all().build().unwrap();
        let mut rig = Rig::new();
        let profile = Profile {
            model_number: "A3047".to_owned(),
            left: Cell {
                level: 15,
                charging: false,
            },
            primary: Placed::OutOfEar,
            secondary: Placed::OutOfEar,
            ..Profile::default()
        };
        let device = rig.add_pods(profile);
        let address = rig.session_bus().to_owned();
        let (_watcher, mut requests) = runtime.block_on(watcher(&address));
        rig.start();
        let bus = runtime.block_on(owned_connection(&address, rig.daemon()));
        runtime.block_on(registered(&mut requests));
        rig.link_up(&device);
        rig.wait_filled();
        runtime.block_on(async {
            let (_, menu) = menu_with_battery(&bus, "Left 15%").await;
            let status = property(&bus, ITEM_PATH, ITEM, "Status").await;
            assert_eq!(String::try_from(status).unwrap(), "NeedsAttention");
            let left = &menu[1].1;
            assert_eq!(
                <&str>::try_from(&*left["icon-name"]).unwrap(),
                "battery-level-10-symbolic"
            );

            // A noise write with no bud in an ear is refused, and the refusal shows under the name.
            click(&bus, row_at(&menu, "_Transparency")).await;
            let (_, menu) = menu_with_battery(&bus, REFUSAL).await;
            assert_eq!(label(&menu[1].1), REFUSAL);
            assert_eq!(
                <&str>::try_from(&*menu[1].1["icon-name"]).unwrap(),
                "dialog-warning-symbolic"
            );
            assert!(bool::try_from(&*menu[1].1["enabled"]).unwrap());

            // Ear detection goes through without a link write, which clears the row.
            let ear = menu
                .iter()
                .find(|(_, props, _)| label(props).starts_with("_Ear detection"))
                .unwrap();
            let choices = children(
                ear.2
                    .iter()
                    .map(|value| value.try_clone().unwrap())
                    .collect(),
            );
            click(&bus, row_at(&choices, "Never pause")).await;
            let menu = menu_without(&bus, REFUSAL).await;
            assert_eq!(label(&menu[1].1), "Left 15%");
        });
        rig.finish();
    }
}
