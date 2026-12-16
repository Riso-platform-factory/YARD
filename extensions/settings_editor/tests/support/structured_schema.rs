#![allow(dead_code)]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

type NullableList = Vec<Option<String>>;
type NullableMap = BTreeMap<String, Option<String>>;

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
pub struct Advanced {
    #[schemars(range(min = 1, max = 100))]
    pub width: u32,
    pub height: u32,
    pub caption: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
pub struct SchemaSample {
    #[schemars(range(min = 1, max = 100))]
    pub ordinary: u32,
    pub advanced: Advanced,
    pub nullable_list: NullableList,
    pub nullable_map: NullableMap,
    pub numbers: Vec<u32>,
    pub number_map: BTreeMap<String, u32>,
    /// Choose an allowed mode.
    pub modes: Vec<String>,
}
impl Default for SchemaSample {
    fn default() -> Self {
        Self {
            ordinary: 50,
            advanced: Advanced {
                width: 50,
                height: 20,
                caption: None,
            },
            nullable_list: vec![None],
            nullable_map: BTreeMap::from([("initial".into(), None)]),
            numbers: vec![50],
            number_map: BTreeMap::new(),
            modes: vec!["allowed".into()],
        }
    }
}
impl yard_settings::Settings for SchemaSample {
    const KEY: &'static str = "schema_probe";
    fn validate(&self) -> Result<(), &'static str> {
        if self.modes.iter().any(|mode| mode == "refused") {
            Err("Choose an allowed mode.")
        } else {
            Ok(())
        }
    }
}
pub fn register(cx: &mut gpui::App) {
    yard_shell::Extension::new(cx, "schema_probe")
        .unwrap()
        .register_editable_settings::<SchemaSample>(cx);
    yard_settings::update_described_schema::<SchemaSample>(cx, |schema| {
        let properties = schema
            .as_object_mut()
            .unwrap()
            .get_mut("properties")
            .unwrap();
        properties["modes"]["items"] = serde_json::json!({
            "type":"string", "enum":["allowed", "refused"]
        });
        let number = serde_json::json!({"type":"integer", "minimum":1, "maximum":100});
        properties["numbers"]["items"] = number.clone();
        properties["number_map"]["additionalProperties"] = number;
        true
    });
}
