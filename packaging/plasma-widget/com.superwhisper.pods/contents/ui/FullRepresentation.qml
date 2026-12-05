pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import org.kde.plasma.plasmoid
import org.kde.plasma.core as PlasmaCore
import org.kde.plasma.components as PlasmaComponents3
import org.kde.kirigami as Kirigami
import "Model.js" as Model
import "PodsModel.js" as PodsModel

Item {
    id: full

    required property var applet

    readonly property var status: full.applet.status
    readonly property var batteryRows: PodsModel.batteryRows(Model, status)
    readonly property var modes: PodsModel.availableModes(Model, status)
    readonly property bool showSwitches: status.connected
        && (status.supportsConversationalAwareness
            || status.supportsOneBudANC
            || status.supportsHeartRate
            || status.supportsHeadTracking)
    readonly property bool showEar: Model.showsEarDetection(status)
    readonly property var earOptions: Model.earChoices(status.isHeadset)
    // The system tray already draws an applet header with the icon; avoid doubling it there.
    readonly property bool inTray: (Plasmoid.containmentDisplayHints & PlasmaCore.Types.ContainmentDrawsPlasmoidHeading) !== 0
    // Debounces key and wheel steps and waits briefly after release so one level goes out.
    readonly property int sliderDelayMs: 180

    Layout.minimumWidth: Kirigami.Units.gridUnit * 19
    Layout.preferredWidth: Kirigami.Units.gridUnit * 20
    Layout.minimumHeight: column.implicitHeight + 2 * Kirigami.Units.largeSpacing
    Layout.preferredHeight: Layout.minimumHeight
    Layout.maximumHeight: Layout.minimumHeight

    ColumnLayout {
        id: column
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.margins: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.largeSpacing

        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.largeSpacing

            Kirigami.Icon {
                visible: !full.inTray
                Layout.preferredWidth: Kirigami.Units.iconSizes.large
                Layout.preferredHeight: Kirigami.Units.iconSizes.large
                source: PodsModel.iconName(Model, full.status)
                fallback: "audio-headphones-symbolic"
                opacity: full.applet.daemonUp && full.status.connected ? 1 : 0.5
            }

            ColumnLayout {
                Layout.fillWidth: true
                spacing: 0

                Kirigami.Heading {
                    Layout.fillWidth: true
                    level: 3
                    type: Kirigami.Heading.Type.Primary
                    text: full.applet.daemonUp ? PodsModel.displayName(Model, full.status) : Model.DEFAULT_NAME
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                }

                PlasmaComponents3.Label {
                    Layout.fillWidth: true
                    text: full.applet.subtitle
                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                    opacity: 0.7
                }
            }
        }

        Kirigami.InlineMessage {
            id: errorBanner
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            text: PodsModel.inlineMessageText(full.applet.errorText)
            visible: full.applet.errorText !== ""
            showCloseButton: true
            onVisibleChanged: {
                if (visible) return
                full.applet.errorText = ""
                // The close button set visible imperatively, so the next refusal needs the binding back.
                visible = Qt.binding(() => full.applet.errorText !== "")
            }
        }

        PlasmaComponents3.Label {
            Layout.fillWidth: true
            visible: !full.applet.daemonUp
            text: Model.DAEMON_DOWN_GUIDANCE
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
        }

        Kirigami.Heading {
            Layout.fillWidth: true
            visible: full.batteryRows.length > 0
            level: 4
            type: Kirigami.Heading.Type.Primary
            text: Model.LABEL_BATTERY
            textFormat: Text.PlainText
        }

        Repeater {
            model: full.batteryRows
            delegate: BatteryRow {
                required property var modelData
                Layout.fillWidth: true
                entry: modelData
            }
        }

        Kirigami.Separator {
            Layout.fillWidth: true
            visible: full.batteryRows.length > 0 && (full.modes.length > 0 || full.showSwitches || full.showEar)
        }

        Kirigami.Heading {
            Layout.fillWidth: true
            visible: full.modes.length > 0
            level: 4
            type: Kirigami.Heading.Type.Primary
            text: Model.LABEL_LISTENING_MODE
            textFormat: Text.PlainText
        }

        Repeater {
            model: full.modes
            delegate: ColumnLayout {
                id: modeRow
                required property int modelData
                readonly property bool adaptiveOpen: modelData === Model.NOISE_ADAPTIVE
                    && full.status.noiseMode === Model.NOISE_ADAPTIVE
                Layout.fillWidth: true
                spacing: 0

                PlasmaComponents3.RadioButton {
                    id: modeButton
                    Layout.fillWidth: true
                    text: Model.noiseModeName(modeRow.modelData)
                    autoExclusive: false
                    checked: full.status.noiseMode === modeRow.modelData
                    onToggled: {
                        full.applet.setMode(modeRow.modelData)
                        checked = Qt.binding(() => full.status.noiseMode === modeRow.modelData)
                    }
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    Layout.leftMargin: modeButton.indicator ? modeButton.indicator.width + modeButton.spacing : 0
                    visible: modeRow.adaptiveOpen
                    spacing: Kirigami.Units.smallSpacing

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Kirigami.Units.largeSpacing

                        PlasmaComponents3.Label {
                            Layout.fillWidth: true
                            text: Model.LABEL_ADAPTIVE_NOISE
                            textFormat: Text.PlainText
                            opacity: 0.7
                        }

                        PlasmaComponents3.Label {
                            Layout.preferredWidth: sliderMetrics.advanceWidth
                            horizontalAlignment: Text.AlignRight
                            text: PodsModel.snapAdaptive(adaptiveSlider.value) + "%"
                            textFormat: Text.PlainText
                            font.features: { "tnum": 1 }

                            TextMetrics {
                                id: sliderMetrics
                                font.features: { "tnum": 1 }
                                text: "100%"
                            }
                        }
                    }

                    PlasmaComponents3.Slider {
                        id: adaptiveSlider
                        Layout.fillWidth: true
                        from: 0
                        to: PodsModel.ADAPTIVE_MAX
                        // No stepSize: Breeze would draw twenty tick marks; the model snaps instead.
                        Accessible.name: Model.LABEL_ADAPTIVE_NOISE
                        // Set on press or step until the timer sends; avoids release handler order and restart() running dips.
                        property bool unsent: false
                        onMoved: if (!pressed) {
                            unsent = true
                            sliderTimer.restart()
                        }
                        onPressedChanged: {
                            unsent = true
                            if (pressed) sliderTimer.stop()
                            else sliderTimer.restart()
                        }
                        // A key held while focus leaves sends its release elsewhere, so pressed would stay true; release so unsent cannot stick.
                        onActiveFocusChanged: if (!activeFocus && pressed) pressed = false

                        // RestoreNone keeps the user's level while unsent pauses the binding.
                        Binding on value {
                            value: full.status.adaptiveNoiseLevel
                            when: !adaptiveSlider.unsent
                            restoreMode: Binding.RestoreNone
                        }

                        Timer {
                            id: sliderTimer
                            interval: full.sliderDelayMs
                            onTriggered: {
                                full.applet.setAdaptive(adaptiveSlider.value)
                                // Cleared after the send, so the binding takes the level the send put in status.
                                adaptiveSlider.unsent = false
                            }
                        }

                        // Steps 5% per wheel notch without setting stepSize, which would draw twenty ticks.
                        MouseArea {
                            anchors.fill: parent
                            acceptedButtons: Qt.NoButton
                            property int wheelDelta: 0
                            onWheel: (wheel) => {
                                if (adaptiveSlider.pressed) return
                                const move = PodsModel.wheelSteps(wheelDelta, wheel.angleDelta.x, wheel.angleDelta.y, wheel.inverted)
                                wheelDelta = move.remainder
                                if (move.steps === 0) return
                                const next = PodsModel.stepAdaptive(adaptiveSlider.value, move.steps)
                                if (next === adaptiveSlider.value) return
                                adaptiveSlider.value = next
                                adaptiveSlider.moved()
                            }
                        }
                    }
                }
            }
        }

        Kirigami.Separator {
            Layout.fillWidth: true
            visible: full.modes.length > 0 && full.showSwitches
        }

        ToggleRow {
            Layout.fillWidth: true
            visible: full.status.connected && full.status.supportsConversationalAwareness
            title: Model.LABEL_CONVERSATION_AWARENESS
            caption: Model.CAPTION_CONVERSATION_AWARENESS
            active: full.status.conversationalAwareness
            onToggled: (enabled) => full.applet.setConversationAwareness(enabled)
        }

        ToggleRow {
            Layout.fillWidth: true
            visible: full.status.connected && full.status.supportsOneBudANC
            title: Model.LABEL_ONE_BUD_ANC
            caption: Model.CAPTION_ONE_BUD_ANC
            active: full.status.oneBudANC
            onToggled: (enabled) => full.applet.setOneBudAnc(enabled)
        }

        ToggleRow {
            Layout.fillWidth: true
            visible: full.status.connected && full.status.supportsHeartRate
            title: Model.LABEL_HEART_RATE
            caption: Model.heartRateCaption(full.status.heartRateState, full.status.heartRateBpm)
            active: full.status.heartRateEnabled
            onToggled: (enabled) => full.applet.setHeartRate(enabled)
        }

        ToggleRow {
            Layout.fillWidth: true
            visible: full.status.connected && full.status.supportsHeadTracking
            title: Model.LABEL_HEAD_TRACKING
            caption: Model.headTrackingCaption(
                full.status.headTrackingState,
                full.status.headTrackingPitch,
                full.status.headTrackingYaw,
                full.status.headTrackingRoll
            )
            active: full.status.headTrackingEnabled
            onToggled: (enabled) => full.applet.setHeadTracking(enabled)
        }

        Kirigami.Separator {
            Layout.fillWidth: true
            visible: full.showEar && (full.modes.length > 0 || full.showSwitches)
        }

        RowLayout {
            Layout.fillWidth: true
            visible: full.showEar
            spacing: Kirigami.Units.largeSpacing

            PlasmaComponents3.Label {
                Layout.fillWidth: true
                text: Model.LABEL_EAR_DETECTION
                textFormat: Text.PlainText
                elide: Text.ElideRight
            }

            PlasmaComponents3.ComboBox {
                id: earBox
                model: full.earOptions
                textRole: "label"
                currentIndex: Model.earChoiceIndex(full.status.earDetectionBehavior, full.status.isHeadset)
                Accessible.name: Model.LABEL_EAR_DETECTION
                onActivated: (index) => {
                    full.applet.setEarDetection(full.earOptions[index].sets)
                    currentIndex = Qt.binding(() => Model.earChoiceIndex(full.status.earDetectionBehavior, full.status.isHeadset))
                }
            }
        }
    }
}
