use gpui::{App, SharedString};
use serde_json::Value;
use yard_i18n::t;
use yard_settings::DescribedSection;

use super::field_title;

pub(super) fn option_label(section: &str, field: &str, value: &str, cx: &App) -> SharedString {
    match (section, field, value) {
        ("theme", "mode", "system") => t(cx, "settings_editor.option.theme.mode.system"),
        ("theme", "mode", "dark") => t(cx, "settings_editor.option.theme.mode.dark"),
        ("theme", "mode", "light") => t(cx, "settings_editor.option.theme.mode.light"),
        _ => value.to_owned().into(),
    }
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
    match section.key {
        "language" => t(cx, "settings_editor.section.language"),
        "network" => t(cx, "settings_editor.section.network"),
        "updates" => t(cx, "settings_editor.section.updates"),
        "theme" => t(cx, "settings_editor.section.theme"),
        _ if section.title.as_str() == section.key => field_title(section.key).into(),
        _ => section.title.clone(),
    }
}

pub(super) fn localized_field_title(section: &str, field: &str, cx: &App) -> SharedString {
    if section == "extensions" {
        return yard_i18n::try_t(cx, &format!("{field}.title"))
            .unwrap_or_else(|| field.to_owned().into());
    }
    match (section, field) {
        ("language", "locale") => t(cx, "settings_editor.field.language.locale"),
        ("network", "proxy") => t(cx, "settings_editor.field.network.proxy"),
        ("network", "no_proxy") => t(cx, "settings_editor.field.network.no_proxy"),
        ("updates", "automatic") => t(cx, "settings_editor.field.updates.automatic"),
        ("theme", "mode") => t(cx, "settings_editor.field.theme.mode"),
        ("theme", "dark") => t(cx, "settings_editor.field.theme.dark"),
        ("theme", "light") => t(cx, "settings_editor.field.theme.light"),
        ("theme", "ui_font_family") => t(cx, "settings_editor.field.theme.ui_font_family"),
        ("theme", "ui_font_size") => t(cx, "settings_editor.field.theme.ui_font_size"),
        ("theme", "ui_density") => t(cx, "settings_editor.field.theme.ui_density"),
        _ => yard_i18n::try_t(cx, &format!("{section}.settings.{field}.title"))
            .unwrap_or_else(|| field_title(field).into()),
    }
}

pub(super) fn field_help(
    section: &str,
    field: &str,
    schema: &Value,
    cx: &App,
) -> Option<SharedString> {
    if section == "extensions" {
        return yard_i18n::try_t(cx, &format!("{field}.description"))
            .or_else(|| Some(field.to_owned().into()));
    }
    Some(match (section, field) {
        ("language", "locale") => t(cx, "settings_editor.help.language.locale"),
        ("network", "proxy") => t(cx, "settings_editor.help.network.proxy"),
        ("network", "no_proxy") => t(cx, "settings_editor.help.network.no_proxy"),
        ("updates", "automatic") => t(cx, "settings_editor.help.updates.automatic"),
        ("theme", "mode") => t(cx, "settings_editor.help.theme.mode"),
        ("theme", "dark") => t(cx, "settings_editor.help.theme.dark"),
        ("theme", "light") => t(cx, "settings_editor.help.theme.light"),
        ("theme", "ui_font_family") => t(cx, "settings_editor.help.theme.ui_font_family"),
        ("theme", "ui_font_size") => t(cx, "settings_editor.help.theme.ui_font_size"),
        ("theme", "ui_density") => t(cx, "settings_editor.help.theme.ui_density"),
        _ => yard_i18n::try_t(cx, &format!("{section}.settings.{field}.help")).or_else(|| {
            schema["description"]
                .as_str()
                .map(|help| help.to_owned().into())
        })?,
    })
}
