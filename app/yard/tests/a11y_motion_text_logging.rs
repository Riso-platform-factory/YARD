use gpui::{App, TestAppContext, px};
use serde_json::json;
use yard_test::{TestApp, capture_logs, capture_trace};
use yard_ui::{A11yPreferences, set_system_a11y_preferences_for_test, ui_font_size};

yard_test::install_before_main!();

fn detect(cx: &mut App, reduce_motion: bool, text_scale: f32) {
    set_system_a11y_preferences_for_test(
        cx,
        A11yPreferences {
            high_contrast: Some(false),
            reduce_motion: Some(reduce_motion),
            text_scale: Some(text_scale),
        },
    );
}

#[gpui::test]
fn apply_span_records_the_effective_preferences_at_startup_and_on_change(cx: &mut TestAppContext) {
    cx.update(|cx| detect(cx, true, 1.5));
    capture_trace(|trace| {
        let _app = TestApp::builder()
            .settings(json!({
                "theme": {"mode": "dark"},
                "accessibility": {"high_contrast": "on"},
            }))
            .boot(cx);
        let apply = trace.group("a11y-apply").expect("startup apply span");
        assert_eq!(
            apply.fields.get("high_contrast").map(String::as_str),
            Some("true"),
        );
        assert_eq!(
            apply.fields.get("reduce_motion").map(String::as_str),
            Some("true"),
        );
        assert_eq!(
            apply
                .fields
                .get("text_scale")
                .and_then(|value| value.parse::<f32>().ok()),
            Some(1.5),
        );
        let startup_groups = trace.groups().len();
        cx.update(|cx| detect(cx, false, 2.25));
        let apply = trace
            .groups()
            .into_iter()
            .skip(startup_groups)
            .find(|group| group.name == "a11y-apply")
            .expect("live apply span");
        assert_eq!(
            apply.fields.get("high_contrast").map(String::as_str),
            Some("true"),
        );
        assert_eq!(
            apply.fields.get("reduce_motion").map(String::as_str),
            Some("false"),
        );
        assert_eq!(
            apply
                .fields
                .get("text_scale")
                .and_then(|value| value.parse::<f32>().ok()),
            Some(2.25),
        );
    });
}

fn verify_invalid_scale(cx: &mut TestAppContext, invalid: f32) {
    cx.update(|cx| detect(cx, false, 1.5));
    capture_logs(|trace| {
        let _app = TestApp::builder()
            .settings(json!({"theme": {"ui_font_size": 20}}))
            .boot(cx);
        for _ in 0..2 {
            cx.update(|cx| detect(cx, false, invalid));
            assert_eq!(cx.read(ui_font_size), px(20.), "invalid scale {invalid:?}");
        }
        let warnings = trace
            .records()
            .into_iter()
            .filter(|record| {
                record.level == log::Level::Warn
                    && record.target.starts_with("yard_ui::")
                    && record.message.contains("scale")
            })
            .collect::<Vec<_>>();
        assert_eq!(
            warnings.len(),
            1,
            "invalid scale {invalid:?}: {:?}",
            trace.records()
        );
    });
}

#[gpui::test]
fn zero_scale_is_ignored_and_warns_once(cx: &mut TestAppContext) {
    verify_invalid_scale(cx, 0.);
}

#[gpui::test]
fn negative_scale_is_ignored_and_warns_once(cx: &mut TestAppContext) {
    verify_invalid_scale(cx, -0.5);
}

#[gpui::test]
fn nan_scale_is_ignored_and_warns_once(cx: &mut TestAppContext) {
    verify_invalid_scale(cx, f32::NAN);
}

#[gpui::test]
fn infinite_scale_is_ignored_and_warns_once(cx: &mut TestAppContext) {
    verify_invalid_scale(cx, f32::INFINITY);
}
