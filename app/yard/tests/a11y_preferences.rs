use gpui::{App, TestAppContext, WindowAppearance, rgb};
use serde_json::json;
use std::{cell::RefCell, fs, rc::Rc};
use yard_shell::Extension;
use yard_test::TestApp;
use yard_ui::{
    A11yPreferences, ColorDefinition, active_theme, color, load_user_themes,
    set_system_a11y_preferences_for_test, set_window_appearance_adapter_for_test,
};

fn system_contrast(cx: &mut App, high_contrast: Option<bool>) {
    set_system_a11y_preferences_for_test(
        cx,
        A11yPreferences {
            high_contrast,
            reduce_motion: None,
            text_scale: None,
        },
    );
}

fn expect_color(cx: &App, id: &str, expected: u32) {
    assert_eq!(color(id, cx), Some(rgb(expected).into()), "{id}");
}

fn expect_dark_contrast(cx: &App, enabled: bool) {
    let expected = if enabled {
        "Dark High Contrast"
    } else {
        "One Dark"
    };
    assert_eq!(active_theme(cx), expected);
}

fn verify_policy(
    cx: &mut TestAppContext,
    policy: &str,
    initial: Option<bool>,
    expected: [bool; 3],
) {
    cx.update(|cx| system_contrast(cx, initial));
    let app = TestApp::builder()
        .settings(json!({
            "theme": {"mode": "dark"},
            "accessibility": {"high_contrast": policy},
        }))
        .boot(cx);

    let settings_path = app.paths().settings_file();
    let original = fs::read(&settings_path).unwrap();
    let inputs = [Some(true), Some(false), None];
    cx.read(|cx| {
        expect_dark_contrast(
            cx,
            expected[inputs.iter().position(|&x| x == initial).unwrap()],
        )
    });

    for (detected, enabled) in inputs.into_iter().zip(expected) {
        cx.update(|cx| system_contrast(cx, detected));
        cx.read(|cx| expect_dark_contrast(cx, enabled));
        assert_eq!(fs::read(&settings_path).unwrap(), original);
    }
}

macro_rules! policy_case {
    ($test:ident, $policy:literal, $initial:expr, $expected:expr) => {
        #[gpui::test]
        fn $test(cx: &mut TestAppContext) {
            verify_policy(cx, $policy, $initial, $expected);
        }
    };
}

policy_case!(
    system_with_detected_on,
    "system",
    Some(true),
    [true, false, false]
);
policy_case!(
    system_with_detected_off,
    "system",
    Some(false),
    [true, false, false]
);
policy_case!(
    system_without_detection,
    "system",
    None,
    [true, false, false]
);
policy_case!(on_with_detected_on, "on", Some(true), [true, true, true]);
policy_case!(on_with_detected_off, "on", Some(false), [true, true, true]);
policy_case!(on_without_detection, "on", None, [true, true, true]);
policy_case!(
    off_with_detected_on,
    "off",
    Some(true),
    [false, false, false]
);
policy_case!(
    off_with_detected_off,
    "off",
    Some(false),
    [false, false, false]
);
policy_case!(off_without_detection, "off", None, [false, false, false]);

fn register_colors(cx: &mut App, ext: &Extension) {
    ext.register_colors(
        cx,
        &[
            ColorDefinition::new("tone", "Theme contrast sample")
                .dark(rgb(0x111111))
                .light(rgb(0x222222))
                .high_contrast_dark(rgb(0x333333))
                .high_contrast_light(rgb(0x444444)),
            ColorDefinition::new("override", "User color customization sample")
                .dark(rgb(0x555555))
                .light(rgb(0x555555))
                .high_contrast_dark(rgb(0x666666))
                .high_contrast_light(rgb(0x666666)),
        ],
    );
}

#[gpui::test]
fn bundled_source_wins_and_reloaded_choice_returns(cx: &mut TestAppContext) {
    cx.update(|cx| system_contrast(cx, Some(false)));
    let app = TestApp::builder()
        .extension("sample", register_colors)
        .settings(json!({
            "theme": {
                "mode": "dark",
                "dark": "User Dark",
                "color_customizations": {"sample.override": "#123456", "text": "#aabbcc"},
            },
        }))
        .boot(cx);
    let settings_path = app.paths().settings_file();
    let original = fs::read(&settings_path).unwrap();
    let themes = app.paths().themes_dir();
    fs::create_dir_all(&themes).unwrap();
    let chosen = themes.join("chosen.json");
    let shadow = themes.join("shadow.json");
    fs::write(
        &chosen,
        r##"{"name":"User Dark","type":"dark","colors":{"editor.background":"#234567"}}"##,
    )
    .unwrap();
    fs::write(&shadow, r##"{"name":"Dark High Contrast","type":"hc-black","colors":{"editor.background":"#ff00ff"}}"##).unwrap();

    cx.update(|cx| load_user_themes(cx, &themes));
    cx.read(|cx| {
        assert_eq!(active_theme(cx), "User Dark");
        expect_color(cx, "background", 0x234567);
        expect_color(cx, "sample.tone", 0x111111);
    });

    cx.update(|cx| system_contrast(cx, Some(true)));
    let bundled_background = cx.read(|cx| {
        expect_dark_contrast(cx, true);
        assert_ne!(color("background", cx), Some(rgb(0xff00ff).into()));
        expect_color(cx, "sample.tone", 0x333333);
        expect_color(cx, "sample.override", 0x123456);
        expect_color(cx, "text", 0xaabbcc);
        color("background", cx).unwrap()
    });
    assert_eq!(fs::read(&settings_path).unwrap(), original);

    fs::write(
        &chosen,
        r##"{"name":"User Dark","type":"dark","colors":{"editor.background":"#345678"}}"##,
    )
    .unwrap();
    cx.update(|cx| load_user_themes(cx, &themes));
    cx.read(|cx| {
        expect_dark_contrast(cx, true);
        assert_eq!(color("background", cx), Some(bundled_background));
    });

    cx.update(|cx| system_contrast(cx, Some(false)));
    cx.read(|cx| {
        assert_eq!(active_theme(cx), "User Dark");
        expect_color(cx, "background", 0x345678);
        expect_color(cx, "sample.tone", 0x111111);
        expect_color(cx, "sample.override", 0x123456);
        expect_color(cx, "text", 0xaabbcc);
    });
    assert_eq!(fs::read(&settings_path).unwrap(), original);
}

#[gpui::test]
fn light_selection_uses_the_light_palette_and_keeps_an_explicit_hc_theme(cx: &mut TestAppContext) {
    cx.update(|cx| system_contrast(cx, Some(true)));
    let app = TestApp::builder()
        .extension("sample", register_colors)
        .settings(json!({"theme": {"mode": "light"}}))
        .boot(cx);
    cx.read(|cx| {
        assert_eq!(active_theme(cx), "Light High Contrast");
        expect_color(cx, "sample.tone", 0x444444);
    });

    let themes = app.paths().themes_dir();
    fs::create_dir_all(&themes).unwrap();
    fs::write(
        themes.join("custom.json"),
        r##"{"name":"Custom HC","type":"hc-light","colors":{"editor.background":"#fedcba"}}"##,
    )
    .unwrap();
    cx.update(|cx| load_user_themes(cx, &themes));
    app.write_settings(
        cx,
        json!({"theme": {"mode": "light", "light": "Custom HC"}}),
    );
    cx.read(|cx| {
        assert_eq!(active_theme(cx), "Custom HC");
        expect_color(cx, "background", 0xfedcba);
        expect_color(cx, "sample.tone", 0x444444);
    });
    app.write_settings(
        cx,
        json!({
            "theme": {"mode": "light", "light": "Custom HC"},
            "accessibility": {"high_contrast": "off"},
        }),
    );
    cx.read(|cx| {
        assert_eq!(active_theme(cx), "Custom HC");
        expect_color(cx, "sample.tone", 0x444444);
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChromeCall {
    Set(Option<WindowAppearance>),
    Read,
}

fn verify_chrome(cx: &mut TestAppContext, mode: &str, forced: WindowAppearance) {
    use WindowAppearance::{Dark, Light};

    let system = if forced == Dark { Light } else { Dark };
    let effective = Rc::new(RefCell::new(Some(forced)));
    let calls = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let set_calls = calls.clone();
        let read_calls = calls.clone();
        let set_effective = effective.clone();
        let read_effective = effective.clone();
        set_window_appearance_adapter_for_test(
            cx,
            move |value, cx| {
                set_calls
                    .borrow_mut()
                    .push((ChromeCall::Set(value), cx.windows().len()));
                *set_effective.borrow_mut() = value;
            },
            move |cx| {
                read_calls
                    .borrow_mut()
                    .push((ChromeCall::Read, cx.windows().len()));
                read_effective.borrow().unwrap_or(system)
            },
        );
        system_contrast(cx, Some(false));
    });

    let app = TestApp::builder()
        .settings(json!({"theme": {"mode": mode}}))
        .boot(cx);
    assert_eq!(
        calls
            .borrow()
            .iter()
            .filter(|(call, _)| matches!(call, ChromeCall::Set(_)))
            .copied()
            .collect::<Vec<_>>(),
        [(ChromeCall::Set(Some(forced)), 0)],
    );
    calls.borrow_mut().clear();

    cx.update(|cx| system_contrast(cx, Some(true)));
    assert_eq!(*calls.borrow(), [(ChromeCall::Set(Some(forced)), 1)]);
    calls.borrow_mut().clear();

    app.write_settings(cx, json!({"theme": {"mode": "system"}}));
    let calls = calls.borrow();
    assert_eq!(
        calls
            .iter()
            .filter(|(call, _)| matches!(call, ChromeCall::Set(_)))
            .copied()
            .collect::<Vec<_>>(),
        [(ChromeCall::Set(None), 1)],
    );
    let clear = calls
        .iter()
        .position(|(call, _)| *call == ChromeCall::Set(None))
        .unwrap();
    assert!(
        calls[clear + 1..]
            .iter()
            .any(|(call, _)| *call == ChromeCall::Read)
    );
    cx.read(|cx| {
        let expected = if system == Light {
            "Light High Contrast"
        } else {
            "Dark High Contrast"
        };
        assert_eq!(active_theme(cx), expected);
    });
}

#[gpui::test]
fn dark_chrome_is_forced_before_the_first_window_and_cleared_before_sampling(
    cx: &mut TestAppContext,
) {
    verify_chrome(cx, "dark", WindowAppearance::Dark);
}

#[gpui::test]
fn light_chrome_is_forced_before_the_first_window_and_cleared_before_sampling(
    cx: &mut TestAppContext,
) {
    verify_chrome(cx, "light", WindowAppearance::Light);
}
