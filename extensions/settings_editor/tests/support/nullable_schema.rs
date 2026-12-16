use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
type EnumList = Vec<Option<Mode>>;
type EnumMap = BTreeMap<String, Option<Mode>>;
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Light,
    Dark,
}
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
pub struct Advanced {
    pub mode: Option<Mode>,
}
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
pub struct Nullable {
    pub advanced: Advanced,
    pub enum_list: EnumList,
    pub enum_map: EnumMap,
}
impl Default for Nullable {
    fn default() -> Self {
        Self {
            advanced: Advanced {
                mode: Some(Mode::Dark),
            },
            enum_list: vec![Some(Mode::Light)],
            enum_map: BTreeMap::from([("initial".into(), Some(Mode::Dark))]),
        }
    }
}
impl yard_settings::Settings for Nullable {
    const KEY: &'static str = "enum_probe";
}
pub fn register(cx: &mut gpui::App) {
    yard_shell::Extension::new(cx, "enum_probe")
        .unwrap()
        .register_editable_settings::<Nullable>(cx);
}
