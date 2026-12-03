// @ts-check
// Sol's main window: an app-drawn title bar over a page list and the page.
// Pages: one per plugin (the scratchpad, the pomodoro) and Settings.
// Closing the window leaves Sol running (in the tray); the tray icon, `sol` or
// `sol://app/show[/<page>]` reopens it.
import { View, div } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import * as sol from "sol";
import { mount, theme as t } from "./theme.js";
import ScratchpadPage from "./scratchpad.js";
import PomodoroPage from "./pomodoro.js";
import Settings from "./settings.js";
/** @import { AsyncContext, Entity } from "gpui-kit" */

const PLATFORM = sol.platform();

/** @typedef {"scratchpad" | "pomodoro" | "settings"} Page */

/** @type {{ page: Page, label: string, hint: string }[]} */
const PAGES = [
  { page: "scratchpad", label: "Scratchpad", hint: "The same text as the sidebar's scratchpad" },
  { page: "pomodoro", label: "Pomodoro", hint: "The same timer as the pomodoro panel" },
  { page: "settings", label: "Settings", hint: "Panels, hotkeys and plugins" },
];

export default class Main extends View {
  /** @param {unknown} _props @param {AsyncContext} cx */
  init(_props, cx) {
    /** @type {Page} */
    this.page = "scratchpad";
    // Opened for a page (tray → Settings): start there.
    const request = sol.state().page_request;
    this.applyPage(request.page);
    let seenRequest = request.id;
    /** @type {Record<Page, Entity>} */
    this.pages = {
      scratchpad: mount(cx, ScratchpadPage),
      pomodoro: mount(cx, PomodoroPage),
      settings: mount(cx, Settings),
    };
    // Asked for a page while open (tray → Settings).
    cx.spawn(async (cx) => {
      let rev = 0;
      for (;;) {
        rev = await sol.changed(rev);
        const { id, page } = sol.state().page_request;
        if (id === seenRequest) continue;
        seenRequest = id;
        if (this.applyPage(page)) cx.notify();
      }
    });
  }

  /** Switches to `page` if it is one; returns whether it did. @param {string} page */
  applyPage(page) {
    const known = PAGES.find((p) => p.page === page);
    if (!known || known.page === this.page) return false;
    this.page = known.page;
    return true;
  }

  render() {
    return v_flex()
      .size_full()
      .bg(t.background)
      .text_color(t.foreground)
      .child(this.titleBar())
      .child(
        h_flex()
          .flex_1()
          .min_h(0)
          .child(
            div().w(200).h_full().flex_none().bg(t.chrome).border_r(1).border_color(t.border).child(this.nav()),
          )
          .child(div().flex_1().min_w(0).h_full().overflow_hidden().child(this.pages[this.page])),
      );
  }

  /** The pages main can show. */
  nav() {
    return v_flex()
      .size_full()
      .p(8)
      .gap(2)
      .children(
        PAGES.map(({ page, label, hint }) => {
          const on = this.page === page;
          return div()
            .id(`nav-${page}`)
            .px(8)
            .py(5)
            .rounded(5)
            .text_size(13)
            .truncate()
            .bg(on ? t.selected : t.chrome)
            .text_color(on ? t.foreground : t.muted)
            .hover((s) => s.bg(t.hover).text_color(t.foreground))
            .tooltip(hint)
            .on_click((_e, cx) => {
              this.page = page;
              cx.notify();
            })
            .child(label);
        }),
      );
  }

  /** Drag strip and caption buttons. macOS keeps its native traffic lights on the left. */
  titleBar() {
    /** @param {"min" | "max" | "close"} area @param {string} glyph @param {`#${string}`} hover @param {`#${string}`} [hoverText] */
    const caption = (area, glyph, hover, hoverText = t.foreground) =>
      div()
        .window_control_area(area)
        .w(46)
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .font_family("Segoe Fluent Icons")
        .text_size(10)
        .text_color(t.muted)
        .hover((style) => style.bg(hover).text_color(hoverText))
        .child(glyph);

    return h_flex()
      .h(32)
      .flex_none()
      .bg(t.chrome)
      .border_b(1)
      .border_color(t.border)
      .when(PLATFORM === "macos", (el) => el.child(div().window_control_area("drag").w(80).h_full().flex_none()))
      .child(
        h_flex()
          .window_control_area("drag")
          .flex_1()
          .h_full()
          .pl(12)
          .items_center()
          .text_size(12)
          .text_color(t.muted)
          .child("Sol"),
      )
      .when(PLATFORM === "windows", (el) =>
        el
          // Segoe Fluent Icons code points, escaped: the raw private-use characters are invisible.
          .child(caption("min", "", t.hover))
          .child(caption("max", "", t.hover))
          .child(caption("close", "", "#c42b1c", "#ffffff")),
      );
  }
}
