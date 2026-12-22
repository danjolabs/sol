//! `state.json`: what Sol was showing, restored at start. Unlike
//! `settings.json` it is Sol's alone, so it has no schema and an unreadable
//! file is just dropped.

use std::{collections::BTreeMap, path::PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::host::{Place, data_dir};

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct StateFile {
    pub panels: BTreeMap<Place, PanelState>,
    /// Each tool's own state, by tool id, plus the host's `window_state` for
    /// a tool in a window of its own.
    pub tools: BTreeMap<String, Value>,
}

/// The key the host keeps in a tool's part; the tool never sees it.
const WINDOW_KEY: &str = "window_state";

/// Where a tool's own window was, in logical px. The rectangle is the
/// restored one, also while maximized or fullscreen.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct WindowState {
    pub mode: WindowMode,
    /// Kept above other windows.
    #[serde(default)]
    pub pinned: bool,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WindowMode {
    Windowed,
    Maximized,
    Fullscreen,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PanelState {
    /// The id of the tool it shows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<String>,
    /// Stays up when it loses the focus.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// Its opacity while faded, out of 255; none: Sol's default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub faded_alpha: Option<u8>,
}

fn path() -> PathBuf {
    data_dir().join("state.json")
}

impl StateFile {
    pub fn read() -> Self {
        std::fs::read_to_string(path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Takes the window states out of the tools' parts.
    pub fn take_windows(&mut self) -> BTreeMap<String, WindowState> {
        let mut windows = BTreeMap::new();
        for (id, value) in &mut self.tools {
            if let Some(window) = value.as_object_mut().and_then(|o| o.remove(WINDOW_KEY))
                && let Ok(window) = serde_json::from_value(window)
            {
                windows.insert(id.clone(), window);
            }
        }
        windows
    }

    /// Puts a tool's part in: its own state, if it has one, with its window state.
    pub fn insert_tool(&mut self, id: &str, own: Option<Value>, window: Option<&WindowState>) {
        let mut value = own.unwrap_or(Value::Null);
        if let Some(window) = window {
            if value.is_null() {
                value = Value::Object(Default::default());
            }
            if let Some(object) = value.as_object_mut() {
                object.insert(
                    WINDOW_KEY.into(),
                    serde_json::to_value(window).expect("plain JSON"),
                );
            }
        }
        if !value.is_null() {
            self.tools.insert(id.into(), value);
        }
    }

    pub fn to_text(&self) -> String {
        serde_json::to_string_pretty(self).expect("state is plain JSON")
    }

    pub fn write_text(text: &str) -> std::io::Result<()> {
        std::fs::create_dir_all(data_dir())?;
        std::fs::write(path(), text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_panels_and_tools() {
        let mut file = StateFile::default();
        file.panels.insert(
            Place::Left,
            PanelState {
                active: Some("scratchpad".into()),
                pinned: true,
                faded_alpha: Some(100),
            },
        );
        file.tools.insert(
            "browser".into(),
            serde_json::json!({ "url": "https://example.com" }),
        );
        let text = file.to_text();
        assert!(text.contains(r#""left""#), "{text}");
        let back: StateFile = serde_json::from_str(&text).unwrap();
        assert_eq!(
            back.panels[&Place::Left].active.as_deref(),
            Some("scratchpad")
        );
        assert!(back.panels[&Place::Left].pinned);
        assert_eq!(back.panels[&Place::Left].faded_alpha, Some(100));
        assert_eq!(back.tools["browser"]["url"], "https://example.com");
    }

    #[test]
    fn keeps_window_state_apart_from_the_tool() {
        let window = WindowState {
            mode: WindowMode::Maximized,
            pinned: true,
            x: 10.,
            y: 20.,
            width: 400.,
            height: 600.,
        };
        let mut file = StateFile::default();
        file.insert_tool(
            "browser",
            Some(serde_json::json!({ "url": "https://example.com" })),
            Some(&window),
        );
        file.insert_tool("scratchpad", None, Some(&window));
        file.insert_tool("pomodoro", None, None);
        let text = file.to_text();
        assert!(text.contains(r#""mode": "maximized""#), "{text}");
        assert!(!text.contains("pomodoro"), "{text}");

        let mut back: StateFile = serde_json::from_str(&text).unwrap();
        let windows = back.take_windows();
        assert_eq!(windows["browser"], window);
        assert_eq!(windows["scratchpad"], window);
        assert_eq!(
            back.tools["browser"],
            serde_json::json!({ "url": "https://example.com" })
        );
    }
}
