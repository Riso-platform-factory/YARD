//! Logging and privacy checks for `yard_settings/policy` and policy-aware consumers
//! (`http-configure` and `theme-apply`).

#![cfg(feature = "dev")]

yard_log_capture::install_before_main!();

use gpui::TestAppContext;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_settings::{PolicyRead, PolicySource, init, is_managed, load, load_policies};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-policy-logging-{}-{}-{nanos:x}",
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

struct FakePolicySource {
    name: &'static str,
    read: PolicyRead,
}

impl FakePolicySource {
    fn loaded(
        name: &'static str,
        entries: impl IntoIterator<Item = (&'static str, Value)>,
    ) -> Self {
        Self {
            name,
            read: PolicyRead::Loaded(
                entries
                    .into_iter()
                    .map(|(key, value)| (key.to_owned(), value))
                    .collect(),
            ),
        }
    }

    fn missing(name: &'static str) -> Self {
        Self {
            name,
            read: PolicyRead::Missing,
        }
    }
}

impl PolicySource for FakePolicySource {
    fn name(&self) -> &'static str {
        self.name
    }

    fn read(&self) -> PolicyRead {
        self.read.clone()
    }
}

fn watched(target: &str) -> bool {
    target.starts_with("yard_settings")
        || target.starts_with("yard_http")
        || target.starts_with("yard_ui")
}

fn text(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(value)
}

fn assert_no_warnings_or_errors(trace: &yard_log_capture::Trace, context: &str) {
    let diag: Vec<_> = trace
        .records()
        .into_iter()
        .filter(|r| watched(&r.target) && r.level <= log::Level::Warn)
        .collect();
    let lines: Vec<_> = trace
        .lines()
        .into_iter()
        .filter(|l| watched(&l.target) && l.level <= tracing::Level::WARN)
        .collect();
    assert!(
        diag.is_empty() && lines.is_empty(),
        "unexpected WARN/ERROR during {context}: diagnostics={diag:?}, traces={lines:?}"
    );
}

#[gpui::test]
fn managed_consumer_logging(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    // `theme-apply` stops logging the mode value when `theme.mode` is managed,
    // while still logging it when unmanaged.
    for (managed_mode, user_mode, expected_theme) in [
        ("dark", "light", "One Dark"),
        ("light", "dark", "One Light"),
    ] {
        let path = temp
            .path()
            .join(format!("theme-managed-{managed_mode}.json"));
        fs::write(&path, format!(r#"{{"theme": {{"mode": "{user_mode}"}}}}"#)).unwrap();
        let source = FakePolicySource::loaded("fake-theme", [("ThemeMode", json!(managed_mode))]);
        let app = cx.new_app();
        yard_log_capture::capture_logs(|trace| {
            app.update(|cx| {
                init(cx);
                load(cx, path);
                load_policies(cx, &source);
                yard_ui::init(cx);
                yard_ui::apply_theme_setting(cx);
            });
            app.read(|cx| {
                assert!(is_managed(cx, "theme", "mode"));
                assert_eq!(yard_ui::active_theme(cx), expected_theme);
            });
            let groups = trace.groups();
            let apply_spans: Vec<_> = groups
                .iter()
                .filter(|g| watched(&g.target) && g.name == "theme-apply")
                .collect();
            assert!(
                !apply_spans.is_empty(),
                "expected at least one theme-apply group: {groups:#?}"
            );
            for span in &apply_spans {
                assert_eq!(span.level, tracing::Level::INFO);
                assert!(span.entered, "`theme-apply` must be entered: {span:#?}");
                if let Some(mode) = span.fields.get("mode") {
                    assert!(
                        !text(mode).eq_ignore_ascii_case(managed_mode),
                        "theme-apply must not log managed mode value {managed_mode:?}: {span:?}"
                    );
                }
            }
            assert_no_warnings_or_errors(trace, "managed theme-apply");
        });
    }

    // Control: unmanaged `theme.mode` still logs its mode value in `theme-apply`.
    {
        let path = temp.path().join("theme-unmanaged.json");
        fs::write(&path, r#"{"theme": {"mode": "light"}}"#).unwrap();
        let app = cx.new_app();
        yard_log_capture::capture_logs(|trace| {
            app.update(|cx| {
                init(cx);
                load(cx, path);
                load_policies(cx, &FakePolicySource::missing("fake-none"));
                yard_ui::init(cx);
                yard_ui::apply_theme_setting(cx);
            });
            app.read(|cx| {
                assert!(!is_managed(cx, "theme", "mode"));
                assert_eq!(yard_ui::active_theme(cx), "One Light");
            });
            let groups = trace.groups();
            let apply_span = groups
                .iter()
                .find(|g| watched(&g.target) && g.name == "theme-apply")
                .expect("unmanaged theme-apply span");
            assert_eq!(
                apply_span.fields.get("mode").map(|value| text(value)),
                Some("light"),
                "unmanaged theme-apply must retain existing mode diagnostic: {apply_span:?}"
            );
        });
    }
}
