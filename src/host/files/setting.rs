//! `settings.json`, and the schema written beside it for editors. Read once at
//! start; rewritten whole on every change.

use std::{collections::BTreeMap, path::Path};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sol_core::{Place, WindowType};

const SCHEMA_FILE: &str = "settings.schema.json";

#[derive(Serialize, Deserialize, JsonSchema, Default)]
#[serde(default)]
pub struct SettingsFile {
    /// The schema this file follows, for editors.
    #[serde(rename = "$schema", skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub panels: Panels,
    /// Each tool's settings, by tool id (`scratchpad`, `pomodoro`, `browser`).
    pub tools: BTreeMap<String, ToolSettings>,
    /// Keeps Sol's panels and tool windows out of screen capture: screen sharing
    /// in calls, recorders and screenshots show what is behind them. Windows 10
    /// 2004 and later.
    #[serde(default = "on")]
    pub hide_from_capture: bool,
    pub notifications: NotificationSettings,
    /// Older names for `tools.<id>.place` and `tools.<id>.enabled`: read, never written.
    #[serde(skip_serializing)]
    #[schemars(skip)]
    pub tool_places: BTreeMap<String, Place>,
    #[serde(skip_serializing)]
    #[schemars(skip)]
    pub tools_enabled: BTreeMap<String, bool>,
    #[serde(skip_serializing)]
    #[schemars(skip)]
    pub plugin_places: BTreeMap<String, Place>,
    #[serde(skip_serializing)]
    #[schemars(skip)]
    pub plugins_enabled: BTreeMap<String, bool>,
}

/// How the tools' notifications show.
#[derive(Serialize, Deserialize, JsonSchema, Default, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct NotificationSettings {
    #[serde(rename = "type")]
    pub kind: NotificationType,
    /// `sol` only: shows them over a full-screen app too. Off: skipped then.
    pub over_full_screen: bool,
    /// `sol` only: shows them while Windows' Do Not Disturb is on too. Off:
    /// skipped then.
    pub during_do_not_disturb: bool,
}

#[derive(Serialize, Deserialize, JsonSchema, Default, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum NotificationType {
    /// The system's: it applies Do Not Disturb and keeps missed ones.
    #[default]
    System,
    /// A card of Sol's own. Missed ones aren't kept.
    Sol,
}

/// One tool's settings. Unset: the tool's own default.
#[derive(Serialize, Deserialize, JsonSchema, Default, Clone)]
#[serde(default)]
pub struct ToolSettings {
    /// Off: out of its panel, or its window stays hidden.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Whether its panel or window takes the keyboard when it shows this tool.
    /// Off (the default): the app underneath keeps it until you click in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<bool>,
    /// A `popup` tool's panel; where a `normal` tool's window first opens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    /// `popup`: in its place's panel, on top of other apps. `normal`: a window
    /// of its own, with a taskbar button. Applied on restart.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_type: Option<WindowType>,
    /// The chord that shows and hides the tool, e.g. `Ctrl+Alt+S`. Unset: none
    /// (a `popup` tool still comes with its panel's). Edited here, applied on restart.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hotkey: Option<String>,
    /// How its notifications show. Unset: as Sol's `notifications` say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notifications: Option<NotificationSettings>,
    /// The tool's own settings: any other key.
    #[serde(flatten)]
    pub own: Map<String, Value>,
}

fn on() -> bool {
    true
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
    /// defaults for the place, the first that registers. Edited here, applied on restart.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hotkey: Option<String>,
}

impl Default for PanelSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            width: None,
            height: None,
            margin_x: 0.,
            margin_y: 0.,
            hotkey: None,
        }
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
            format!(
                "{} is invalid ({error}); copied to {}, starting from the defaults",
                path.display(),
                aside.display()
            )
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

    /// Writes `settings.schema.json` into `dir`, with each tool's own keys
    /// (`tools`: tool id and the schema of each key) under its id.
    pub fn write_schema(dir: &Path, tools: &[(&str, &Value)]) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        std::fs::write(
            dir.join(SCHEMA_FILE),
            serde_json::to_string_pretty(&Self::schema(tools))?,
        )
    }

    fn schema(tools: &[(&str, &Value)]) -> Value {
        let mut schema =
            serde_json::to_value(schemars::schema_for!(SettingsFile)).expect("a schema is JSON");
        if let Some(by_id) = schema
            .pointer_mut("/properties/tools")
            .and_then(Value::as_object_mut)
        {
            let properties = by_id
                .entry("properties")
                .or_insert_with(|| Value::Object(Map::new()));
            for (id, keys) in tools {
                properties[*id] = serde_json::json!({
                    "allOf": [{ "$ref": "#/$defs/ToolSettings" }, { "type": "object", "properties": keys }]
                });
            }
        }
        schema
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
        assert!(
            file.hide_from_capture,
            "panels are hidden from capture unless turned off"
        );
        assert_eq!(file.plugin_places.get("scratchpad"), Some(&Place::Right));
        assert_eq!(file.plugins_enabled.get("pomodoro"), Some(&false));
    }

    #[test]
    fn reads_tool_settings() {
        let file: SettingsFile = serde_json::from_str(
            r#"{ "tools": { "scratchpad": { "window_type": "normal", "place": "right", "hotkey": "Ctrl+Alt+S", "focus": true },
                            "browser": { "enabled": false, "window_type": "normal" } } }"#,
        )
        .unwrap();
        let scratchpad = &file.tools["scratchpad"];
        assert_eq!(scratchpad.window_type, Some(WindowType::Normal));
        assert_eq!(scratchpad.place, Some(Place::Right));
        assert_eq!(scratchpad.hotkey.as_deref(), Some("Ctrl+Alt+S"));
        assert_eq!(scratchpad.enabled, None);
        assert_eq!(scratchpad.focus, Some(true));
        assert_eq!(file.tools["browser"].focus, None);
        assert_eq!(file.tools["browser"].enabled, Some(false));
        assert_eq!(file.tools["browser"].window_type, Some(WindowType::Normal));
    }

    #[test]
    fn rejects_an_unknown_place_or_window_type() {
        assert!(
            serde_json::from_str::<SettingsFile>(
                r#"{ "tools": { "scratchpad": { "place": "middle" } } }"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<SettingsFile>(
                r#"{ "tools": { "scratchpad": { "window_type": "dialog" } } }"#
            )
            .is_err()
        );
    }

    #[test]
    fn writes_new_keys_only() {
        let mut file = SettingsFile::default();
        file.plugin_places.insert("scratchpad".into(), Place::Left);
        file.tool_places.insert("scratchpad".into(), Place::Right);
        file.tools.insert(
            "scratchpad".into(),
            ToolSettings {
                own: Map::new(),
                notifications: None,
                enabled: Some(true),
                focus: Some(false),
                window_type: Some(WindowType::Popup),
                place: Some(Place::Right),
                hotkey: None,
            },
        );
        let text = serde_json::to_string(&file).unwrap();
        assert!(!text.contains("plugin_places"));
        assert!(!text.contains("tool_places"));
        assert!(text.contains(r#""tools":{"scratchpad":{"enabled":true,"focus":false,"place":"right","window_type":"popup"}}"#), "{text}");
    }

    #[test]
    fn schema_names_places_kinds_and_ranges() {
        let schema = serde_json::to_string(&schemars::schema_for!(SettingsFile)).unwrap();
        for expected in [
            r#""left""#,
            r#""bottom""#,
            r#""normal""#,
            r#""maximum":800"#,
            "hotkey",
        ] {
            assert!(
                schema.contains(expected),
                "schema lacks {expected}: {schema}"
            );
        }
        assert!(!schema.contains("plugin_places"));
        assert!(!schema.contains("tool_places"));
    }

    #[test]
    fn reads_notification_settings() {
        let read = |text| {
            serde_json::from_str::<SettingsFile>(text)
                .unwrap()
                .notifications
        };
        assert_eq!(read("{}"), NotificationSettings::default());
        assert_eq!(
            read(
                r#"{ "notifications": { "type": "sol", "over_full_screen": true, "during_do_not_disturb": true } }"#
            ),
            NotificationSettings {
                kind: NotificationType::Sol,
                over_full_screen: true,
                during_do_not_disturb: true,
            }
        );
    }

    #[test]
    fn reads_a_tools_own_notification_settings() {
        let file: SettingsFile = serde_json::from_str(
            r#"{ "tools": { "pomodoro": { "notifications": { "type": "sol" } }, "hourly-chime": {} } }"#,
        )
        .unwrap();
        let pomodoro = &file.tools["pomodoro"];
        assert_eq!(
            pomodoro.notifications.map(|n| n.kind),
            Some(NotificationType::Sol)
        );
        assert!(pomodoro.own.is_empty());
        assert_eq!(file.tools["hourly-chime"].notifications, None);
    }

    #[test]
    fn keeps_a_tools_own_keys_beside_sols() {
        let file: SettingsFile = serde_json::from_str(
            r#"{ "tools": { "pomodoro": { "window_type": "popup", "work_minutes": 30 } } }"#,
        )
        .unwrap();
        let pomodoro = &file.tools["pomodoro"];
        assert_eq!(pomodoro.window_type, Some(WindowType::Popup));
        assert_eq!(pomodoro.own["work_minutes"], 30);
        assert!(!pomodoro.own.contains_key("window_type"));
        let text = serde_json::to_string(&file).unwrap();
        assert!(text.contains(r#""work_minutes":30"#), "{text}");
    }

    #[test]
    fn schema_has_each_tools_own_keys() {
        let keys = serde_json::json!({ "work_minutes": { "type": "integer" } });
        let schema = SettingsFile::schema(&[("pomodoro", &keys)]);
        assert_eq!(
            schema["properties"]["tools"]["properties"]["pomodoro"]["allOf"][1]["properties"],
            keys
        );
    }
}
