use gpui::TestAppContext;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_keymap::{load_user_keymap, watch_user_keymap};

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

#[derive(Debug)]
struct Diagnostic {
    level: log::Level,
    span_name: Option<&'static str>,
    message: String,
}

struct Captured {
    next_id: u64,
    spans: BTreeMap<u64, (&'static str, &'static str)>,
    entered: Vec<u64>,
    diagnostics: Vec<Diagnostic>,
}

impl Captured {
    const fn new() -> Self {
        Self {
            next_id: 1,
            spans: BTreeMap::new(),
            entered: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    fn current_keymap_span(&self) -> Option<&'static str> {
        self.entered.iter().rev().find_map(|id| {
            self.spans
                .get(id)
                .filter(|(target, _)| target.starts_with("yard_keymap"))
                .map(|(_, name)| *name)
        })
    }
}

static CAPTURED: Mutex<Captured> = Mutex::new(Captured::new());

// Alone in this binary: installs the process-wide diagnostic logger and captures every callsite.
#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_keymap")
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let mut captured = CAPTURED.lock().unwrap();
        let span_name = captured.current_keymap_span();
        captured.diagnostics.push(Diagnostic {
            level: record.level(),
            span_name,
            message: record.args().to_string(),
        });
    }

    fn flush(&self) {}
}

struct Trace;

impl tracing::Subscriber for Trace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attrs: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let meta = attrs.metadata();
        let mut captured = CAPTURED.lock().unwrap();
        let id = captured.next_id;
        captured.next_id += 1;
        captured.spans.insert(id, (meta.target(), meta.name()));
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, _: &tracing::Event<'_>) {}

    fn enter(&self, id: &tracing::span::Id) {
        CAPTURED.lock().unwrap().entered.push(id.into_u64());
    }

    fn exit(&self, id: &tracing::span::Id) {
        let mut captured = CAPTURED.lock().unwrap();
        if let Some(pos) = captured
            .entered
            .iter()
            .rposition(|entry| *entry == id.into_u64())
        {
            captured.entered.remove(pos);
        }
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

    tracing::subscriber::with_default(Trace, || {
        // First load: one WARN per deprecated action name, none for canonical.
        assert_eq!(cx.update(|cx| load_user_keymap(cx, &path)), 4);

        let after_first = {
            let captured = CAPTURED.lock().unwrap();
            assert!(
                captured
                    .diagnostics
                    .iter()
                    .all(|d| d.level != log::Level::Error),
                "unexpected ERROR diagnostics: {:#?}",
                captured.diagnostics
            );
            let warns: Vec<&Diagnostic> = captured
                .diagnostics
                .iter()
                .filter(|d| d.level == log::Level::Warn)
                .collect();
            assert_eq!(
                warns.len(),
                2,
                "expected exactly 2 WARNs (one for OldBind, one for OldUnbind), got: {warns:#?}"
            );
            assert!(
                warns.iter().all(|w| w.span_name == Some("keymap-load")),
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
                    contains_token(&w.message, OLD_UNBIND)
                        && contains_token(&w.message, UNBIND_ACTION)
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
            captured.diagnostics.len()
        };

        // Reload via load_user_keymap: must NOT warn again.
        assert_eq!(cx.update(|cx| load_user_keymap(cx, &path)), 4);
        {
            let captured = CAPTURED.lock().unwrap();
            assert_eq!(
                captured.diagnostics.len(),
                after_first,
                "reloading emitted duplicate WARN(s): {:#?}",
                &captured.diagnostics[after_first..]
            );
        }

        // Reload via watch_user_keymap after modifying the file: must NOT warn again.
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
        {
            let captured = CAPTURED.lock().unwrap();
            let new_warns: Vec<&Diagnostic> = captured.diagnostics[after_first..]
                .iter()
                .filter(|d| d.level == log::Level::Warn)
                .collect();
            assert!(
                new_warns.is_empty(),
                "watched reload emitted duplicate WARN(s): {new_warns:#?}"
            );
        }
    });
}
