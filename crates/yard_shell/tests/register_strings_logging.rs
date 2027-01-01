//! Logging tests for `Extension::register_strings` reserved-namespace refusals.

use gpui::TestAppContext;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_i18n::{CatalogError, init, set_system_locale_for_tests};
use yard_shell::Extension;

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-register-strings-logging-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn line_field<'a>(line: &'a yard_log_capture::TraceLine, name: &str) -> Option<&'a str> {
    line.fields.get(name).map(|value| value.trim_matches('"'))
}

#[gpui::test]
fn reserved_namespace_registration_logs_info_with_reason_and_no_errors(cx: &mut TestAppContext) {
    let dir = TempDir::new();
    let path = dir.path().join("settings.json");
    fs::write(&path, "{}").unwrap();

    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, path);
            init(cx);
            set_system_locale_for_tests(cx, None);
        });

        for namespace in ["app", "yard_ui"] {
            let ext = cx.update(|cx| Extension::new(cx, namespace).unwrap());
            let line_mark = trace.lines().len();
            let record_mark = trace.records().len();

            let Err(err) =
                cx.update(|cx| ext.register_strings(cx, "en", r#"{"title": "Hijacked"}"#))
            else {
                panic!("reserved namespace {namespace:?} must be refused");
            };
            assert!(
                matches!(err, CatalogError::ReservedNamespace),
                "expected ReservedNamespace for {namespace:?}, got {err:?}"
            );

            let events: Vec<_> = trace.lines()[line_mark..]
                .iter()
                .filter(|line| {
                    line.target.starts_with("yard_shell") || line.target.starts_with("yard_i18n")
                })
                .cloned()
                .collect();
            let diagnostics: Vec<_> = trace.records()[record_mark..]
                .iter()
                .filter(|record| {
                    record.target.starts_with("yard_shell")
                        || record.target.starts_with("yard_i18n")
                })
                .cloned()
                .collect();
            let info_events: Vec<_> = events
                .iter()
                .filter(|event| {
                    event.target.starts_with("yard_shell") && event.level == tracing::Level::INFO
                })
                .collect();
            assert_eq!(
                info_events.len(),
                1,
                "reserved namespace {namespace:?} must emit one info! event: {events:#?}"
            );
            assert!(
                info_events[0]
                    .message
                    .to_ascii_lowercase()
                    .contains("reserved"),
                "info! for {namespace:?} must state the reserved-namespace reason: {:#?}",
                info_events[0]
            );
            assert_eq!(
                line_field(info_events[0], "namespace"),
                Some(namespace),
                "info! for {namespace:?} must record the namespace field: {:#?}",
                info_events[0]
            );
            assert_eq!(
                line_field(info_events[0], "locale"),
                Some("en"),
                "info! for {namespace:?} must record the locale field: {:#?}",
                info_events[0]
            );

            let unexpected_trace: Vec<_> = events
                .iter()
                .filter(|event| matches!(event.level, tracing::Level::WARN | tracing::Level::ERROR))
                .collect();
            assert!(
                unexpected_trace.is_empty(),
                "reserved namespace refusal for {namespace:?} must not emit WARN/ERROR tracing events: {unexpected_trace:#?}"
            );
            assert!(
                diagnostics.is_empty(),
                "reserved namespace refusal for {namespace:?} must not emit diagnostic log records: {diagnostics:#?}"
            );
        }
    });
}
