//! Sol's tools.

use std::collections::BTreeMap;

use serde_json::Value;
use sol_core::Tool;

mod browser;
mod hourly_chime;
mod pomodoro;
mod scratchpad;

/// Every tool, in list order, each with its part of the last `state.json`.
pub fn all(saved: &BTreeMap<String, Value>) -> Vec<Tool> {
    vec![
        scratchpad::tool(),
        pomodoro::tool(),
        browser::tool(saved.get("browser")),
        hourly_chime::tool(),
    ]
}
