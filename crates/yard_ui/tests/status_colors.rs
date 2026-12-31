//! Tests for `TextColor::Info` and `yard_ui::accent_color`.

use gpui::{App, Hsla, Rgba, TestAppContext, rgb};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};
use theme::{AccentColors, ActiveTheme as _};
use yard_ui::{TextColor, accent_color};

struct TempHome {
    _dir: tempfile::TempDir,
    settings: PathBuf,
    themes: PathBuf,
}

impl TempHome {
    fn new(settings: &Value) -> Self {
        let dir = tempfile::tempdir().expect("create temp dir");
        let settings_path = dir.path().join("settings.json");
        let themes_dir = dir.path().join("themes");
        fs::create_dir_all(&themes_dir).expect("create themes dir");
        fs::write(&settings_path, settings.to_string()).expect("write settings");
        Self {
            _dir: dir,
            settings: settings_path,
            themes: themes_dir,
        }
    }

    fn add_theme(&self, name: &str, content: &Value) {
        fs::write(self.themes.join(name), content.to_string()).expect("write theme");
    }
}

fn boot(cx: &mut App, home: &TempHome, expected_themes: usize) {
    yard_settings::init(cx);
    yard_settings::load(cx, home.settings.clone());
    yard_ui::init(cx);
    if expected_themes > 0 {
        assert_eq!(yard_ui::load_user_themes(cx, &home.themes), expected_themes);
    }
    yard_ui::register_theme_setting(cx);
    yard_ui::register_accessibility_setting(cx);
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

fn hsla_bytes(color: Hsla) -> [u8; 4] {
    let rgba = Rgba::from(color);
    [rgba.r, rgba.g, rgba.b, rgba.a].map(|channel| (channel * 255.0).round() as u8)
}

#[gpui::test]
fn text_color_info_reads_status_info_and_follows_overrides(cx: &mut TestAppContext) {
    let home = TempHome::new(&json!({ "theme": { "mode": "dark" } }));
    cx.update(|cx| boot(cx, &home, 0));

    let dark_info = cx.read(|cx| cx.theme().status().info);
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "One Dark");
        assert_eq!(TextColor::Info.hsla(cx), dark_info);
        assert_eq!(yard_ui::color("info", cx), Some(dark_info));
    });

    write_setting(cx, "mode", json!("light"));
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "One Light");
        assert_eq!(TextColor::Info.hsla(cx), cx.theme().status().info);
    });

    write_setting(cx, "color_customizations", json!({ "info": "#1188cc" }));
    cx.read(|cx| {
        assert_eq!(TextColor::Info.hsla(cx), hex(0x1188cc));
        assert_eq!(cx.theme().status().info, hex(0x1188cc));
        assert_eq!(yard_ui::color("info", cx), Some(hex(0x1188cc)));
    });

    write_setting(
        cx,
        "color_customizations",
        json!({
            "info": "#1188cc",
            "[One Dark]": {
                "info": "#22aa66"
            }
        }),
    );
    write_setting(cx, "mode", json!("dark"));
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "One Dark");
        assert_eq!(TextColor::Info.hsla(cx), hex(0x22aa66));
    });

    write_setting(cx, "mode", json!("light"));
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "One Light");
        assert_eq!(TextColor::Info.hsla(cx), hex(0x1188cc));
    });

    write_setting(cx, "color_customizations", json!({}));
    write_setting(cx, "mode", json!("dark"));
    cx.read(|cx| {
        assert_eq!(TextColor::Info.hsla(cx), dark_info);
    });
}

#[gpui::test]
fn accent_color_wraps_user_theme_accents(cx: &mut TestAppContext) {
    let home = TempHome::new(&json!({
        "theme": {
            "mode": "dark",
            "dark": "Accented Dark"
        }
    }));
    home.add_theme(
        "accented.json",
        &json!({
            "name": "Accented",
            "author": "yard's tests",
            "themes": [{
                "name": "Accented Dark",
                "appearance": "dark",
                "style": {
                    "accents": ["#ff0000ff", "#00ff00ff"]
                }
            }]
        }),
    );
    cx.update(|cx| boot(cx, &home, 1));
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "Accented Dark");
        assert_eq!(hsla_bytes(accent_color(0, cx)), [0xff, 0, 0, 0xff]);
        assert_eq!(hsla_bytes(accent_color(1, cx)), [0, 0xff, 0, 0xff]);
        assert_eq!(hsla_bytes(accent_color(2, cx)), [0xff, 0, 0, 0xff]);
        assert_eq!(hsla_bytes(accent_color(3, cx)), [0, 0xff, 0, 0xff]);
    });
}

#[gpui::test]
fn accent_color_uses_default_accents_when_theme_has_none(cx: &mut TestAppContext) {
    let home = TempHome::new(&json!({
        "theme": {
            "mode": "dark",
            "dark": "Plain Dark",
            "light": "Plain Light"
        }
    }));
    home.add_theme(
        "plain.json",
        &json!({
            "name": "Plain",
            "author": "yard's tests",
            "themes": [
                { "name": "Plain Dark", "appearance": "dark", "style": {} },
                { "name": "Plain Light", "appearance": "light", "style": { "accents": [] } }
            ]
        }),
    );
    cx.update(|cx| boot(cx, &home, 2));

    let dark_defaults = AccentColors::dark().0;
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "Plain Dark");
        for (index, &expected) in dark_defaults.iter().enumerate() {
            assert_eq!(
                hsla_bytes(accent_color(index, cx)),
                hsla_bytes(expected),
                "dark accent {index}"
            );
        }
        assert_eq!(
            hsla_bytes(accent_color(dark_defaults.len(), cx)),
            hsla_bytes(dark_defaults[0]),
            "dark accent wraps"
        );
    });

    write_setting(cx, "mode", json!("light"));
    let light_defaults = AccentColors::light().0;
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "Plain Light");
        for (index, &expected) in light_defaults.iter().enumerate() {
            assert_eq!(
                hsla_bytes(accent_color(index, cx)),
                hsla_bytes(expected),
                "light accent {index}"
            );
        }
        assert_eq!(
            hsla_bytes(accent_color(light_defaults.len(), cx)),
            hsla_bytes(light_defaults[0]),
            "light accent wraps"
        );
    });
}

#[cfg(feature = "test-support")]
#[gpui::test]
fn accent_color_uses_hotlight_under_forced_colors_and_restores(cx: &mut TestAppContext) {
    use yard_ui::forced_colors::{PaletteSource, SystemColorRole};

    const SENTINELS: [u32; 8] = [
        0x112233, 0x445566, 0x778899, 0xAA3355, 0x22AA44, 0xEECC11, 0x8844CC, 0xDD6622,
    ];
    const HOTLIGHT: [u8; 4] = [0xDD, 0x66, 0x22, 0xFF];

    struct SentinelSource([u32; 8]);

    impl PaletteSource for SentinelSource {
        fn read_color(&mut self, role: SystemColorRole) -> Result<u32, &'static str> {
            let index = SystemColorRole::ALL
                .iter()
                .position(|&candidate| candidate == role)
                .expect("system role index");
            let [_, r, g, b] = self.0[index].to_be_bytes();
            Ok(u32::from_le_bytes([r, g, b, 0]))
        }
    }

    let home = TempHome::new(&json!({
        "theme": {
            "mode": "dark",
            "dark": "Accented Dark"
        }
    }));
    home.add_theme(
        "accented.json",
        &json!({
            "name": "Accented",
            "author": "yard's tests",
            "themes": [{
                "name": "Accented Dark",
                "appearance": "dark",
                "style": {
                    "accents": ["#ff0000ff", "#00ff00ff"]
                }
            }]
        }),
    );
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, home.settings.clone());
        yard_ui::init(cx);
        assert_eq!(yard_ui::load_user_themes(cx, &home.themes), 1);
        yard_ui::register_theme_setting(cx);
        yard_ui::register_accessibility_setting(cx);
        yard_ui::set_system_a11y_preferences_for_test(
            cx,
            yard_ui::A11yPreferences {
                high_contrast: Some(false),
                ..Default::default()
            },
        );
        yard_ui::set_system_forced_colors_for_test(cx, SentinelSource(SENTINELS));
        yard_ui::finish_theme_startup(cx);
    });

    let red = [0xff, 0, 0, 0xff];
    let green = [0, 0xff, 0, 0xff];
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "Accented Dark");
        assert_eq!(hsla_bytes(accent_color(0, cx)), red);
        assert_eq!(hsla_bytes(accent_color(1, cx)), green);
        assert_eq!(hsla_bytes(accent_color(2, cx)), red);
    });

    cx.update(|cx| {
        yard_ui::set_system_a11y_preferences_for_test(
            cx,
            yard_ui::A11yPreferences {
                high_contrast: Some(true),
                ..Default::default()
            },
        );
    });
    cx.read(|cx| {
        for index in [0, 1, 2, 5] {
            assert_eq!(
                hsla_bytes(accent_color(index, cx)),
                HOTLIGHT,
                "forced colors accent {index}"
            );
        }
    });

    cx.update(|cx| {
        yard_ui::set_system_a11y_preferences_for_test(
            cx,
            yard_ui::A11yPreferences {
                high_contrast: Some(false),
                ..Default::default()
            },
        );
    });
    cx.read(|cx| {
        assert_eq!(hsla_bytes(accent_color(0, cx)), red);
        assert_eq!(hsla_bytes(accent_color(1, cx)), green);
        assert_eq!(hsla_bytes(accent_color(2, cx)), red);
    });
}
