use gpui::{
    App, AppContext, Bounds, Context, Entity, Focusable, Global, InteractiveElement, IntoElement,
    ParentElement, Pixels, Render, Styled, TestAppContext, VisualTestContext, Window, div, px,
    size,
};
use serde_json::json;
use std::{fs, time::Duration};
use yard_shell::Extension;
use yard_test::TestApp;
use yard_ui::{
    A11yPreferences, TextInput, Toast, ToastKind, ToastLayer, set_system_a11y_preferences_for_test,
    ui_font_size,
};

fn detect(cx: &mut App, reduce_motion: Option<bool>, text_scale: Option<f32>) {
    set_system_a11y_preferences_for_test(
        cx,
        A11yPreferences {
            high_contrast: None,
            reduce_motion,
            text_scale,
        },
    );
}

fn verify_motion(
    cx: &mut TestAppContext,
    setting: &str,
    initial: Option<bool>,
    expected: [bool; 3],
) {
    cx.update(|cx| detect(cx, initial, None));
    let _app = TestApp::builder()
        .settings(json!({"accessibility": {"reduce_motion": setting}}))
        .boot(cx);
    let detected = [Some(true), Some(false), None];
    let initial_index = detected.iter().position(|&value| value == initial).unwrap();
    assert_eq!(
        cx.read(App::reduce_motion),
        expected[initial_index],
        "startup: {setting}, {initial:?}",
    );
    for (detected, enabled) in detected.into_iter().zip(expected) {
        cx.update(|cx| detect(cx, detected, None));
        assert_eq!(
            cx.read(App::reduce_motion),
            enabled,
            "live: {setting}, {detected:?}",
        );
    }
}

macro_rules! motion_case {
    ($name:ident, $setting:literal, $initial:expr, $expected:expr) => {
        #[gpui::test]
        fn $name(cx: &mut TestAppContext) {
            verify_motion(cx, $setting, $initial, $expected);
        }
    };
}

motion_case!(
    system_detected_on,
    "system",
    Some(true),
    [true, false, false]
);
motion_case!(
    system_detected_off,
    "system",
    Some(false),
    [true, false, false]
);
motion_case!(system_undetected, "system", None, [true, false, false]);
motion_case!(on_detected_on, "on", Some(true), [true; 3]);
motion_case!(on_detected_off, "on", Some(false), [true; 3]);
motion_case!(on_undetected, "on", None, [true; 3]);
motion_case!(off_detected_on, "off", Some(true), [false; 3]);
motion_case!(off_detected_off, "off", Some(false), [false; 3]);
motion_case!(off_undetected, "off", None, [false; 3]);

#[gpui::test]
fn motion_override_updates_gpui_on_settings_reload(cx: &mut TestAppContext) {
    cx.update(|cx| detect(cx, Some(false), None));
    let app = TestApp::builder().boot(cx);
    assert!(!cx.read(App::reduce_motion));
    app.write_settings(cx, json!({"accessibility": {"reduce_motion": "on"}}));
    assert!(cx.read(App::reduce_motion));
    cx.update(|cx| detect(cx, Some(true), None));
    app.write_settings(cx, json!({"accessibility": {"reduce_motion": "off"}}));
    assert!(!cx.read(App::reduce_motion));
    app.write_settings(cx, json!({"accessibility": {"reduce_motion": "system"}}));
    assert!(cx.read(App::reduce_motion));
}

fn verify_scale(cx: &mut TestAppContext, configured: f32, base: f32) {
    cx.update(|cx| detect(cx, None, Some(1.5)));
    let settings = json!({"theme": {"ui_font_size": configured}});
    let original = format!("{}\n", serde_json::to_string_pretty(&settings).unwrap()).into_bytes();
    let app = TestApp::builder().settings(settings).boot(cx);
    let path = app.paths().settings_file();
    assert_eq!(
        fs::read(&path).unwrap(),
        original,
        "startup preserves settings bytes"
    );
    assert_eq!(cx.read(ui_font_size), px(base * 1.5), "startup scale");

    for (detected, factor) in [(Some(2.25), 2.25), (None, 1.0), (Some(1.5), 1.5)] {
        cx.update(|cx| detect(cx, None, detected));
        assert_eq!(cx.read(ui_font_size), px(base * factor), "live scale");
        assert_eq!(fs::read(&path).unwrap(), original);
    }
    app.write_settings(
        cx,
        json!({
            "theme": {"ui_font_size": configured},
            "accessibility": {"text_scale": "off"},
        }),
    );
    let opted_out = fs::read(&path).unwrap();
    assert_eq!(cx.read(ui_font_size), px(base), "live settings opt-out");
    cx.update(|cx| detect(cx, None, Some(2.25)));
    assert_eq!(
        cx.read(ui_font_size),
        px(base),
        "opt-out ignores live scale"
    );
    assert_eq!(fs::read(&path).unwrap(), opted_out);

    app.write_settings(
        cx,
        json!({
            "theme": {"ui_font_size": 24.0},
            "accessibility": {"text_scale": "system"},
        }),
    );
    assert_eq!(
        cx.read(ui_font_size),
        px(54.),
        "scale and base reload together"
    );
}

#[gpui::test]
fn scale_multiplies_the_configured_font(cx: &mut TestAppContext) {
    verify_scale(cx, 20., 20.);
}

#[gpui::test]
fn scale_multiplies_after_the_minimum_base_clamp(cx: &mut TestAppContext) {
    verify_scale(cx, 3., 6.);
}

#[gpui::test]
fn scale_multiplies_after_the_maximum_base_clamp(cx: &mut TestAppContext) {
    verify_scale(cx, 130., 100.);
}

#[gpui::test]
fn startup_text_scale_off_ignores_a_detected_factor(cx: &mut TestAppContext) {
    cx.update(|cx| detect(cx, None, Some(2.25)));
    let _app = TestApp::builder()
        .settings(json!({
            "theme": {"ui_font_size": 20},
            "accessibility": {"text_scale": "off"},
        }))
        .boot(cx);
    assert_eq!(cx.read(ui_font_size), px(20.));
}

fn draw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has no layout"))
}

struct InputProbe(Entity<TextInput>);

impl Render for InputProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "A11Y-INPUT".into())
            .w(px(280.))
            .child(self.0.clone())
    }
}

struct ProbeInput(Entity<TextInput>);
impl Global for ProbeInput {}

fn input_extension(cx: &mut App, ext: &Extension) {
    yard_shell::set_window_title(cx, "Text Scale");
    ext.register(cx, "a11y_probe.input", &[], |_, _, window, cx| {
        let input = cx.new(|cx| TextInput::new(window, cx).placeholder("Search"));
        cx.set_global(ProbeInput(input.clone()));
        cx.new(|_| InputProbe(input)).into()
    });
    ext.place_root(cx, "root", "a11y_probe.input");
}

fn focus_input(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        let focus = cx.global::<ProbeInput>().0.focus_handle(cx);
        focus.focus(window, cx);
    });
}

fn painted_caret(visual: &mut VisualTestContext) -> Option<(Pixels, bool)> {
    draw(visual);
    let input = bounds(visual, "A11Y-INPUT");
    visual.update(|window, _| {
        let scale = window.scale_factor();
        let input = input.scale(scale);
        window
            .painted_quads()
            .into_iter()
            .find(|quad| {
                quad.bounds.size.width == px(2.).scale(scale)
                    && quad.bounds.top() == input.top()
                    && quad.bounds.bottom() <= input.bottom()
                    && quad.bounds.left() == input.left()
                    && quad.background.as_solid().is_some_and(|color| color.a > 0.)
            })
            .map(|quad| {
                let height = px(quad.bounds.size.height.as_f32() / scale);
                let unclipped = quad.bounds.intersect(&quad.content_mask.bounds) == quad.bounds;
                (height, unclipped)
            })
    })
}

fn caret_is_unclipped(visual: &mut VisualTestContext) -> Option<bool> {
    painted_caret(visual).map(|(_, unclipped)| unclipped)
}

#[gpui::test]
fn caret_is_steady_while_focused_then_resumes_blinking(cx: &mut TestAppContext) {
    cx.update(|cx| detect(cx, Some(true), None));
    let app = TestApp::builder()
        .extension("a11y_probe", input_extension)
        .boot(cx);
    let mut visual = app.visual(cx);
    assert!(caret_is_unclipped(&mut visual).is_none(), "unfocused input");
    focus_input(&mut visual);
    assert!(
        caret_is_unclipped(&mut visual) == Some(true),
        "focused input"
    );
    for tick in 1..=4 {
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
        assert!(
            caret_is_unclipped(&mut visual) == Some(true),
            "caret vanished at tick {tick}"
        );
    }

    cx.update(|cx| detect(cx, Some(false), None));
    let samples = (0..4)
        .map(|_| {
            cx.executor().advance_clock(Duration::from_millis(500));
            cx.run_until_parked();
            caret_is_unclipped(&mut visual) == Some(true)
        })
        .collect::<Vec<_>>();
    assert!(
        samples
            .windows(3)
            .any(|ticks| ticks == [true, false, true] || ticks == [false, true, false]),
        "expected alternating focused caret after reduced motion ends: {samples:?}",
    );
}

#[gpui::test]
fn shell_title_label_and_input_have_room_at_225_percent(cx: &mut TestAppContext) {
    cx.update(|cx| detect(cx, None, Some(1.0)));
    let app = TestApp::builder()
        .extension("a11y_probe", input_extension)
        .boot(cx);
    let mut visual = app.visual(cx);
    let title = "WINDOW-TITLE-Text Scale";
    let title_height = bounds(&mut visual, title).size.height;
    focus_input(&mut visual);
    // The caret spans the input line, while the probe wrapper fills the shell body.
    let (input_height, baseline_unclipped) = painted_caret(&mut visual).expect("baseline caret");
    assert!(title_height > px(0.) && input_height > px(0.));
    assert!(baseline_unclipped, "baseline input line is clipped");

    cx.update(|cx| detect(cx, None, Some(2.25)));
    let (scaled_height, scaled_unclipped) = painted_caret(&mut visual).expect("scaled caret");
    let scaled_title = bounds(&mut visual, title);
    let scaled_input = bounds(&mut visual, "A11Y-INPUT");
    assert!(
        scaled_title.size.height >= title_height * 2.25 - px(2.),
        "title label height: {title_height:?} -> {:?}",
        scaled_title.size.height
    );
    assert!(
        scaled_height >= input_height * 2.25 - px(2.),
        "input line height: {input_height:?} -> {scaled_height:?}",
    );
    assert!(
        scaled_title.top() >= px(0.) && scaled_title.bottom() <= scaled_input.top(),
        "title label runs into the body: title {scaled_title:?}, input {scaled_input:?}",
    );

    assert!(scaled_unclipped, "scaled input line is clipped");
}

fn toast_frame(visual: &mut VisualTestContext) -> (Bounds<Pixels>, f32) {
    draw(visual);
    let toast = bounds(visual, "TOAST");
    let opacity = visual.update(|window, cx| {
        let surface = yard_ui::color("surface_background", cx).unwrap();
        window
            .painted_quads()
            .iter()
            .filter(|quad| quad.bounds == toast.scale(window.scale_factor()))
            .filter_map(|quad| quad.background.as_solid())
            .find(|color| (color.h, color.s, color.l) == (surface.h, surface.s, surface.l))
            .expect("toast surface quad")
            .a
    });
    (toast, opacity)
}

fn show_toast(visual: &mut VisualTestContext, layer: &Entity<ToastLayer>) {
    visual.update(|_, cx| {
        layer.update(cx, |layer, cx| {
            layer.show_toast(Toast::new(ToastKind::Info, "Scale and motion"), cx);
        });
    });
}

#[gpui::test]
fn toast_starts_at_its_final_position_and_opacity_with_reduced_motion(cx: &mut TestAppContext) {
    cx.update(|cx| detect(cx, Some(false), None));
    let _app = TestApp::builder().boot(cx);
    let window = cx.open_window(size(px(800.), px(600.)), |_, _| ToastLayer::new());
    let layer = window.root(cx).expect("toast layer root");
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    show_toast(&mut visual, &layer);
    let animated_start = toast_frame(&mut visual);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let animated_end = toast_frame(&mut visual);
    assert_ne!(animated_start.0, animated_end.0, "normal toast slides");
    assert!(animated_start.1 < animated_end.1, "normal toast fades in");

    cx.update(|cx| detect(cx, Some(true), None));
    let rendered = std::rc::Rc::new(std::cell::Cell::new(false));
    let observed = rendered.clone();
    visual.update(|_, cx| {
        layer.update(cx, |layer, cx| {
            layer.hide_toast(yard_ui::ToastHideReason::HideToast, cx);
            // Keep the message width identical so the frame can be compared.
            layer.show_toast(
                Toast::localized(ToastKind::Info, move |_| {
                    observed.set(true);
                    "Scale and motion".into()
                }),
                cx,
            );
        });
    });
    rendered.set(false);
    let reduced_motion_frame = toast_frame(&mut visual);
    assert!(rendered.get(), "the frame painted the newly shown toast");
    assert_eq!(
        reduced_motion_frame, animated_end,
        "first reduced-motion paint"
    );
}

#[gpui::test]
fn completed_toast_entrance_does_not_restart_when_motion_returns(cx: &mut TestAppContext) {
    cx.update(|cx| detect(cx, Some(true), None));
    let _app = TestApp::builder().boot(cx);
    let window = cx.open_window(size(px(800.), px(600.)), |_, _| ToastLayer::new());
    let layer = window.root(cx).expect("toast layer root");
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, _| window.activate_window());
    cx.run_until_parked();
    show_toast(&mut visual, &layer);
    cx.run_until_parked();
    let completed = toast_frame(&mut visual);
    assert_eq!(completed.1, 1.0);

    cx.executor().advance_clock(Duration::from_millis(50));
    cx.run_until_parked();
    cx.update(|cx| detect(cx, Some(false), None));
    let after_change = toast_frame(&mut visual);

    cx.executor().advance_clock(Duration::from_millis(9949));
    cx.run_until_parked();
    assert!(cx.read(|cx| layer.read(cx).has_active_toast()));
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert!(
        !cx.read(|cx| layer.read(cx).has_active_toast()),
        "the original 10-second dismiss deadline still applies"
    );
    assert_eq!(after_change, completed, "motion change restarted entrance");
}

#[gpui::test]
fn pending_provider_reduces_startup_motion_until_the_first_read(cx: &mut TestAppContext) {
    cx.update(yard_ui::set_system_a11y_preferences_pending_for_test);
    let _app = TestApp::builder().boot(cx);
    assert!(cx.read(yard_ui::reduced_motion));
    assert!(cx.read(App::reduce_motion));

    let window = cx.open_window(size(px(800.), px(600.)), |_, _| ToastLayer::new());
    let layer = window.root(cx).expect("toast layer root");
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    show_toast(&mut visual, &layer);
    let startup_frame = toast_frame(&mut visual);
    assert_eq!(startup_frame.1, 1.0, "startup toast is immediately opaque");

    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    assert!(cx.read(yard_ui::reduced_motion));
    assert_eq!(toast_frame(&mut visual), startup_frame);
    cx.update(|cx| detect(cx, Some(false), None));
    assert!(!cx.read(yard_ui::reduced_motion));
    assert!(!cx.read(App::reduce_motion));

    show_toast(&mut visual, &layer);
    assert_eq!(toast_frame(&mut visual), startup_frame);
    visual.update(|_, cx| {
        layer.update(cx, |layer, cx| {
            layer.hide_toast(yard_ui::ToastHideReason::HideToast, cx);
        });
    });
    let animated_start = toast_frame(&mut visual);
    assert_ne!(animated_start.0, startup_frame.0, "the new toast slides");
    assert!(animated_start.1 < startup_frame.1, "the new toast fades");
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(
        toast_frame(&mut visual),
        startup_frame,
        "the startup toast began at the normal entrance's endpoint"
    );
}

#[gpui::test]
fn pending_provider_falls_back_to_normal_motion_at_500_ms(cx: &mut TestAppContext) {
    cx.update(yard_ui::set_system_a11y_preferences_pending_for_test);
    let _app = TestApp::builder().boot(cx);
    assert!(cx.read(yard_ui::reduced_motion));

    cx.executor().advance_clock(Duration::from_millis(499));
    cx.run_until_parked();
    assert!(cx.read(yard_ui::reduced_motion));
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert!(!cx.read(yard_ui::reduced_motion));
    assert!(!cx.read(App::reduce_motion));
}
