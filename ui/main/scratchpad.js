// @ts-check
// Scratchpad page: the same text as the sidebar's scratchpad, full size.
// Both editors sync through Rust's store (the `scratchpad` module), which
// writes it to disk; an edit here shows in the sidebar within half a second,
// and the other way round.
import { View, div } from "gpui-kit";
import { v_flex, TextareaState, Textarea } from "gpui-base";
import * as scratchpad from "scratchpad";
import { theme as t } from "./theme.js";
/** @import { AsyncContext, Context } from "gpui-kit" */

const SEND_AFTER_MS = 250;

export default class ScratchpadPage extends View {
  /** @param {unknown} _props @param {AsyncContext} cx */
  init(_props, cx) {
    /** The text last exchanged with the store. */
    this.synced = scratchpad.text();
    this.text = TextareaState.new({ value: this.synced });
    this.seq = 0;

    // Our edits → the store, once typing pauses.
    this.text.on("change", (_e, cx) => {
      const seq = ++this.seq;
      cx.spawn(async () => {
        await cx.sleep(SEND_AFTER_MS);
        if (seq !== this.seq) return;
        const value = this.text.value();
        if (value === this.synced) return;
        this.synced = value;
        scratchpad.set_text(value);
      });
    });

    // The sidebar's edits → here.
    cx.spawn(async (cx) => {
      let rev = scratchpad.revision();
      for (;;) {
        rev = await scratchpad.changed(rev);
        const theirs = scratchpad.text();
        if (theirs === this.synced) continue;
        this.synced = theirs;
        if (theirs !== this.text.value()) {
          this.text.set_value(theirs);
          cx.notify();
        }
      }
    });
  }

  /** @param {Context} _cx */
  render(_cx) {
    return v_flex()
      .size_full()
      .child(div().flex_1().min_h(0).p(16).text_size(14).child(Textarea.new(this.text).size_full()))
      .child(
        div()
          .flex_none()
          .h(24)
          .px(16)
          .flex()
          .items_center()
          .border_t(1)
          .border_color(t.border)
          .text_size(11)
          .text_color(t.dim)
          .child("Saved to %APPDATA%\\sol\\scratchpad.md · same text as the sidebar's scratchpad"),
      );
  }
}
