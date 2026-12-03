// @ts-check
// Pomodoro page: the same timer the pomodoro panel shows (it lives in Rust).
import { View, div } from "gpui-kit";
import { v_flex, h_flex, Button } from "gpui-base";
import * as pomodoro from "pomodoro";
/** @import { AsyncContext, Context } from "gpui-kit" */
/** @import { PomodoroState } from "pomodoro" */

const ACCENT = /** @type {const} */ ({ work: "#e5484d", short: "#30a46c", long: "#0090ff" });

export default class PomodoroPage extends View {
  /** @param {unknown} _props @param {AsyncContext} cx */
  init(_props, cx) {
    /** @type {PomodoroState} */
    this.state = pomodoro.state();
    cx.spawn(async (cx) => {
      for (;;) {
        await pomodoro.changed(this.state.revision);
        this.sync(pomodoro.state(), cx);
      }
    });
  }

  /** @param {PomodoroState} next @param {AsyncContext | Context} cx */
  sync(next, cx) {
    if (next.revision === this.state.revision) return;
    this.state = next;
    cx.notify();
  }

  /** @param {Context} _cx */
  render(_cx) {
    const s = this.state;
    const accent = ACCENT[s.phase];
    /** @param {string} id @param {string} caption @param {() => PomodoroState} action @param {boolean} [primary] */
    const btn = (id, caption, action, primary = false) =>
      Button.new(id)
        .flex()
        .items_center()
        .justify_center()
        .h(34)
        .px(20)
        .rounded(17)
        .text_size(14)
        .bg(primary ? accent : "#0000000f")
        .text_color(primary ? "#ffffff" : "#18181b")
        .hover((style) => style.opacity(0.85))
        .on_click((_e, cx) => this.sync(action(), cx))
        .child(caption);

    return v_flex()
      .size_full()
      .items_center()
      .justify_center()
      .gap(16)
      .child(
        h_flex()
          .gap(8)
          .text_size(14)
          .child(div().text_color(accent).child(s.label))
          .child(div().text_color("#71717a").child(`Round ${s.round}`)),
      )
      .child(div().text_size(80).font_semibold().line_height(1).text_color("#18181b").child(s.clock))
      .child(
        h_flex()
          .gap(8)
          .child(btn("toggle", s.running ? "Pause" : "Start", pomodoro.toggle, true))
          .child(btn("skip", "Skip", pomodoro.skip))
          .child(btn("reset", "Reset", pomodoro.reset)),
      );
  }
}
