//! Lifecycle trace and diagnostic log tests for `yard_i18n/catalog`.

use gpui::TestAppContext;
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_i18n::{CatalogError, init, locale, register, set_system_locale_for_tests, t};
use yard_log_capture::{Trace, TraceLine, group_and_descendants};
use yard_settings::WriteOutcome;

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-i18n-logging-{}-{}-{nanos:x}",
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

fn i18n_lines(trace: &Trace) -> Vec<TraceLine> {
    trace
        .lines()
        .into_iter()
        .filter(|line| line.target.starts_with("yard_i18n"))
        .collect()
}

fn lifecycle_warn_count(trace: &Trace) -> usize {
    let trace_warns = i18n_lines(trace)
        .into_iter()
        .filter(|line| line.level == tracing::Level::WARN)
        .count();
    let diag_warns = trace
        .records()
        .into_iter()
        .filter(|record| record.target.starts_with("yard_i18n") && record.level == log::Level::Warn)
        .count();
    trace_warns + diag_warns
}

fn lines_under(trace: &Trace, root_id: u64) -> Vec<TraceLine> {
    let groups = trace.groups();
    let ids = group_and_descendants(&groups, root_id);
    trace
        .lines()
        .into_iter()
        .filter(|line| line.group.is_some_and(|id| ids.contains(&id)))
        .collect()
}

fn assert_no_i18n_errors(trace: &Trace) {
    let trace_errors: Vec<_> = trace
        .lines()
        .into_iter()
        .filter(|line| line.target.starts_with("yard_i18n") && line.level == tracing::Level::ERROR)
        .collect();
    let diag_errors: Vec<_> = trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard_i18n") && record.level == log::Level::Error
        })
        .collect();
    assert!(
        trace_errors.is_empty() && diag_errors.is_empty(),
        "unexpected errors: trace={trace_errors:#?}, diagnostics={diag_errors:#?}"
    );
}

#[gpui::test]
fn logging_covers_registration_locale_apply_and_missing_key_warnings(cx: &mut TestAppContext) {
    let dir = TempDir::new();
    let path = dir.path().join("settings.json");
    fs::write(&path, "{}").unwrap();

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, path);
        init(cx);
        set_system_locale_for_tests(cx, None);
    });

    // 0. Before any catalog is registered, requesting `en` or `en-US` must never
    //    emit the "no catalog" info message.
    for tag in ["en", "en-US"] {
        yard_log_capture::capture_logs(|trace| {
            let task =
                cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!(tag)));
            let outcome = settle(cx, task);
            assert_eq!(outcome, WriteOutcome::Written);
            let info_events: Vec<_> = i18n_lines(trace)
                .into_iter()
                .filter(|line| line.level == tracing::Level::INFO)
                .collect();
            assert!(
                info_events.is_empty(),
                "no \"no catalog\" info! may be emitted for {tag:?}: {info_events:#?}"
            );
            assert_no_i18n_errors(trace);
        });
    }
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!(null)));
    let outcome = settle(cx, task);
    assert_eq!(outcome, WriteOutcome::Written);

    // 1. catalog-register{namespace, locale, keys} with `keys` as an opening field
    //    and debug!("registered").
    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            register(
                cx,
                "app",
                "en",
                r#"{"hello": "Hello", "only_en": "Only English"}"#,
            )
            .unwrap();
        });
        let register_span = trace
            .groups()
            .into_iter()
            .find(|group| group.target.starts_with("yard_i18n") && group.name == "catalog-register")
            .unwrap_or_else(|| panic!("expected catalog-register span, got {:#?}", trace.groups()));
        assert_eq!(register_span.level, tracing::Level::INFO);
        assert!(
            register_span.entered,
            "catalog-register span must be entered while registration runs"
        );
        assert_eq!(
            register_span.fields.get("namespace").map(String::as_str),
            Some("app"),
            "catalog-register fields: {:#?}",
            register_span.fields
        );
        assert_eq!(
            register_span.fields.get("locale").map(String::as_str),
            Some("en"),
            "catalog-register fields: {:#?}",
            register_span.fields
        );
        assert_eq!(
            register_span.fields.get("keys").map(String::as_str),
            Some("2"),
            "catalog-register must supply `keys`: {:#?}",
            register_span.fields
        );
        let in_register = lines_under(trace, register_span.id);
        assert!(
            in_register
                .iter()
                .any(|line| line.level == tracing::Level::DEBUG && line.message == "registered"),
            "expected debug!(\"registered\") inside catalog-register, got {in_register:#?}"
        );
        assert_no_i18n_errors(trace);
        let i18n_diags: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|r| r.target.starts_with("yard_i18n"))
            .collect();
        assert!(
            i18n_diags.is_empty(),
            "valid catalog registration must not emit diagnostics: {i18n_diags:#?}"
        );
    });

    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            register(cx, "app", "vi", r#"{"hello": "Xin chào"}"#).unwrap();
        });
        let vi_span = trace
            .groups()
            .into_iter()
            .find(|group| group.target.starts_with("yard_i18n") && group.name == "catalog-register")
            .unwrap_or_else(|| {
                panic!(
                    "expected catalog-register span for vi, got {:#?}",
                    trace.groups()
                )
            });
        assert_eq!(vi_span.fields.get("locale").map(String::as_str), Some("vi"));
        assert_eq!(
            vi_span.fields.get("keys").map(String::as_str),
            Some("1"),
            "catalog-register must supply `keys`: {:#?}",
            vi_span.fields
        );
        assert_no_i18n_errors(trace);
    });

    // 2. Malformed catalog logs ERROR inside catalog-register and never logs "registered".
    yard_log_capture::capture_logs(|trace| {
        let err = cx
            .update(|cx| register(cx, "app", "en", r#"{"good": "No", "bad": 42}"#))
            .expect_err("malformed catalog must be refused");
        match err {
            CatalogError::BadValue { key } => assert_eq!(key, "bad"),
            other => panic!("expected BadValue {{ key: \"bad\" }}, got {other:?}"),
        }
        let bad_span = trace
            .groups()
            .into_iter()
            .find(|group| group.target.starts_with("yard_i18n") && group.name == "catalog-register")
            .unwrap_or_else(|| {
                panic!(
                    "expected catalog-register span on failure, got {:#?}",
                    trace.groups()
                )
            });
        assert_eq!(bad_span.level, tracing::Level::INFO);
        assert!(bad_span.entered, "catalog-register span must be entered");
        let in_bad = lines_under(trace, bad_span.id);
        assert!(
            !in_bad.iter().any(|line| line.message == "registered"),
            "malformed catalog must not log \"registered\": {in_bad:#?}"
        );
        let trace_errors: Vec<_> = in_bad
            .iter()
            .filter(|line| line.level == tracing::Level::ERROR)
            .collect();
        let diag_errors: Vec<_> = trace
            .records_in(&bad_span)
            .into_iter()
            .filter(|record| {
                record.target.starts_with("yard_i18n") && record.level == log::Level::Error
            })
            .collect();
        assert!(
            trace_errors.len() <= 1
                && diag_errors.len() <= 1
                && (trace_errors.len() + diag_errors.len()) >= 1,
            "malformed catalog must emit one ERROR inside catalog-register: trace={trace_errors:#?}, diagnostics={diag_errors:#?}"
        );
        for record in &diag_errors {
            assert!(
                !record.message.is_empty(),
                "diagnostic error must carry a message"
            );
        }
    });

    // 3. `fi -> es -> fi` in one update emits the "no catalog" info! exactly once,
    //    inside `locale-apply`.
    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            set_system_locale_for_tests(cx, Some("fi"));
            set_system_locale_for_tests(cx, Some("es"));
            set_system_locale_for_tests(cx, Some("fi"));
        });
        cx.run_until_parked();
        let info_events: Vec<_> = i18n_lines(trace)
            .into_iter()
            .filter(|line| line.level == tracing::Level::INFO)
            .collect();
        assert_eq!(
            info_events.len(),
            1,
            "fi -> es -> fi in one update must emit the \"no catalog\" message once: {info_events:#?}"
        );
        let groups = trace.groups();
        assert!(
            groups.iter().any(|group| {
                group.target.starts_with("yard_i18n")
                    && group.name == "locale-apply"
                    && info_events[0]
                        .group
                        .is_some_and(|id| group_and_descendants(&groups, group.id).contains(&id))
            }),
            "\"no catalog\" info! must be emitted inside locale-apply: event={:#?}, groups={groups:#?}",
            info_events[0]
        );
        assert_no_i18n_errors(trace);
    });

    // 3b. Requesting `FI` in a later update must not emit a second "no catalog" notice.
    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| set_system_locale_for_tests(cx, Some("FI")));
        cx.run_until_parked();
        let info_events: Vec<_> = i18n_lines(trace)
            .into_iter()
            .filter(|line| line.level == tracing::Level::INFO)
            .collect();
        assert!(
            info_events.is_empty(),
            "FI after fi must not emit a second \"no catalog\" notice: {info_events:#?}"
        );
        assert_no_i18n_errors(trace);
    });

    // 3c. An unchanged request opens no `locale-apply` span.
    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| set_system_locale_for_tests(cx, Some("FI")));
        cx.run_until_parked();
        let groups = trace.groups();
        assert!(
            !groups
                .iter()
                .any(|group| group.target.starts_with("yard_i18n") && group.name == "locale-apply"),
            "unchanged request must not open a locale-apply span: {groups:#?}"
        );
        let info_events: Vec<_> = i18n_lines(trace)
            .into_iter()
            .filter(|line| line.level == tracing::Level::INFO)
            .collect();
        assert!(
            info_events.is_empty(),
            "unchanged request must not emit info events: {info_events:#?}"
        );
        assert_no_i18n_errors(trace);
    });

    // 3d. Resetting to `None` and then requesting `fi` again emits one fresh notice.
    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| set_system_locale_for_tests(cx, None));
        cx.run_until_parked();
        let info_events: Vec<_> = i18n_lines(trace)
            .into_iter()
            .filter(|line| line.level == tracing::Level::INFO)
            .collect();
        assert!(
            info_events.is_empty(),
            "resetting to None must not emit a \"no catalog\" notice: {info_events:#?}"
        );
        assert_no_i18n_errors(trace);
    });

    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| set_system_locale_for_tests(cx, Some("fi")));
        cx.run_until_parked();
        let info_events: Vec<_> = i18n_lines(trace)
            .into_iter()
            .filter(|line| line.level == tracing::Level::INFO)
            .collect();
        assert_eq!(
            info_events.len(),
            1,
            "fi after None must emit one fresh \"no catalog\" notice: {info_events:#?}"
        );
        let groups = trace.groups();
        assert!(
            groups.iter().any(|group| {
                group.target.starts_with("yard_i18n")
                    && group.name == "locale-apply"
                    && info_events[0]
                        .group
                        .is_some_and(|id| group_and_descendants(&groups, group.id).contains(&id))
            }),
            "\"no catalog\" info! after reset must be emitted inside locale-apply: event={:#?}, groups={groups:#?}",
            info_events[0]
        );
        assert_no_i18n_errors(trace);
    });

    cx.update(|cx| set_system_locale_for_tests(cx, None));
    cx.run_until_parked();

    // 4. locale-apply{source, status} with debug!("applied").
    yard_log_capture::capture_logs(|trace| {
        let task =
            cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!("vi")));
        let outcome = settle(cx, task);
        assert_eq!(outcome, WriteOutcome::Written);
        cx.read(|cx| assert_eq!(locale(cx).as_str(), "vi"));
        let apply_span = trace
            .groups()
            .into_iter()
            .find(|group| group.target.starts_with("yard_i18n") && group.name == "locale-apply")
            .unwrap_or_else(|| panic!("expected locale-apply span, got {:#?}", trace.groups()));
        assert_eq!(apply_span.level, tracing::Level::INFO);
        assert!(
            apply_span.entered,
            "locale-apply span must be entered while applying the locale"
        );
        assert_eq!(
            apply_span.fields.get("status").map(String::as_str),
            Some("matched"),
            "locale-apply fields: {:#?}",
            apply_span.fields
        );
        assert_eq!(
            apply_span.fields.get("source").map(String::as_str),
            Some("setting")
        );
        let in_apply = lines_under(trace, apply_span.id);
        assert!(
            in_apply
                .iter()
                .any(|line| line.level == tracing::Level::DEBUG && line.message == "applied"),
            "expected debug!(\"applied\") inside locale-apply, got {in_apply:#?}"
        );
        assert_no_i18n_errors(trace);
    });

    // 5. Found lookups are trace! only (never debug/info/warn/error).
    yard_log_capture::capture_logs(|trace| {
        cx.read(|cx| assert_eq!(t(cx, "app.hello").as_str(), "Xin chào"));
        let non_trace: Vec<_> = i18n_lines(trace)
            .into_iter()
            .filter(|line| line.level != tracing::Level::TRACE)
            .collect();
        assert!(
            non_trace.is_empty(),
            "found lookup must log at trace! only, got {non_trace:#?}"
        );
        let diags: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|r| r.target.starts_with("yard_i18n"))
            .collect();
        assert!(
            diags.is_empty(),
            "found lookup must not write diagnostics, got {diags:#?}"
        );
    });

    // 6. Two lookups of a missing key in `vi` (falls back to `en`) give
    //    1 diagnostic warning and 2 lifecycle warnings (1 forwarded from log::warn! + 1 tracing::warn!).
    yard_log_capture::capture_logs(|trace| {
        cx.read(|cx| {
            for _ in 0..2 {
                assert_eq!(t(cx, "app.only_en").as_str(), "Only English");
            }
        });
        let diag_warns: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| {
                record.target.starts_with("yard_i18n") && record.level == log::Level::Warn
            })
            .collect();
        let lifecycle_warns = lifecycle_warn_count(trace);
        assert_eq!(
            diag_warns.len(),
            1,
            "two lookups of a missing key must emit one diagnostic warning: {diag_warns:#?}"
        );
        assert_eq!(
            lifecycle_warns,
            2,
            "two lookups of a missing key must emit two lifecycle warnings: diagnostics={diag_warns:#?}, lines={:#?}",
            i18n_lines(trace)
        );
        assert_no_i18n_errors(trace);
    });

    // 7. Missing key everywhere in `vi`: 1 diagnostic warning and 3 lifecycle warnings over 3 lookups.
    yard_log_capture::capture_logs(|trace| {
        cx.read(|cx| {
            for _ in 0..3 {
                assert_eq!(t(cx, "app.nowhere").as_str(), "app.nowhere");
            }
        });
        let diag_warns: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| {
                record.target.starts_with("yard_i18n") && record.level == log::Level::Warn
            })
            .collect();
        let lifecycle_warns = lifecycle_warn_count(trace);
        assert_eq!(
            diag_warns.len(),
            1,
            "missing key everywhere in vi must log one diagnostic warning over three lookups: {diag_warns:#?}"
        );
        assert_eq!(
            lifecycle_warns,
            3,
            "missing key everywhere in vi must log three lifecycle warnings over three lookups: lines={:#?}",
            i18n_lines(trace)
        );
        assert_no_i18n_errors(trace);
    });

    // 8. Switching locale to `en` gives one fresh diagnostic warning for ("en", "app.nowhere")
    //    and 3 lifecycle warnings over 3 lookups.
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!("en")));
    let outcome = settle(cx, task);
    assert_eq!(outcome, WriteOutcome::Written);
    cx.read(|cx| assert_eq!(locale(cx).as_str(), "en"));

    yard_log_capture::capture_logs(|trace| {
        cx.read(|cx| {
            for _ in 0..3 {
                assert_eq!(t(cx, "app.nowhere").as_str(), "app.nowhere");
            }
        });
        let diag_warns: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| {
                record.target.starts_with("yard_i18n") && record.level == log::Level::Warn
            })
            .collect();
        let lifecycle_warns = lifecycle_warn_count(trace);
        assert_eq!(
            diag_warns.len(),
            1,
            "log::warn! deduplication is per locale and key: {diag_warns:#?}"
        );
        assert_eq!(
            lifecycle_warns,
            3,
            "missing key in en must log three lifecycle warnings over three lookups: lines={:#?}",
            i18n_lines(trace)
        );
        assert_no_i18n_errors(trace);
    });

    // 9. A key with no namespace dot returns the key and emits 1 diagnostic warning and 1 lifecycle warning.
    yard_log_capture::capture_logs(|trace| {
        cx.read(|cx| assert_eq!(t(cx, "nodot").as_str(), "nodot"));
        let diag_warns = trace
            .records()
            .into_iter()
            .filter(|record| {
                record.target.starts_with("yard_i18n") && record.level == log::Level::Warn
            })
            .count();
        let lifecycle_warns = lifecycle_warn_count(trace);
        assert_eq!(
            diag_warns, 1,
            "key without namespace dot must emit one diagnostic warning"
        );
        assert_eq!(
            lifecycle_warns, 1,
            "key without namespace dot must emit one lifecycle warning"
        );
        assert_no_i18n_errors(trace);
    });
}

fn settle<T: 'static>(cx: &TestAppContext, task: gpui::Task<T>) -> T {
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    slot.borrow_mut().take().expect("task did not complete")
}
