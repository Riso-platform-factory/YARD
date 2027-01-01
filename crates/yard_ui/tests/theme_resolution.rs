use gpui::{
    App, Context, Hsla, IntoElement, Render, Rgba, TestAppContext, Window, WindowAppearance, div,
    px,
};
use serde_json::{Value, json};
#[cfg(target_os = "macos")]
use std::sync::Arc;
use std::{
    cell::{Cell, RefCell},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use theme::{AccentColors, ActiveTheme as _, Appearance, PlayerColors, ThemeColors, ThemeRegistry};
use yard_ui::{
    A11yPreferences, ThemeAppearance, active_theme, apply_theme_setting, color,
    finish_theme_startup, follow_appearance,
    forced_colors::{PaletteSource, SystemColorRole, active_palette},
    forced_colors_active, high_contrast, load_user_themes, register_accessibility_setting,
    register_theme_setting, set_system_a11y_preferences_for_test,
    set_system_forced_colors_for_test, set_window_appearance_adapter_for_test, ui_font,
    ui_font_size,
};

struct TempHome(PathBuf);

impl TempHome {
    fn new(prefix: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-ui-{prefix}-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(path.join("themes")).unwrap();
        Self(path)
    }

    fn settings(&self) -> PathBuf {
        self.0.join("settings.json")
    }

    fn themes(&self) -> PathBuf {
        self.0.join("themes")
    }

    fn write_settings(&self, value: &Value) {
        fs::write(self.settings(), value.to_string()).unwrap();
    }

    fn write_theme(&self, name: &str, value: &Value) {
        fs::write(self.themes().join(name), value.to_string()).unwrap();
    }

    fn remove_theme(&self, name: &str) {
        fs::remove_file(self.themes().join(name)).unwrap();
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct FixedPalette([u32; 8]);

impl PaletteSource for FixedPalette {
    fn read_color(&mut self, role: SystemColorRole) -> Result<u32, &'static str> {
        let index = match role {
            SystemColorRole::Window => 0,
            SystemColorRole::WindowText => 1,
            SystemColorRole::ButtonFace => 2,
            SystemColorRole::ButtonText => 3,
            SystemColorRole::Highlight => 4,
            SystemColorRole::HighlightText => 5,
            SystemColorRole::GrayText => 6,
            SystemColorRole::Hotlight => 7,
        };
        Ok(self.0[index])
    }
}

const FORCED_PALETTE: [u32; 8] = [
    0x0010_1010,
    0x00F0_F0F0,
    0x0020_2020,
    0x00E0_E0E0,
    0x0000_80FF,
    0x00FF_FFFF,
    0x0080_8080,
    0x0000_FFFF,
];

fn custom_themes() -> Value {
    json!({
        "name": "Resolution Fixtures",
        "author": "yard tests",
        "themes": [
            {
                "name": "Custom Dark",
                "appearance": "dark",
                "style": {"background": "#121314ff", "text": "#e6e7e8ff"}
            },
            {
                "name": "Custom Light",
                "appearance": "light",
                "style": {"background": "#f1f2f3ff", "text": "#1a1b1cff"}
            },
            {
                "name": "Custom HC Dark",
                "appearance": "dark",
                "contrast": "high",
                "style": {"background": "#000000ff", "text": "#ffffffff"}
            },
            {
                "name": "Custom HC Light",
                "appearance": "light",
                "contrast": "high",
                "style": {"background": "#ffffffff", "text": "#000000ff"}
            }
        ]
    })
}

fn boot_finished(
    cx: &mut App,
    home: &TempHome,
    settings: &Value,
    system_appearance: WindowAppearance,
    contrast_requested: bool,
    forced_colors: bool,
) {
    assert!(
        contrast_requested || !forced_colors,
        "forced colors cannot be active without contrast requested"
    );
    home.write_settings(settings);
    yard_settings::init(cx);
    yard_settings::load(cx, home.settings());
    yard_settings::watch(cx);
    yard_ui::init(cx);
    register_theme_setting(cx);
    register_accessibility_setting(cx);
    set_window_appearance_adapter_for_test(cx, |_, _| {}, move |_| system_appearance);
    theme::SystemAppearance::global_mut(cx).0 = Appearance::from(system_appearance);
    if forced_colors {
        set_system_forced_colors_for_test(cx, FixedPalette(FORCED_PALETTE));
    }
    set_system_a11y_preferences_for_test(
        cx,
        A11yPreferences {
            high_contrast: Some(contrast_requested),
            reduce_motion: None,
            text_scale: None,
        },
    );
    load_user_themes(cx, &home.themes());
    finish_theme_startup(cx);
}

fn boot_before_extensions(
    cx: &mut App,
    home: &TempHome,
    settings: &Value,
    system_appearance: WindowAppearance,
) {
    home.write_settings(settings);
    yard_settings::init(cx);
    yard_settings::load(cx, home.settings());
    yard_ui::init(cx);
    theme::SystemAppearance::global_mut(cx).0 = Appearance::from(system_appearance);
    apply_theme_setting(cx);
}

fn tick(cx: &TestAppContext) {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
}

fn read_theme_setting(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn rgba_bytes(color: Hsla) -> [u8; 4] {
    let rgba = Rgba::from(color);
    [rgba.r, rgba.g, rgba.b, rgba.a].map(|channel| (channel * 255.).round() as u8)
}

#[track_caller]
fn assert_color(actual: Hsla, expected: u32, what: &str) {
    let actual = rgba_bytes(actual);
    let expected = expected.to_be_bytes();
    assert!(
        actual.iter().zip(expected).all(|(a, e)| a.abs_diff(e) <= 1),
        "{what}: got {actual:02x?}, expected {expected:02x?}"
    );
}

#[gpui::test]
fn resolution_matrix_after_extensions_registered(cx: &mut TestAppContext) {
    let modes = [
        ("system", None),
        ("light", Some(Appearance::Light)),
        ("dark", Some(Appearance::Dark)),
    ];
    let system_appearances = [
        (WindowAppearance::Light, Appearance::Light),
        (WindowAppearance::Dark, Appearance::Dark),
    ];
    // (contrast_requested, forced_colors)
    let contrast_states = [(false, false), (true, false), (true, true)];

    for (mode, fixed_appearance) in modes {
        for (window_appearance, sys_appearance) in system_appearances {
            let eff_appearance = fixed_appearance.unwrap_or(sys_appearance);
            let (present_name, bundled_base, bundled_hc) = match eff_appearance {
                Appearance::Dark => ("Custom Dark", "One Dark", "Dark High Contrast"),
                Appearance::Light => ("Custom Light", "One Light", "Light High Contrast"),
            };
            for (contrast, forced) in contrast_states {
                let expected_present = if contrast && !forced {
                    bundled_hc
                } else {
                    present_name
                };
                let expected_missing = if contrast && !forced {
                    bundled_hc
                } else {
                    bundled_base
                };

                // Case 1: configured theme present -> removed while in use -> back again.
                let present_home = TempHome::new("matrix-present");
                present_home.write_theme("custom.json", &custom_themes());
                let present_settings = json!({
                    "theme": {
                        "mode": mode,
                        "dark": "Custom Dark",
                        "light": "Custom Light",
                    },
                    "accessibility": {
                        "high_contrast": "system",
                    }
                });
                let app = cx.new_app();
                app.update(|cx| {
                    boot_finished(
                        cx,
                        &present_home,
                        &present_settings,
                        window_appearance,
                        contrast,
                        forced,
                    );
                });
                let label = format!(
                    "mode={mode} sys={sys_appearance:?} contrast={contrast} forced={forced}"
                );
                app.read(|cx| {
                    assert_eq!(active_theme(cx), expected_present, "present: {label}");
                    assert_eq!(
                        cx.theme().appearance,
                        eff_appearance,
                        "present appearance: {label}"
                    );
                    assert_eq!(high_contrast(cx), contrast, "present hc: {label}");
                    assert_eq!(forced_colors_active(cx), forced, "present forced: {label}");
                });

                present_home.remove_theme("custom.json");
                app.update(|cx| load_user_themes(cx, &present_home.themes()));
                app.read(|cx| {
                    assert_eq!(active_theme(cx), expected_missing, "removed: {label}");
                    assert_eq!(
                        cx.theme().appearance,
                        eff_appearance,
                        "removed appearance: {label}"
                    );
                    assert_eq!(high_contrast(cx), contrast, "removed hc: {label}");
                    assert_eq!(forced_colors_active(cx), forced, "removed forced: {label}");
                });
                assert_eq!(
                    read_theme_setting(&present_home.settings())["theme"],
                    present_settings["theme"],
                    "settings on disk keep configured name when removed: {label}"
                );

                present_home.write_theme("custom.json", &custom_themes());
                app.update(|cx| load_user_themes(cx, &present_home.themes()));
                app.read(|cx| {
                    assert_eq!(active_theme(cx), expected_present, "restored: {label}");
                    assert_eq!(
                        cx.theme().appearance,
                        eff_appearance,
                        "restored appearance: {label}"
                    );
                    assert_eq!(high_contrast(cx), contrast, "restored hc: {label}");
                    assert_eq!(forced_colors_active(cx), forced, "restored forced: {label}");
                });

                // Case 2: configured theme missing after extensions registered.
                let missing_home = TempHome::new("matrix-missing");
                let missing_settings = json!({
                    "theme": {
                        "mode": mode,
                        "dark": "Missing Dark",
                        "light": "Missing Light",
                    },
                    "accessibility": {
                        "high_contrast": "system",
                    }
                });
                let app = cx.new_app();
                app.update(|cx| {
                    boot_finished(
                        cx,
                        &missing_home,
                        &missing_settings,
                        window_appearance,
                        contrast,
                        forced,
                    );
                });
                app.read(|cx| {
                    assert_eq!(
                        active_theme(cx),
                        expected_missing,
                        "missing after ext: {label}"
                    );
                    assert_eq!(
                        cx.theme().appearance,
                        eff_appearance,
                        "missing after ext appearance: {label}"
                    );
                    assert_eq!(high_contrast(cx), contrast, "missing after ext hc: {label}");
                    assert_eq!(
                        forced_colors_active(cx),
                        forced,
                        "missing after ext forced: {label}"
                    );
                });
                assert_eq!(
                    read_theme_setting(&missing_home.settings())["theme"],
                    missing_settings["theme"],
                    "settings on disk keep missing name: {label}"
                );
            }
        }
    }
}

#[gpui::test]
fn resolution_matrix_missing_at_startup_before_extensions(cx: &mut TestAppContext) {
    // Before finish_theme_startup, fallback_by_appearance is false, so the
    // initial base theme installed by yard_ui::init ("One Dark") is kept.
    for mode in ["system", "light", "dark"] {
        for window_appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let home = TempHome::new("matrix-startup-missing");
            let settings = json!({
                "theme": {
                    "mode": mode,
                    "dark": "Missing Startup Dark",
                    "light": "Missing Startup Light",
                }
            });
            let app = cx.new_app();
            app.update(|cx| boot_before_extensions(cx, &home, &settings, window_appearance));
            app.read(|cx| {
                assert_eq!(
                    active_theme(cx),
                    "One Dark",
                    "mode={mode} sys={window_appearance:?}"
                );
                assert_eq!(
                    cx.theme().appearance,
                    Appearance::Dark,
                    "mode={mode} sys={window_appearance:?}"
                );
                assert!(!high_contrast(cx));
                assert!(!forced_colors_active(cx));
            });
        }
    }
}

#[gpui::test]
fn forced_colors_stays_off_when_high_contrast_preference_is_off(cx: &mut TestAppContext) {
    let home = TempHome::new("forced-off");
    home.write_settings(&json!({
        "theme": {"mode": "dark"},
        "accessibility": {"high_contrast": "off"},
    }));
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, home.settings());
        yard_ui::init(cx);
        register_theme_setting(cx);
        register_accessibility_setting(cx);
        set_system_forced_colors_for_test(cx, FixedPalette(FORCED_PALETTE));
        set_system_a11y_preferences_for_test(
            cx,
            A11yPreferences {
                high_contrast: Some(true),
                reduce_motion: None,
                text_scale: None,
            },
        );
        finish_theme_startup(cx);
    });
    cx.read(|cx| {
        assert_eq!(active_theme(cx), "One Dark");
        assert!(!high_contrast(cx));
        assert!(!forced_colors_active(cx));
        assert!(active_palette(cx).is_none());
    });
}

#[gpui::test]
fn custom_high_contrast_theme_is_kept_across_contrast_and_forced_colors(cx: &mut TestAppContext) {
    for (mode, expected_name, expected_appearance) in [
        ("dark", "Custom HC Dark", Appearance::Dark),
        ("light", "Custom HC Light", Appearance::Light),
    ] {
        for (contrast, forced) in [(false, false), (true, false), (true, true)] {
            let home = TempHome::new("custom-hc");
            home.write_theme("custom.json", &custom_themes());
            let settings = json!({
                "theme": {
                    "mode": mode,
                    "dark": "Custom HC Dark",
                    "light": "Custom HC Light",
                },
                "accessibility": {"high_contrast": "system"},
            });
            let app = cx.new_app();
            app.update(|cx| {
                boot_finished(
                    cx,
                    &home,
                    &settings,
                    WindowAppearance::Light,
                    contrast,
                    forced,
                );
            });
            app.read(|cx| {
                assert_eq!(
                    active_theme(cx),
                    expected_name,
                    "mode={mode} contrast={contrast} forced={forced}"
                );
                assert_eq!(cx.theme().appearance, expected_appearance);
                assert!(high_contrast(cx));
                assert_eq!(forced_colors_active(cx), forced);
            });
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FrameCall {
    Set(Option<WindowAppearance>),
    Read,
}

#[gpui::test]
fn native_frame_rechecks_system_and_keeps_explicit_mode_appearance(cx: &mut TestAppContext) {
    for (mode, forced, flipped_system, themes, expected_after_system) in [
        (
            "dark",
            WindowAppearance::Dark,
            WindowAppearance::Light,
            ["One Dark", "Dark+", "Dark High Contrast"],
            "One Light",
        ),
        (
            "light",
            WindowAppearance::Light,
            WindowAppearance::Dark,
            ["One Light", "Light+", "Light High Contrast"],
            "One Dark",
        ),
    ] {
        let home = TempHome::new("native-frame");
        let calls = Rc::new(RefCell::new(Vec::new()));
        let system = Rc::new(Cell::new(forced));
        let app = cx.new_app();
        app.update(|cx| {
            let set_calls = calls.clone();
            let read_calls = calls.clone();
            let read_system = system.clone();
            home.write_settings(&json!({"theme": {"mode": mode}}));
            yard_settings::init(cx);
            yard_settings::load(cx, home.settings());
            yard_settings::watch(cx);
            yard_ui::init(cx);
            register_theme_setting(cx);
            register_accessibility_setting(cx);
            set_window_appearance_adapter_for_test(
                cx,
                move |appearance, _| set_calls.borrow_mut().push(FrameCall::Set(appearance)),
                move |_| {
                    read_calls.borrow_mut().push(FrameCall::Read);
                    read_system.get()
                },
            );
            set_system_a11y_preferences_for_test(
                cx,
                A11yPreferences {
                    high_contrast: Some(false),
                    reduce_motion: None,
                    text_scale: None,
                },
            );
            finish_theme_startup(cx);
        });
        assert!(
            calls
                .borrow()
                .iter()
                .all(|call| *call == FrameCall::Set(Some(forced))),
            "startup in {mode} mode must only set {forced:?}: {:?}",
            calls.borrow()
        );
        calls.borrow_mut().clear();

        // Changing only the theme's name inside one explicit mode does not
        // change the window's appearance or ask the system.
        for name in &themes[1..] {
            let mut theme_obj = serde_json::Map::new();
            theme_obj.insert("mode".into(), json!(mode));
            theme_obj.insert(mode.into(), json!(name));
            home.write_settings(&json!({"theme": theme_obj}));
            tick(&app);
            app.read(|cx| assert_eq!(active_theme(cx), *name));
            for call in calls.borrow().iter() {
                assert_eq!(
                    *call,
                    FrameCall::Set(Some(forced)),
                    "mode={mode} theme={name}: unexpected frame call"
                );
            }
            calls.borrow_mut().clear();
        }

        // Flip the system appearance while in explicit mode, then return to `system`.
        system.set(flipped_system);
        home.write_settings(&json!({"theme": {"mode": "system"}}));
        tick(&app);
        {
            let recorded = calls.borrow();
            let clear_pos = recorded
                .iter()
                .position(|call| *call == FrameCall::Set(None))
                .expect("returning to system must clear the appearance override");
            assert!(
                recorded[clear_pos + 1..].contains(&FrameCall::Read),
                "returning to system must re-read the system appearance after clearing: {recorded:?}"
            );
            assert!(
                recorded
                    .iter()
                    .all(|call| matches!(call, FrameCall::Set(None) | FrameCall::Read)),
                "returning to system must not force an explicit appearance: {recorded:?}"
            );
        }
        app.read(|cx| assert_eq!(active_theme(cx), expected_after_system));

        // Changing the active theme's name inside `system` mode keeps override cleared.
        calls.borrow_mut().clear();
        let (slot, next_theme) = if flipped_system == WindowAppearance::Light {
            ("light", "Light+")
        } else {
            ("dark", "Dark+")
        };
        let mut theme_obj = serde_json::Map::new();
        theme_obj.insert("mode".into(), json!("system"));
        theme_obj.insert(slot.into(), json!(next_theme));
        home.write_settings(&json!({"theme": theme_obj}));
        tick(&app);
        app.read(|cx| assert_eq!(active_theme(cx), next_theme));
        assert!(
            calls
                .borrow()
                .iter()
                .all(|call| matches!(call, FrameCall::Set(None) | FrameCall::Read)),
            "system mode name change must not force an appearance: {:?}",
            calls.borrow()
        );
    }
}

fn boot_with_frame_recorder(
    cx: &mut App,
    home: &TempHome,
    settings: &Value,
    initial_system: WindowAppearance,
    accessibility_first: bool,
) -> (Rc<RefCell<Vec<FrameCall>>>, Rc<Cell<WindowAppearance>>) {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let system = Rc::new(Cell::new(initial_system));
    let set_calls = calls.clone();
    let read_calls = calls.clone();
    let read_system = system.clone();
    home.write_settings(settings);
    yard_settings::init(cx);
    yard_settings::load(cx, home.settings());
    yard_settings::watch(cx);
    yard_ui::init(cx);
    if accessibility_first {
        register_accessibility_setting(cx);
        register_theme_setting(cx);
    } else {
        register_theme_setting(cx);
        register_accessibility_setting(cx);
    }
    set_window_appearance_adapter_for_test(
        cx,
        move |appearance, _| set_calls.borrow_mut().push(FrameCall::Set(appearance)),
        move |_| {
            read_calls.borrow_mut().push(FrameCall::Read);
            read_system.get()
        },
    );
    theme::SystemAppearance::global_mut(cx).0 = Appearance::from(initial_system);
    set_system_a11y_preferences_for_test(
        cx,
        A11yPreferences {
            high_contrast: Some(false),
            reduce_motion: Some(false),
            text_scale: None,
        },
    );
    finish_theme_startup(cx);
    (calls, system)
}

#[gpui::test]
fn system_mode_theme_change_resamples_appearance_without_a_window(cx: &mut TestAppContext) {
    let home = TempHome::new("frame-resample-theme");
    let (calls, system) = cx.update(|cx| {
        boot_with_frame_recorder(
            cx,
            &home,
            &json!({
                "theme": {"mode": "system", "light": "One Light", "dark": "One Dark"},
                "accessibility": {"high_contrast": "off"},
            }),
            WindowAppearance::Light,
            false,
        )
    });
    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
    calls.borrow_mut().clear();

    system.set(WindowAppearance::Dark);
    home.write_settings(&json!({
        "theme": {"mode": "system", "light": "Light+", "dark": "One Dark"},
        "accessibility": {"high_contrast": "off"},
    }));
    tick(cx);

    let recorded = calls.borrow();
    cx.read(|cx| {
        assert_eq!(
            active_theme(cx),
            "One Dark",
            "changing theme.light in system mode must re-read OS appearance: {recorded:?}"
        );
        assert_eq!(cx.theme().appearance, Appearance::Dark);
    });
    let clear_pos = recorded
        .iter()
        .position(|call| *call == FrameCall::Set(None))
        .expect("changing theme in system mode must clear the override");
    assert!(
        recorded[clear_pos + 1..].contains(&FrameCall::Read),
        "changing theme in system mode must re-read after clearing: {recorded:?}"
    );
}

#[gpui::test]
fn system_mode_contrast_change_resamples_appearance_without_a_window(cx: &mut TestAppContext) {
    let home = TempHome::new("frame-resample-contrast");
    let (calls, system) = cx.update(|cx| {
        boot_with_frame_recorder(
            cx,
            &home,
            &json!({
                "theme": {"mode": "system", "light": "One Light", "dark": "One Dark"},
                "accessibility": {"high_contrast": "off"},
            }),
            WindowAppearance::Light,
            false,
        )
    });
    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
    calls.borrow_mut().clear();

    system.set(WindowAppearance::Dark);
    home.write_settings(&json!({
        "theme": {"mode": "system", "light": "One Light", "dark": "One Dark"},
        "accessibility": {"high_contrast": "on"},
    }));
    tick(cx);

    let recorded = calls.borrow();
    cx.read(|cx| {
        assert_eq!(
            active_theme(cx),
            "Dark High Contrast",
            "changing high_contrast in system mode must re-read OS appearance: {recorded:?}"
        );
        assert_eq!(cx.theme().appearance, Appearance::Dark);
    });
    let clear_pos = recorded
        .iter()
        .position(|call| *call == FrameCall::Set(None))
        .expect("changing high_contrast in system mode must clear the override");
    assert!(
        recorded[clear_pos + 1..].contains(&FrameCall::Read),
        "changing high_contrast in system mode must re-read after clearing: {recorded:?}"
    );
}

#[gpui::test]
fn returning_to_system_with_reduce_motion_clears_override_once(cx: &mut TestAppContext) {
    let home = TempHome::new("frame-clear-once");
    let (calls, system) = cx.update(|cx| {
        boot_with_frame_recorder(
            cx,
            &home,
            &json!({
                "theme": {"mode": "dark", "light": "One Light", "dark": "One Dark"},
                "accessibility": {"high_contrast": "off", "reduce_motion": "off"},
            }),
            WindowAppearance::Dark,
            true,
        )
    });
    cx.read(|cx| {
        assert_eq!(active_theme(cx), "One Dark");
        assert!(!yard_ui::reduced_motion(cx));
    });
    calls.borrow_mut().clear();

    // Flip system appearance while in explicit dark mode, then change both
    // theme.mode and accessibility.reduce_motion in one save with accessibility observed first.
    system.set(WindowAppearance::Light);
    home.write_settings(&json!({
        "theme": {"mode": "system", "light": "One Light", "dark": "One Dark"},
        "accessibility": {"high_contrast": "off", "reduce_motion": "on"},
    }));
    tick(cx);

    let recorded = calls.borrow();
    let clears = recorded
        .iter()
        .filter(|call| **call == FrameCall::Set(None))
        .count();
    assert_eq!(
        clears, 1,
        "returning to system must clear the native override once: {recorded:?}"
    );
    assert!(
        recorded
            .iter()
            .all(|call| matches!(call, FrameCall::Set(None) | FrameCall::Read)),
        "returning to system must not force an explicit appearance: {recorded:?}"
    );
    cx.read(|cx| {
        assert_eq!(active_theme(cx), "One Light");
        assert!(yard_ui::reduced_motion(cx));
    });
}

#[gpui::test]
fn font_size_change_sets_no_native_frame(cx: &mut TestAppContext) {
    for mode in ["dark", "light", "system"] {
        let home = TempHome::new("frame-font-only");
        let app = cx.new_app();
        let (calls, _system) = app.update(|cx| {
            boot_with_frame_recorder(
                cx,
                &home,
                &json!({
                    "theme": {
                        "mode": mode,
                        "light": "One Light",
                        "dark": "One Dark",
                        "ui_font_size": 16,
                    },
                    "accessibility": {"high_contrast": "off"},
                }),
                WindowAppearance::Light,
                false,
            )
        });
        calls.borrow_mut().clear();

        home.write_settings(&json!({
            "theme": {
                "mode": mode,
                "light": "One Light",
                "dark": "One Dark",
                "ui_font_size": 20,
            },
            "accessibility": {"high_contrast": "off"},
        }));
        tick(&app);

        app.read(|cx| assert_eq!(ui_font_size(cx), px(20.), "mode={mode}"));
        assert!(
            calls.borrow().is_empty(),
            "mode={mode}: font size change must not touch the native frame: {:?}",
            calls.borrow()
        );
    }
}

struct CountingView(Rc<Cell<usize>>);

impl Render for CountingView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.set(self.0.get() + 1);
        div()
    }
}

#[gpui::test]
fn unchanged_settings_do_not_refresh_and_each_change_refreshes_once(cx: &mut TestAppContext) {
    let home = TempHome::new("refresh-count");
    let initial = json!({
        "theme": {
            "mode": "dark",
            "dark": "One Dark",
            "light": "One Light",
            "ui_font_size": 16,
            "ui_density": "default",
        },
        "accessibility": {
            "high_contrast": "off",
        }
    });
    cx.update(|cx| {
        boot_finished(cx, &home, &initial, WindowAppearance::Light, false, false);
    });

    let renders = Rc::new(Cell::new(0));
    let counted_renders = renders.clone();
    cx.add_window(|window, cx| {
        follow_appearance(window, cx);
        CountingView(counted_renders)
    });
    cx.run_until_parked();

    let theme_updates = Rc::new(Cell::new(0));
    let counted_theme = theme_updates.clone();
    let _sub = cx.update(|cx| {
        cx.observe_global::<theme::GlobalTheme>(move |_| {
            counted_theme.set(counted_theme.get() + 1);
        })
    });

    renders.set(0);
    theme_updates.set(0);

    // Same effective settings saved again (with an unrelated section added).
    home.write_settings(&json!({
        "theme": {
            "mode": "dark",
            "dark": "One Dark",
            "light": "One Light",
            "ui_font_size": 16,
            "ui_density": "default",
        },
        "accessibility": {
            "high_contrast": "off",
        },
        "unrelated": {"flag": true}
    }));
    tick(cx);
    assert_eq!(renders.get(), 0, "unrelated section must not refresh");
    assert_eq!(theme_updates.get(), 0, "unrelated section must not rebuild");

    // Touching only the unused theme slot keeps active theme, font, and density.
    home.write_settings(&json!({
        "theme": {
            "mode": "dark",
            "dark": "One Dark",
            "light": "Light+",
            "ui_font_size": 16,
            "ui_density": "default",
        },
        "accessibility": {
            "high_contrast": "off",
        }
    }));
    tick(cx);
    assert_eq!(renders.get(), 0, "unused slot change must not refresh");
    assert_eq!(
        theme_updates.get(),
        0,
        "unused slot change must not rebuild"
    );

    // One change of theme.
    home.write_settings(&json!({
        "theme": {
            "mode": "dark",
            "dark": "Dark+",
            "light": "Light+",
            "ui_font_size": 16,
            "ui_density": "default",
        },
        "accessibility": {
            "high_contrast": "off",
        }
    }));
    tick(cx);
    cx.read(|cx| assert_eq!(active_theme(cx), "Dark+"));
    assert_eq!(renders.get(), 1, "one theme change refreshes once");
    assert_eq!(theme_updates.get(), 1, "one theme change rebuilds once");
    renders.set(0);
    theme_updates.set(0);

    // One change of contrast.
    home.write_settings(&json!({
        "theme": {
            "mode": "dark",
            "dark": "Dark+",
            "light": "Light+",
            "ui_font_size": 16,
            "ui_density": "default",
        },
        "accessibility": {
            "high_contrast": "on",
        }
    }));
    tick(cx);
    cx.read(|cx| assert_eq!(active_theme(cx), "Dark High Contrast"));
    assert_eq!(renders.get(), 1, "one contrast change refreshes once");
    assert_eq!(theme_updates.get(), 1, "one contrast change rebuilds once");
    renders.set(0);
    theme_updates.set(0);

    // One change of font size.
    home.write_settings(&json!({
        "theme": {
            "mode": "dark",
            "dark": "Dark+",
            "light": "Light+",
            "ui_font_size": 20,
            "ui_density": "default",
        },
        "accessibility": {
            "high_contrast": "on",
        }
    }));
    tick(cx);
    cx.read(|cx| assert_eq!(ui_font_size(cx), px(20.)));
    assert_eq!(renders.get(), 1, "one font change refreshes once");
    assert_eq!(
        theme_updates.get(),
        0,
        "font change must not rebuild colors"
    );
    renders.set(0);
    theme_updates.set(0);

    // One change of density.
    home.write_settings(&json!({
        "theme": {
            "mode": "dark",
            "dark": "Dark+",
            "light": "Light+",
            "ui_font_size": 20,
            "ui_density": "compact",
        },
        "accessibility": {
            "high_contrast": "on",
        }
    }));
    tick(cx);
    cx.read(|cx| {
        assert_eq!(
            theme::theme_settings(cx).ui_density(cx),
            theme::UiDensity::Compact
        );
    });
    assert_eq!(renders.get(), 1, "one density change refreshes once");
    assert_eq!(
        theme_updates.get(),
        0,
        "density change must not rebuild colors"
    );
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn font_size_and_density_changed_in_one_save_apply_together(cx: &mut TestAppContext) {
    let home = TempHome::new("one-save");
    let app = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(gpui_platform_apple::AppleTextSystem::new()),
    );
    app.update(|cx| {
        boot_finished(
            cx,
            &home,
            &json!({
                "theme": {
                    "mode": "dark",
                    "ui_font_family": "IBM Plex Sans",
                    "ui_font_size": 16,
                    "ui_density": "default",
                }
            }),
            WindowAppearance::Light,
            false,
            false,
        );
    });

    home.write_settings(&json!({
        "theme": {
            "mode": "dark",
            "ui_font_family": "Menlo",
            "ui_font_size": 22,
            "ui_density": "comfortable",
        }
    }));
    tick(&app);

    app.read(|cx| {
        assert_eq!(ui_font(cx).family, "Menlo");
        assert_eq!(ui_font_size(cx), px(22.));
        assert_eq!(
            theme::theme_settings(cx).ui_density(cx),
            theme::UiDensity::Comfortable
        );
    });
}

#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn font_size_and_density_changed_in_one_save_apply_together(cx: &mut TestAppContext) {
    let home = TempHome::new("one-save");
    cx.update(|cx| {
        boot_finished(
            cx,
            &home,
            &json!({
                "theme": {
                    "mode": "dark",
                    "ui_font_size": 16,
                    "ui_density": "default",
                }
            }),
            WindowAppearance::Light,
            false,
            false,
        );
    });

    home.write_settings(&json!({
        "theme": {
            "mode": "dark",
            "ui_font_size": 22,
            "ui_density": "comfortable",
        }
    }));
    tick(cx);

    cx.read(|cx| {
        assert_eq!(ui_font(cx).family, "IBM Plex Sans");
        assert_eq!(ui_font_size(cx), px(22.));
        assert_eq!(
            theme::theme_settings(cx).ui_density(cx),
            theme::UiDensity::Comfortable
        );
    });
}

#[gpui::test]
fn zed_theme_tolerates_invalid_values_and_keeps_the_rest(cx: &mut TestAppContext) {
    let home = TempHome::new("zed-invalid");
    home.write_theme(
        "partial.json",
        &json!({
            "name": "Partial",
            "author": "yard tests",
            "themes": [
                {
                    "name": "Partial Invalid",
                    "appearance": "dark",
                    "style": {
                        "background": "#102030ff",
                        "text": "#ddeeffaa",
                        "border": "#334455ff",
                        "panel.background": "#203040ff",
                        "tab_active.background": 12345,
                        "surface.background": true,
                        "toolbar.background": ["not", "a", "color"],
                        "players": [
                            {"cursor": 42, "selection": "#11223380"},
                            "not-an-object",
                            {"cursor": "#00ff00ff", "background": 99}
                        ],
                        "syntax": {
                            "keyword": 42,
                            "string": {"color": 123, "font_style": 99, "font_weight": "bold"},
                            "comment": {
                                "color": "#888888ff",
                                "font_style": "italic",
                                "font_weight": 700
                            }
                        },
                        "accents": "#ff0000ff"
                    }
                },
                {
                    "name": "Bad Players Type",
                    "appearance": "light",
                    "style": {
                        "background": "#eeeeeeff",
                        "players": "not-an-array"
                    }
                }
            ]
        }),
    );

    cx.update(|cx| {
        yard_ui::init(cx);
        assert_eq!(load_user_themes(cx, &home.themes()), 2);
        let default_dark = ThemeColors::dark();
        let default_players = PlayerColors::dark();
        let default_accents = AccentColors::dark();

        let partial = ThemeRegistry::global(cx)
            .get("Partial Invalid")
            .expect("theme loads despite invalid entries");
        assert_color(partial.styles.colors.background, 0x102030ff, "background");
        assert_color(partial.styles.colors.text, 0xddeeffaa, "text");
        assert_color(partial.styles.colors.border, 0x334455ff, "border");
        assert_color(
            partial.styles.colors.panel_background,
            0x203040ff,
            "panel_background",
        );
        assert_eq!(
            partial.styles.colors.tab_active_background, default_dark.tab_active_background,
            "numeric color falls back to appearance default"
        );
        assert_eq!(
            partial.styles.colors.surface_background, default_dark.surface_background,
            "boolean color falls back to appearance default"
        );
        assert_eq!(
            partial.styles.colors.toolbar_background, default_dark.toolbar_background,
            "array color falls back to appearance default"
        );

        assert_eq!(
            partial.styles.player.0[0].cursor, default_players.0[0].cursor,
            "numeric player cursor falls back to default"
        );
        assert_color(
            partial.styles.player.0[0].selection,
            0x11223380,
            "valid player selection loads",
        );
        assert_color(
            partial.styles.colors.element_selection_background,
            0x11223380,
            "element_selection_background derives from valid player 0 selection",
        );
        assert_eq!(
            partial.styles.player.0[1], default_players.0[1],
            "non-object player entry falls back to default"
        );
        assert_color(
            partial.styles.player.0[2].cursor,
            0x00ff00ff,
            "valid cursor on player 2 loads",
        );
        assert_eq!(
            partial.styles.player.0[2].background, default_players.0[2].background,
            "numeric background on player 2 falls back to default"
        );

        let comment = partial
            .styles
            .syntax
            .style_for_name("comment")
            .expect("valid syntax entry loads");
        assert_color(comment.color.unwrap(), 0x888888ff, "comment color");
        assert_eq!(comment.font_style, Some(gpui::FontStyle::Italic));
        assert_eq!(comment.font_weight, Some(gpui::FontWeight(700.)));

        let actual_accents: Vec<_> = partial
            .styles
            .accents
            .0
            .iter()
            .copied()
            .map(rgba_bytes)
            .collect();
        let expected_accents: Vec<_> = default_accents.0.iter().copied().map(rgba_bytes).collect();
        assert_eq!(
            actual_accents, expected_accents,
            "string accents falls back to appearance defaults"
        );

        let bad_players = ThemeRegistry::global(cx)
            .get("Bad Players Type")
            .expect("theme with non-array players loads");
        assert_color(
            bad_players.styles.colors.background,
            0xeeeeeeff,
            "bad players background",
        );
        assert_eq!(bad_players.styles.player.0, PlayerColors::light().0);
    });

    cx.read(|cx| {
        assert!(
            yard_ui::theme_list(cx).iter().any(|entry| {
                entry.name == "Partial Invalid" && matches!(entry.appearance, ThemeAppearance::Dark)
            }),
            "loaded theme appears in theme_list"
        );
        assert!(color("background", cx).is_some());
    });
}
