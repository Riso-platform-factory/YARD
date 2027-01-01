use gpui::TestAppContext;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_keymap::{load_user_keymap, watch_user_keymap};
use yard_log_capture::DiagnosticRecord;

yard_log_capture::install_before_main!();

#[derive(Clone, PartialEq, Default, gpui::Action)]
#[action(namespace = deprecated_log_test, deprecated_aliases = ["deprecated_log_test::OldBind"])]
struct BindAction;

#[derive(Clone, PartialEq, Default, gpui::Action)]
#[action(namespace = deprecated_log_test, deprecated_aliases = ["deprecated_log_test::OldUnbind"])]
struct UnbindAction;

#[derive(Clone, PartialEq, Default, gpui::Action)]
#[action(namespace = deprecated_log_test, deprecated_aliases = ["deprecated_log_test::OldCurrent"])]
struct CurrentAction;

const BIND_ACTION: &str = "deprecated_log_test::BindAction";
const OLD_BIND: &str = "deprecated_log_test::OldBind";
const UNBIND_ACTION: &str = "deprecated_log_test::UnbindAction";
const OLD_UNBIND: &str = "deprecated_log_test::OldUnbind";
const CURRENT_ACTION: &str = "deprecated_log_test::CurrentAction";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-keymap-deprecated-log-{}-{}-{nanos:x}",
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
        fs::remove_dir_all(&self.0).ok(); // best-effort test cleanup
    }
}

fn contains_token(text: &str, token: &str) -> bool {
    let is_ident = |ch: char| ch.is_ascii_alphanumeric() || ch == '_' || ch == ':';
    let mut start = 0;
    while let Some(pos) = text[start..].find(token) {
        let abs = start + pos;
        let end = abs + token.len();
        let before_ok = text[..abs].chars().next_back().is_none_or(|c| !is_ident(c));
        let after_ok = text[end..].chars().next().is_none_or(|c| !is_ident(c));
        if before_ok && after_ok {
            return true;
        }
        start = abs + token.len();
    }
    false
}

#[gpui::test]
fn deprecated_action_warns_once_per_alias_per_run(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[
            {
                "context": "Shell",
                "bindings": {
                    "ctrl-a": "deprecated_log_test::OldBind",
                    "ctrl-b": "deprecated_log_test::OldBind",
                    "ctrl-d": "deprecated_log_test::CurrentAction"
                },
                "unbind": {
                    "ctrl-c": "deprecated_log_test::OldUnbind"
                }
            }
        ]"#,
    )
    .unwrap();

    // First load: one WARN per deprecated action name, none for canonical.
    yard_log_capture::capture_logs(|trace| {
        assert_eq!(cx.update(|cx| load_user_keymap(cx, &path)), 4);

        let groups = trace.groups();
        let diagnostics: Vec<DiagnosticRecord> = trace
            .records()
            .into_iter()
            .filter(|d| d.target.starts_with("yard_keymap"))
            .collect();
        assert!(
            diagnostics.iter().all(|d| d.level != log::Level::Error),
            "unexpected ERROR diagnostics: {diagnostics:#?}"
        );
        let warns: Vec<&DiagnosticRecord> = diagnostics
            .iter()
            .filter(|d| d.level == log::Level::Warn)
            .collect();
        assert_eq!(
            warns.len(),
            2,
            "expected exactly 2 WARNs (one for OldBind, one for OldUnbind), got: {warns:#?}"
        );
        assert!(
            warns.iter().all(|w| {
                w.group.is_some_and(|id| {
                    groups.iter().any(|g| {
                        g.id == id && g.target.starts_with("yard_keymap") && g.name == "keymap-load"
                    })
                })
            }),
            "expected alias WARNs inside keymap-load span, got: {warns:#?}"
        );
        let bind_warns = warns
            .iter()
            .filter(|w| {
                contains_token(&w.message, OLD_BIND) && contains_token(&w.message, BIND_ACTION)
            })
            .count();
        assert_eq!(
            bind_warns, 1,
            "expected 1 WARN naming {OLD_BIND} and {BIND_ACTION}: {warns:#?}"
        );
        let unbind_warns = warns
            .iter()
            .filter(|w| {
                contains_token(&w.message, OLD_UNBIND) && contains_token(&w.message, UNBIND_ACTION)
            })
            .count();
        assert_eq!(
            unbind_warns, 1,
            "expected 1 WARN naming {OLD_UNBIND} and {UNBIND_ACTION}: {warns:#?}"
        );
        assert!(
            warns
                .iter()
                .all(|w| !contains_token(&w.message, CURRENT_ACTION)),
            "canonical action name must not warn: {warns:#?}"
        );
    });

    // Reload via load_user_keymap: must NOT warn again.
    yard_log_capture::capture_logs(|trace| {
        assert_eq!(cx.update(|cx| load_user_keymap(cx, &path)), 4);
        let diagnostics: Vec<DiagnosticRecord> = trace
            .records()
            .into_iter()
            .filter(|d| d.target.starts_with("yard_keymap"))
            .collect();
        assert!(
            diagnostics.is_empty(),
            "reloading emitted duplicate WARN(s): {diagnostics:#?}"
        );
    });

    // Reload via watch_user_keymap after modifying the file: must NOT warn again.
    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| watch_user_keymap(cx, path.clone()));
        fs::write(
            &path,
            r#"[
                {
                    "context": "Shell",
                    "bindings": {
                        "ctrl-a": "deprecated_log_test::OldBind",
                        "ctrl-e": "deprecated_log_test::CurrentAction"
                    },
                    "unbind": {
                        "ctrl-c": "deprecated_log_test::OldUnbind"
                    }
                }
            ]"#,
        )
        .unwrap();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let new_warns: Vec<DiagnosticRecord> = trace
            .records()
            .into_iter()
            .filter(|d| d.target.starts_with("yard_keymap") && d.level == log::Level::Warn)
            .collect();
        assert!(
            new_warns.is_empty(),
            "watched reload emitted duplicate WARN(s): {new_warns:#?}"
        );
    });
}
