use crate::Extension;
use gpui::App;
use schemars::JsonSchema;
use serde::Serialize;
use yard_settings::Settings;

impl Extension {
    /// Registers and describes the section `T`, whose key must be this extension's name.
    pub fn register_editable_settings<T: Settings + Serialize + JsonSchema>(&self, cx: &mut App) {
        if T::KEY == self.name {
            yard_settings::register_described::<T>(cx);
        } else {
            self.register_settings::<T>(cx);
        }
    }
}

/// Enablement overrides for compiled extensions.
#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(transparent)]
pub struct ExtensionSettings(pub std::collections::BTreeMap<String, serde_json::Value>);
impl yard_settings::Settings for ExtensionSettings {
    const KEY: &'static str = "extensions";
}
impl ExtensionSettings {
    pub fn is_off(&self, name: &str) -> bool {
        self.0.get(name).and_then(serde_json::Value::as_bool) == Some(false)
    }
}
pub(crate) fn describe_extension(cx: &mut App, name: &str) {
    if !yard_settings::is_initialized(cx) {
        return;
    }
    yard_settings::register_described::<ExtensionSettings>(cx);
    yard_settings::describe::<ExtensionSettings>(cx);
    yard_settings::update_described_schema::<ExtensionSettings>(cx, |schema| {
        let mut properties = schema
            .get("properties")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        // The name is data: its texts come from the extension's own catalog.
        properties[name] = serde_json::json!({
            "type": "boolean",
            "default": true,
            "description": name,
            "x-yard-title": format!("{name}.title"),
            "x-yard-help": format!("{name}.description"),
        });
        schema.insert("properties".into(), properties);
        schema.insert("x-yard-page".into(), serde_json::json!("extensions"));
        true
    });
}
