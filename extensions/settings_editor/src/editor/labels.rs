use gpui::{App, SharedString};
use serde_json::Value;
use yard_i18n::{t, try_t};
use yard_settings::DescribedSection;

use super::{field_title, fields::SYSTEM_FONT};

pub(super) fn option_label(section: &str, field: &str, value: &str, cx: &App) -> SharedString {
    if section == "theme"
        && matches!(field, "ui_font_family" | "code_font_family")
        && value == SYSTEM_FONT
    {
        return t(cx, "settings_editor.font.system");
    }
    try_t(
        cx,
        &format!("settings_editor.option.{section}.{field}.{value}"),
    )
    .unwrap_or_else(|| value.to_owned().into())
}

pub(super) fn value_label(section: &str, field: &str, value: &Value, cx: &App) -> SharedString {
    match value {
        Value::Bool(true) => t(cx, "settings_editor.value.on"),
        Value::Bool(false) => t(cx, "settings_editor.value.off"),
        Value::String(value) => option_label(section, field, value, cx),
        _ => value.to_string().into(),
    }
}

pub(super) fn section_title(section: &DescribedSection, cx: &App) -> SharedString {
    try_t(cx, &format!("settings_editor.section.{}", section.key)).unwrap_or_else(|| {
        if section.title.as_str() == section.key {
            field_title(section.key).into()
        } else {
            section.title.clone()
        }
    })
}

pub(super) fn localized_field_title(
    section: &str,
    field: &str,
    schema: &Value,
    cx: &App,
) -> SharedString {
    if let Some(key) = schema["x-yard-title"].as_str() {
        return try_t(cx, key).unwrap_or_else(|| field.to_owned().into());
    }
    try_t(cx, &format!("settings_editor.field.{section}.{field}"))
        .or_else(|| try_t(cx, &format!("{section}.settings.{field}.title")))
        .unwrap_or_else(|| field_title(field).into())
}

pub(super) fn field_help(
    section: &str,
    field: &str,
    schema: &Value,
    cx: &App,
) -> Option<SharedString> {
    schema["x-yard-help"]
        .as_str()
        .and_then(|key| try_t(cx, key))
        .or_else(|| try_t(cx, &format!("settings_editor.help.{section}.{field}")))
        .or_else(|| try_t(cx, &format!("{section}.settings.{field}.help")))
        .or_else(|| {
            schema["description"]
                .as_str()
                .map(|help| help.to_owned().into())
        })
}
