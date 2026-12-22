//! Where a tool shows, and in what kind of window.

use gpui_kit::WindowKind;

#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    Left,
    Right,
    Top,
    Bottom,
}

impl Place {
    pub const ALL: [Place; 4] = [Place::Left, Place::Right, Place::Top, Place::Bottom];

    pub fn index(self) -> usize {
        self as usize
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Place::Left => "left",
            Place::Right => "right",
            Place::Top => "top",
            Place::Bottom => "bottom",
        }
    }
    /// As a heading: "Left side panel".
    pub fn label_title(self) -> &'static str {
        match self {
            Place::Left => "Left side panel",
            Place::Right => "Right side panel",
            Place::Top => "Top center panel",
            Place::Bottom => "Bottom center panel",
        }
    }
    pub fn short_label(self) -> &'static str {
        match self {
            Place::Left => "Left",
            Place::Right => "Right",
            Place::Top => "Top",
            Place::Bottom => "Bottom",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Place::Left => "left side panel",
            Place::Right => "right side panel",
            Place::Top => "top center panel",
            Place::Bottom => "bottom center panel",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "left" => Some(Place::Left),
            "right" => Some(Place::Right),
            "top" => Some(Place::Top),
            "bottom" => Some(Place::Bottom),
            _ => None,
        }
    }
    /// A side panel: full height, sized by width only.
    pub fn is_side(self) -> bool {
        matches!(self, Place::Left | Place::Right)
    }
}

/// How a tool shows.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum WindowType {
    /// In its place's panel, with the other `popup` tools there.
    Popup,
    /// In a window of its own.
    Normal,
}

/// The GPUI kind of the window a tool shows in: a `popup` tool's panel, or a
/// `normal` tool's own window.
impl From<WindowType> for WindowKind {
    fn from(window_type: WindowType) -> Self {
        match window_type {
            WindowType::Popup => WindowKind::PopUp,
            WindowType::Normal => WindowKind::Normal,
        }
    }
}

impl WindowType {
    /// As Settings shows it.
    pub fn label(self) -> &'static str {
        match self {
            WindowType::Popup => "Panel",
            WindowType::Normal => "Own window",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            WindowType::Popup => "popup",
            WindowType::Normal => "normal",
        }
    }
}
