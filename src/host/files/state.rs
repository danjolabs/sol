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
    /// Each tool's own state, by tool id.
    pub tools: BTreeMap<String, Value>,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PanelState {
    /// The id of the tool it shows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<String>,
}

fn path() -> PathBuf {
    data_dir().join("state.json")
}

impl StateFile {
    pub fn read() -> Self {
        std::fs::read_to_string(path()).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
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
        file.panels.insert(Place::Left, PanelState { active: Some("scratchpad".into()) });
        file.tools.insert("browser".into(), serde_json::json!({ "url": "https://example.com" }));
        let text = file.to_text();
        assert!(text.contains(r#""left""#), "{text}");
        let back: StateFile = serde_json::from_str(&text).unwrap();
        assert_eq!(back.panels[&Place::Left].active.as_deref(), Some("scratchpad"));
        assert_eq!(back.tools["browser"]["url"], "https://example.com");
    }
}
