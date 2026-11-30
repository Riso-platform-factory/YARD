use gpui::{App, Global};
use serde_json::{Map, Value, json};

use crate::{ThemeAppearance, theme_list, theme_setting::ThemeSettings};

/// Finalizes extension color registration and describes the theme section.
pub fn describe_theme_settings(cx: &mut App) {
    crate::colors::finish_registration(cx);
    let colors = crate::colors::customizations_schema(cx);
    let (dark, light) = names(cx);
    let icons = crate::icon_registry::product_icon_theme_names(cx);
    yard_settings::describe_with_schema::<ThemeSettings>(cx, |schema| {
        if let Some(Value::Object(properties)) = schema.get_mut("properties") {
            properties.insert("color_customizations".into(), colors);
            suggest_names(properties, dark, light);
            if let Some(Value::Object(schema)) = properties.get_mut("product_icon_theme") {
                schema.insert("enum".into(), json!(icons));
            }
        }
    });
}

/// Published after the theme names suggested by the settings schema change.
pub struct ThemeSuggestionsChanged;
impl Global for ThemeSuggestionsChanged {}

pub(crate) fn refresh_theme_suggestions(cx: &mut App) {
    let (dark, light) = names(cx);
    let changed = yard_settings::update_described_schema::<ThemeSettings>(cx, |schema| {
        if let Some(Value::Object(properties)) = schema.get_mut("properties") {
            return suggest_names(properties, dark, light);
        }
        false
    });
    if changed {
        cx.set_global(ThemeSuggestionsChanged);
    }
}

fn names(cx: &App) -> (Vec<String>, Vec<String>) {
    let mut dark = Vec::new();
    let mut light = Vec::new();
    for theme in theme_list(cx) {
        match theme.appearance {
            ThemeAppearance::Dark => dark.push(theme.name.to_string()),
            ThemeAppearance::Light => light.push(theme.name.to_string()),
        }
    }
    (dark, light)
}

fn suggest_names(
    properties: &mut Map<String, Value>,
    dark: Vec<String>,
    light: Vec<String>,
) -> bool {
    let mut changed = false;
    for (field, names) in [("dark", dark), ("light", light)] {
        if let Some(Value::Object(schema)) = properties.get_mut(field) {
            // JSON Schema tools can offer explicit names while the string branch
            // also accepts a theme that has yet to be installed.
            if names.is_empty() {
                changed |= schema.remove("anyOf").is_some();
            } else {
                let suggestions = json!([{"enum": names}, {"type": "string"}]);
                if schema.get("anyOf") != Some(&suggestions) {
                    schema.insert("anyOf".into(), suggestions);
                    changed = true;
                }
            }
        }
    }
    changed
}
