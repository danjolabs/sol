// @ts-check
// The main window's palette, and small helpers its pages share.
/** @import { Context, Entity, ViewClass } from "gpui-kit" */

export const theme = /** @type {const} */ ({
  background: "#ffffff",
  chrome: "#f4f4f5",
  raised: "#ececee",
  foreground: "#18181b",
  muted: "#52525b",
  dim: "#71717a",
  border: "#e4e4e7",
  hover: "#0000000a",
  selected: "#00000012",
  solid: "#18181b",
  solid_foreground: "#fafafa",
  error: "#dc2626",
});

/**
 * `cx.new(Class, props)`: creates a retained nested view. Called through `any`
 * because the generated typings declare `new(...)` on `Context`, which
 * TypeScript reads as a construct signature rather than a method.
 * @param {Context} cx @param {ViewClass} Class @param {Record<string, any>} [props] @returns {Entity}
 */
export const mount = (cx, Class, props) => /** @type {any} */ (cx).new(Class, props);
