use gpui::{App, TestAppContext};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fmt,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tracing::{
    Event, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
};
use yard_test::{TestApp, Trace, capture_logs};
use yard_ui::{
    A11yPreferences, set_system_a11y_preferences_for_test, set_system_a11y_read_error_for_test,
};

yard_test::install_before_main!();

fn contrast(cx: &mut App, high_contrast: Option<bool>) {
    set_system_a11y_preferences_for_test(
        cx,
        A11yPreferences {
            high_contrast,
            reduce_motion: None,
            text_scale: None,
        },
    );
}

fn snapshots(trace: &Trace) -> usize {
    trace
        .groups()
        .iter()
        .filter(|group| group.name == "color-snapshot")
        .count()
}

#[gpui::test]
fn preference_reads_and_effective_updates_log_once(cx: &mut TestAppContext) {
    cx.update(|cx| contrast(cx, Some(false)));
    let app = TestApp::builder()
        .settings(json!({"theme":{"mode":"dark"}}))
        .boot(cx);

    capture_logs(|trace| {
        cx.update(|cx| contrast(cx, Some(true)));
        let read = trace
            .group("a11y-preferences")
            .expect("preference read span");
        assert!(
            read.fields
                .get("source")
                .is_some_and(|value| !value.is_empty())
        );
        let apply = trace.group("a11y-apply").expect("preference apply span");
        assert_eq!(
            apply.fields.get("high_contrast").map(String::as_str),
            Some("true")
        );
        for field in ["reduce_motion", "text_scale"] {
            assert!(
                apply.fields.contains_key(field),
                "missing {field} in {apply:?}"
            );
        }
        assert_eq!(snapshots(trace), 1, "theme and registry share one snapshot");
        cx.update(|cx| contrast(cx, Some(true)));
        assert_eq!(snapshots(trace), 1, "duplicate input changed the snapshot");
    });

    capture_logs(|trace| {
        cx.update(|cx| contrast(cx, None));
        cx.update(|cx| contrast(cx, Some(false)));
        cx.update(|cx| contrast(cx, None));
        assert_eq!(
            snapshots(trace),
            1,
            "only the exit from high contrast changes the snapshot"
        );
        let unsupported = trace
            .lines()
            .into_iter()
            .filter(|line| {
                line.target.starts_with("yard_ui::")
                    && line.level.as_str() == "DEBUG"
                    && line.message.contains("unsupported")
                    && (line.message.contains("high_contrast")
                        || line.fields.values().any(|value| value == "high_contrast"))
            })
            .count();
        assert_eq!(unsupported, 1, "{:?}", trace.lines());
    });

    capture_logs(|trace| {
        let fault = "test contrast read failure";
        let other_fault = "test contrast subscription failure";
        cx.update(|cx| contrast(cx, Some(true)));
        for cause in [fault, fault, other_fault, other_fault] {
            cx.update(|cx| set_system_a11y_read_error_for_test(cx, cause));
            cx.read(|cx| assert_eq!(yard_ui::active_theme(cx), "One Dark"));
        }
        for cause in [fault, other_fault] {
            let warnings = trace
                .records()
                .into_iter()
                .filter(|record| {
                    record.target.starts_with("yard_ui::")
                        && record.level == log::Level::Warn
                        && record.message.contains(cause)
                })
                .count();
            assert_eq!(warnings, 1, "{:?}", trace.records());
        }
    });

    capture_logs(|trace| {
        cx.update(|cx| contrast(cx, Some(true)));
        let initial = snapshots(trace);
        app.write_settings(
            cx,
            json!({
                "theme": {"mode": "dark"},
                "accessibility": {"high_contrast": "off"},
            }),
        );
        assert_eq!(
            snapshots(trace) - initial,
            1,
            "settings change rebuilds once"
        );
    });
    // A subscriber that only reads initial fields reproduces the lifecycle layer's behavior.
    app.write_settings(
        cx,
        json!({"theme": {"mode": "dark", "dark": "Dark High Contrast"}}),
    );
    let seen = Arc::new(AtomicBool::new(false));
    tracing::subscriber::with_default(InitialApplyFields(seen.clone()), || {
        cx.update(|cx| contrast(cx, Some(false)));
    });
    assert!(seen.load(Ordering::Relaxed));
}

struct InitialApplyFields(Arc<AtomicBool>);

impl Subscriber for InitialApplyFields {
    fn enabled(&self, meta: &Metadata<'_>) -> bool {
        meta.name() == "a11y-apply"
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        struct Fields(BTreeMap<&'static str, String>);
        impl Visit for Fields {
            fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
                self.0.insert(field.name(), format!("{value:?}"));
            }
        }

        let mut fields = Fields(BTreeMap::new());
        attributes.record(&mut fields);
        assert_eq!(
            fields.0.get("high_contrast").map(String::as_str),
            Some("true")
        );
        assert_eq!(
            fields.0.get("reduce_motion").map(String::as_str),
            Some("false")
        );
        assert_eq!(fields.0.get("text_scale").map(String::as_str), Some("1.0"));
        self.0.store(true, Ordering::Relaxed);
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, _: &Event<'_>) {}
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}
