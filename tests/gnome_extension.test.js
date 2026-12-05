import PodsExtension from '../packaging/gnome-extension/pods@superwhisper.com/extension.js';
import {harness, reset} from './gnome_stubs.js';

const iconsDir = new URL('../packaging/icons/', import.meta.url);

function assert(condition, message) {
    if (!condition)
        throw new Error(message);
}

function assertEq(actual, expected, label) {
    if (JSON.stringify(actual) !== JSON.stringify(expected))
        throw new Error(`${label}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
}

function makeStatus(overrides = {}) {
    return {
        schema_version: 1,
        connected: true,
        device_name: 'Test AirPods Pro',
        model_name: 'AirPods Pro 2',
        model_int: 12,
        is_pro_series: true,
        is_headset: false,
        supports_noise_control: true,
        supports_noise_off: true,
        supports_adaptive: true,
        supports_conversational_awareness: true,
        supports_one_bud_anc: true,
        noise_mode: 1,
        adaptive_noise_level: 50,
        conversational_awareness: false,
        ear_detection_behavior: 0,
        one_bud_anc_mode: false,
        lid_state: 2,
        left: {available: true, level: 60, charging: false, in_ear: true},
        right: {available: true, level: 18, charging: false, in_ear: false},
        case: {available: true, level: 90, charging: true},
        headset: {available: false, level: 0, charging: false},
        ...overrides,
    };
}

function enableExtension() {
    reset();
    const ext = new PodsExtension({
        uuid: 'pods@superwhisper.com',
        dir: harness.makeDir(iconsDir),
    });
    ext.enable();
    return ext;
}

Deno.test('Pro 2 Omarchy layout: modes, Adaptive slider gating, switches, ear detection submenu, refusal banner, teardown', () => {
    const ext = enableExtension();
    assertEq(harness.state.watches.size, 1, 'bus watch count');
    assert(!ext._indicator.visible, 'indicator starts hidden');

    harness.appear(':1.90');
    assertEq(harness.state.subscriptions.size, 1, 'PropertiesChanged subscription');
    assertEq(harness.state.calls.length, 1, 'initial Get call');
    assertEq(harness.state.calls[0].method, 'Get', 'initial D-Bus method');
    assertEq(harness.state.calls[0].args, ['com.superwhisper.Pods1', 'StatusJson'], 'Get args');

    // Deliver Pro 2 in ANC (noise_mode = 1).
    harness.resolveGet(harness.state.calls[0], makeStatus({noise_mode: 1, adaptive_noise_level: 50}));
    assert(ext._indicator.visible, 'indicator visible when connected');
    assertEq(ext._panelIcon.gicon.file.name, 'pods-pro-symbolic.svg', 'pro icon');
    assertEq(ext._percentage.text, '18%', 'lowest bud percentage');
    assertEq(ext._device.text, 'AirPods Pro 2', 'model name preferred in header');
    assertEq(ext._connection.text, 'Noise Cancellation', 'subtitle names the active listening mode');
    assert(ext._percentage.has_style_class_name('pods-low'), 'top-bar percentage turns low at 18%');
    assertEq(ext._percentage.opacity, 255, 'connected top-bar percentage at full opacity');
    assert(ext._modeHeader.visible, 'mode header visible');
    assertEq(ext._modes.map(m => [m.text.text, m.row.visible, m.check.visible]), [
        ['Off', true, false],
        ['Transparency', true, false],
        ['Adaptive', true, false],
        ['Noise Cancellation', true, true],
    ], 'Omarchy mode order and active checkmark in ANC');
    assert(!ext._adaptiveRow.visible, 'Adaptive slider must stay hidden while ANC is active');

    // Battery rows show In ear, low-battery class (<=20% uncharged), and Charging metadata.
    const leftRow = ext._batteries.find(b => b.key === 'left');
    const rightRow = ext._batteries.find(b => b.key === 'right');
    const caseRow = ext._batteries.find(b => b.key === 'case');
    assertEq(leftRow.meta.text, 'In ear', 'left meta');
    assert(!leftRow.fill.has_style_class_name('pods-meter-low'), 'left not low');
    assertEq(leftRow.fill.style, 'background-color: rgba(255, 255, 255, 0.88);', 'dark theme foreground fill');
    assert(rightRow.fill.has_style_class_name('pods-meter-low'), 'right <=20% gets low class');
    assertEq(rightRow.fill.style, null, 'low battery uses CSS red class instead of inline foreground');
    assert(rightRow.percent.has_style_class_name('pods-low'), 'popup percentage turns low with the meter');
    assert(!leftRow.percent.has_style_class_name('pods-low'), 'healthy popup percentage stays neutral');
    assert(!caseRow.percent.has_style_class_name('pods-low'), 'charging case stays neutral');
    assertEq(caseRow.meta.text, 'Charging', 'case charging meta');

    // Theme switch to light foreground updates battery fill and low-battery contrast dynamically.
    ext._device._fg = {red: 46, green: 52, blue: 54};
    ext._device.emit('style-changed');
    assertEq(leftRow.fill.style, 'background-color: rgba(46, 52, 54, 0.88);', 'light theme foreground fill');
    assertEq(rightRow.percent.style, 'color: #c01c28;', 'light theme low battery text hits AA contrast');
    assertEq(leftRow.percent.style, null, 'healthy light theme percent keeps default foreground');
    ext._device._fg = {red: 255, green: 255, blue: 255};
    ext._device.emit('style-changed');
    assertEq(rightRow.percent.style, null, 'dark theme low battery uses stylesheet #ff7b63');

    // Mode rows are toggle buttons with a name and the checked state only on the active mode.
    assertEq(ext._modes.map(m => [m.button.accessible_name, m.button.toggle_mode, m.button.checked]), [
        ['Off', true, false],
        ['Transparency', true, false],
        ['Adaptive', true, false],
        ['Noise Cancellation', true, true],
    ], 'mode accessibility');
    assertEq(ext._switches.map(sw => [sw.button.accessible_name, sw.button.toggle_mode, sw.button.checked]), [
        ['Conversation Awareness', true, false],
        ['One-Bud ANC', true, false],
        ['Heart rate', true, false],
        ['Head tracking', true, false],
    ], 'switch accessibility');
    assert(!ext._modes[3].text.has_style_class_name('pods-mode-selected'), 'no selection fill class');

    // Clicking the active radio again leaves it checked.
    ext._modes[3].button.click();
    assert(ext._modes[3].button.checked, 'active radio stays checked after a repeat click');
    assertEq(harness.state.calls.at(-1).args, ['anc'], 'repeat click resends anc');

    // The Adaptive slider row sits directly under the Adaptive mode row.
    const items = ext._indicator.menu.items;
    assertEq(items.indexOf(ext._adaptiveRow), items.indexOf(ext._modes[2].row) + 1, 'slider under Adaptive');
    assertEq(items.indexOf(ext._modes[3].row), items.indexOf(ext._adaptiveRow) + 1, 'ANC after the slider');

    // Clicking Adaptive sends SetNoiseMode("adaptive").
    ext._modes[2].button.click();
    const modeCall = harness.state.calls.at(-1);
    assertEq(modeCall.iface, 'com.superwhisper.Pods1', 'SetNoiseMode iface');
    assertEq(modeCall.method, 'SetNoiseMode', 'SetNoiseMode method');
    assertEq(modeCall.signature, '(s)', 'SetNoiseMode sig');
    assertEq(modeCall.args, ['adaptive'], 'SetNoiseMode arg');
    harness.resolveVoid(modeCall);

    // Daemon emits PropertiesChanged with noise_mode = 3 (Adaptive).
    harness.emitStatus(makeStatus({noise_mode: 3, adaptive_noise_level: 50}));
    assert(ext._adaptiveRow.visible, 'Adaptive slider visible in Adaptive mode');
    assertEq(ext._connection.text, 'Adaptive', 'subtitle follows the mode');
    assertEq(ext._modes.map(m => m.button.checked), [false, false, true, false], 'checked follows the mode');
    assertEq(ext._adaptivePercent.text, '50%', 'initial Adaptive percent');
    assertEq(ext._slider.value, 0.5, 'initial slider value');

    // Drag slider to 75%: no timer during drag, sends SetAdaptiveLevel(75) on drag-end.
    const callsBeforeDrag = harness.state.calls.length;
    ext._slider.emit('drag-begin');
    ext._slider.value = 0.75;
    assertEq(ext._adaptivePercent.text, '75%', 'live percent during drag');
    assertEq(harness.state.timers.size, 0, 'no debounce timer while dragging');
    assertEq(harness.state.calls.length, callsBeforeDrag, 'no D-Bus call mid-drag');
    ext._slider.emit('drag-end');
    const dragCall = harness.state.calls.at(-1);
    assertEq(dragCall.method, 'SetAdaptiveLevel', 'drag-end method');
    assertEq(dragCall.signature, '(y)', 'drag-end sig');
    assertEq(dragCall.args, [75], 'drag-end level');

    // Non-drag slider change schedules a 180 ms debounce timer; leaving Adaptive cancels it.
    ext._slider.value = 0.25;
    assertEq(harness.state.timers.size, 1, 'debounce timer scheduled');
    const callsBeforeLeave = harness.state.calls.length;
    harness.emitStatus(makeStatus({noise_mode: 1, adaptive_noise_level: 75}));
    assert(!ext._adaptiveRow.visible, 'Adaptive slider hidden again after leaving Adaptive');
    assertEq(harness.state.timers.size, 0, 'pending slider timer cancelled on mode change');
    harness.runTimers();
    assertEq(harness.state.calls.length, callsBeforeLeave, 'no refused SetAdaptiveLevel sent after leaving Adaptive');

    // Re-enter Adaptive and let non-drag debounce fire.
    harness.emitStatus(makeStatus({noise_mode: 3, adaptive_noise_level: 75}));
    ext._slider.value = 0.30;
    assertEq(harness.state.timers.size, 1, 'debounce timer armed');
    harness.runTimers();
    const debounceCall = harness.state.calls.at(-1);
    assertEq(debounceCall.method, 'SetAdaptiveLevel', 'debounced method');
    assertEq(debounceCall.args, [30], 'debounced level');

    // Arrow keys and wheel scroll step cleanly by 5% rather than snapping back to the current value.
    ext._slider.value = 0.75;
    harness.runTimers();
    ext._slider.emit('key-press-event', {get_key_symbol: () => 0xff53});
    assertEq(ext._adaptivePercent.text, '80%', 'Right arrow steps 75% to 80%');
    harness.runTimers();
    assertEq(harness.state.calls.at(-1).args, [80], 'Right arrow sends 80');
    ext._slider.emit('scroll-event', {get_scroll_direction: () => 1});
    assertEq(ext._adaptivePercent.text, '75%', 'Scroll down steps 80% back to 75%');
    harness.runTimers();
    assertEq(harness.state.calls.at(-1).args, [75], 'Scroll down sends 75');

    // Off-grid values snap to 5 percent in the label and on the wire.
    ext._slider.value = 0.37;
    assertEq(ext._adaptivePercent.text, '35%', 'label snaps down to 35');
    harness.runTimers();
    assertEq(harness.state.calls.at(-1).args, [35], '37 sends 35');
    ext._slider.value = 0.38;
    assertEq(ext._adaptivePercent.text, '40%', 'label snaps up to 40');
    harness.runTimers();
    assertEq(harness.state.calls.at(-1).args, [40], '38 sends 40');
    ext._slider.emit('drag-begin');
    ext._slider.value = 1.02;
    ext._slider.emit('drag-end');
    assertEq(harness.state.calls.at(-1).args, [100], 'snap clamps at 100');

    // Feature toggles and 3-state ear detection cycle.
    const [caSwitch, oneBudSwitch] = ext._switches;
    caSwitch.button.click();
    assertEq(harness.state.calls.at(-1).method, 'SetConversationalAwareness', 'CA method');
    assertEq(harness.state.calls.at(-1).args, [true], 'CA arg');
    assert(caSwitch.button.checked && caSwitch.toggle.state, 'CA checked and switch on optimistically');

    // Ear detection is an inline submenu of three checkable choices, the active one in the row.
    assertEq(ext._earItem.label.text, 'Ear detection', 'ear submenu title');
    assertEq(ext._earItem.children.at(-2), ext._earValue, 'value sits just before the triangle');
    assertEq(ext._earItem.menu.items, ext._earChoices, 'three choices live in the submenu');
    assertEq(ext._earChoices.map(item => item.label.text),
        ['Pause when one is out', 'Pause when both are out', 'Never pause'], 'ear choice labels');
    assertEq(ext._earValue.text, 'Pause when one is out', 'ear 0 label');
    assertEq(ext._earChoices.map(item => item.ornament), [2, 0, 0], 'check on ear 0');
    for (const [index, word, behavior, label] of [
        [1, 'both', 1, 'Pause when both are out'],
        [2, 'off', 2, 'Never pause'],
        [0, 'one', 0, 'Pause when one is out'],
    ]) {
        ext._earChoices[index].emit('activate');
        assertEq(harness.state.calls.at(-1).method, 'SetEarDetection', 'Ear method');
        assertEq(harness.state.calls.at(-1).args, [word], `ear choice ${index} sends ${word}`);
        harness.emitStatus(makeStatus({ear_detection_behavior: behavior}));
        assertEq(ext._earValue.text, label, `ear ${behavior} label`);
        assertEq(ext._earChoices.map(item => item.ornament === 2), [0, 1, 2].map(i => i === behavior),
            `check follows ear ${behavior}`);
    }

    oneBudSwitch.button.click();
    assertEq(harness.state.calls.at(-1).method, 'SetOneBudAnc', 'One-Bud method');
    assertEq(harness.state.calls.at(-1).args, [true], 'One-Bud arg');

    // Failed setter re-renders authoritative daemon state and shows a one-sentence banner.
    assert(!ext._errorRow.visible, 'no banner before a refusal');
    const timersBeforeRefusal = harness.state.timers.size;
    const prevError = console.error;
    console.error = () => {};
    try {
        harness.rejectCall(harness.state.calls.at(-1),
            'GDBus.Error:com.superwhisper.Pods1.Error.NotSupported: These AirPods do not support that.\nValues: on, off');
    } finally {
        console.error = prevError;
    }
    assertEq(oneBudSwitch.toggle.state, false, 'failed setter reverts switch to last daemon status');
    assertEq(oneBudSwitch.button.checked, false, 'failed setter reverts accessible state');
    assert(ext._errorRow.visible, 'banner shown on refusal');
    assertEq(ext._errorLabel.text, 'These AirPods do not support that.', 'banner is the stripped first sentence');
    assertEq(ext._errorLabel.clutter_text.line_wrap, true, 'banner wraps');
    assertEq(harness.state.timers.size, timersBeforeRefusal + 1, 'banner arms one clear timer');
    const errorTimer = [...harness.state.timers.values()].at(-1);
    assertEq(errorTimer.delayMs, 5000, 'banner clears after 5 s');
    ext._switches[0].button.click();
    console.error = () => {};
    try {
        harness.rejectCall(harness.state.calls.at(-1), 'x'.repeat(200));
    } finally {
        console.error = prevError;
    }
    assertEq(harness.state.timers.size, timersBeforeRefusal + 1, 'second refusal replaces the timer');
    assertEq(ext._errorLabel.text, `${'x'.repeat(137)}…`, 'long refusal elided');

    // Full teardown with the banner timer pending leaves zero watches, subscriptions, timers, signals, or actor refs.
    const indicator = ext._indicator;
    ext.disable();
    assert(indicator.destroyed, 'indicator destroyed');
    assertEq(harness.state.watches.size, 0, 'watches cleared on disable');
    assertEq(harness.state.subscriptions.size, 0, 'subscriptions cleared on disable');
    assertEq(harness.state.timers.size, 0, 'timers cleared on disable');
    assertEq(harness.connectedSignalCount(), 0, 'all actor signals disconnected on disable');
    for (const [key, value] of Object.entries(ext)) {
        if (key.startsWith('_'))
            assert(value === null || value === 0 || value === false, `leaked field ${key} after disable`);
    }
});

Deno.test('Plain AirPods hide noise modes (including Off), Max uses Headphones row, away/empty/invalid states', () => {
    const ext = enableExtension();
    harness.appear(':1.91');

    // PropertiesChanged arriving before Get wins over a stale Get reply.
    harness.emitStatus(makeStatus({
        device_name: 'AirPods',
        model_name: '',
        model_int: 2,
        is_pro_series: false,
        is_headset: false,
        supports_noise_control: false,
        supports_noise_off: true,
        supports_adaptive: false,
        supports_conversational_awareness: false,
        supports_one_bud_anc: false,
        noise_mode: 0,
        left: {available: true, level: 95, charging: false, in_ear: false},
        right: {available: false, level: 0, charging: false, in_ear: false},
        case: {available: false, level: 0, charging: false},
    }));
    harness.resolveGet(harness.state.calls[0], makeStatus({device_name: 'Stale', model_name: 'Stale'}));

    assertEq(ext._device.text, 'AirPods', 'stale Get ignored after PropertiesChanged');
    assertEq(ext._panelIcon.gicon.file.name, 'pods-buds-symbolic.svg', 'buds icon');
    assert(!ext._modeHeader.visible, 'plain buds hide mode header');
    assert(ext._modes.every(m => !m.row.visible), 'plain buds hide all mode rows including Off');
    assert(!ext._adaptiveRow.visible, 'plain buds hide Adaptive row');
    assert(ext._switches.every(s => !s.row.visible), 'plain buds hide Pro switches');
    assert(ext._earItem.visible, 'plain buds keep Ear detection row');
    assertEq(ext._connection.text, 'Connected', 'no listening modes reads Connected');

    // AirPods Max uses headset icon and Headphones battery row with flush-left meter.
    harness.emitStatus(makeStatus({
        device_name: 'AirPods Max',
        model_name: 'AirPods Max',
        is_pro_series: false,
        is_headset: true,
        supports_adaptive: false,
        supports_conversational_awareness: false,
        supports_one_bud_anc: false,
        left: {available: false, level: 0, charging: false, in_ear: false},
        right: {available: false, level: 0, charging: false, in_ear: false},
        case: {available: false, level: 0, charging: false},
        headset: {available: true, level: 42, charging: false},
    }));
    assertEq(ext._panelIcon.gicon.file.name, 'pods-max-symbolic.svg', 'max icon');
    assertEq(ext._percentage.text, '42%', 'headset percentage');
    const headsetRow = ext._batteries.find(b => b.key === 'headset');
    assert(headsetRow.line.visible, 'headset row visible');
    assertEq(headsetRow.track.x_align, 'start', 'meter track anchored flush-left');
    assertEq(headsetRow.meta.visible, false, 'headset hides empty meta slot when not charging');
    assertEq(headsetRow.track.width, 172, 'uncharged headset meter uses wide track');
    assertEq(headsetRow.fill.width, 72, 'headset meter rounded pixel width (42% of 172)');

    // Charging AirPods Max reveals Charging meta, shrinks track to fit rail, and suppresses low-battery red.
    harness.emitStatus(makeStatus({
        device_name: 'AirPods Max',
        model_name: 'AirPods Max',
        is_pro_series: false,
        is_headset: true,
        supports_adaptive: false,
        supports_conversational_awareness: false,
        supports_one_bud_anc: false,
        left: {available: false, level: 0, charging: false, in_ear: false},
        right: {available: false, level: 0, charging: false, in_ear: false},
        case: {available: false, level: 0, charging: false},
        headset: {available: true, level: 15, charging: true},
    }));
    assert(headsetRow.meta.visible, 'charging headset shows meta label');
    assertEq(headsetRow.meta.text, 'Charging', 'charging headset meta text');
    assertEq(headsetRow.track.width, 104, 'charging headset meter fits rail alongside Charging label');
    assertEq(headsetRow.fill.width, 16, 'charging headset fill width (15% of 104)');
    assert(!headsetRow.fill.has_style_class_name('pods-meter-low'), 'charging headset suppresses low-battery class');

    // Disconnected with case battery stays visible as Not connected with lid state and controls hidden.
    harness.emitStatus(makeStatus({
        connected: false,
        lid_state: 1,
        left: {available: false, level: 0, charging: false, in_ear: false},
        right: {available: false, level: 0, charging: false, in_ear: false},
        case: {available: true, level: 64, charging: false},
        headset: {available: false, level: 0, charging: false},
    }));
    assert(ext._indicator.visible, 'away with case battery remains visible');
    assertEq(ext._connection.text, 'Not connected', 'away subtitle');
    assertEq(ext._headerIcon.opacity, 120, 'dimmed icon when away');
    assertEq(ext._panelIcon.opacity, 150, 'dimmed panel icon when away');
    assertEq(ext._batteries.find(b => b.key === 'case').meta.text, 'Closed', 'lid closed meta');
    assert(!ext._modeHeader.visible && !ext._adaptiveRow.visible && !ext._earItem.visible, 'controls hidden when away');

    // Away with bud adverts dims the top-bar percentage together with the icon.
    harness.emitStatus(makeStatus({connected: false, left: {available: true, level: 97, charging: false, in_ear: false}}));
    assertEq(ext._percentage.text, '18%', 'away percentage still shown');
    assertEq(ext._percentage.opacity, 150, 'away percentage dimmed with the icon');

    // Disconnected with no available batteries hides indicator.
    harness.emitStatus(makeStatus({
        connected: false,
        left: {available: false, level: 0, charging: false, in_ear: false},
        right: {available: false, level: 0, charging: false, in_ear: false},
        case: {available: false, level: 0, charging: false},
        headset: {available: false, level: 0, charging: false},
    }));
    assert(!ext._indicator.visible, 'empty away state hides indicator');

    // Invalid schema hides indicator without throwing.
    const prevError = console.error;
    console.error = () => {};
    try {
        harness.emitStatus('{"schema_version":99}');
    } finally {
        console.error = prevError;
    }
    assert(!ext._indicator.visible, 'unsupported schema hides indicator');

    // Owner vanish shows the daemon-down state and unsubscribes.
    harness.emitStatus(makeStatus());
    assert(ext._indicator.visible, 'visible before vanish');
    harness.vanish();
    assert(ext._indicator.visible, 'daemon down stays visible');
    assertEq(ext._connection.text, 'Pods is not running', 'daemon down subtitle');
    assertEq(harness.state.subscriptions.size, 0, 'signal unsubscribed on vanish');

    ext.disable();
});

Deno.test('Daemon down shows a dimmed mark and guidance, then gives way to live status', () => {
    const ext = enableExtension();
    assert(!ext._indicator.visible, 'hidden until the bus watch reports');
    harness.vanish();
    assert(ext._indicator.visible, 'daemon down is shown, not hidden');
    assertEq(ext._panelIcon.gicon.file.name, 'pods-buds-symbolic.svg', 'default mark');
    assertEq(ext._panelIcon.opacity, 150, 'dimmed mark');
    assert(!ext._percentage.visible, 'no percentage while the daemon is down');
    assertEq(ext._device.text, 'AirPods', 'default title');
    assertEq(ext._connection.text, 'Pods is not running', 'daemon down subtitle');
    assert(ext._downRow.visible, 'guidance row visible');
    assertEq(ext._downRow.children[0].text, 'Run systemctl --user start podsd to see your AirPods.',
        'guidance copy');
    assert(!ext._batterySection.visible && !ext._modeHeader.visible && !ext._earItem.visible,
        'every control hidden while down');
    assert(ext._modes.every(m => !m.row.visible) && ext._switches.every(sw => !sw.row.visible), 'rows hidden');
    assert(!ext._batterySep.visible && !ext._switchSep.visible && !ext._earSep.visible, 'separators hidden');

    // Clicking a hidden control while down sends nothing.
    ext._modes[0].button.click();
    assertEq(harness.state.calls.length, 0, 'no call without an owner');

    harness.appear(':1.92');
    assert(!ext._indicator.visible, 'hidden while waiting for the first status');
    harness.resolveGet(harness.state.calls[0], makeStatus());
    assert(ext._indicator.visible && !ext._downRow.visible, 'live status replaces the guidance');
    assertEq(ext._panelIcon.opacity, 255, 'mark at full opacity when connected');
    assert(ext._percentage.visible, 'percentage back');

    // Daemon up with nothing to show still self-hides.
    harness.emitStatus(makeStatus({
        connected: false,
        left: {available: false, level: 0, charging: false, in_ear: false},
        right: {available: false, level: 0, charging: false, in_ear: false},
        case: {available: false, level: 0, charging: false},
    }));
    assert(!ext._indicator.visible, 'running daemon with no AirPods self-hides');

    // A refusal banner pending at vanish is cleared with its timer.
    harness.emitStatus(makeStatus());
    ext._switches[1].button.click();
    const prevError = console.error;
    console.error = () => {};
    try {
        harness.rejectCall(harness.state.calls.at(-1), 'GDBus.Error:org.freedesktop.DBus.Error.NoReply: Timeout was reached');
    } finally {
        console.error = prevError;
    }
    assertEq(ext._errorLabel.text, 'Timeout was reached', 'remote prefix stripped');
    harness.vanish();
    assert(!ext._errorRow.visible, 'banner cleared when the daemon goes away');
    assertEq(harness.state.timers.size, 0, 'banner timer cleared on vanish');

    // The banner clears itself after its timer fires.
    harness.appear(':1.93');
    harness.resolveGet(harness.state.calls.at(-1), makeStatus());
    ext._switches[1].button.click();
    console.error = () => {};
    try {
        harness.rejectCall(harness.state.calls.at(-1), '');
    } finally {
        console.error = prevError;
    }
    assertEq(ext._errorLabel.text, 'Pods refused the change.', 'empty refusal gets a sentence');
    harness.runTimers();
    assert(!ext._errorRow.visible, 'banner auto-clears');

    // Headset low battery turns the top-bar label red; charging does not.
    harness.emitStatus(makeStatus({
        is_headset: true,
        is_pro_series: false,
        headset: {available: true, level: 12, charging: false},
    }));
    assert(ext._percentage.has_style_class_name('pods-low'), 'low headset top-bar red');
    harness.emitStatus(makeStatus({
        is_headset: true,
        is_pro_series: false,
        headset: {available: true, level: 12, charging: true},
    }));
    assert(!ext._percentage.has_style_class_name('pods-low'), 'charging headset top-bar neutral');

    const indicator = ext._indicator;
    ext.disable();
    assert(indicator.destroyed, 'indicator destroyed');
    assertEq(harness.state.timers.size, 0, 'timers cleared on disable');
    assertEq(harness.connectedSignalCount(), 0, 'all actor signals disconnected on disable');
    for (const [key, value] of Object.entries(ext)) {
        if (key.startsWith('_'))
            assert(value === null || value === 0 || value === false, `leaked field ${key} after disable`);
    }
});

function quietly(fn) {
    const prevError = console.error;
    console.error = () => {};
    try {
        fn();
    } finally {
        console.error = prevError;
    }
}

Deno.test('Top bar mark is centered with even padding, wide buds get the larger square, guidance wraps', () => {
    const ext = enableExtension();
    assertEq(ext._panelIcon.y_align, 'center', 'icon vertically centered');
    assertEq(ext._percentage.y_align, 'center', 'percentage vertically centered');
    harness.vanish();
    assert(ext._panelIcon.has_style_class_name('pods-panel-wide'), 'daemon-down buds use the wide square');
    assert(!ext._percentage.visible, 'icon stands alone while down');
    const guidance = ext._downRow.children[0];
    assertEq(guidance.clutter_text.line_wrap, true, 'guidance wraps');
    assertEq(guidance.clutter_text.line_wrap_mode, 2, 'guidance wraps at words, then characters');
    assertEq(guidance.clutter_text.ellipsize, 0, 'guidance never ellipsizes');

    harness.appear(':1.94');
    harness.resolveGet(harness.state.calls[0], makeStatus());
    assert(ext._panelIcon.has_style_class_name('pods-panel-wide'), 'Pro uses the wide square');
    for (const {meta} of ext._batteries)
        assertEq(meta.x_expand, true, 'meta column takes the rest of the row so it ends on the right edge');
    harness.emitStatus(makeStatus({is_headset: true, is_pro_series: false,
        headset: {available: true, level: 70, charging: false}}));
    assert(!ext._panelIcon.has_style_class_name('pods-panel-wide'), 'the Max keeps the stock 16 px square');
    harness.emitStatus(makeStatus({is_pro_series: false}));
    assert(ext._panelIcon.has_style_class_name('pods-panel-wide'), 'plain buds use the wide square');
    ext.disable();
});

Deno.test('AirPods Max ear detection offers two choices; buds keep three', () => {
    const ext = enableExtension();
    harness.appear(':1.95');
    const max = overrides => makeStatus({
        model_name: 'AirPods Max',
        is_headset: true,
        is_pro_series: false,
        supports_adaptive: false,
        supports_one_bud_anc: false,
        headset: {available: true, level: 80, charging: false},
        ...overrides,
    });
    harness.resolveGet(harness.state.calls[0], max({ear_detection_behavior: 1}));
    const surfaces = [
        ['popup', ext._earChoices, ext._earValue],
        ['quick', ext._quick._earChoices, ext._quick._earValue],
    ];
    for (const [name, choices, value] of surfaces) {
        assertEq(choices.map(item => item.visible && item.label.text),
            ['Pause when removed', 'Never pause', false], `${name} headset labels`);
        assertEq(value.text, 'Pause when removed', `${name} both-out reads as pause when removed`);
        assertEq(choices.slice(0, 2).map(item => item.ornament), [2, 0], `${name} check on pause`);
    }
    for (const [name, choices] of surfaces) {
        choices[1].emit('activate');
        assertEq(harness.state.calls.at(-1).args, ['off'], `${name} Never pause sends off`);
        choices[0].emit('activate');
        assertEq(harness.state.calls.at(-1).args, ['one'], `${name} Pause when removed sends one`);
    }
    harness.emitStatus(max({ear_detection_behavior: 0}));
    assertEq(ext._earValue.text, 'Pause when removed', 'one-out reads as pause when removed');
    harness.emitStatus(max({ear_detection_behavior: 2}));
    assertEq(ext._earValue.text, 'Never pause', 'disabled reads never pause');
    assertEq(ext._earChoices.slice(0, 2).map(item => item.ornament), [0, 2], 'check on never pause');

    harness.emitStatus(makeStatus({ear_detection_behavior: 1}));
    for (const [name, choices, value] of surfaces) {
        assertEq(choices.map(item => [item.visible, item.label.text]), [
            [true, 'Pause when one is out'], [true, 'Pause when both are out'], [true, 'Never pause'],
        ], `${name} buds labels come back`);
        assertEq(value.text, 'Pause when both are out', `${name} buds value`);
    }
    ext._earChoices[1].emit('activate');
    assertEq(harness.state.calls.at(-1).args, ['both'], 'buds second choice sends both');
    ext.disable();
});

Deno.test('Quick Settings tile mirrors the status, toggles noise control and tears down cleanly', () => {
    const ext = enableExtension();
    const quick = ext._quick;
    const {toggle, indicator} = quick;
    assertEq(harness.state.quickIndicators, [indicator], 'one external indicator added');
    assertEq(indicator.quickSettingsItems, [toggle], 'the tile is the indicator item');
    assertEq(toggle.toggleMode, false, 'the extension owns checked');
    assert(!toggle.visible, 'hidden until the bus watch reports');

    harness.vanish();
    assert(toggle.visible, 'daemon down shows the tile');
    assertEq([toggle.title, toggle.subtitle, toggle.checked], ['AirPods', 'Pods is not running', false], 'down tile');
    assert(quick._downItem.visible, 'tile menu explains how to start the daemon');
    toggle.click();
    assert(toggle.menu.isOpen, 'press while down opens the menu');
    assertEq(harness.state.calls.length, 0, 'press while down sends nothing');

    harness.appear(':1.96');
    assert(!toggle.visible, 'hidden while waiting for the first status');
    harness.resolveGet(harness.state.calls[0], makeStatus());
    assertEq([toggle.title, toggle.subtitle, toggle.checked], ['AirPods', 'Noise Cancellation · 18%', true],
        'connected tile keeps short title');
    assertEq(toggle.gicon.file.name, 'pods-pro-symbolic.svg', 'tile mark follows the model');
    assertEq(toggle.menu.header.title, 'AirPods Pro 2', 'menu header title');
    assertEq(toggle.menu.header.subtitle, 'Noise Cancellation · 18%', 'menu header subtitle');
    assert(!quick._downItem.visible, 'guidance gone once connected');
    assertEq(quick._batterySection.ornament, 3, 'tile battery block hides empty ornament gutter');
    assertEq(quick._adaptiveItem.ornament, 3, 'tile adaptive slider hides empty ornament gutter');
    assert(quick._switches.every(sw => sw.item.ornament === 3), 'tile switches hide empty ornament gutter');
    assertEq(quick._earItem.ornament, 3, 'tile ear row hides empty ornament gutter');

    // Battery rows read like the popup's, with meters and right-aligned meta.
    const rows = quick._batteries.map(row => [row.key, row.line.visible, row.percent.text, row.meta.text]);
    assertEq(rows, [
        ['left', true, '60%', 'In ear'],
        ['right', true, '18%', ''],
        ['case', true, '90%', 'Charging'],
        ['headset', false, '', ''],
    ], 'tile battery rows');
    assert(quick._batteries[1].percent.has_style_class_name('pods-low'), 'low bud turns red in the tile');
    assert(quick._batteries[1].fill.has_style_class_name('pods-meter-low'), 'low bud meter turns red in the tile');

    // Listening modes in panel order with right checkmarks and the slider directly under Adaptive.
    assertEq(quick._modes.map(mode => [mode.item.label.text, mode.item.visible, mode.check.visible, mode.item.ornament]), [
        ['Off', true, false, 3], ['Transparency', true, false, 3], ['Adaptive', true, false, 3], ['Noise Cancellation', true, true, 3],
    ], 'tile modes');
    const items = toggle.menu.items;
    assertEq(items.indexOf(quick._adaptiveItem), items.indexOf(quick._modes[2].item) + 1, 'tile slider under Adaptive');
    assert(!quick._adaptiveItem.visible, 'slider hidden outside Adaptive');

    // A press turns noise control off, and the next press brings back the last mode.
    toggle.click();
    assertEq([harness.state.calls.at(-1).method, harness.state.calls.at(-1).args], ['SetNoiseMode', ['off']],
        'press in ANC sends off');
    assertEq(toggle.checked, false, 'tile unchecks at once');
    harness.emitStatus(makeStatus({noise_mode: 0}));
    assertEq([toggle.subtitle, toggle.checked], ['Off · 18%', false], 'off tile');
    toggle.click();
    assertEq(harness.state.calls.at(-1).args, ['anc'], 'press in Off restores ANC');
    harness.emitStatus(makeStatus({noise_mode: 3, adaptive_noise_level: 50}));
    assert(quick._adaptiveItem.visible, 'slider shows in Adaptive');
    assertEq(quick._adaptivePercent.text, '50%', 'tile slider percent');
    quick._adaptive.slider.value = 0.37;
    assertEq(quick._adaptivePercent.text, '35%', 'tile slider snaps to 5');
    harness.runTimers();
    assertEq([harness.state.calls.at(-1).method, harness.state.calls.at(-1).args], ['SetAdaptiveLevel', [35]],
        'tile slider sends the snapped level');
    harness.emitStatus(makeStatus({noise_mode: 0}));
    toggle.click();
    assertEq(harness.state.calls.at(-1).args, ['adaptive'], 'press in Off restores the last mode, Adaptive');

    // Choosing a mode and flipping a switch send the same calls as the popup.
    quick._modes[1].item.emit('activate');
    assertEq(harness.state.calls.at(-1).args, ['transparency'], 'tile mode item');
    assertEq(quick._switches.map(sw => [sw.item.label.text, sw.item.visible]),
        [['Conversation Awareness', true], ['One-Bud ANC', true], ['Heart rate', false], ['Head tracking', false]], 'tile switches');
    quick._switches[0].item.toggle();
    assertEq([harness.state.calls.at(-1).method, harness.state.calls.at(-1).args],
        ['SetConversationalAwareness', [true]], 'tile switch call');

    // A refusal shows in the tile too and clears with the popup's timer.
    const refusalReason = 'These AirPods do not support that.';
    const refusedSubtitle = 'Not changed';
    quietly(() => harness.rejectCall(harness.state.calls.at(-1),
        `GDBus.Error:com.superwhisper.Pods1.Error.NotSupported: ${refusalReason}`));
    assert(quick._errorItem.visible, 'tile shows the refusal');
    assertEq(quick._errorLabel.text, refusalReason, 'the menu shows the full reason');
    assertEq(quick._switches[0].item.state, false, 'tile switch reverts to the daemon state');
    assertEq(toggle.subtitle, refusedSubtitle, 'the closed tile shows the short refusal');
    assertEq(toggle.menu.header.subtitle, 'Off · 18%', 'menu header keeps the status');
    harness.emitStatus(makeStatus({noise_mode: 1}));
    assertEq(toggle.subtitle, refusedSubtitle, 'a status read keeps the short refusal while it lasts');
    assert(quick._errorItem.visible, 'a status read keeps the error row visible');
    assertEq(quick._errorLabel.text, refusalReason, 'the menu keeps the full reason');
    harness.runTimers();
    assert(!quick._errorItem.visible, 'tile refusal clears');
    assertEq(toggle.subtitle, 'Noise Cancellation · 18%', 'tile subtitle returns to the status read during the refusal');

    // Without Off, a press in a noise mode opens the menu rather than guessing.
    harness.emitStatus(makeStatus({model_name: 'AirPods Pro 3', supports_noise_off: false, noise_mode: 1}));
    const callsBefore = harness.state.calls.length;
    toggle.menu.close();
    toggle.click();
    assert(toggle.menu.isOpen, 'press without Off opens the menu');
    assertEq(harness.state.calls.length, callsBefore, 'press without Off sends nothing');

    // Plain buds have no listening modes, so a press opens the menu.
    harness.emitStatus(makeStatus({model_name: 'AirPods 4', is_pro_series: false, supports_noise_control: false,
        supports_adaptive: false, supports_conversational_awareness: false, supports_one_bud_anc: false}));
    assertEq([toggle.subtitle, toggle.checked], ['Connected · 18%', false], 'plain buds tile');
    assert(quick._modes.every(mode => !mode.item.visible), 'plain buds hide tile modes');

    // Away with a bud advert reads Not connected; nothing to show hides the tile.
    harness.emitStatus(makeStatus({connected: false,
        left: {available: true, level: 97, charging: false, in_ear: false},
        right: {available: false, level: 0, charging: false, in_ear: false}}));
    assertEq([toggle.visible, toggle.subtitle, toggle.checked], [true, 'Not connected · 97%', false], 'away tile');
    assert(!quick._earItem.visible && quick._modes.every(mode => !mode.item.visible), 'away hides controls');
    harness.emitStatus(makeStatus({connected: false,
        left: {available: false, level: 0, charging: false, in_ear: false},
        right: {available: false, level: 0, charging: false, in_ear: false},
        case: {available: false, level: 0, charging: false}}));
    assert(!toggle.visible, 'running daemon with nothing to show hides the tile');
    quietly(() => harness.emitStatus('{"schema_version":99}'));
    assert(!toggle.visible, 'unsupported schema hides the tile');

    harness.emitStatus(makeStatus({noise_mode: 3}));
    quick._adaptive.slider.value = 0.6;
    assertEq(harness.state.timers.size, 1, 'tile slider send pending at disable');
    ext.disable();
    assert(toggle.destroyed && indicator.destroyed, 'tile and indicator destroyed');
    assertEq(harness.state.timers.size, 0, 'tile timers cleared on disable');
    assertEq(harness.connectedSignalCount(), 0, 'tile signals disconnected on disable');
    for (const [key, value] of Object.entries(quick)) {
        if (key === 'indicator' || key === 'toggle' || key === '_signals' || key === '_adaptive')
            assertEq(value, null, `tile released ${key}`);
    }
});

Deno.test('Heart rate and Head tracking switches show live state in panel and Quick Settings', () => {
    const ext = enableExtension();
    harness.appear(':1.91');
    harness.resolveGet(harness.state.calls[0], makeStatus({
        model_name: 'AirPods Pro 3',
        supports_heart_rate: true,
        supports_head_tracking: true,
    }));

    const quick = ext._quick;
    const [, , hrRow, htRow] = ext._switches;
    const [, , hrQuick, htQuick] = quick._switches;
    assert(hrRow.row.visible && htRow.row.visible, 'Pro 3 shows both sensor rows in popup');
    assert(hrQuick.item.visible && htQuick.item.visible, 'Pro 3 shows both sensor rows in Quick Settings');
    assertEq(hrRow.captionLabel.text, 'Measure your pulse while wearing AirPods', 'default heart rate caption');
    assertEq(htRow.captionLabel.text, 'Track head movement while wearing AirPods', 'default head tracking caption');

    hrRow.button.click();
    assertEq([harness.state.calls.at(-1).method, harness.state.calls.at(-1).args], ['SetHeartRate', [true]],
        'popup heart rate click sends SetHeartRate(true)');
    htQuick.item.toggle();
    assertEq([harness.state.calls.at(-1).method, harness.state.calls.at(-1).args], ['SetHeadTracking', [true]],
        'Quick Settings head tracking toggle sends SetHeadTracking(true)');

    harness.emitStatus(makeStatus({
        model_name: 'AirPods Pro 3',
        supports_heart_rate: true,
        supports_head_tracking: true,
        heart_rate_enabled: true,
        heart_rate_state: 'waiting',
        head_tracking_enabled: true,
        head_tracking_state: 'waiting',
    }));
    assertEq(hrRow.captionLabel.text, 'Waiting for pulse', 'waiting heart rate caption');
    assertEq(htRow.captionLabel.text, 'Waiting for movement', 'waiting head tracking caption');
    assertEq([hrQuick.item.label.text, htQuick.item.label.text], ['Heart rate', 'Head tracking'],
        'Quick Settings titles stay plain while waiting');

    harness.emitStatus(makeStatus({
        model_name: 'AirPods Pro 3',
        supports_heart_rate: true,
        supports_head_tracking: true,
        heart_rate_enabled: true,
        heart_rate_state: 'not_worn',
        head_tracking_enabled: true,
        head_tracking_state: 'not_worn',
    }));
    assertEq(hrRow.captionLabel.text, 'Put an AirPod in your ear', 'not_worn heart rate caption');
    assertEq(htRow.captionLabel.text, 'Put an AirPod in your ear', 'not_worn head tracking caption');

    harness.emitStatus(makeStatus({
        model_name: 'AirPods Pro 3',
        supports_heart_rate: true,
        supports_head_tracking: true,
        heart_rate_enabled: true,
        heart_rate_state: 'active',
        heart_rate_bpm: 72,
        head_tracking_enabled: true,
        head_tracking_state: 'active',
        head_tracking_pitch: -4,
        head_tracking_yaw: 12,
        head_tracking_roll: 2,
    }));
    assertEq(hrRow.captionLabel.text, '72 bpm', 'active heart rate caption');
    assertEq(htRow.captionLabel.text, 'P -4° · Y 12° · R 2°', 'active head tracking caption');
    assertEq(hrQuick.item.label.text, 'Heart rate · 72 bpm', 'Quick Settings live bpm title');
    assertEq(htQuick.item.label.text, 'Head tracking · P -4° Y 12° R 2°', 'Quick Settings live orientation title');

    harness.emitStatus(makeStatus({
        model_name: 'AirPods Pro 3',
        supports_heart_rate: true,
        supports_head_tracking: true,
        heart_rate_enabled: false,
        heart_rate_state: 'off',
        head_tracking_enabled: false,
        head_tracking_state: 'off',
    }));
    assertEq(hrRow.captionLabel.text, 'Measure your pulse while wearing AirPods', 'reset heart rate caption');
    assertEq(htRow.captionLabel.text, 'Track head movement while wearing AirPods', 'reset head tracking caption');

    harness.emitStatus(makeStatus({
        model_name: 'AirPods Pro 2',
        supports_heart_rate: false,
        supports_head_tracking: true,
    }));
    assert(!hrRow.row.visible && htRow.row.visible, 'Pro 2 hides Heart rate and shows Head tracking in popup');
    assert(!hrQuick.item.visible && htQuick.item.visible, 'Pro 2 hides Heart rate and shows Head tracking in Quick Settings');

    ext.disable();
});
