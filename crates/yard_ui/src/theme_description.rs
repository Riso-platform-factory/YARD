use gpui::App;

/// Finalizes extension color registration and describes the theme section.
pub fn describe_theme_settings(cx: &mut App) {
    // TODO(settings-ui): Offer theme names and fonts as schema choices. Patch the runtime-known names into the schema as enums.
    crate::colors::finish_registration(cx);
    let colors = crate::colors::customizations_schema(cx);
    yard_settings::describe_with_schema::<crate::theme_setting::ThemeSettings>(cx, |schema| {
        if let Some(serde_json::Value::Object(properties)) = schema.get_mut("properties") {
            properties.insert("color_customizations".into(), colors);
        }
    });
}
