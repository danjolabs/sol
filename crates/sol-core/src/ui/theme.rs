//! The main window's palette.

pub const BACKGROUND: u32 = 0xffffff;
pub const CHROME: u32 = 0xf4f4f5;
pub const RAISED: u32 = 0xececee;
pub const FOREGROUND: u32 = 0x18181b;
pub const MUTED: u32 = 0x52525b;
pub const DIM: u32 = 0x71717a;
pub const BORDER: u32 = 0xe4e4e7;
/// Translucent black over whatever is under it (`0xRRGGBBAA`).
pub const HOVER: u32 = 0x0000000a;
pub const SELECTED: u32 = 0x00000012;
pub const SOLID: u32 = 0x18181b;
pub const SOLID_FOREGROUND: u32 = 0xfafafa;
pub const ERROR: u32 = 0xdc2626;
pub const ON: u32 = 0x30a46c;
/// A switch that is off: as easy to see as one that is on.
pub const OFF: u32 = 0x8e8e96;
/// A control that is taking input, such as a hotkey being recorded.
pub const FOCUS: u32 = 0x2563eb;
/// Something waiting on the user, such as a restart.
pub const NOTICE: u32 = 0xfff7ed;
pub const NOTICE_BORDER: u32 = 0xfed7aa;
pub const NOTICE_FOREGROUND: u32 = 0x7c2d12;
