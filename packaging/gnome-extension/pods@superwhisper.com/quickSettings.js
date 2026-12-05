import Clutter from 'gi://Clutter';
import Pango from 'gi://Pango';
import St from 'gi://St';
import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';
import * as QuickSettings from 'resource:///org/gnome/shell/ui/quickSettings.js';

import {
    ADAPTIVE_MODE, ADAPTIVE_TITLE, AdaptiveSlider, BATTERIES, DAEMON_DOWN_GUIDANCE, DAEMON_DOWN_TEXT,
    DEFAULT_NAME, EAR_TITLE, MODES, NOT_CHANGED_TEXT, OFF_MODE, SWITCHES, deviceName, earChoices, earValue,
    hasBattery, isLow, modeName, podMeta, quickSubtitle, quickSwitchTitle, setClass, toggleTarget, variantFor,
} from './shared.js';

// Compact meter widths that fill the Quick Settings submenu rail up to the percentage and meta columns.
const QUICK_METER_WIDTH = 156;
const QUICK_HEADSET_METER_WIDTH = 184;
const QUICK_HEADSET_CHARGING_METER_WIDTH = 116;

function wrapped(styleClass, text = '') {
    const label = new St.Label({style_class: styleClass, text, x_expand: true});
    label.clutter_text.line_wrap = true;
    label.clutter_text.line_wrap_mode = Pango.WrapMode.WORD_CHAR;
    label.clutter_text.ellipsize = Pango.EllipsizeMode.NONE;
    return label;
}

// The Quick Settings tile: a second view of the same status, sending the same D-Bus calls.
export class PodsQuickToggle {
    constructor(icons, set) {
        this._icons = icons;
        this._set = set;
        this._signals = [];
        this._state = null;
        this._lastMode = null;
        this._subtitle = null;
        this._refusal = '';
        this._lowTextStyle = null;
        this._meterFillStyle = null;
        // No _addIndicator(), so the tile adds no second mark to the top bar.
        this.indicator = new QuickSettings.SystemIndicator();
        this.toggle = new QuickSettings.QuickMenuToggle({
            title: DEFAULT_NAME,
            gicon: icons.buds,
            toggleMode: false,
        });
        this.toggle.visible = false;
        this.toggle.menu.box.add_style_class_name('pods-quick-menu');
        this.indicator.quickSettingsItems.push(this.toggle);
        this._connect(this.toggle, 'clicked', () => this._clicked());
        this._build();
    }

    _connect(actor, signal, callback) {
        this._signals.push([actor, actor.connect(signal, callback)]);
    }

    _item(child, styleClass) {
        const item = new PopupMenu.PopupBaseMenuItem({
            activate: false,
            can_focus: false,
            hover: false,
            style_class: styleClass,
        });
        item.setOrnament(PopupMenu.Ornament.HIDDEN);
        item.add_child(child);
        this.toggle.menu.addMenuItem(item);
        return item;
    }

    _separator() {
        const sep = new PopupMenu.PopupSeparatorMenuItem();
        this.toggle.menu.addMenuItem(sep);
        return sep;
    }

    _build() {
        this._errorLabel = wrapped('pods-error');
        this._errorItem = this._item(this._errorLabel, 'pods-quick-message');
        this._errorItem.hide();
        this._downItem = this._item(wrapped('pods-guidance', DAEMON_DOWN_GUIDANCE), 'pods-quick-message');
        this._downItem.hide();

        const batteryBox = new St.BoxLayout({
            style_class: 'pods-quick-batteries',
            layout_manager: new Clutter.BoxLayout({orientation: Clutter.Orientation.VERTICAL}),
            x_expand: true,
        });
        this._batteries = BATTERIES.map(([key, name]) => {
            const line = new St.BoxLayout({style_class: 'pods-battery-row', y_align: Clutter.ActorAlign.CENTER});
            const label = new St.Label({
                text: name,
                style_class: key === 'headset' ? 'pods-battery-label pods-battery-wide' : 'pods-battery-label',
                y_align: Clutter.ActorAlign.CENTER,
            });
            const fill = new St.Bin({style_class: 'pods-meter-fill'});
            const track = new St.BoxLayout({
                style_class: 'pods-meter-track',
                x_align: Clutter.ActorAlign.START,
                y_align: Clutter.ActorAlign.CENTER,
            });
            track.add_child(fill);
            const percent = new St.Label({style_class: 'pods-battery-pct', y_align: Clutter.ActorAlign.CENTER});
            const meta = new St.Label({
                style_class: 'pods-battery-meta',
                x_expand: true,
                y_align: Clutter.ActorAlign.CENTER,
            });
            line.add_child(label);
            line.add_child(track);
            line.add_child(percent);
            line.add_child(meta);
            batteryBox.add_child(line);
            return {key, line, track, fill, percent, meta};
        });
        this._batterySection = this._item(batteryBox, 'pods-quick-section');
        this._batterySep = this._separator();

        this._modes = MODES.map(([label, word, capability, value]) => {
            const item = new PopupMenu.PopupMenuItem(label);
            item.setOrnament(PopupMenu.Ornament.HIDDEN);
            item.label.x_expand = true;
            const check = new St.Icon({
                icon_name: 'object-select-symbolic',
                style_class: 'pods-check',
                y_align: Clutter.ActorAlign.CENTER,
            });
            item.add_child(check);
            this._connect(item, 'activate', () => this._set('SetNoiseMode', '(s)', word));
            this.toggle.menu.addMenuItem(item);
            if (value === ADAPTIVE_MODE)
                this._buildAdaptive();
            return {item, check, capability, value};
        });
        this._switchSep = this._separator();
        this._switches = SWITCHES.map(([title, , key, capability, method]) => {
            const item = new PopupMenu.PopupSwitchMenuItem(title, false);
            item.setOrnament(PopupMenu.Ornament.HIDDEN);
            this._connect(item, 'toggled', (_item, state) => this._set(method, '(b)', state));
            this.toggle.menu.addMenuItem(item);
            return {item, title, key, capability};
        });
        this._earSep = this._separator();
        this._buildEar();
    }

    _buildAdaptive() {
        const box = new St.BoxLayout({
            style_class: 'pods-adaptive-box',
            layout_manager: new Clutter.BoxLayout({orientation: Clutter.Orientation.VERTICAL}),
            x_expand: true,
        });
        const head = new St.BoxLayout({style_class: 'pods-adaptive-head'});
        head.add_child(new St.Label({text: ADAPTIVE_TITLE, style_class: 'pods-adaptive-title', x_expand: true}));
        this._adaptivePercent = new St.Label({style_class: 'pods-adaptive-pct'});
        head.add_child(this._adaptivePercent);
        this._adaptive = new AdaptiveSlider((actor, signal, callback) => this._connect(actor, signal, callback),
            percent => {
                if (this._adaptiveItem.visible)
                    this._set('SetAdaptiveLevel', '(y)', percent);
            },
            percent => {
                this._adaptivePercent.text = `${percent}%`;
            });
        box.add_child(head);
        box.add_child(this._adaptive.slider);
        this._adaptiveItem = new PopupMenu.PopupBaseMenuItem({activate: false, style_class: 'pods-quick-adaptive'});
        this._adaptiveItem.setOrnament(PopupMenu.Ornament.HIDDEN);
        this._adaptiveItem.add_child(box);
        this.toggle.menu.addMenuItem(this._adaptiveItem);
    }

    _buildEar() {
        this._earItem = new PopupMenu.PopupSubMenuMenuItem(EAR_TITLE);
        this._earItem.setOrnament(PopupMenu.Ornament.HIDDEN);
        this._earValue = new St.Label({style_class: 'pods-ear-value', y_align: Clutter.ActorAlign.CENTER});
        this._earItem.insert_child_at_index(this._earValue, this._earItem.get_n_children() - 1);
        this._earWords = [];
        this._earChoices = [0, 1, 2].map(index => {
            const item = new PopupMenu.PopupMenuItem('');
            this._connect(item, 'activate', () => this._set('SetEarDetection', '(s)', this._earWords[index]));
            this._earItem.menu.addMenuItem(item);
            return item;
        });
        this.toggle.menu.addMenuItem(this._earItem);
    }

    _clicked() {
        const target = toggleTarget(this._state, this._lastMode);
        if (target === null) {
            this.toggle.menu.open();
            return;
        }
        this.toggle.checked = target !== 'off';
        this._set('SetNoiseMode', '(s)', target);
    }

    _present(gicon, headerTitle, subtitle, checked) {
        this.toggle.visible = true;
        this.toggle.gicon = gicon;
        // Keep the tile title short so it never ellipsizes; the menu header shows the full model name.
        this.toggle.title = DEFAULT_NAME;
        this._subtitle = subtitle;
        // A press on the tile changes the mode with its menu shut, so a refusal leads the subtitle while it lasts.
        this.toggle.subtitle = this._refusal || subtitle;
        this.toggle.checked = checked;
        this.toggle.menu.setHeader(gicon, headerTitle, subtitle);
    }

    setThemeStyles(lowStyle, meterFillStyle) {
        this._lowTextStyle = lowStyle;
        this._meterFillStyle = meterFillStyle;
        this._errorLabel.style = lowStyle;
        for (const {fill, percent} of this._batteries) {
            const low = percent.has_style_class_name('pods-low');
            percent.style = low ? lowStyle : null;
            fill.style = low ? null : meterFillStyle;
        }
    }

    showError(text) {
        this._errorLabel.text = text;
        this._errorLabel.style = this._lowTextStyle;
        this._errorItem.show();
        this._refusal = NOT_CHANGED_TEXT;
        this.toggle.subtitle = this._refusal;
    }

    clearError() {
        this._errorItem.hide();
        if (!this._refusal)
            return;
        this._refusal = '';
        this.toggle.subtitle = this._subtitle;
    }

    hide() {
        this._state = null;
        this._adaptive.reset();
        this.toggle.visible = false;
        this.toggle.menu.close();
    }

    renderDown() {
        this.hide();
        this._present(this._icons.buds, DEFAULT_NAME, DAEMON_DOWN_TEXT, false);
        this._downItem.show();
        this._renderRows({}, false);
    }

    render(state) {
        const available = hasBattery(state);
        if (!state.connected && !available) {
            this.hide();
            return;
        }
        this._state = state;
        if (modeName(state) !== null && state.noise_mode !== OFF_MODE)
            this._lastMode = state.noise_mode;
        const noiseOn = !!(state.connected && state.supports_noise_control && modeName(state) !== null &&
            state.noise_mode !== OFF_MODE);
        this._present(this._icons[variantFor(state)], deviceName(state), quickSubtitle(state), noiseOn);
        this._downItem.hide();
        this._renderRows(state, available);
    }

    _renderRows(state, available) {
        this._batterySection.visible = available;
        for (const {key, line, track, fill, percent, meta} of this._batteries) {
            const cell = state[key];
            const show = !!cell?.available && (key === 'headset') === !!state.is_headset;
            line.visible = show;
            if (!show)
                continue;
            const level = Math.max(0, Math.min(100, cell.level));
            const metaText = podMeta(key, cell, state.lid_state);
            const showMeta = key !== 'headset' || metaText.length > 0;
            const width = key === 'headset'
                ? (showMeta ? QUICK_HEADSET_CHARGING_METER_WIDTH : QUICK_HEADSET_METER_WIDTH)
                : QUICK_METER_WIDTH;
            percent.text = `${level}%`;
            track.width = width;
            fill.width = Math.round(width * level / 100);
            const low = isLow(cell);
            setClass(fill, 'pods-meter-low', low);
            setClass(percent, 'pods-low', low);
            percent.style = low ? this._lowTextStyle : null;
            fill.style = low ? null : this._meterFillStyle;
            meta.visible = showMeta;
            meta.text = metaText;
        }
        let anyMode = false;
        for (const {item, check, capability, value} of this._modes) {
            item.visible = !!(state.connected && state.supports_noise_control && state[capability]);
            anyMode ||= item.visible;
            const active = state.noise_mode === value;
            check.visible = active;
            setClass(item.label, 'pods-mode-active', active);
        }
        this._adaptiveItem.visible = !!(state.connected && state.supports_adaptive &&
            state.noise_mode === ADAPTIVE_MODE);
        if (this._adaptiveItem.visible)
            this._adaptive.render(state.adaptive_noise_level);
        else
            this._adaptive.cancel();
        let anySwitch = false;
        for (const {item, title, key, capability} of this._switches) {
            item.visible = !!(state.connected && state[capability]);
            anySwitch ||= item.visible;
            if (item.visible) {
                item.setToggleState(!!state[key]);
                item.label.text = quickSwitchTitle(key, title, state);
            }
        }
        this._renderEar(state);
        const showEar = this._earItem.visible;
        this._batterySep.visible = available && (anyMode || anySwitch || showEar);
        this._switchSep.visible = anyMode && anySwitch;
        this._earSep.visible = (anyMode || anySwitch) && showEar;
    }

    _renderEar(state) {
        this._earItem.visible = !!(state.connected && state.model_int > 0);
        if (!this._earItem.visible) {
            this._earItem.menu.close();
            return;
        }
        const choices = earChoices(state.is_headset);
        const behavior = state.ear_detection_behavior;
        this._earWords = choices.map(choice => choice[1]);
        this._earValue.text = earValue(behavior, state.is_headset);
        this._earChoices.forEach((item, index) => {
            const choice = choices[index];
            item.visible = !!choice;
            if (!choice)
                return;
            item.label.text = choice[0];
            item.setOrnament(choice[2].includes(behavior) ? PopupMenu.Ornament.CHECK : PopupMenu.Ornament.NONE);
        });
    }

    destroy() {
        this._adaptive.reset();
        for (const [actor, id] of this._signals)
            actor.disconnect(id);
        this._signals = null;
        this.indicator.quickSettingsItems.forEach(item => item.destroy());
        this.indicator.destroy();
        this.indicator = null;
        this.toggle = null;
        this._icons = null;
        this._set = null;
        this._state = null;
        this._adaptive = null;
    }
}
