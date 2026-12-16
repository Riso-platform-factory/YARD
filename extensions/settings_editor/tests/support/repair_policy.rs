#![allow(dead_code)]

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;

// Deliberately keep the unlocked field first: section repair must authorize
// actual targets rather than borrowing this field's authorization.
#[derive(Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
pub struct DarkFirst {
    pub dark: String,
    pub mode: String,
    pub ui_font_size: u32,
}
impl yard_settings::Settings for DarkFirst {
    const KEY: &'static str = "theme";
}

#[derive(Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
pub struct ModeFirst {
    pub mode: String,
    pub dark: String,
    pub ui_font_size: u32,
}
impl yard_settings::Settings for ModeFirst {
    const KEY: &'static str = "theme";
}

pub struct Source;
impl yard_settings::PolicySource for Source {
    fn name(&self) -> &'static str {
        "repair-test"
    }
    fn read(&self) -> yard_settings::PolicyRead {
        yard_settings::PolicyRead::Loaded(BTreeMap::from([("ThemeMode".into(), json!("dark"))]))
    }
}
