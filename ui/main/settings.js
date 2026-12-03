// @ts-check
// Settings (PRD H6): each panel on or off, its size and margins, its hotkey
// (read-only here: set in settings.json, applied on restart); each plugin on
// or off (Rust loads or unloads it for real) and where it goes among the
// places it allows. Everything is saved to %APPDATA%\sol\settings.json.
import { View, div } from "gpui-kit";
import { v_flex, h_flex, Button } from "gpui-base";
import * as sol from "sol";
import { theme as t } from "./theme.js";
/** @import { AsyncContext, Context, Element } from "gpui-kit" */
/** @import { SolState, SolPlugin, SolPanel, Place } from "sol" */

/** @type {[Place, string, string][]} place, label, short label */
const PLACES = [
  ["left", "Left sidebar", "Left"],
  ["right", "Right sidebar", "Right"],
  ["top", "Center top", "Top"],
  ["bottom", "Center bottom", "Bottom"],
];
const label = (/** @type {Place} */ place) => PLACES.find(([p]) => p === place)?.[1] ?? place;

export default class Settings extends View {
  /** @param {unknown} _props @param {AsyncContext} cx */
  init(_props, cx) {
    /** @type {SolState} */
    this.s = sol.state();
    cx.spawn(async (cx) => {
      for (;;) {
        await sol.changed(this.s.revision);
        this.s = sol.state();
        cx.notify();
      }
    });
  }

  /** @param {Context} _cx */
  render(_cx) {
    const s = this.s;
    return v_flex()
      .id("settings-page")
      .size_full()
      .overflow_y_scroll()
      .p(20)
      .gap(16)
      .child(div().text_size(18).font_semibold().child("Settings"))
      .child(
        group(
          "Plugins",
          "Off unloads a plugin; on loads it again. Moving one reloads it in that panel. Greyed-out places are ones the plugin doesn't allow.",
          s.plugins.map((p) => pluginRow(p)),
        ),
      )
      .children(
        PLACES.map(([place]) => s.panels.find((p) => p.place === place))
          .filter((p) => p !== undefined)
          .map((p) => group(label(p.place), null, panelRows(p))),
      )
      .child(
        group("Sol", null, [
          settingRow(
            "Quit Sol",
            "Closing this window keeps Sol running in the tray. Quitting stops the hotkeys and panels.",
            Button.new("quit")
              .h(28)
              .px(14)
              .rounded(6)
              .text_size(12)
              .bg(t.chrome)
              .border(1)
              .border_color(t.border)
              .text_color(t.error)
              .hover((style) => style.bg(t.raised))
              .on_click(() => sol.quit())
              .child("Quit"),
          ),
        ]),
      );
  }
}

/** @param {SolPlugin} p */
function pluginRow(p) {
  const detail = [p.source === "rust" ? "Built in (Rust)" : "JS plugin", p.needs_focus ? "takes the keyboard" : "no keyboard"]
    .filter(Boolean)
    .join(" · ");
  return settingRow(
    p.name,
    p.error ? `Error: ${p.error}` : detail,
    h_flex()
      .gap(12)
      .items_center()
      .child(
        h_flex()
          .gap(4)
          .children(
            PLACES.map(([place, , short]) =>
              p.places.includes(place)
                ? segment(`place-${p.id}-${place}`, short, p.place === place, () => sol.set_plugin_place(p.id, place))
                : disabledSegment(`place-${p.id}-${place}`, short),
            ),
          ),
      )
      .child(toggle(`plugin-${p.id}`, p.enabled, (on) => sol.set_plugin(p.id, on))),
    Boolean(p.error),
  );
}

/** Enabled + hotkey, size, margins. The sidebar is full height, sized by width;
 * center bars are sized by width and height and centered.
 * @param {SolPanel} p */
function panelRows(p) {
  const { place, margin_x, margin_y, width, height } = p;
  const side = place === "left" || place === "right";
  /** @param {Partial<{ x: number, y: number }>} next */
  const margins = (next) => sol.set_margins(place, next.x ?? margin_x, next.y ?? margin_y);
  /** @param {Partial<{ w: number, h: number }>} next */
  const resize = (next) => sol.set_size(place, next.w ?? width, next.h ?? height);
  const hotkey = p.hotkey
    ? `${p.hotkey} shows and hides it. Off: the hotkey does nothing.`
    : `No hotkey: ${p.hotkey_error ?? "not registered"}. Set "hotkey" for this panel in settings.json and restart Sol.`;
  /** @type {Element[]} */
  const rows = [
    settingRow("Enabled", hotkey, toggle(`panel-${place}`, p.enabled, (on) => sol.set_panel(place, on)), !p.hotkey),
    settingRow(
      "Width",
      side
        ? `Also drag the panel's ${place === "left" ? "right" : "left"} edge (px).`
        : "Also drag the panel's left or right edge (px).",
      stepper(`${place}-width`, width, (w) => resize({ w }), { min: 240, max: 1600, step: 20, reset: side ? 380 : 420 }),
    ),
  ];
  if (!side) {
    rows.push(
      settingRow(
        "Height",
        `Also drag the panel's ${place === "top" ? "bottom" : "top"} edge (px).`,
        stepper(`${place}-height`, height, (h) => resize({ h }), { min: 120, max: 1000, step: 20, reset: 220 }),
      ),
    );
  }
  rows.push(
    settingRow(
      side ? "Margin top & bottom" : place === "top" ? "Margin top" : "Margin bottom",
      side ? "Gap to the top and bottom of the work area (px)." : `Gap to the ${place} of the work area (px).`,
      stepper(`${place}-margin-y`, margin_y, (y) => margins({ y })),
    ),
  );
  if (side) {
    rows.push(
      settingRow(
        place === "left" ? "Margin left" : "Margin right",
        `Gap to the ${place} edge of the screen (px).`,
        stepper(`${place}-margin-x`, margin_x, (x) => margins({ x })),
      ),
    );
  }
  return rows;
}

/** @param {string} title @param {string | null} hint @param {Element[]} rows */
function group(title, hint, rows) {
  return v_flex()
    .gap(2)
    .child(div().text_size(13).font_semibold().child(title))
    .when(Boolean(hint), (el) => el.child(div().text_size(12).text_color(t.muted).pb(6).child(hint ?? "")))
    .child(v_flex().rounded(8).border(1).border_color(t.border).children(rows));
}

/** @param {string} name @param {string} detail @param {Element} control @param {boolean} [warn] */
function settingRow(name, detail, control, warn = false) {
  return h_flex()
    .px(12)
    .py(10)
    .gap(12)
    .justify_between()
    .items_center()
    .border_b(1)
    .border_color(t.border)
    .child(
      v_flex()
        .flex_1()
        .min_w(0)
        .child(div().text_size(13).child(name))
        .child(div().text_size(11).text_color(warn ? t.error : t.muted).child(detail)),
    )
    .child(control);
}

/** @param {string} id @param {boolean} on @param {(on: boolean) => void} onChange */
function toggle(id, on, onChange) {
  return Button.new(id)
    .w(40)
    .h(22)
    .p(3)
    .rounded(11)
    .flex()
    .flex_none()
    .items_center()
    .map((el) => (on ? el.justify_end() : el.justify_start()))
    .bg(on ? "#30a46c" : "#0000000f")
    .on_click(() => onChange(!on))
    .child(div().size(16).rounded(8).bg("#ffffff").shadow_sm());
}

/**
 * −/+ buttons around a number, and a reset button.
 * @param {string} id @param {number} value @param {(next: number) => void} onChange
 * @param {{ min?: number, max?: number, step?: number, reset?: number }} [opts]
 */
function stepper(id, value, onChange, opts = {}) {
  const { min = 0, max = 400, step = 8, reset = 0 } = opts;
  const clamp = (/** @type {number} */ v) => Math.max(min, Math.min(max, v));
  /** @param {string} key @param {string} glyph @param {number} delta */
  const btn = (key, glyph, delta) =>
    Button.new(`${id}-${key}`)
      .w(26)
      .h(26)
      .rounded(6)
      .text_size(14)
      .bg(t.chrome)
      .border(1)
      .border_color(t.border)
      .hover((style) => style.bg(t.raised))
      .on_click(() => onChange(clamp(value + delta)))
      .child(glyph);
  return h_flex()
    .gap(4)
    .items_center()
    .child(btn("minus", "−", -step))
    .child(div().w(40).text_size(12).text_center().child(String(Math.round(value))))
    .child(btn("plus", "+", step))
    .child(btn("reset", reset === 0 ? "0" : "↺", reset - value));
}

/** @param {string} id @param {string} caption @param {boolean} on @param {() => void} action */
function segment(id, caption, on, action) {
  return Button.new(id)
    .h(26)
    .px(10)
    .rounded(6)
    .text_size(12)
    .bg(on ? t.solid : t.chrome)
    .text_color(on ? t.solid_foreground : t.foreground)
    .on_click(() => action())
    .child(caption);
}

/** A place the plugin doesn't allow: shown, greyed out, not clickable.
 * @param {string} id @param {string} caption */
function disabledSegment(id, caption) {
  return div()
    .id(id)
    .h(26)
    .px(10)
    .rounded(6)
    .flex()
    .items_center()
    .text_size(12)
    .bg(t.chrome)
    .text_color(t.dim)
    .opacity(0.5)
    .child(caption);
}
