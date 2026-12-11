//! `%APPDATA%\sol\settings.json`, typed. Sol writes `settings.schema.json`
//! beside it and names it in `$schema`, so an editor checks and completes a
//! hand edit.
//!
//! Sol reads the file once, at start, and rewrites all of it whenever a
//! setting changes: edit it by hand while Sol is not running. A file that
//! doesn't parse is copied to `settings.invalid.json` and Sol starts from the
//! defaults.

use std::{collections::BTreeMap, path::Path};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Place;

const SCHEMA_FILE: &str = "settings.schema.json";

#[derive(Serialize, Deserialize, JsonSchema, Default)]
#[serde(default)]
pub struct SettingsFile {
    /// The schema this file follows, for editors.
    #[serde(rename = "$schema", skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub panels: Panels,
    /// The panel each tool is in, by tool id (`scratchpad`, `pomodoro`, `browser`).
    pub tool_places: BTreeMap<String, Place>,
    /// Whether each tool is on, by tool id.
    pub tools_enabled: BTreeMap<String, bool>,
    /// The old name of `tool_places`: read, never written.
    #[serde(skip_serializing)]
    #[schemars(skip)]
    pub plugin_places: BTreeMap<String, Place>,
    /// The old name of `tools_enabled`: read, never written.
    #[serde(skip_serializing)]
    #[schemars(skip)]
    pub plugins_enabled: BTreeMap<String, bool>,
}

/// One entry per panel.
#[derive(Serialize, Deserialize, JsonSchema, Default)]
#[serde(default)]
pub struct Panels {
    /// The left side panel.
    pub left: PanelSettings,
    /// The right side panel.
    pub right: PanelSettings,
    /// The center panel at the top.
    pub top: PanelSettings,
    /// The center panel at the bottom.
    pub bottom: PanelSettings,
}

impl Panels {
    pub fn get(&self, place: Place) -> &PanelSettings {
        match place {
            Place::Left => &self.left,
            Place::Right => &self.right,
            Place::Top => &self.top,
            Place::Bottom => &self.bottom,
        }
    }

    pub fn get_mut(&mut self, place: Place) -> &mut PanelSettings {
        match place {
            Place::Left => &mut self.left,
            Place::Right => &mut self.right,
            Place::Top => &mut self.top,
            Place::Bottom => &mut self.bottom,
        }
    }
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct PanelSettings {
    /// Off: its hotkey does nothing and it stays hidden.
    pub enabled: bool,
    /// Logical px. Side panels 400–800 (default 400); center panels 480–720
    /// (default 600). Out of range: brought into it.
    #[schemars(range(min = 400, max = 800))]
    pub width: Option<f32>,
    /// Logical px; center panels only, 200–400 (default 240). Side panels are
    /// as tall as the work area minus their margins.
    #[schemars(range(min = 200, max = 400))]
    pub height: Option<f32>,
    /// Logical px. Side panels: from the screen edge, 0–32. Unused by center panels.
    #[schemars(range(min = 0, max = 32))]
    pub margin_x: f32,
    /// Logical px. Side panels: from the top and bottom of the work area, 0–200.
    /// Center panels: from their edge, 0–16.
    #[schemars(range(min = 0, max = 200))]
    pub margin_y: f32,
    /// The chord that shows and hides it, e.g. `Ctrl+Alt+H`. Unset: Sol's
    /// defaults for the place, the first that registers. Applied on restart.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hotkey: Option<String>,
    /// The id of the tool it shows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<String>,
}

impl Default for PanelSettings {
    fn default() -> Self {
        Self { enabled: true, width: None, height: None, margin_x: 0., margin_y: 0., hotkey: None, active: None }
    }
}

impl SettingsFile {
    /// `Ok(None)` without a file. A file that doesn't parse is copied aside
    /// first, so the next save doesn't lose it.
    pub fn read(path: &Path) -> Result<Option<Self>, String> {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Ok(None);
        };
        serde_json::from_str(&text).map(Some).map_err(|error| {
            let aside = path.with_file_name("settings.invalid.json");
            let _ = std::fs::write(&aside, &text);
            format!("{} is invalid ({error}); copied to {}, starting from the defaults", path.display(), aside.display())
        })
    }

    /// Writes the file, with `$schema` pointing at the schema beside it.
    pub fn write(mut self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        self.schema = Some(format!("./{SCHEMA_FILE}"));
        std::fs::write(path, serde_json::to_string_pretty(&self)?)
    }

    /// Writes `settings.schema.json` into `dir`.
    pub fn write_schema(dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let schema = schemars::schema_for!(SettingsFile);
        std::fs::write(dir.join(SCHEMA_FILE), serde_json::to_string_pretty(&schema)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_old_plugin_keys_and_partial_panels() {
        let file: SettingsFile = serde_json::from_str(
            r#"{ "panels": { "left": { "width": 400, "hotkey": "Ctrl+Alt+H" } },
                 "plugin_places": { "scratchpad": "right" }, "plugins_enabled": { "pomodoro": false } }"#,
        )
        .unwrap();
        assert_eq!(file.panels.left.width, Some(400.));
        assert!(file.panels.left.enabled, "unset fields take their defaults");
        assert!(file.panels.top.enabled);
        assert_eq!(file.plugin_places.get("scratchpad"), Some(&Place::Right));
        assert_eq!(file.plugins_enabled.get("pomodoro"), Some(&false));
    }

    #[test]
    fn rejects_an_unknown_place() {
        assert!(serde_json::from_str::<SettingsFile>(r#"{ "tool_places": { "scratchpad": "middle" } }"#).is_err());
    }

    #[test]
    fn writes_new_keys_only() {
        let mut file = SettingsFile::default();
        file.plugin_places.insert("scratchpad".into(), Place::Left);
        file.tool_places.insert("scratchpad".into(), Place::Right);
        let text = serde_json::to_string(&file).unwrap();
        assert!(!text.contains("plugin_places"));
        assert!(text.contains(r#""tool_places":{"scratchpad":"right"}"#));
    }

    #[test]
    fn schema_names_places_and_ranges() {
        let schema = serde_json::to_string(&schemars::schema_for!(SettingsFile)).unwrap();
        for expected in [r#""left""#, r#""bottom""#, r#""maximum":800"#, "tool_places"] {
            assert!(schema.contains(expected), "schema lacks {expected}: {schema}");
        }
        assert!(!schema.contains("plugin_places"));
    }
}
