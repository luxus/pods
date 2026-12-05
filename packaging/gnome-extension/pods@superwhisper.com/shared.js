import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import {Slider} from 'resource:///org/gnome/shell/ui/slider.js';

// The words docs/ui-labels.md lists; tests/ui_labels.test.js holds every surface to them.
export const SLIDER_DELAY_MS = 180;
export const ADAPTIVE_STEP_PERCENT = 5;
export const LOW_BATTERY_PERCENT = 20;
export const OFF_MODE = 0;
export const ADAPTIVE_MODE = 3;
const MAX_ERROR_CHARS = 140;
const ELIDED_ERROR_CHARS = 137;

export const MODES = [
    ['Off', 'off', 'supports_noise_off', OFF_MODE],
    ['Transparency', 'transparency', 'supports_noise_control', 2],
    ['Adaptive', 'adaptive', 'supports_adaptive', ADAPTIVE_MODE],
    ['Noise Cancellation', 'anc', 'supports_noise_control', 1],
];
export const BATTERIES = [
    ['left', 'Left'],
    ['right', 'Right'],
    ['case', 'Case'],
    ['headset', 'Headphones'],
];
export const SWITCHES = [
    ['Conversation Awareness', 'Lower the volume when you start talking',
        'conversational_awareness', 'supports_conversational_awareness', 'SetConversationalAwareness'],
    ['One-Bud ANC', 'Keep noise cancellation on with one pod in',
        'one_bud_anc_mode', 'supports_one_bud_anc', 'SetOneBudAnc'],
    ['Heart rate', 'Measure your pulse while wearing AirPods',
        'heart_rate_enabled', 'supports_heart_rate', 'SetHeartRate'],
    ['Head tracking', 'Track head movement while wearing AirPods',
        'head_tracking_enabled', 'supports_head_tracking', 'SetHeadTracking'],
];
// Each choice lists the ear_detection_behavior values it stands for.
export const EAR_MODES = [
    ['Pause when one is out', 'one', [0]],
    ['Pause when both are out', 'both', [1]],
    ['Never pause', 'off', [2]],
];
// A headset pauses when taken off under either pause setting, so it offers two.
export const HEADSET_EAR_MODES = [
    ['Pause when removed', 'one', [0, 1]],
    ['Never pause', 'off', [2]],
];
export const LID_LABELS = ['Open', 'Closed'];
export const EAR_TITLE = 'Ear detection';
export const ADAPTIVE_TITLE = 'Adaptive noise';
export const BATTERY_TITLE = 'Battery';
export const MODE_TITLE = 'Listening mode';
export const DEFAULT_NAME = 'AirPods';
export const CONNECTED_TEXT = 'Connected';
export const NOT_CONNECTED_TEXT = 'Not connected';
export const NOT_CHANGED_TEXT = 'Not changed';
export const DAEMON_DOWN_TEXT = 'Pods is not running';
export const DAEMON_DOWN_GUIDANCE = 'Run systemctl --user start podsd to see your AirPods.';
export const REFUSED_TEXT = 'Pods refused the change.';
// On a light popup surface, #ff7b63 drops below AA text contrast; #c01c28 holds 5.86:1 on #FAFAFB.
export const LIGHT_LOW_STYLE = 'color: #c01c28;';

export function lowTextStyleFor(fg) {
    return fg && (0.299 * fg.red + 0.587 * fg.green + 0.114 * fg.blue) < 128 ? LIGHT_LOW_STYLE : null;
}

export function earChoices(isHeadset) {
    return isHeadset ? HEADSET_EAR_MODES : EAR_MODES;
}

export function earValue(behavior, isHeadset) {
    return earChoices(isHeadset).find(choice => choice[2].includes(behavior))?.[0] ?? 'Unknown';
}

export function podMeta(key, cell, lidState) {
    if (key === 'case')
        return LID_LABELS[lidState] ?? (cell?.charging ? 'Charging' : '');
    if (cell?.charging)
        return 'Charging';
    if (cell?.in_ear)
        return 'In ear';
    return '';
}

export function isLow(cell) {
    return cell.level <= LOW_BATTERY_PERCENT && !cell.charging;
}

export function hasBattery(state) {
    return BATTERIES.some(([key]) => state[key]?.available);
}

// The cells the top bar reads: the headset alone, or both buds; the case never counts.
export function wornCells(state) {
    return (state.is_headset ? [state.headset] : [state.left, state.right]).filter(cell => cell?.available);
}

export function lowestText(state) {
    const cells = wornCells(state);
    return cells.length > 0 ? `${Math.min(...cells.map(cell => cell.level))}%` : '';
}

export function variantFor(state) {
    return state.is_headset ? 'max' : state.is_pro_series ? 'pro' : 'buds';
}

export function deviceName(state) {
    return state.model_name || state.device_name || DEFAULT_NAME;
}

export function setClass(actor, name, on) {
    if (on)
        actor.add_style_class_name(name);
    else
        actor.remove_style_class_name(name);
}

// The native slider is continuous; every surface steps the adaptive level by 5.
export function snapPercent(fraction) {
    const percent = Math.round(fraction * 100 / ADAPTIVE_STEP_PERCENT) * ADAPTIVE_STEP_PERCENT;
    return Math.max(0, Math.min(100, percent));
}

// Sample input: "These AirPods do not support that.\nValues: off, anc" after the remote prefix is stripped.
export function oneSentence(text) {
    const value = String(text || '').split('\n')[0].replace(/\s+/g, ' ').trim();
    if (value.length === 0)
        return REFUSED_TEXT;
    return value.length > MAX_ERROR_CHARS ? `${value.substring(0, ELIDED_ERROR_CHARS)}…` : value;
}

export function modeName(state) {
    return MODES.find(entry => entry[3] === state.noise_mode)?.[0] ?? null;
}

export function subtitleFor(state) {
    if (!state.connected)
        return NOT_CONNECTED_TEXT;
    const mode = modeName(state);
    return state.supports_noise_control && mode ? mode : CONNECTED_TEXT;
}

// Sample output: "Adaptive · 65%", "Not connected · 97%" or "Connected".
export function quickSubtitle(state) {
    const level = lowestText(state);
    return level ? `${subtitleFor(state)} · ${level}` : subtitleFor(state);
}

function offered(state, value) {
    const mode = MODES.find(entry => entry[3] === value);
    return !!(mode && state.supports_noise_control && state[mode[2]]);
}

// The noise mode a press of the tile asks for, or null when the tile opens its menu instead.
export function toggleTarget(state, lastMode) {
    if (!state?.connected || !state.supports_noise_control)
        return null;
    if (modeName(state) !== null && state.noise_mode !== OFF_MODE)
        return offered(state, OFF_MODE) ? 'off' : null;
    const order = [lastMode, 1, ADAPTIVE_MODE, 2];
    const value = order.find(candidate => candidate !== OFF_MODE && offered(state, candidate));
    return value === undefined ? null : MODES.find(entry => entry[3] === value)[1];
}

// One pending send at a time: a drag sends on release, a click or key after a short pause.
export class AdaptiveSlider {
    constructor(connect, send, show) {
        this.slider = new Slider(0);
        this.slider.accessible_name = ADAPTIVE_TITLE;
        this._send = send;
        this._show = show;
        this._timer = 0;
        this._dragging = false;
        this._rendering = false;
        connect(this.slider, 'drag-begin', () => {
            this._dragging = true;
            this.cancel();
        });
        connect(this.slider, 'drag-end', () => {
            this._dragging = false;
            this._send(this.percent());
        });
        connect(this.slider, 'notify::value', () => {
            this._show(this.percent());
            if (this._rendering || this._dragging)
                return;
            this.cancel();
            this._timer = GLib.timeout_add(GLib.PRIORITY_DEFAULT, SLIDER_DELAY_MS, () => {
                this._timer = 0;
                this._send(this.percent());
                return GLib.SOURCE_REMOVE;
            });
        });
        // The shell slider steps 2% per key or scroll notch, which snaps right back to the same 5% grid point.
        connect(this.slider, 'key-press-event', (_actor, event) => {
            const symbol = event.get_key_symbol();
            const delta = symbol === Clutter.KEY_Right || symbol === Clutter.KEY_Up ? ADAPTIVE_STEP_PERCENT
                : symbol === Clutter.KEY_Left || symbol === Clutter.KEY_Down ? -ADAPTIVE_STEP_PERCENT : 0;
            if (delta === 0)
                return Clutter.EVENT_PROPAGATE;
            this._step(delta);
            return Clutter.EVENT_STOP;
        });
        connect(this.slider, 'scroll-event', (_actor, event) => {
            const direction = event.get_scroll_direction();
            const delta = direction === Clutter.ScrollDirection.UP ? ADAPTIVE_STEP_PERCENT
                : direction === Clutter.ScrollDirection.DOWN ? -ADAPTIVE_STEP_PERCENT : 0;
            if (delta === 0)
                return Clutter.EVENT_PROPAGATE;
            this._step(delta);
            return Clutter.EVENT_STOP;
        });
    }

    _step(deltaPercent) {
        const next = Math.max(0, Math.min(100, this.percent() + deltaPercent));
        this.slider.value = next / 100;
    }

    percent() {
        return snapPercent(this.slider.value);
    }

    // A level from the daemon never overrides a drag or a send still waiting.
    render(level) {
        if (this._dragging || this._timer)
            return;
        this._rendering = true;
        this.slider.value = level / 100;
        this._show(this.percent());
        this._rendering = false;
    }

    cancel() {
        if (this._timer)
            GLib.source_remove(this._timer);
        this._timer = 0;
    }

    reset() {
        this.cancel();
        this._dragging = false;
    }
}

export function switchCaption(key, state, defaultCaption) {
    if (key === 'heart_rate_enabled') {
        if (state.heart_rate_state === 'active' && state.heart_rate_bpm !== null && state.heart_rate_bpm !== undefined)
            return `${state.heart_rate_bpm} bpm`;
        if (state.heart_rate_state === 'waiting')
            return 'Waiting for pulse';
        if (state.heart_rate_state === 'not_worn')
            return 'Put an AirPod in your ear';
    }
    if (key === 'head_tracking_enabled') {
        if (state.head_tracking_state === 'active'
            && state.head_tracking_pitch !== null && state.head_tracking_pitch !== undefined
            && state.head_tracking_yaw !== null && state.head_tracking_yaw !== undefined
            && state.head_tracking_roll !== null && state.head_tracking_roll !== undefined) {
            return `P ${state.head_tracking_pitch}° · Y ${state.head_tracking_yaw}° · R ${state.head_tracking_roll}°`;
        }
        if (state.head_tracking_state === 'waiting')
            return 'Waiting for movement';
        if (state.head_tracking_state === 'not_worn')
            return 'Put an AirPod in your ear';
    }
    return defaultCaption;
}

export function quickSwitchTitle(key, title, state) {
    if (key === 'heart_rate_enabled' && state.heart_rate_state === 'active'
        && state.heart_rate_bpm !== null && state.heart_rate_bpm !== undefined)
        return `${title} · ${state.heart_rate_bpm} bpm`;
    if (key === 'head_tracking_enabled' && state.head_tracking_state === 'active'
        && state.head_tracking_pitch !== null && state.head_tracking_pitch !== undefined
        && state.head_tracking_yaw !== null && state.head_tracking_yaw !== undefined
        && state.head_tracking_roll !== null && state.head_tracking_roll !== undefined) {
        return `${title} · P ${state.head_tracking_pitch}° Y ${state.head_tracking_yaw}° R ${state.head_tracking_roll}°`;
    }
    return title;
}
