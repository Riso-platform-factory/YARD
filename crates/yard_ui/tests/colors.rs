use gpui::{App, Hsla, TestAppContext, rgb};
use serde_json::{Value, json};
use std::path::PathBuf;
use theme::ActiveTheme;
use yard_ui::{Color, ColorDefinition, TextColor};

struct TempSettings {
    _dir: tempfile::TempDir,
    file: PathBuf,
}

impl TempSettings {
    fn new(content: &Value) -> Self {
        let dir = tempfile::tempdir().expect("create temp dir");
        let file = dir.path().join("settings.json");
        std::fs::write(&file, content.to_string()).expect("write settings");
        Self { _dir: dir, file }
    }
}

fn boot_with_settings(cx: &mut App, settings: &TempSettings) {
    boot_with_extensions(cx, settings, |_| {});
}

fn boot_with_extensions(cx: &mut App, settings: &TempSettings, register: impl FnOnce(&mut App)) {
    yard_settings::init(cx);
    yard_settings::load(cx, settings.file.clone());
    yard_ui::init(cx);
    yard_ui::register_theme_setting(cx);
    yard_ui::register_accessibility_setting(cx);
    register(cx);
    yard_ui::finish_theme_startup(cx);
}

fn write_setting(cx: &mut TestAppContext, key: &str, value: Value) {
    let task = cx.update(|cx| yard_settings::write_value(cx, "theme", key, value));
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let outcome = slot.borrow_mut().take().expect("write task did not finish");
    assert!(
        matches!(outcome, yard_settings::WriteOutcome::Written),
        "expected Written outcome, got {outcome:?}"
    );
}

fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

#[gpui::test]
fn builtin_keys_read_the_active_theme_and_unknown_ids_are_absent(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    cx.read(|cx| {
        let palette = yard_ui::palette(cx);
        for (key, expected) in [
            ("background", palette.background),
            ("text", palette.text),
            ("border", palette.border),
            ("border_focused", palette.border_focused),
            ("drop_target_background", palette.drop_target),
        ] {
            assert_eq!(yard_ui::color(key, cx), Some(expected), "{key}");
        }
        assert!(yard_ui::color("title_bar_background", cx).is_some());
        assert_eq!(yard_ui::color("no_extension.missing", cx), None);
    });
}

#[gpui::test]
fn content_background_and_foreground_set_theme_colors(cx: &mut TestAppContext) {
    let settings = TempSettings::new(&json!({
        "theme": {
            "mode": "dark",
            "color_customizations": {
                "content_background": "#112233",
                "content_foreground": "#445566"
            }
        }
    }));
    cx.update(|cx| boot_with_settings(cx, &settings));
    cx.read(|cx| {
        assert_eq!(cx.theme().colors().editor_background, hex(0x112233));
        assert_eq!(cx.theme().colors().editor_foreground, hex(0x445566));
        assert_eq!(
            yard_ui::color("content_background", cx),
            Some(hex(0x112233))
        );
        assert_eq!(
            yard_ui::color("content_foreground", cx),
            Some(hex(0x445566))
        );
    });
}

#[gpui::test]
fn legacy_editor_keys_still_set_theme_colors(cx: &mut TestAppContext) {
    let settings = TempSettings::new(&json!({
        "theme": {
            "mode": "dark",
            "color_customizations": {
                "editor_background": "#112233",
                "editor_foreground": "#445566"
            }
        }
    }));
    cx.update(|cx| boot_with_settings(cx, &settings));
    cx.read(|cx| {
        assert_eq!(cx.theme().colors().editor_background, hex(0x112233));
        assert_eq!(cx.theme().colors().editor_foreground, hex(0x445566));
        assert_eq!(yard_ui::color("editor_background", cx), Some(hex(0x112233)));
        assert_eq!(yard_ui::color("editor_foreground", cx), Some(hex(0x445566)));
    });
}

#[gpui::test]
fn both_names_in_one_scope_prefer_content_keys(cx: &mut TestAppContext) {
    let settings = TempSettings::new(&json!({
        "theme": {
            "mode": "dark",
            "color_customizations": {
                "editor_background": "#445566",
                "content_background": "#112233",
                "editor_foreground": "#556677",
                "content_foreground": "#223344",
                "[One Light]": {
                    "editor_background": "#999999",
                    "content_background": "#aa1122",
                    "editor_foreground": "#888888",
                    "content_foreground": "#bb2233"
                }
            }
        }
    }));
    cx.update(|cx| boot_with_settings(cx, &settings));
    cx.read(|cx| {
        assert_eq!(cx.theme().colors().editor_background, hex(0x112233));
        assert_eq!(cx.theme().colors().editor_foreground, hex(0x223344));
        assert_eq!(
            yard_ui::color("content_background", cx),
            Some(hex(0x112233))
        );
        assert_eq!(yard_ui::color("editor_background", cx), Some(hex(0x112233)));
        assert_eq!(
            yard_ui::color("content_foreground", cx),
            Some(hex(0x223344))
        );
        assert_eq!(yard_ui::color("editor_foreground", cx), Some(hex(0x223344)));
    });

    write_setting(cx, "mode", json!("light"));
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "One Light");
        assert_eq!(cx.theme().colors().editor_background, hex(0xaa1122));
        assert_eq!(cx.theme().colors().editor_foreground, hex(0xbb2233));
    });
}

#[gpui::test]
fn scope_precedence_holds_across_old_and_new_names(cx: &mut TestAppContext) {
    // Scoped old name beats global new name.
    let settings = TempSettings::new(&json!({
        "theme": {
            "mode": "dark",
            "color_customizations": {
                "content_background": "#112233",
                "content_foreground": "#223344",
                "[One Dark]": {
                    "editor_background": "#aa1122",
                    "editor_foreground": "#bb2233"
                }
            }
        }
    }));
    cx.update(|cx| boot_with_settings(cx, &settings));
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "One Dark");
        assert_eq!(cx.theme().colors().editor_background, hex(0xaa1122));
        assert_eq!(cx.theme().colors().editor_foreground, hex(0xbb2233));
    });

    write_setting(cx, "mode", json!("light"));
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "One Light");
        assert_eq!(cx.theme().colors().editor_background, hex(0x112233));
        assert_eq!(cx.theme().colors().editor_foreground, hex(0x223344));
    });

    // Scoped new name beats global old name.
    write_setting(
        cx,
        "color_customizations",
        json!({
            "editor_background": "#112233",
            "editor_foreground": "#223344",
            "[One Dark]": {
                "content_background": "#cc3344",
                "content_foreground": "#dd4455"
            }
        }),
    );
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "One Light");
        assert_eq!(cx.theme().colors().editor_background, hex(0x112233));
        assert_eq!(cx.theme().colors().editor_foreground, hex(0x223344));
    });

    write_setting(cx, "mode", json!("dark"));
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "One Dark");
        assert_eq!(cx.theme().colors().editor_background, hex(0xcc3344));
        assert_eq!(cx.theme().colors().editor_foreground, hex(0xdd4455));
    });
}

#[gpui::test]
fn color_lookup_and_token_registration_accept_both_names(cx: &mut TestAppContext) {
    let settings = TempSettings::new(&json!({
        "theme": {
            "mode": "dark",
            "color_customizations": {}
        }
    }));
    cx.update(|cx| {
        boot_with_extensions(cx, &settings, |cx| {
            let owner = yard_ui::claim_color_namespace(cx, "sample").expect("claim sample");
            yard_ui::register_colors(
                cx,
                &owner,
                &[
                    ColorDefinition::new("legacy_bg", "Legacy background ref")
                        .light(Color::Token("editor_background"))
                        .dark(Color::Token("editor_background")),
                    ColorDefinition::new("content_bg", "Content background ref")
                        .light(Color::Token("content_background"))
                        .dark(Color::Token("content_background")),
                    ColorDefinition::new("legacy_fg", "Legacy foreground ref")
                        .light(Color::Token("editor_foreground"))
                        .dark(Color::Token("editor_foreground")),
                    ColorDefinition::new("content_fg", "Content foreground ref")
                        .light(Color::Token("content_foreground"))
                        .dark(Color::Token("content_foreground")),
                ],
            );
        });
    });

    cx.read(|cx| {
        let bg = cx.theme().colors().editor_background;
        let fg = cx.theme().colors().editor_foreground;
        assert_eq!(yard_ui::color("editor_background", cx), Some(bg));
        assert_eq!(yard_ui::color("content_background", cx), Some(bg));
        assert_eq!(yard_ui::color("editor_foreground", cx), Some(fg));
        assert_eq!(yard_ui::color("content_foreground", cx), Some(fg));
        assert_eq!(yard_ui::color("sample.legacy_bg", cx), Some(bg));
        assert_eq!(yard_ui::color("sample.content_bg", cx), Some(bg));
        assert_eq!(yard_ui::color("sample.legacy_fg", cx), Some(fg));
        assert_eq!(yard_ui::color("sample.content_fg", cx), Some(fg));
    });

    write_setting(
        cx,
        "color_customizations",
        json!({
            "content_background": "#123456",
            "content_foreground": "#654321"
        }),
    );
    cx.read(|cx| {
        assert_eq!(yard_ui::color("editor_background", cx), Some(hex(0x123456)));
        assert_eq!(
            yard_ui::color("content_background", cx),
            Some(hex(0x123456))
        );
        assert_eq!(yard_ui::color("editor_foreground", cx), Some(hex(0x654321)));
        assert_eq!(
            yard_ui::color("content_foreground", cx),
            Some(hex(0x654321))
        );
        assert_eq!(yard_ui::color("sample.legacy_bg", cx), Some(hex(0x123456)));
        assert_eq!(yard_ui::color("sample.content_bg", cx), Some(hex(0x123456)));
        assert_eq!(yard_ui::color("sample.legacy_fg", cx), Some(hex(0x654321)));
        assert_eq!(yard_ui::color("sample.content_fg", cx), Some(hex(0x654321)));
    });
}

#[gpui::test]
fn theme_color_schema_lists_content_keys_and_omits_legacy_names(cx: &mut TestAppContext) {
    let settings = TempSettings::new(&json!({}));
    cx.update(|cx| boot_with_settings(cx, &settings));
    cx.read(|cx| {
        let schema = yard_settings::json_schema(cx);
        let field = &schema["properties"]["theme"]["properties"]["color_customizations"];
        let properties = field["properties"]
            .as_object()
            .expect("color_customizations.properties");
        assert!(properties.contains_key("content_background"));
        assert!(properties.contains_key("content_foreground"));
        assert!(!properties.contains_key("editor_background"));
        assert!(!properties.contains_key("editor_foreground"));

        let scope_props = field["patternProperties"][r"^\[[\s\S]+\]$"]["properties"]
            .as_object()
            .expect("scoped color_customizations properties");
        assert!(scope_props.contains_key("content_background"));
        assert!(scope_props.contains_key("content_foreground"));
        assert!(!scope_props.contains_key("editor_background"));
        assert!(!scope_props.contains_key("editor_foreground"));
        assert_eq!(field["additionalProperties"]["type"], "string");
    });
}

const STATUS_KEYS: &[&str] = &[
    "error",
    "error_background",
    "error_border",
    "warning",
    "warning_background",
    "warning_border",
    "success",
    "success_background",
    "success_border",
    "info",
    "info_background",
    "info_border",
];

fn status_field(cx: &App, key: &str) -> Hsla {
    let status = cx.theme().status();
    match key {
        "error" => status.error,
        "error_background" => status.error_background,
        "error_border" => status.error_border,
        "warning" => status.warning,
        "warning_background" => status.warning_background,
        "warning_border" => status.warning_border,
        "success" => status.success,
        "success_background" => status.success_background,
        "success_border" => status.success_border,
        "info" => status.info,
        "info_background" => status.info_background,
        "info_border" => status.info_border,
        other => panic!("unexpected status key {other}"),
    }
}

#[gpui::test]
fn status_keys_read_the_active_theme_in_dark_and_light_modes(cx: &mut TestAppContext) {
    let settings = TempSettings::new(&json!({ "theme": { "mode": "dark" } }));
    cx.update(|cx| boot_with_settings(cx, &settings));
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "One Dark");
        for &key in STATUS_KEYS {
            assert_eq!(
                yard_ui::color(key, cx),
                Some(status_field(cx, key)),
                "dark {key}"
            );
        }
    });

    write_setting(cx, "mode", json!("light"));
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "One Light");
        for &key in STATUS_KEYS {
            assert_eq!(
                yard_ui::color(key, cx),
                Some(status_field(cx, key)),
                "light {key}"
            );
        }
    });
}

#[gpui::test]
fn status_key_overrides_apply_globally_and_per_theme_and_restore(cx: &mut TestAppContext) {
    let settings = TempSettings::new(&json!({ "theme": { "mode": "dark" } }));
    cx.update(|cx| boot_with_settings(cx, &settings));
    let dark_error = cx.read(|cx| cx.theme().status().error);
    let dark_warning_bg = cx.read(|cx| cx.theme().status().warning_background);
    assert_eq!(cx.read(|cx| TextColor::Error.hsla(cx)), dark_error);

    write_setting(
        cx,
        "color_customizations",
        json!({
            "error": "#aa1122",
            "warning_background": "#223344"
        }),
    );
    cx.read(|cx| {
        assert_eq!(yard_ui::color("error", cx), Some(hex(0xaa1122)));
        assert_eq!(cx.theme().status().error, hex(0xaa1122));
        assert_eq!(TextColor::Error.hsla(cx), hex(0xaa1122));
        assert_eq!(
            yard_ui::color("warning_background", cx),
            Some(hex(0x223344))
        );
        assert_eq!(cx.theme().status().warning_background, hex(0x223344));
    });

    write_setting(
        cx,
        "color_customizations",
        json!({
            "error": "#aa1122",
            "warning_background": "#223344",
            "[One Dark]": {
                "error": "#cc4455"
            }
        }),
    );
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "One Dark");
        assert_eq!(yard_ui::color("error", cx), Some(hex(0xcc4455)));
        assert_eq!(cx.theme().status().error, hex(0xcc4455));
        assert_eq!(TextColor::Error.hsla(cx), hex(0xcc4455));
    });

    // Switching themes leaves the One Dark scope so the global override applies.
    write_setting(cx, "mode", json!("light"));
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "One Light");
        assert_eq!(yard_ui::color("error", cx), Some(hex(0xaa1122)));
        assert_eq!(cx.theme().status().error, hex(0xaa1122));
        assert_eq!(TextColor::Error.hsla(cx), hex(0xaa1122));
        assert_eq!(
            yard_ui::color("warning_background", cx),
            Some(hex(0x223344))
        );
        assert_eq!(cx.theme().status().warning_background, hex(0x223344));
    });

    write_setting(cx, "mode", json!("dark"));
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "One Dark");
        assert_eq!(yard_ui::color("error", cx), Some(hex(0xcc4455)));
        assert_eq!(cx.theme().status().error, hex(0xcc4455));
        assert_eq!(TextColor::Error.hsla(cx), hex(0xcc4455));
    });

    write_setting(cx, "color_customizations", json!({}));
    cx.read(|cx| {
        assert_eq!(yard_ui::color("error", cx), Some(dark_error));
        assert_eq!(cx.theme().status().error, dark_error);
        assert_eq!(TextColor::Error.hsla(cx), dark_error);
        assert_eq!(
            yard_ui::color("warning_background", cx),
            Some(dark_warning_bg)
        );
        assert_eq!(cx.theme().status().warning_background, dark_warning_bg);
    });
}

#[gpui::test]
fn registered_color_referencing_status_key_follows_theme_and_override(cx: &mut TestAppContext) {
    let settings = TempSettings::new(&json!({
        "theme": {
            "mode": "dark",
            "color_customizations": {}
        }
    }));
    cx.update(|cx| {
        boot_with_extensions(cx, &settings, |cx| {
            let owner = yard_ui::claim_color_namespace(cx, "sample").expect("claim sample");
            yard_ui::register_colors(
                cx,
                &owner,
                &[
                    ColorDefinition::new("warn", "Warning token alias")
                        .light(Color::Token("warning"))
                        .dark(Color::Token("warning")),
                    ColorDefinition::new("error_bg", "Error background token alias")
                        .light(Color::Token("error_background"))
                        .dark(Color::Token("error_background")),
                ],
            );
        });
    });

    let dark_warning = cx.read(|cx| cx.theme().status().warning);
    let dark_error_bg = cx.read(|cx| cx.theme().status().error_background);
    cx.read(|cx| {
        assert_eq!(yard_ui::color("sample.warn", cx), Some(dark_warning));
        assert_eq!(yard_ui::color("sample.error_bg", cx), Some(dark_error_bg));
    });

    write_setting(
        cx,
        "color_customizations",
        json!({
            "warning": "#dd8800",
            "error_background": "#331111"
        }),
    );
    cx.read(|cx| {
        assert_eq!(yard_ui::color("sample.warn", cx), Some(hex(0xdd8800)));
        assert_eq!(yard_ui::color("sample.error_bg", cx), Some(hex(0x331111)));
    });

    write_setting(
        cx,
        "color_customizations",
        json!({
            "warning": "#dd8800",
            "[One Dark]": {
                "warning": "#eeaa22"
            }
        }),
    );
    cx.read(|cx| {
        assert_eq!(yard_ui::color("sample.warn", cx), Some(hex(0xeeaa22)));
        assert_eq!(yard_ui::color("sample.error_bg", cx), Some(dark_error_bg));
    });

    write_setting(cx, "mode", json!("light"));
    cx.read(|cx| {
        assert_eq!(yard_ui::color("sample.warn", cx), Some(hex(0xdd8800)));
    });

    write_setting(cx, "color_customizations", json!({}));
    cx.read(|cx| {
        assert_eq!(
            yard_ui::color("sample.warn", cx),
            Some(cx.theme().status().warning)
        );
        assert_eq!(
            yard_ui::color("sample.error_bg", cx),
            Some(cx.theme().status().error_background)
        );
    });
}

#[gpui::test]
fn theme_color_schema_lists_status_keys(cx: &mut TestAppContext) {
    let settings = TempSettings::new(&json!({}));
    cx.update(|cx| boot_with_settings(cx, &settings));
    cx.read(|cx| {
        let schema = yard_settings::json_schema(cx);
        let field = &schema["properties"]["theme"]["properties"]["color_customizations"];
        let properties = field["properties"]
            .as_object()
            .expect("color_customizations.properties");
        let scope_props = field["patternProperties"][r"^\[[\s\S]+\]$"]["properties"]
            .as_object()
            .expect("scoped color_customizations properties");
        for &key in STATUS_KEYS {
            assert!(
                properties.contains_key(key),
                "top-level schema missing {key}"
            );
            assert!(scope_props.contains_key(key), "scoped schema missing {key}");
        }
    });
}
