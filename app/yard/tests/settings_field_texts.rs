use gpui::TestAppContext;
use serde_json::Value;
use std::{collections::HashSet, fs};
use yard_test::TestApp;

fn non_empty_text(catalog: &Value, key: &str) -> bool {
    catalog
        .get(key)
        .and_then(Value::as_str)
        .is_some_and(|text| !text.trim().is_empty())
}

fn boot_schema(cx: &mut TestAppContext) -> Value {
    let mut builder = TestApp::builder().application(yard::startup::application());
    for &(name, init) in yard::startup::EXTENSIONS {
        builder = builder.extension(name, init);
    }
    let app = builder.boot(cx);
    cx.run_until_parked();

    let schema_path = app
        .paths()
        .settings_file()
        .with_file_name("settings.schema.json");
    serde_json::from_str(
        &fs::read_to_string(&schema_path)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", schema_path.display())),
    )
    .expect("valid settings.schema.json")
}

fn decode_fragment(fragment: &str) -> Option<String> {
    let mut bytes = fragment.bytes();
    let mut decoded = Vec::with_capacity(fragment.len());
    while let Some(byte) = bytes.next() {
        decoded.push(if byte == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            (high * 16 + low) as u8
        } else {
            byte
        });
    }
    String::from_utf8(decoded).ok()
}

fn resolve_schema<'a>(root: &'a Value, mut schema: &'a Value) -> Option<(&'a Value, bool)> {
    let mut nullable = false;
    let mut visited = HashSet::new();
    loop {
        if let Some(reference) = schema.get("$ref") {
            let pointer = decode_fragment(reference.as_str()?.strip_prefix('#')?)?;
            if !visited.insert(pointer.clone()) {
                return None;
            }
            schema = root.pointer(&pointer)?;
        } else if let Some(all_of) = schema.get("allOf") {
            let [only] = all_of.as_array()?.as_slice() else {
                return None;
            };
            schema = only;
        } else if let Some(any_of) = schema.get("anyOf").or_else(|| {
            schema.get("oneOf").filter(|branches| {
                branches.as_array().is_some_and(|branches| {
                    branches.len() == 2 && branches.iter().any(|branch| branch["type"] == "null")
                })
            })
        }) {
            let [first, second] = any_of.as_array()?.as_slice() else {
                return None;
            };
            schema = match (first["type"].as_str(), second["type"].as_str()) {
                (Some("null"), _) => second,
                (_, Some("null")) => first,
                _ => return None,
            };
            nullable = true;
        } else {
            break;
        }
    }
    Some((schema, nullable))
}

fn string_branch_values(root: &Value, schema: &Value) -> Option<Vec<String>> {
    let (schema, nullable) = resolve_schema(root, schema)?;
    if nullable || schema["type"] != "string" {
        return None;
    }
    if let Some(value) = schema.get("const") {
        Some(vec![value.as_str()?.to_owned()])
    } else {
        schema["enum"]
            .as_array()?
            .iter()
            .map(|value| value.as_str().map(str::to_owned))
            .collect()
    }
}

fn string_choices(root: &Value, schema: &Value) -> Vec<String> {
    let Some((schema, mut nullable)) = resolve_schema(root, schema) else {
        return Vec::new();
    };
    if let Some(branches) = schema.get("oneOf").and_then(Value::as_array) {
        if branches.is_empty() {
            return Vec::new();
        }
        let mut values = Vec::new();
        for branch in branches {
            let Some(branch_values) = string_branch_values(root, branch) else {
                return Vec::new();
            };
            values.extend(branch_values);
        }
        return values;
    }
    let is_string = match &schema["type"] {
        Value::String(name) => name == "string",
        Value::Array(types) => match types.as_slice() {
            [first, second] => {
                nullable = true;
                matches!(
                    (first.as_str(), second.as_str()),
                    (Some("null"), Some("string")) | (Some("string"), Some("null"))
                )
            }
            _ => false,
        },
        _ => false,
    };
    if !is_string {
        return Vec::new();
    }
    schema["enum"]
        .as_array()
        .and_then(|options| {
            options
                .iter()
                .filter(|value| !(nullable && value.is_null()))
                .map(|value| value.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
        })
        .unwrap_or_default()
}

#[gpui::test]
fn every_platform_described_setting_field_has_title_and_help_in_both_catalogs(
    cx: &mut TestAppContext,
) {
    let en: Value = serde_json::from_str(include_str!(
        "../../../extensions/settings_editor/locales/en.json"
    ))
    .unwrap();
    let vi: Value = serde_json::from_str(include_str!(
        "../../../extensions/settings_editor/locales/vi.json"
    ))
    .unwrap();

    let root = boot_schema(cx);
    let sections = root["properties"]
        .as_object()
        .expect("settings.schema.json top-level properties");
    assert!(
        sections.keys().any(|key| key != "$schema"),
        "expected a full application to register described settings sections"
    );

    let mut missing = Vec::new();
    for (section_key, section_schema) in sections {
        if section_key == "$schema" {
            continue;
        }
        let Some(properties) = section_schema["properties"].as_object() else {
            continue;
        };
        for (field, schema) in properties {
            let path = format!("{section_key}.{field}");
            if let Some(title_key) = schema["x-yard-title"].as_str() {
                for locale in ["en", "vi"] {
                    cx.update(|cx| yard_i18n::set_system_locale_for_tests(cx, Some(locale)));
                    let ok = cx.read(|cx| {
                        yard_i18n::try_t(cx, title_key).is_some_and(|s| !s.trim().is_empty())
                    });
                    if !ok {
                        missing.push(format!("{path} title ({locale}): {title_key}"));
                    }
                }
            } else {
                let title_key = format!("field.{section_key}.{field}");
                if !non_empty_text(&en, &title_key) {
                    missing.push(format!("{path} title (en): settings_editor.{title_key}"));
                }
                if !non_empty_text(&vi, &title_key) {
                    missing.push(format!("{path} title (vi): settings_editor.{title_key}"));
                }
            }

            if let Some(help_key) = schema["x-yard-help"].as_str() {
                for locale in ["en", "vi"] {
                    cx.update(|cx| yard_i18n::set_system_locale_for_tests(cx, Some(locale)));
                    let ok = cx.read(|cx| {
                        yard_i18n::try_t(cx, help_key).is_some_and(|s| !s.trim().is_empty())
                    });
                    if !ok {
                        missing.push(format!("{path} help ({locale}): {help_key}"));
                    }
                }
            } else {
                let help_key = format!("help.{section_key}.{field}");
                if !non_empty_text(&en, &help_key) {
                    missing.push(format!("{path} help (en): settings_editor.{help_key}"));
                }
                if !non_empty_text(&vi, &help_key) {
                    missing.push(format!("{path} help (vi): settings_editor.{help_key}"));
                }
            }
        }
    }

    assert!(
        missing.is_empty(),
        "described setting fields missing title or help text:\n{}",
        missing.join("\n")
    );
}

#[gpui::test]
fn every_platform_described_choice_value_has_option_text_in_both_catalogs(cx: &mut TestAppContext) {
    let en: Value = serde_json::from_str(include_str!(
        "../../../extensions/settings_editor/locales/en.json"
    ))
    .unwrap();
    let vi: Value = serde_json::from_str(include_str!(
        "../../../extensions/settings_editor/locales/vi.json"
    ))
    .unwrap();

    let root = boot_schema(cx);
    let sections = root["properties"]
        .as_object()
        .expect("settings.schema.json top-level properties");
    let mut missing = Vec::new();
    for (section_key, section_schema) in sections {
        if section_key == "$schema" {
            continue;
        }
        let Some(properties) = section_schema["properties"].as_object() else {
            continue;
        };
        for (field, schema) in properties {
            for value in string_choices(&root, schema) {
                let key = format!("option.{section_key}.{field}.{value}");
                if !non_empty_text(&en, &key) {
                    missing.push(format!(
                        "{section_key}.{field}={value} (en): settings_editor.{key}"
                    ));
                }
                if !non_empty_text(&vi, &key) {
                    missing.push(format!(
                        "{section_key}.{field}={value} (vi): settings_editor.{key}"
                    ));
                }
            }
        }
    }

    assert!(
        missing.is_empty(),
        "described choice values missing option text:\n{}",
        missing.join("\n")
    );
}
