#![cfg(feature = "dev")]

//! Integration and template tests for `examples/documents_tour` (`documents` #70 part E):
//! - unset `DOCUMENTS_TOUR` does nothing, draws nothing, and logs no warning;
//! - unknown `DOCUMENTS_TOUR` logs a `WARN` and draws nothing;
//! - each case (`recent`, `unsaved`, `drafts`, `watch`, `data`) draws one card titled `"Documents"` on the
//!   tour card template with the controls listed in the tour README;
//! - pressing the controls exercises `yard_shell`'s real extension APIs for recent documents,
//!   unsaved documents and close checks, native and polling file watching, and per-extension data
//!   folders;
//! - the tour touches only files under `YARD_HOME`, never calls any system recent list (the
//!   recording seam stays empty), never opens a system file dialog or external URL/file manager,
//!   emits zero `ERROR`s, and never leaks any path, folder name, file name, or document title into
//!   any log line.
//!
//! Assumed seams for `examples/documents_tour`:
//! - Wired in `app/yard/Cargo.toml` (`documents_tour` optional dep enabled by `dev` feature) and
//!   registered in `app/yard/src/dev/review.rs` as:
//!   - `("documents_tour_peer", documents_tour::peer)` (second extension for `unsaved`'s second note)
//!   - `("documents_tour", documents_tour::init)`
//! - Card prefix: `documents-tour` (`documents-tour-card`, `documents-tour-title`,
//!   `documents-tour-group-<n>`, `documents-tour-group-<n>-heading`,
//!   `documents-tour-group-<n>-status`), title `"Documents"`.
//! - Controls (debug selector, README label):
//!   - `recent`:
//!     - `documents-tour-open-first` ("Open the first notes.note")
//!     - `documents-tour-open-second` ("Open the second notes.note")
//!     - `documents-tour-open-missing` ("Open a note, then delete it")
//!   - `unsaved`:
//!     - `documents-tour-note-one` (first editable note field, tracked by `documents_tour`)
//!     - `documents-tour-note-two` (second editable note field, tracked by `documents_tour_peer`)
//!     - `documents-tour-fail-next-save` ("Make the next save fail")
//!   - `drafts`:
//!     - `documents-tour-drafts-note` (editable note field with drafts enabled)
//!     - `documents-tour-drafts-restore` ("Restore", shown when a draft was recovered)
//!     - `documents-tour-drafts-discard` ("Discard", shown when a draft was recovered)
//!     - `documents-tour-drafts-abort` ("Abort the app", calls `std::process::abort()`; never pressed in tests)
//!   - `watch`:
//!     - `documents-tour-watch-native` ("Watch the note")
//!     - `documents-tour-watch-polling` ("Watch by polling")
//!     - `documents-tour-watch-change` ("Change")
//!     - `documents-tour-watch-replace` ("Replace (atomic save)")
//!     - `documents-tour-watch-rename` ("Rename")
//!     - `documents-tour-watch-remove-folder` ("Remove the folder")
//!     - `documents-tour-watch-make-folder` ("Make the folder again")
//!     - `documents-tour-watch-delete` ("Delete")
//!     - `documents-tour-watch-recreate` ("Recreate")
//!     - `documents-tour-close-card` ("Close the card")
//!   - `data`:
//!     - `documents-tour-use-data-dir` ("Use the data folder")
//!     - `documents-tour-write-marker` ("Write a marker")
//!     - `documents-tour-read-marker` ("Read the marker")
//!     - `documents-tour-put-file-in-way` ("Put a file in the way")

mod tour_cards_support;

use gpui::{AnyWindowHandle, App, MenuItem, TestAppContext, VisualTestContext, px, size};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    env,
    ffi::OsString,
    fmt, fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tour_cards_support::{
    BootedTour, RenderTrace, TourSpec, contains_rect, lock_tests,
    verify_tour_card_template_with_env,
    window_bars_support::{TextRecorder, bounds, click, dispatch, draw},
};
use yard_shell::{
    AutostartBackend, Extension, RecentDocument, RecentPickerSnapshot, SecretStore, TrayBackend,
    file_watch_worker_running_for_tests, is_window_edited, recent_documents,
    recent_picker_snapshot, set_dock_menu_recorder, set_system_recent_recorder,
};
use yard_test::TestApp;

const ENV: &str = "DOCUMENTS_TOUR";
const PREFIX: &str = "documents-tour";
const TITLE: &str = "Documents";

const OPEN_FIRST: (&str, &str) = ("documents-tour-open-first", "Open the first notes.note");
const OPEN_SECOND: (&str, &str) = ("documents-tour-open-second", "Open the second notes.note");
const OPEN_MISSING: (&str, &str) = ("documents-tour-open-missing", "Open a note, then delete it");

const NOTE_ONE: &str = "documents-tour-note-one";
const NOTE_TWO: &str = "documents-tour-note-two";
const FAIL_NEXT_SAVE: (&str, &str) = ("documents-tour-fail-next-save", "Make the next save fail");

const DRAFTS_NOTE: &str = "documents-tour-drafts-note";
const DRAFTS_RESTORE: (&str, &str) = ("documents-tour-drafts-restore", "Restore");
const DRAFTS_DISCARD: (&str, &str) = ("documents-tour-drafts-discard", "Discard");
const DRAFTS_ABORT: (&str, &str) = ("documents-tour-drafts-abort", "Abort the app");

const WATCH_NATIVE: (&str, &str) = ("documents-tour-watch-native", "Watch the note");
const WATCH_POLLING: (&str, &str) = ("documents-tour-watch-polling", "Watch by polling");
const WATCH_CHANGE: (&str, &str) = ("documents-tour-watch-change", "Change");
const WATCH_REPLACE: (&str, &str) = ("documents-tour-watch-replace", "Replace (atomic save)");
const WATCH_RENAME: (&str, &str) = ("documents-tour-watch-rename", "Rename");
const WATCH_REMOVE_FOLDER: (&str, &str) =
    ("documents-tour-watch-remove-folder", "Remove the folder");
const WATCH_MAKE_FOLDER: (&str, &str) =
    ("documents-tour-watch-make-folder", "Make the folder again");
const WATCH_DELETE: (&str, &str) = ("documents-tour-watch-delete", "Delete");
const WATCH_RECREATE: (&str, &str) = ("documents-tour-watch-recreate", "Recreate");
const CLOSE_CARD: (&str, &str) = ("documents-tour-close-card", "Close the card");

const USE_DATA_DIR: (&str, &str) = ("documents-tour-use-data-dir", "Use the data folder");
const WRITE_MARKER: (&str, &str) = ("documents-tour-write-marker", "Write a marker");
const READ_MARKER: (&str, &str) = ("documents-tour-read-marker", "Read the marker");
const PUT_FILE_IN_WAY: (&str, &str) = ("documents-tour-put-file-in-way", "Put a file in the way");

const ALL_BUTTON_CONTROLS: [(&str, &str); 21] = [
    OPEN_FIRST,
    OPEN_SECOND,
    OPEN_MISSING,
    FAIL_NEXT_SAVE,
    DRAFTS_RESTORE,
    DRAFTS_DISCARD,
    DRAFTS_ABORT,
    WATCH_NATIVE,
    WATCH_POLLING,
    WATCH_CHANGE,
    WATCH_REPLACE,
    WATCH_RENAME,
    WATCH_REMOVE_FOLDER,
    WATCH_MAKE_FOLDER,
    WATCH_DELETE,
    WATCH_RECREATE,
    CLOSE_CARD,
    USE_DATA_DIR,
    WRITE_MARKER,
    READ_MARKER,
    PUT_FILE_IN_WAY,
];

const SAVE_ALL: &str = "Save All";
const DISCARD_ALL: &str = "Discard All";
const CANCEL: &str = "Cancel";
const CLOSE_PROMPT_TITLE: &str = "Save changes to these documents before closing?";
const MISSING_TOAST_TEXT: &str = "This document is missing.";

const REDIRECTED_ENV_VARS: [&str; 12] = [
    "HOME",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_STATE_HOME",
    "XDG_RUNTIME_DIR",
    "TMPDIR",
    "TMP",
    "TEMP",
];

// ---------------------------------------------------------------------------
// All-thread tracing & diagnostic capture (mirrors yard_log's notify filter).
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    parent_id: Option<u64>,
    name: &'static str,
    level: tracing::Level,
    target: String,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct EventRecord {
    span_id: Option<u64>,
    level: tracing::Level,
    target: String,
    message: String,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    span_id: Option<u64>,
    level: log::Level,
    target: String,
    message: String,
}

#[derive(Default)]
struct Captured {
    spans: BTreeMap<u64, SpanRecord>,
    events: Vec<EventRecord>,
    diagnostics: Vec<DiagnosticRecord>,
    all_lines: Vec<String>,
}

static NEXT_SPAN_ID: AtomicU64 = AtomicU64::new(1);
static CAPTURED: Mutex<Captured> = Mutex::new(Captured {
    spans: BTreeMap::new(),
    events: Vec::new(),
    diagnostics: Vec::new(),
    all_lines: Vec::new(),
});
static CAPTURE_INSTALLED: OnceLock<()> = OnceLock::new();

thread_local! {
    static ENTERED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

#[derive(Default)]
struct FieldMap(BTreeMap<String, String>);

impl tracing::field::Visit for FieldMap {
    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn fmt::Debug) {
        let formatted = format!("{value:?}");
        let trimmed = formatted
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(&formatted);
        self.0.insert(field.name().to_owned(), trimmed.to_owned());
    }
}

// Mirrors `yard_log::diagnostic_log::is_suppressed_dependency`.
fn is_suppressed_dependency(target: &str) -> bool {
    let crate_name = target.split_once("::").map_or(target, |(name, _)| name);
    matches!(
        crate_name,
        "rustls_platform_verifier" | "rustls_native_certs" | "notify"
    )
}

fn map_log_level(level: log::Level) -> tracing::Level {
    match level {
        log::Level::Error => tracing::Level::ERROR,
        log::Level::Warn => tracing::Level::WARN,
        log::Level::Info => tracing::Level::INFO,
        log::Level::Debug => tracing::Level::DEBUG,
        log::Level::Trace => tracing::Level::TRACE,
    }
}

struct AllThreadTrace;

impl tracing::Subscriber for AllThreadTrace {
    fn register_callsite(
        &self,
        metadata: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        if self.enabled(metadata) {
            tracing::subscriber::Interest::always()
        } else {
            tracing::subscriber::Interest::never()
        }
    }

    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        !is_suppressed_dependency(metadata.target())
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let id = NEXT_SPAN_ID.fetch_add(1, Ordering::Relaxed);
        let meta = attributes.metadata();
        if is_suppressed_dependency(meta.target()) {
            return tracing::span::Id::from_u64(id);
        }
        let parent_id = attributes.parent().map(|p| p.into_u64()).or_else(|| {
            if attributes.is_contextual() {
                ENTERED.with(|stack| stack.borrow().last().copied())
            } else {
                None
            }
        });
        let mut fields = FieldMap::default();
        attributes.record(&mut fields);
        let line = format!("SPAN {} {} {:?}", meta.target(), meta.name(), fields.0);
        let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        guard.spans.insert(
            id,
            SpanRecord {
                id,
                parent_id,
                name: meta.name(),
                level: *meta.level(),
                target: meta.target().to_owned(),
                fields: fields.0,
            },
        );
        guard.all_lines.push(line);
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, id: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let raw_id = id.into_u64();
        let mut fields = FieldMap::default();
        values.record(&mut fields);
        let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(span) = guard.spans.get_mut(&raw_id) {
            span.fields.extend(fields.0.clone());
            guard
                .all_lines
                .push(format!("RECORD {raw_id} {:?}", fields.0));
        }
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let meta = event.metadata();
        if is_suppressed_dependency(meta.target()) {
            return;
        }
        let span_id = event.parent().map(|p| p.into_u64()).or_else(|| {
            if event.is_contextual() {
                ENTERED.with(|stack| stack.borrow().last().copied())
            } else {
                None
            }
        });
        let mut fields = FieldMap::default();
        event.record(&mut fields);
        let message = fields.0.remove("message").unwrap_or_default();
        let line = format!(
            "EVENT {:?} {} {} {:?}",
            meta.level(),
            meta.target(),
            message,
            fields.0
        );
        let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        guard.events.push(EventRecord {
            span_id,
            level: *meta.level(),
            target: meta.target().to_owned(),
            message,
            fields: fields.0,
        });
        guard.all_lines.push(line);
    }

    fn enter(&self, span: &tracing::span::Id) {
        ENTERED.with(|stack| stack.borrow_mut().push(span.into_u64()));
    }

    fn exit(&self, span: &tracing::span::Id) {
        ENTERED.with(|stack| {
            let mut stack = stack.borrow_mut();
            if let Some(pos) = stack.iter().rposition(|&id| id == span.into_u64()) {
                stack.remove(pos);
            }
        });
    }
}

struct AllThreadDiagnostics;

impl log::Log for AllThreadDiagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        !is_suppressed_dependency(metadata.target())
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let message = record.args().to_string();
        let span_id = ENTERED.with(|stack| stack.borrow().last().copied());
        let trace_level = map_log_level(record.level());
        let log_line = format!("LOG {:?} {} {message}", record.level(), record.target());
        let trace_line = format!("EVENT {:?} {} {message} {{}}", trace_level, record.target());
        let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        guard.diagnostics.push(DiagnosticRecord {
            span_id,
            level: record.level(),
            target: record.target().to_owned(),
            message: message.clone(),
        });
        guard.events.push(EventRecord {
            span_id,
            level: trace_level,
            target: record.target().to_owned(),
            message,
            fields: BTreeMap::new(),
        });
        guard.all_lines.push(log_line);
        guard.all_lines.push(trace_line);
    }

    fn flush(&self) {}
}

fn install_and_reset_capture() {
    CAPTURE_INSTALLED.get_or_init(|| {
        log::set_logger(&AllThreadDiagnostics).expect("install test logger");
        log::set_max_level(log::LevelFilter::Trace);
        tracing::subscriber::set_global_default(AllThreadTrace)
            .expect("install test tracing subscriber");
    });
    tracing::callsite::rebuild_interest_cache();
    let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Captured::default();
}

struct CaptureSnapshot {
    spans: BTreeMap<u64, SpanRecord>,
    events: Vec<EventRecord>,
    diags: Vec<DiagnosticRecord>,
    all_lines: Vec<String>,
}

impl CaptureSnapshot {
    fn spans_named(&self, name: &str) -> Vec<&SpanRecord> {
        self.spans
            .values()
            .filter(|span| span.name == name)
            .collect()
    }

    fn in_span(&self, mut current: Option<u64>, target_span: u64) -> bool {
        while let Some(id) = current {
            if id == target_span {
                return true;
            }
            current = self.spans.get(&id).and_then(|span| span.parent_id);
        }
        false
    }

    fn events_in(&self, span_id: u64) -> Vec<&EventRecord> {
        self.events
            .iter()
            .filter(|event| self.in_span(event.span_id, span_id))
            .collect()
    }

    fn diags_in(&self, span_id: u64) -> Vec<&DiagnosticRecord> {
        self.diags
            .iter()
            .filter(|diag| self.in_span(diag.span_id, span_id))
            .collect()
    }

    fn assert_no_errors(&self) {
        let trace_errors: Vec<_> = self
            .events
            .iter()
            .filter(|event| event.level == tracing::Level::ERROR)
            .collect();
        let diag_errors: Vec<_> = self
            .diags
            .iter()
            .filter(|diag| diag.level == log::Level::Error)
            .collect();
        assert!(
            trace_errors.is_empty() && diag_errors.is_empty(),
            "unexpected ERRORs: trace={trace_errors:#?}, diags={diag_errors:#?}"
        );
    }

    fn assert_no_forbidden_substrings(&self, context: &str, forbidden: &[String]) {
        for needle in forbidden {
            if needle.is_empty() {
                continue;
            }
            for line in &self.all_lines {
                assert!(
                    !line.contains(needle.as_str()),
                    "{context}: forbidden substring {needle:?} leaked in log line: {line}"
                );
            }
        }
    }

    fn assert_documents_logs_omit_home(&self, context: &str, home: &Path) {
        let mut needles = vec![home.to_string_lossy().into_owned()];
        if let Some(root_name) = home
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
        {
            needles.push(root_name.to_string_lossy().into_owned());
        }
        let doc_span_ids: BTreeSet<u64> = self
            .spans
            .values()
            .filter(|span| {
                matches!(
                    span.name,
                    "recent-record"
                        | "recent-open"
                        | "recent-clear"
                        | "document-close-check"
                        | "document-save"
                        | "document-draft-write"
                        | "document-draft-delete"
                        | "document-drafts-recover"
                        | "file-watch"
                        | "extension-data-dir"
                ) || span.target.starts_with("documents_tour")
            })
            .map(|span| span.id)
            .collect();
        for span in self.spans.values() {
            if doc_span_ids.contains(&span.id) {
                let rendered = format!("{span:?}");
                for needle in &needles {
                    assert!(
                        !rendered.contains(needle.as_str()),
                        "{context}: YARD_HOME token {needle:?} leaked in span: {rendered}"
                    );
                }
            }
        }
        for event in &self.events {
            let is_doc = event.target.starts_with("documents_tour")
                || event.target.contains("documents")
                || event.target.contains("file_watch")
                || event.target.contains("extension_data")
                || doc_span_ids
                    .iter()
                    .any(|&id| self.in_span(event.span_id, id));
            if is_doc {
                let rendered = format!("{event:?}");
                for needle in &needles {
                    assert!(
                        !rendered.contains(needle.as_str()),
                        "{context}: YARD_HOME token {needle:?} leaked in event: {rendered}"
                    );
                }
            }
        }
        for diag in &self.diags {
            let is_doc = diag.target.starts_with("documents_tour")
                || diag.target.contains("documents")
                || diag.target.contains("file_watch")
                || diag.target.contains("extension_data")
                || doc_span_ids
                    .iter()
                    .any(|&id| self.in_span(diag.span_id, id));
            if is_doc {
                let rendered = format!("{diag:?}");
                for needle in &needles {
                    assert!(
                        !rendered.contains(needle.as_str()),
                        "{context}: YARD_HOME token {needle:?} leaked in diagnostic: {rendered}"
                    );
                }
            }
        }
    }

    fn assert_no_system_dialog_or_reveal_spans(&self, context: &str) {
        for span in self.spans.values() {
            assert!(
                !matches!(
                    span.name,
                    "file-dialog-open"
                        | "file-dialog-save"
                        | "external-reveal"
                        | "external-open-path"
                        | "external-open-url"
                ),
                "{context}: tour must never open system dialogs or file managers, saw span {span:?}"
            );
        }
    }
}

fn snapshot_capture() -> CaptureSnapshot {
    let guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    CaptureSnapshot {
        spans: guard.spans.clone(),
        events: guard.events.clone(),
        diags: guard.diagnostics.clone(),
        all_lines: guard.all_lines.clone(),
    }
}

// ---------------------------------------------------------------------------
// Test guards for system recent list and macOS Dock menu recording.
// ---------------------------------------------------------------------------

type DockMenuItem = (String, &'static str, bool);
type CaseLayout<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a [&'a str], bool);

static SYSTEM_RECENT_CALLS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static DOCK_MENU_CALLS: Mutex<Vec<Vec<DockMenuItem>>> = Mutex::new(Vec::new());

fn reset_shell_recorders() {
    SYSTEM_RECENT_CALLS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    DOCK_MENU_CALLS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

fn install_test_recorders(cx: &mut App, _: &Extension) {
    set_system_recent_recorder(cx, |call| {
        SYSTEM_RECENT_CALLS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(format!("{call:?}"));
    });
    set_dock_menu_recorder(cx, |items| {
        let recorded: Vec<_> = items
            .iter()
            .filter_map(|item| match item {
                gpui::MenuItem::Action {
                    name,
                    action,
                    disabled,
                    ..
                } => Some((name.to_string(), action.name(), *disabled)),
                _ => None,
            })
            .collect();
        DOCK_MENU_CALLS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(recorded);
    });
}

fn assert_system_recent_seam_empty(context: &str) {
    let calls = SYSTEM_RECENT_CALLS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    assert!(
        calls.is_empty(),
        "{context}: tour must never call a system recent list, saw {calls:?}"
    );
}

// ---------------------------------------------------------------------------
// Registered extension discovery and process environment RAII guard.
// ---------------------------------------------------------------------------

fn registered_extensions() -> &'static [(&'static str, yard_app::Init)] {
    static EXTENSIONS: OnceLock<Vec<(&'static str, yard_app::Init)>> = OnceLock::new();
    EXTENSIONS.get_or_init(|| {
        let all = yard::dev::extensions();
        let review: Vec<_> = all
            .iter()
            .copied()
            .filter(|(name, _)| *name == "review")
            .collect();
        let tour: Vec<_> = all
            .iter()
            .copied()
            .filter(|(name, _)| *name == "documents_tour")
            .collect();
        let peer: Vec<_> = all
            .iter()
            .copied()
            .filter(|(name, _)| *name == "documents_tour_peer")
            .collect();
        assert_eq!(
            review.len(),
            1,
            "dev review must register \"review\" once (installs recent documents)"
        );
        assert_eq!(
            tour.len(),
            1,
            "register examples/documents_tour as \"documents_tour\" exactly once in app/yard/src/dev/review.rs"
        );
        assert_eq!(
            peer.len(),
            1,
            "register examples/documents_tour's second extension as \"documents_tour_peer\" exactly once in app/yard/src/dev/review.rs"
        );
        let mut ordered = Vec::new();
        for &(name, init) in &all {
            if matches!(name, "review" | "documents_tour_peer" | "documents_tour") {
                ordered.push((name, init));
            }
        }
        ordered
    })
}

fn spec() -> TourSpec {
    TourSpec::simple(
        "documents_tour",
        PREFIX,
        ENV,
        "recent",
        registered_extensions(),
    )
    .with_expected_titles(&[TITLE])
}

fn extensions_with_guards() -> Vec<(&'static str, yard_app::Init)> {
    let mut out = Vec::new();
    for &(name, init) in registered_extensions() {
        out.push((name, init));
        if name == "review" {
            // Attach system-recent and Dock-menu recorders immediately after `review`
            // installs recent documents, before `documents_tour` runs or startup installs menus.
            out.push(("documents_tour_test_guards", install_test_recorders));
        }
    }
    out
}

// All tests in this binary hold the tour lock while changing process environment variables.
struct Environment {
    variables: Vec<(&'static str, Option<OsString>)>,
    working_directory: PathBuf,
}

impl Environment {
    fn new() -> Self {
        Self {
            variables: Vec::new(),
            working_directory: env::current_dir().unwrap(),
        }
    }

    fn set(&mut self, key: &'static str, value: Option<&std::ffi::OsStr>) {
        self.variables.push((key, env::var_os(key)));
        // SAFETY: every test in this binary holds `lock_tests()` while mutating env vars.
        unsafe {
            match value {
                Some(value) => env::set_var(key, value),
                None => env::remove_var(key),
            }
        }
    }
}

impl Drop for Environment {
    fn drop(&mut self) {
        // SAFETY: caller still holds `lock_tests()`.
        unsafe {
            for (key, value) in self.variables.drain(..).rev() {
                match value {
                    Some(value) => env::set_var(key, value),
                    None => env::remove_var(key),
                }
            }
        }
        env::set_current_dir(&self.working_directory).expect("restore working directory");
    }
}

// ---------------------------------------------------------------------------
// Sandboxed home & restartable session harness.
// ---------------------------------------------------------------------------

struct Sandbox {
    // Drop `_env` BEFORE `home_owner` so cwd is restored before TempDir deletes it.
    _env: Environment,
    home_owner: TestApp,
    home: PathBuf,
    outside: PathBuf,
    working_directory: PathBuf,
}

impl Sandbox {
    fn new(case: &str) -> Self {
        // Borrow a temporary Paths value from TestApp, then shut down its bootstrap context
        // and recreate an empty `YARD_HOME` directory before redirecting env vars.
        let mut bootstrap_cx = TestAppContext::single();
        let home_owner = TestApp::builder().boot(&mut bootstrap_cx);
        let home = home_owner
            .paths()
            .config_dir()
            .parent()
            .unwrap()
            .to_path_buf();
        bootstrap_cx.quit();
        bootstrap_cx.run_until_parked();
        drop(bootstrap_cx);

        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();

        let outside = home.with_file_name("outside-yard-home");
        let mut env = Environment::new();
        env.set(ENV, Some(case.as_ref()));
        env.set("YARD_HOME", Some(home.as_os_str()));
        for key in REDIRECTED_ENV_VARS {
            let dir = outside.join(key);
            fs::create_dir_all(&dir).unwrap();
            env.set(key, Some(dir.as_os_str()));
        }
        let working_directory = outside.join("working-directory");
        fs::create_dir_all(&working_directory).unwrap();
        env::set_current_dir(&working_directory).unwrap();

        Self {
            _env: env,
            home_owner,
            home,
            outside,
            working_directory,
        }
    }

    fn boot(&self) -> Session {
        let extensions = tour_cards_support::instrument_extensions(&extensions_with_guards());
        let text = Arc::new(TextRecorder::default());
        let mut cx = TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            text.clone(),
        );
        cx.executor().allow_parking();
        let paths = self.home_owner.paths();
        cx.update(|cx| {
            let app = yard::startup::application();
            cx.set_app_identity(app.product.identifier, app.product.name);
            yard::menus::register_catalogs(cx);
            yard_i18n::set_system_locale_for_tests(cx, Some("en"));
            yard_app::init_with_backends(
                cx,
                app,
                paths,
                &extensions,
                yard::menus::menus,
                &RefCell::new(yard_app::OpenUrls::default()),
                yard_app::Backends {
                    tray_backend: Some(TrayBackend::memory()),
                    secret_store: Some(SecretStore::memory()),
                    autostart_backend: Some(AutostartBackend::memory()),
                },
            );
            yard_app::open_initial_windows(cx, app, paths);
        });
        cx.run_until_parked();
        let first = cx.update(|cx| {
            let [first] = cx.windows().try_into().expect("one initial window");
            first
        });
        tour_cards_support::open_requested_tour_pages(first, &mut cx);
        cx.simulate_window_resize(first, size(px(1000.), px(700.)));
        draw(first, &mut cx);
        Session { cx, first, text }
    }

    fn assert_nothing_written_outside_home(&self, context: &str) {
        let expected: BTreeSet<_> = REDIRECTED_ENV_VARS
            .into_iter()
            .map(|key| self.outside.join(key))
            .chain([self.working_directory.clone()])
            .collect();
        let actual = dir_entries(&self.outside);
        assert_eq!(actual, expected, "{context} wrote outside YARD_HOME");
        for dir in actual {
            assert!(
                dir_entries(&dir).is_empty(),
                "{context} wrote to {dir:?} outside YARD_HOME"
            );
        }
        assert_eq!(
            dir_entries(self.home.parent().unwrap()),
            BTreeSet::from([self.home.clone(), self.outside.clone()]),
            "{context} wrote next to YARD_HOME"
        );
    }
}

struct Session {
    cx: TestAppContext,
    first: AnyWindowHandle,
    text: Arc<TextRecorder>,
}

impl Session {
    fn visual(&self) -> VisualTestContext {
        VisualTestContext::from_window(self.first, &self.cx)
    }

    fn activate(&mut self) {
        self.visual().update(|window, _| window.activate_window());
        draw(self.first, &mut self.cx);
    }

    fn redraw(&mut self) {
        if self.cx.windows().contains(&self.first) {
            draw(self.first, &mut self.cx);
        } else {
            self.cx.run_until_parked();
        }
    }

    fn press(&mut self, selector: &'static str) {
        self.activate();
        click(&mut self.visual(), selector);
        self.cx.run_until_parked();
        self.redraw();
        self.assert_no_system_dialogs(selector);
    }

    fn type_in(&mut self, selector: &'static str, input: &str) {
        self.activate();
        let mut visual = self.visual();
        click(&mut visual, selector);
        draw(self.first, &mut self.cx);
        visual.simulate_input(input);
        self.cx.run_until_parked();
        draw(self.first, &mut self.cx);
        self.assert_no_system_dialogs(selector);
    }

    fn shaped_lines(&mut self) -> Vec<String> {
        self.text.lines.lock().unwrap().clear();
        self.cx
            .read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
        self.redraw();
        self.text.lines.lock().unwrap().clone()
    }

    fn recent_list(&mut self) -> Vec<RecentDocument> {
        self.cx.run_until_parked();
        let docs = self.cx.update(|cx| {
            let task = recent_documents(cx);
            cx.foreground_executor().block_on(task)
        });
        self.cx.run_until_parked();
        docs
    }

    fn open_recent_picker(&mut self) -> RecentPickerSnapshot {
        self.activate();
        dispatch(&mut self.visual(), "yard::OpenRecent");
        self.cx.run_until_parked();
        self.redraw();
        self.cx.run_until_parked();
        self.redraw();
        self.visual()
            .update(|window, cx| recent_picker_snapshot(window, cx))
            .expect("yard::OpenRecent must open the Recent Documents picker")
    }

    fn picker_snapshot(&mut self) -> Option<RecentPickerSnapshot> {
        self.visual()
            .update(|window, cx| recent_picker_snapshot(window, cx))
    }

    fn is_edited(&mut self) -> bool {
        self.visual()
            .update(|window, cx| is_window_edited(window, cx))
    }

    fn request_close(&mut self) {
        self.activate();
        let mut visual = self.visual();
        let closed_immediately = visual.simulate_close();
        assert!(
            !closed_immediately,
            "YARD close guard owns the window close commit"
        );
        self.cx.run_until_parked();
        self.redraw();
    }

    fn answer_prompt(&mut self, label: &str) {
        self.cx.simulate_prompt_answer(label);
        self.cx.run_until_parked();
        self.redraw();
    }

    fn assert_no_system_dialogs(&self, context: &str) {
        assert!(
            !self.cx.did_prompt_for_paths(),
            "{context}: tour must never open a system open-file dialog"
        );
        assert!(
            !self.cx.did_prompt_for_new_path(),
            "{context}: tour must never open a system save-file dialog"
        );
        assert_eq!(
            self.cx.opened_url(),
            None,
            "{context}: tour must never open an external URL or file manager"
        );
    }

    fn shutdown(self) {
        self.assert_no_system_dialogs("shutdown");
        self.cx.quit();
        self.cx.run_until_parked();
    }
}

fn dir_entries(path: &Path) -> BTreeSet<PathBuf> {
    fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect()
}

/// Collects regular files created by the tour under `home`, skipping YARD's own
/// configuration, cache, logs, and SQLite/shell state files.
fn tour_files_under(home: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(home: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let rel = path.strip_prefix(home).unwrap_or(&path);
            let mut comps = rel.components();
            let first = comps.next().and_then(|c| c.as_os_str().to_str());
            if matches!(first, Some("config" | "logs" | "cache" | "themes")) {
                continue;
            }
            if first == Some("data") {
                let second = comps.next().and_then(|c| c.as_os_str().to_str());
                if matches!(second, Some("store")) {
                    continue;
                }
                if let Some(name) = second
                    && (name.starts_with("data.sqlite")
                        || matches!(
                            name,
                            "layout.json" | "state.json" | "session.json" | "window.json"
                        ))
                {
                    continue;
                }
            }
            if path.is_dir() {
                walk(home, &path, out);
            } else if path.is_file()
                && let Ok(bytes) = fs::read(&path)
            {
                out.insert(path, bytes);
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(home, home, &mut files);
    files
}

fn wait_until(
    session: &mut Session,
    timeout: Duration,
    mut condition: impl FnMut(&mut Session) -> bool,
) {
    let deadline = Instant::now() + timeout;
    loop {
        session.cx.run_until_parked();
        session.redraw();
        if condition(session) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out after {timeout:?} waiting for condition"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

fn picker_row_selector(index: usize) -> &'static str {
    Box::leak(format!("RECENT-PICKER-ROW-{index}").into_boxed_str())
}

fn file_watch_batches(snapshot: &CaptureSnapshot, span_id: u64) -> Vec<&EventRecord> {
    snapshot
        .events_in(span_id)
        .into_iter()
        .filter(|event| event.level == tracing::Level::TRACE && event.message == "file watch batch")
        .collect()
}

fn field_u64(event: &EventRecord, name: &str) -> u64 {
    event
        .fields
        .get(name)
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// 1. Unset & unknown DOCUMENTS_TOUR cases.
// ---------------------------------------------------------------------------

#[test]
fn unset_draws_nothing_unknown_draws_one_refusal_card_and_warns() {
    let _lock = lock_tests();
    install_and_reset_capture();
    let mut environment = Environment::new();
    environment.set(ENV, None);

    let spec = spec();
    let baseline = BootedTour::open_custom(&[], None, &[], 16., 1400., 1200.).shaped_lines();

    for case in [None, Some("not-a-documents-case")] {
        install_and_reset_capture();
        reset_shell_recorders();
        environment.set(ENV, None);

        let mut tour = BootedTour::open_with_env(spec, case, 16., 1400., 1200.);
        let render = RenderTrace::default();
        tour.redraw_capturing(&render);
        assert_eq!(
            render.snapshot().cards,
            usize::from(case.is_some()),
            "case={case:?}"
        );
        assert!(tour.visual().debug_bounds(spec.card_selector()).is_none());
        tour_cards_support::assert_refused_page(
            &mut tour,
            &baseline,
            "documents_tour",
            case.is_some(),
        );
        assert_eq!(tour.cx.windows().len(), 1);
        assert!(!tour.cx.did_prompt_for_paths());
        assert!(!tour.cx.did_prompt_for_new_path());
        assert_eq!(tour.cx.opened_url(), None);
        assert!(!tour.cx.read(file_watch_worker_running_for_tests));
        tour.cx.executor().allow_parking();
        let recents = tour.cx.update(|cx| {
            let task = recent_documents(cx);
            cx.foreground_executor().block_on(task)
        });
        assert!(recents.is_empty(), "case={case:?} must record no recents");

        let snapshot = snapshot_capture();
        snapshot.assert_no_errors();
        let warned = snapshot.diags.iter().any(|record| {
            record.level == log::Level::Warn
                && (record.target.starts_with("documents_tour") || record.message.contains(ENV))
        }) || snapshot.events.iter().any(|event| {
            event.level == tracing::Level::WARN
                && (event.target.starts_with("documents_tour")
                    || event.message.contains(ENV)
                    || event.fields.values().any(|value| value == ENV))
        });
        assert_eq!(
            warned,
            case.is_some(),
            "only an unknown {ENV} case should emit a WARN (case={case:?}, diags={:#?})",
            snapshot.diags
        );
        tour.cx.quit();
        tour.cx.run_until_parked();
    }
}

// ---------------------------------------------------------------------------
// 2. Card template and controls for each of the four cases.
// ---------------------------------------------------------------------------

#[test]
fn each_case_draws_one_template_card_with_its_controls() {
    let _lock = lock_tests();
    install_and_reset_capture();
    let mut environment = Environment::new();
    environment.set(ENV, None);

    let cases: [CaseLayout<'_>; 5] = [
        (
            "recent",
            &[OPEN_FIRST, OPEN_SECOND, OPEN_MISSING],
            &[],
            true,
        ),
        ("unsaved", &[FAIL_NEXT_SAVE], &[NOTE_ONE, NOTE_TWO], false),
        ("drafts", &[DRAFTS_ABORT], &[DRAFTS_NOTE], true),
        (
            "watch",
            &[
                WATCH_NATIVE,
                WATCH_POLLING,
                WATCH_CHANGE,
                WATCH_REPLACE,
                WATCH_RENAME,
                WATCH_REMOVE_FOLDER,
                WATCH_MAKE_FOLDER,
                WATCH_DELETE,
                WATCH_RECREATE,
                CLOSE_CARD,
            ],
            &[],
            true,
        ),
        (
            "data",
            &[USE_DATA_DIR, WRITE_MARKER, READ_MARKER, PUT_FILE_IN_WAY],
            &[],
            true,
        ),
    ];

    for (case, buttons, extra_selectors, expects_pair) in cases {
        environment.set(ENV, None);
        let mut case_spec = spec();
        case_spec.expects_neighbour_pair = expects_pair;
        verify_tour_card_template_with_env(case_spec, case);

        environment.set(ENV, None);
        let mut tour = BootedTour::open_with_env(case_spec, Some(case), 16., 1400., 1200.);
        let render = RenderTrace::default();
        tour.redraw_capturing(&render);
        assert_eq!(render.snapshot().cards, 1, "{case}");

        let lines = tour.shaped_lines();
        assert_eq!(
            lines.iter().filter(|line| line.as_str() == TITLE).count(),
            2,
            "{case}: expected exactly one {TITLE:?} card title"
        );
        let mut visual = tour.visual();
        let card = bounds(&mut visual, case_spec.card_selector());

        for &(selector, label) in buttons {
            assert!(
                contains_rect(card, bounds(&mut visual, selector)),
                "{case}: missing control {selector} inside card"
            );
            assert!(
                lines.iter().any(|line| line == label),
                "{case}: missing README button label {label:?} in {lines:?}"
            );
        }
        for &selector in extra_selectors {
            assert!(
                contains_rect(card, bounds(&mut visual, selector)),
                "{case}: missing control {selector} inside card"
            );
        }
        for (selector, label) in ALL_BUTTON_CONTROLS {
            if !buttons.contains(&(selector, label)) {
                assert!(
                    visual.debug_bounds(selector).is_none(),
                    "{case}: unexpected control {selector} ({label:?})"
                );
            }
        }
        if extra_selectors.is_empty() {
            assert!(
                visual.debug_bounds(NOTE_ONE).is_none(),
                "{case}: {NOTE_ONE}"
            );
            assert!(
                visual.debug_bounds(NOTE_TWO).is_none(),
                "{case}: {NOTE_TWO}"
            );
            assert!(
                visual.debug_bounds(DRAFTS_NOTE).is_none(),
                "{case}: {DRAFTS_NOTE}"
            );
        }

        // Before pressing any control, no background side effects have fired.
        assert!(
            !visual.update(|window, cx| is_window_edited(window, cx)),
            "{case}: window must start clean"
        );
        assert!(
            !tour.cx.read(file_watch_worker_running_for_tests),
            "{case}: no file watch may start before pressing Watch"
        );
        tour.cx.executor().allow_parking();
        let recents = tour.cx.update(|cx| {
            let task = recent_documents(cx);
            cx.foreground_executor().block_on(task)
        });
        assert!(
            recents.is_empty(),
            "{case}: no recent documents may be recorded before pressing Open"
        );
        let ext_dir = tour
            .app
            .paths()
            .data_dir()
            .join("extensions")
            .join("ext-documents_tour");
        assert!(
            !ext_dir.exists(),
            "{case}: extension data folder must not be created eagerly on startup"
        );

        drop(visual);
        tour.cx.quit();
        tour.cx.run_until_parked();
    }
}

// ---------------------------------------------------------------------------
// 3. `recent` case.
// ---------------------------------------------------------------------------

#[test]
fn recent_case_records_opens_disambiguates_reopens_removes_missing_and_persists_clear() {
    let _lock = lock_tests();
    install_and_reset_capture();
    reset_shell_recorders();

    let sandbox = Sandbox::new("recent");

    // --- Run 1: open three notes (two `notes.note` in distinct folders + one deleted note). ---
    let (first_doc, second_doc, missing_doc) = {
        let mut session = sandbox.boot();

        // File menu exposes Open Recent… (enabled); on macOS Dock menu does too.
        session.cx.read(|cx| {
            let menus = cx.get_menus().expect("GPUI menus");
            let file_menu = menus
                .iter()
                .find(|menu| menu.name == "File")
                .expect("File menu");
            let has_open_recent = file_menu.items.iter().any(|item| {
                matches!(
                    item,
                    MenuItem::Action {
                        name,
                        action,
                        disabled: false,
                        ..
                    } if name == "Open Recent…" && action.name() == "yard::OpenRecent"
                )
            });
            assert!(
                has_open_recent,
                "File menu must include enabled Open Recent… (yard::OpenRecent)"
            );
        });
        #[cfg(target_os = "macos")]
        {
            let dock = DOCK_MENU_CALLS.lock().unwrap();
            assert!(
                dock.iter().any(|items| {
                    items.iter().any(|(name, action, disabled)| {
                        name == "Open Recent…" && *action == "yard::OpenRecent" && !disabled
                    })
                }),
                "macOS Dock menu must include enabled Open Recent…, saw {dock:?}"
            );
        }

        // No entries recorded before pressing the tour's open buttons.
        assert!(
            session.recent_list().is_empty(),
            "recent list must start empty before the tour opens any document"
        );

        session.press(OPEN_FIRST.0);
        let after_first = session.recent_list();
        assert_eq!(after_first.len(), 1, "first open must record one entry");
        let first_doc = after_first[0].clone();
        assert_eq!(first_doc.extension, "documents_tour");
        assert!(
            first_doc.path.starts_with(&sandbox.home),
            "first note must live inside YARD_HOME"
        );
        assert_eq!(
            first_doc.path.file_name().and_then(|n| n.to_str()),
            Some("notes.note")
        );
        assert!(first_doc.path.is_file(), "first notes.note must exist");

        session.press(OPEN_SECOND.0);
        let after_second = session.recent_list();
        assert_eq!(
            after_second.len(),
            2,
            "second open must record a second entry"
        );
        let second_doc = after_second[0].clone();
        assert_eq!(second_doc.extension, "documents_tour");
        assert!(
            second_doc.path.starts_with(&sandbox.home),
            "second note must live inside YARD_HOME"
        );
        assert_eq!(
            second_doc.path.file_name().and_then(|n| n.to_str()),
            Some("notes.note")
        );
        assert_ne!(
            second_doc.path.parent(),
            first_doc.path.parent(),
            "the two notes.note files must be in different folders"
        );
        assert!(second_doc.path.is_file(), "second notes.note must exist");

        session.press(OPEN_MISSING.0);
        let after_third = session.recent_list();
        assert_eq!(after_third.len(), 3, "third open must record a third entry");
        let missing_doc = after_third[0].clone();
        assert_eq!(missing_doc.extension, "documents_tour");
        assert!(
            missing_doc.path.starts_with(&sandbox.home),
            "deleted note path must live inside YARD_HOME"
        );
        assert!(
            !missing_doc.path.exists(),
            "the deleted note must already be removed from disk"
        );
        assert!(
            missing_doc.path.parent().is_some_and(Path::is_dir),
            "the deleted note's parent folder must remain reachable so YARD confirms it missing"
        );

        session.shutdown();
        (first_doc, second_doc, missing_doc)
    };

    // --- Run 2: restart with the same YARD_HOME before clearing -> list kept, reopen, remove missing, clear. ---
    {
        let mut session = sandbox.boot();
        let initial_lines = session.shaped_lines();

        let picker = session.open_recent_picker();
        assert_eq!(
            picker.items.len(),
            3,
            "restarting with the same YARD_HOME must keep all 3 recent entries"
        );
        assert_eq!(picker.items[0].id, missing_doc.id);
        assert_eq!(picker.items[1].id, second_doc.id);
        assert_eq!(picker.items[2].id, first_doc.id);
        assert_eq!(picker.items[1].label, "notes.note");
        assert_eq!(picker.items[2].label, "notes.note");
        assert!(
            picker.items[1].parent_hint.is_some()
                && picker.items[2].parent_hint.is_some()
                && picker.items[1].parent_hint != picker.items[2].parent_hint,
            "the two notes.note entries must show distinct parent folders: ({:?}, {:?})",
            picker.items[1].parent_hint,
            picker.items[2].parent_hint
        );

        // Choose second notes.note from the picker -> reopens it on the card.
        let opens_before = snapshot_capture().spans_named("recent-open").len();
        click(&mut session.visual(), picker_row_selector(1));
        wait_until(&mut session, Duration::from_secs(5), |_| {
            let snap = snapshot_capture();
            let opens = snap.spans_named("recent-open");
            opens.len() > opens_before
                && snap
                    .events_in(opens.last().unwrap().id)
                    .iter()
                    .any(|event| {
                        event.level == tracing::Level::DEBUG && event.fields.contains_key("result")
                    })
        });
        assert!(
            session.picker_snapshot().is_none(),
            "choosing a picker row must close the picker"
        );
        let lines_after_second = session.shaped_lines();
        assert_ne!(
            lines_after_second, initial_lines,
            "choosing the second notes.note must reopen it on the card"
        );

        // Choose first notes.note from the picker -> reopens it on the card (distinct from second).
        let picker = session.open_recent_picker();
        let first_idx = picker
            .items
            .iter()
            .position(|item| {
                item.id == first_doc.id
                    || (item.label == "notes.note"
                        && item.parent_hint
                            == first_doc
                                .path
                                .parent()
                                .and_then(Path::file_name)
                                .map(|n| n.to_string_lossy().into_owned()))
            })
            .expect("first notes.note must still be in the picker");
        let opens_before = snapshot_capture().spans_named("recent-open").len();
        click(&mut session.visual(), picker_row_selector(first_idx));
        wait_until(&mut session, Duration::from_secs(5), |_| {
            let snap = snapshot_capture();
            let opens = snap.spans_named("recent-open");
            opens.len() > opens_before
                && snap
                    .events_in(opens.last().unwrap().id)
                    .iter()
                    .any(|event| {
                        event.level == tracing::Level::DEBUG && event.fields.contains_key("result")
                    })
        });
        let lines_after_first = session.shaped_lines();
        assert_ne!(
            lines_after_first, initial_lines,
            "choosing the first notes.note must reopen it on the card"
        );
        assert_ne!(
            lines_after_first, lines_after_second,
            "reopening the first notes.note must update the card distinctly from the second"
        );

        // Choose the deleted note -> removed from list and short missing-file message shown.
        let picker = session.open_recent_picker();
        let missing_idx = picker
            .items
            .iter()
            .position(|item| item.id == missing_doc.id)
            .expect("deleted note must still be in the picker before choosing it");
        let opens_before = snapshot_capture().spans_named("recent-open").len();
        click(&mut session.visual(), picker_row_selector(missing_idx));
        wait_until(&mut session, Duration::from_secs(5), |_| {
            let snap = snapshot_capture();
            let opens = snap.spans_named("recent-open");
            opens.len() > opens_before
                && snap
                    .events_in(opens.last().unwrap().id)
                    .iter()
                    .any(|event| {
                        event.level == tracing::Level::DEBUG && event.fields.contains_key("result")
                    })
        });
        let lines_after_missing = session.shaped_lines();
        assert!(
            lines_after_missing
                .iter()
                .any(|line| line.contains(MISSING_TOAST_TEXT)),
            "choosing the deleted note must show a short missing-file notice ({MISSING_TOAST_TEXT:?}), saw {lines_after_missing:?}"
        );
        let remaining = session.recent_list();
        assert_eq!(
            remaining.len(),
            2,
            "the confirmed-missing note must be removed from the recent list"
        );
        assert!(
            remaining.iter().all(|doc| doc.id != missing_doc.id),
            "deleted note must no longer be in the recent list"
        );

        // Clear Recent Documents from the picker.
        let picker = session.open_recent_picker();
        assert_eq!(picker.items.len(), 2);
        click(&mut session.visual(), "RECENT-PICKER-CLEAR");
        session.cx.run_until_parked();
        session.redraw();
        assert!(
            session.recent_list().is_empty(),
            "Clear Recent Documents must empty the persisted list"
        );
        let picker = session.open_recent_picker();
        assert!(
            picker.items.is_empty(),
            "picker must be empty immediately after Clear Recent Documents"
        );
        session.shutdown();
    }

    // --- Run 3: restart after Clear -> stays empty. ---
    {
        let mut session = sandbox.boot();
        assert!(
            session.recent_list().is_empty(),
            "recent list must stay empty after restarting with the same YARD_HOME"
        );
        let picker = session.open_recent_picker();
        assert!(
            picker.items.is_empty(),
            "picker must remain empty after restart"
        );
        session.shutdown();
    }

    // Verify lifecycle groups, log privacy, system-recent seam, and filesystem isolation.
    let snap = snapshot_capture();
    snap.assert_no_errors();
    snap.assert_no_system_dialog_or_reveal_spans("recent");
    snap.assert_documents_logs_omit_home("recent", &sandbox.home);
    assert_system_recent_seam_empty("recent");
    sandbox.assert_nothing_written_outside_home("recent");

    let record_spans = snap.spans_named("recent-record");
    assert!(
        record_spans.len() >= 3,
        "expected at least 3 recent-record spans, got {record_spans:#?}"
    );
    assert!(record_spans.iter().all(|span| {
        span.level == tracing::Level::INFO
            && span.fields.get("extension").map(String::as_str) == Some("documents_tour")
    }));

    let open_results: Vec<String> = snap
        .spans_named("recent-open")
        .into_iter()
        .filter_map(|span| {
            snap.events_in(span.id).into_iter().find_map(|event| {
                (event.level == tracing::Level::DEBUG)
                    .then(|| event.fields.get("result").cloned())
                    .flatten()
            })
        })
        .collect();
    assert_eq!(
        open_results,
        vec!["opened", "opened", "missing"],
        "recent-open debug lines must record opened, opened, missing"
    );

    let clear_spans = snap.spans_named("recent-clear");
    assert_eq!(clear_spans.len(), 1, "expected one recent-clear span");
    assert!(
        snap.events_in(clear_spans[0].id)
            .iter()
            .any(|event| event.level == tracing::Level::DEBUG),
        "recent-clear must include a debug line"
    );

    let mut forbidden = vec!["notes.note".to_owned()];
    for doc in [&first_doc, &second_doc, &missing_doc] {
        forbidden.push(doc.path.to_string_lossy().into_owned());
        if let Some(name) = doc.path.file_name() {
            forbidden.push(name.to_string_lossy().into_owned());
        }
        if let Some(parent_name) = doc
            .path
            .parent()
            .filter(|parent| *parent != sandbox.home)
            .and_then(Path::file_name)
        {
            forbidden.push(parent_name.to_string_lossy().into_owned());
        }
    }
    snap.assert_no_forbidden_substrings("recent", &forbidden);
}

// ---------------------------------------------------------------------------
// 4. `unsaved` case.
// ---------------------------------------------------------------------------

#[test]
fn unsaved_case_prompts_cancels_handles_failed_save_saves_all_and_discards_with_original_bytes() {
    let _lock = lock_tests();
    install_and_reset_capture();
    reset_shell_recorders();

    // --- Run A: type in both notes -> Cancel -> Make the next save fail -> Save All fails -> Save All succeeds. ---
    let sandbox_a = Sandbox::new("unsaved");
    let (titles_a, files_a_before) = {
        let mut session = sandbox_a.boot();
        assert!(!session.is_edited(), "window must start clean");

        let original_files = tour_files_under(&sandbox_a.home);
        assert!(
            original_files.len() >= 2,
            "unsaved case must create initial note files inside YARD_HOME, found {original_files:?}"
        );

        session.type_in(NOTE_ONE, " edit-one");
        session.type_in(NOTE_TWO, " edit-two");
        assert!(
            session.is_edited(),
            "typing in tracked notes must mark the window edited"
        );

        // Close -> prompt lists both titles -> Cancel keeps window open and edits unsaved.
        session.request_close();
        let (message, detail) = session
            .cx
            .pending_prompt()
            .expect("closing with dirty notes must show the close prompt");
        assert_eq!(message, CLOSE_PROMPT_TITLE);
        let titles: Vec<String> = detail
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        assert_eq!(
            titles.len(),
            2,
            "close prompt must list both unsaved note titles, got detail={detail:?}"
        );
        assert_ne!(
            titles[0], titles[1],
            "the two unsaved notes must have distinct titles: {titles:?}"
        );

        session.answer_prompt(CANCEL);
        assert_eq!(
            session.cx.windows().len(),
            1,
            "Cancel must keep the window open"
        );
        assert!(session.is_edited(), "Cancel must keep edits unsaved");
        assert_eq!(
            tour_files_under(&sandbox_a.home),
            original_files,
            "Cancel must not modify the note files on disk"
        );

        // Make the next save fail -> close -> Save All keeps window open with note still unsaved.
        session.press(FAIL_NEXT_SAVE.0);
        session.request_close();
        assert!(session.cx.has_pending_prompt());
        session.answer_prompt(SAVE_ALL);
        assert_eq!(
            session.cx.windows().len(),
            1,
            "a failing save must keep the window open"
        );
        assert!(
            session.is_edited(),
            "a failing save must leave the failed note unsaved"
        );

        // Close again -> Save All now succeeds and closes the window.
        session.request_close();
        assert!(
            session.cx.has_pending_prompt(),
            "closing again while a note is still unsaved must prompt again"
        );
        session.answer_prompt(SAVE_ALL);
        assert!(
            session.cx.windows().is_empty(),
            "Save All succeeding on every remaining unsaved note must close the window"
        );

        // Saved bytes on disk must reflect the typed edits.
        let saved_files = tour_files_under(&sandbox_a.home);
        let saved_contents: Vec<String> = saved_files
            .values()
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
            .collect();
        assert!(
            saved_contents.iter().any(|text| text.contains("edit-one"))
                && saved_contents.iter().any(|text| text.contains("edit-two")),
            "Save All must write both notes' edits to disk inside YARD_HOME: {saved_contents:?}"
        );

        session.shutdown();
        (titles, original_files)
    };

    let snap_a = snapshot_capture();
    snap_a.assert_no_errors();
    snap_a.assert_no_system_dialog_or_reveal_spans("unsaved-save");
    snap_a.assert_documents_logs_omit_home("unsaved-save", &sandbox_a.home);
    assert_system_recent_seam_empty("unsaved-save");
    sandbox_a.assert_nothing_written_outside_home("unsaved-save");

    let check_outcomes: Vec<(String, String)> = snap_a
        .spans_named("document-close-check")
        .into_iter()
        .filter_map(|span| {
            snap_a.events_in(span.id).into_iter().find_map(|event| {
                (event.level == tracing::Level::DEBUG
                    && event.fields.contains_key("answer")
                    && event.fields.contains_key("outcome"))
                .then(|| {
                    (
                        event.fields["answer"].clone(),
                        event.fields["outcome"].clone(),
                    )
                })
            })
        })
        .collect();
    assert_eq!(
        check_outcomes,
        vec![
            ("cancel".to_owned(), "cancelled".to_owned()),
            ("save-all".to_owned(), "kept-open".to_owned()),
            ("save-all".to_owned(), "saved".to_owned()),
        ],
        "document-close-check must end with expected answer/outcome pairs"
    );

    let failed_save_warns: Vec<_> = snap_a
        .diags
        .iter()
        .filter(|diag| diag.level == log::Level::Warn && diag.message.contains("save-failed"))
        .collect();
    assert_eq!(
        failed_save_warns.len(),
        1,
        "a failed save must emit exactly one diagnostic WARN, got {failed_save_warns:#?}"
    );
    let save_results: Vec<String> = snap_a
        .spans_named("document-save")
        .into_iter()
        .filter_map(|span| {
            snap_a.events_in(span.id).into_iter().find_map(|event| {
                (event.level == tracing::Level::DEBUG)
                    .then(|| event.fields.get("result").cloned())
                    .flatten()
            })
        })
        .collect();
    assert!(
        save_results.iter().any(|r| r == "failed") && save_results.iter().any(|r| r == "saved"),
        "document-save must record both failed and saved results: {save_results:?}"
    );

    let mut forbidden_a = titles_a;
    for path in files_a_before.keys() {
        forbidden_a.push(path.to_string_lossy().into_owned());
        if let Some(name) = path.file_name() {
            forbidden_a.push(name.to_string_lossy().into_owned());
        }
    }
    snap_a.assert_no_forbidden_substrings("unsaved-save", &forbidden_a);

    // --- Run B: type in both notes -> close -> Discard All closes and preserves original bytes. ---
    install_and_reset_capture();
    reset_shell_recorders();
    let sandbox_b = Sandbox::new("unsaved");
    let (titles_b, files_b_before) = {
        let mut session = sandbox_b.boot();
        let original_files = tour_files_under(&sandbox_b.home);
        assert!(
            original_files.len() >= 2,
            "unsaved discard run must start with initial note files inside YARD_HOME"
        );

        session.type_in(NOTE_ONE, " discarded-one");
        session.type_in(NOTE_TWO, " discarded-two");
        assert!(session.is_edited());

        session.request_close();
        let (_, detail) = session
            .cx
            .pending_prompt()
            .expect("closing with dirty notes must prompt");
        let titles: Vec<String> = detail
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        assert_eq!(titles.len(), 2);

        session.answer_prompt(DISCARD_ALL);
        assert!(
            session.cx.windows().is_empty(),
            "Discard All must close the window"
        );
        assert_eq!(
            tour_files_under(&sandbox_b.home),
            original_files,
            "Discard All must leave the note files with their exact original bytes"
        );

        session.shutdown();
        (titles, original_files)
    };

    let snap_b = snapshot_capture();
    snap_b.assert_no_errors();
    snap_b.assert_no_system_dialog_or_reveal_spans("unsaved-discard");
    snap_b.assert_documents_logs_omit_home("unsaved-discard", &sandbox_b.home);
    assert_system_recent_seam_empty("unsaved-discard");
    sandbox_b.assert_nothing_written_outside_home("unsaved-discard");

    let discard_checks = snap_b.spans_named("document-close-check");
    assert_eq!(discard_checks.len(), 1);
    assert_eq!(
        discard_checks[0]
            .fields
            .get("documents")
            .map(String::as_str),
        Some("2")
    );
    assert!(
        snap_b.events_in(discard_checks[0].id).iter().any(|event| {
            event.level == tracing::Level::DEBUG
                && event.fields.get("answer").map(String::as_str) == Some("discard-all")
                && event.fields.get("outcome").map(String::as_str) == Some("discarded")
        }),
        "Discard All close check must end with answer=discard-all, outcome=discarded"
    );

    let mut forbidden_b = titles_b;
    for path in files_b_before.keys() {
        forbidden_b.push(path.to_string_lossy().into_owned());
        if let Some(name) = path.file_name() {
            forbidden_b.push(name.to_string_lossy().into_owned());
        }
    }
    snap_b.assert_no_forbidden_substrings("unsaved-discard", &forbidden_b);
}

// ---------------------------------------------------------------------------
// 5. `watch` case (native and polling).
// ---------------------------------------------------------------------------

fn exercise_watch(polling: bool) {
    let context = if polling {
        "watch-polling"
    } else {
        "watch-native"
    };
    let start_button = if polling {
        WATCH_POLLING.0
    } else {
        WATCH_NATIVE.0
    };
    let step_timeout = if polling {
        Duration::from_secs(6)
    } else {
        Duration::from_secs(7)
    };

    install_and_reset_capture();
    reset_shell_recorders();
    let sandbox = Sandbox::new("watch");
    let mut watched_paths: BTreeSet<PathBuf> = BTreeSet::new();

    {
        let mut session = sandbox.boot();
        assert!(
            !session.cx.read(file_watch_worker_running_for_tests),
            "{context}: watch worker must not start before pressing Watch"
        );

        session.press(start_button);
        wait_until(&mut session, Duration::from_secs(3), |session| {
            session.cx.read(file_watch_worker_running_for_tests)
                && !snapshot_capture().spans_named("file-watch").is_empty()
        });
        // Give the background worker a moment to finish initial registration & baseline probe.
        thread::sleep(Duration::from_millis(200));
        session.cx.run_until_parked();
        session.redraw();

        watched_paths.extend(tour_files_under(&sandbox.home).into_keys());
        assert!(
            !watched_paths.is_empty(),
            "{context}: tour must create its watched note inside YARD_HOME"
        );

        let watch_span_id = {
            let snap = snapshot_capture();
            let spans = snap.spans_named("file-watch");
            assert_eq!(spans.len(), 1, "{context}: expected one file-watch span");
            assert_eq!(
                spans[0].fields.get("extension").map(String::as_str),
                Some("documents_tour")
            );
            assert_eq!(
                spans[0].fields.get("polling").map(String::as_str),
                Some(if polling { "true" } else { "false" })
            );
            spans[0].id
        };

        let mut seen_batches = file_watch_batches(&snapshot_capture(), watch_span_id).len();

        // Helper: press a file-mutating button, wait for a new trace batch, and check status text.
        let mut run_step = |session: &mut Session,
                            button: &'static str,
                            step_name: &str,
                            expect_changed: bool,
                            expect_removed: bool,
                            allow_renamed_or_removed: bool| {
            session.press(button);
            watched_paths.extend(tour_files_under(&sandbox.home).into_keys());
            wait_until(session, step_timeout, |_| {
                let snap = snapshot_capture();
                let batches = file_watch_batches(&snap, watch_span_id);
                batches.len() > seen_batches
                    && batches[seen_batches..].iter().any(|batch| {
                        let changed = field_u64(batch, "changed");
                        let removed = field_u64(batch, "removed");
                        let renamed = field_u64(batch, "renamed");
                        if expect_changed {
                            changed >= 1
                        } else if expect_removed {
                            removed >= 1
                        } else if allow_renamed_or_removed {
                            renamed >= 1 || removed >= 1
                        } else {
                            false
                        }
                    })
            });
            let snap = snapshot_capture();
            let batches = file_watch_batches(&snap, watch_span_id);
            let new_batches = &batches[seen_batches..];
            seen_batches = batches.len();

            let saw_renamed = new_batches
                .iter()
                .any(|batch| field_u64(batch, "renamed") >= 1);
            let lines = session.shaped_lines();
            let expected_word = if expect_changed {
                "Changed"
            } else if expect_removed {
                "Removed"
            } else if saw_renamed {
                "Renamed"
            } else {
                "Removed"
            };
            assert!(
                lines.iter().any(|line| line.contains(expected_word)),
                "{context} ({step_name}): expected status line containing {expected_word:?}, got {lines:?}"
            );
        };

        // Change, atomic replace twice, delete, recreate, rename.
        run_step(&mut session, WATCH_CHANGE.0, "change", true, false, false);
        run_step(
            &mut session,
            WATCH_REPLACE.0,
            "replace-1",
            true,
            false,
            false,
        );
        run_step(
            &mut session,
            WATCH_REPLACE.0,
            "replace-2",
            true,
            false,
            false,
        );
        run_step(&mut session, WATCH_DELETE.0, "delete", false, true, false);
        run_step(
            &mut session,
            WATCH_RECREATE.0,
            "recreate",
            true,
            false,
            false,
        );
        run_step(&mut session, WATCH_RENAME.0, "rename", false, false, true);

        watched_paths.extend(tour_files_under(&sandbox.home).into_keys());

        // Close the card -> card disappears, watch ends, and subsequent file writes emit no events.
        session.press(CLOSE_CARD.0);
        assert!(
            session
                .visual()
                .debug_bounds(spec().card_selector())
                .is_none(),
            "{context}: pressing Close the card must close the tour card"
        );
        wait_until(&mut session, Duration::from_secs(3), |session| {
            !session.cx.read(file_watch_worker_running_for_tests)
        });

        let batches_after_close = file_watch_batches(&snapshot_capture(), watch_span_id).len();
        for path in &watched_paths {
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(path, b"mutation after closing card");
        }
        let quiet_window = if polling {
            Duration::from_millis(1400)
        } else {
            Duration::from_millis(350)
        };
        let quiet_until = Instant::now() + quiet_window;
        while Instant::now() < quiet_until {
            session.cx.run_until_parked();
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(
            file_watch_batches(&snapshot_capture(), watch_span_id).len(),
            batches_after_close,
            "{context}: no watch events may arrive after the card closes"
        );
        assert!(
            !session.cx.read(file_watch_worker_running_for_tests),
            "{context}: watch worker must remain stopped after the card closes"
        );

        session.shutdown();
    }

    let snap = snapshot_capture();
    snap.assert_no_errors();
    snap.assert_no_system_dialog_or_reveal_spans(context);
    snap.assert_documents_logs_omit_home(context, &sandbox.home);
    assert_system_recent_seam_empty(context);
    sandbox.assert_nothing_written_outside_home(context);

    let mut forbidden = Vec::new();
    for path in &watched_paths {
        forbidden.push(path.to_string_lossy().into_owned());
        if let Some(name) = path.file_name() {
            forbidden.push(name.to_string_lossy().into_owned());
        }
        if let Some(parent_name) = path
            .parent()
            .filter(|parent| *parent != sandbox.home)
            .and_then(Path::file_name)
        {
            forbidden.push(parent_name.to_string_lossy().into_owned());
        }
    }
    snap.assert_no_forbidden_substrings(context, &forbidden);
}

#[test]
fn watch_case_native_reports_each_step_and_stops_when_card_closes() {
    let _lock = lock_tests();
    exercise_watch(false);
}

#[test]
fn watch_case_polling_reports_each_step_and_stops_when_card_closes() {
    let _lock = lock_tests();
    exercise_watch(true);
}

fn exercise_watch_folder_cycle(polling: bool) {
    let context = if polling {
        "watch-folder-polling"
    } else {
        "watch-folder-native"
    };
    let start_button = if polling {
        WATCH_POLLING.0
    } else {
        WATCH_NATIVE.0
    };
    let expected_active_status = if polling {
        "Watching by polling"
    } else {
        "Watching for native events"
    };
    let step_timeout = if polling {
        Duration::from_secs(6)
    } else {
        Duration::from_secs(7)
    };
    let rescan_timeout = if polling {
        Duration::from_secs(6)
    } else {
        Duration::from_secs(15)
    };

    install_and_reset_capture();
    reset_shell_recorders();
    let sandbox = Sandbox::new("watch");
    let mut watched_paths: BTreeSet<PathBuf> = BTreeSet::new();

    {
        let mut session = sandbox.boot();
        assert!(
            !session.cx.read(file_watch_worker_running_for_tests),
            "{context}: watch worker must not start before pressing Watch"
        );

        session.press(start_button);
        wait_until(&mut session, Duration::from_secs(3), |session| {
            session.cx.read(file_watch_worker_running_for_tests)
                && !snapshot_capture().spans_named("file-watch").is_empty()
        });
        // Give the background worker a moment to finish initial registration & baseline probe.
        thread::sleep(Duration::from_millis(200));
        session.cx.run_until_parked();
        session.redraw();

        watched_paths.extend(tour_files_under(&sandbox.home).into_keys());
        let watched_note = watched_paths.iter().next().cloned().unwrap_or_else(|| {
            panic!("{context}: tour must create its watched note inside YARD_HOME")
        });
        let watched_folder = watched_note
            .parent()
            .expect("watched note must have a parent folder")
            .to_path_buf();

        let watch_span_id = {
            let snap = snapshot_capture();
            let spans = snap.spans_named("file-watch");
            assert_eq!(spans.len(), 1, "{context}: expected one file-watch span");
            assert_eq!(
                spans[0].fields.get("extension").map(String::as_str),
                Some("documents_tour")
            );
            assert_eq!(
                spans[0].fields.get("polling").map(String::as_str),
                Some(if polling { "true" } else { "false" })
            );
            spans[0].id
        };

        let mut seen_batches = file_watch_batches(&snapshot_capture(), watch_span_id).len();

        // Remove the folder -> FolderRemoved batch; subscription and card stay open.
        session.press(WATCH_REMOVE_FOLDER.0);
        assert!(
            !watched_folder.exists(),
            "{context}: Remove the folder must delete the watched note's folder"
        );
        wait_until(&mut session, step_timeout, |_| {
            let snap = snapshot_capture();
            let batches = file_watch_batches(&snap, watch_span_id);
            batches.len() > seen_batches
                && batches[seen_batches..]
                    .iter()
                    .any(|batch| field_u64(batch, "folder_removed") >= 1)
        });
        {
            let snap = snapshot_capture();
            assert_eq!(
                snap.spans_named("file-watch").len(),
                1,
                "{context}: file-watch group must stay open across folder removal"
            );
            let batches = file_watch_batches(&snap, watch_span_id);
            assert!(
                batches[seen_batches..]
                    .iter()
                    .all(|batch| field_u64(batch, "refused") == 0),
                "{context}: folder removal must not refuse the subscription"
            );
            seen_batches = batches.len();
        }
        let lines = session.shaped_lines();
        assert!(
            lines.iter().any(|line| line.contains("Folder removed")),
            "{context} (remove-folder): expected status line containing \"Folder removed\", got {lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains(expected_active_status)),
            "{context} (remove-folder): subscription must remain active ({expected_active_status:?}), got {lines:?}"
        );
        assert!(
            !lines
                .iter()
                .any(|line| line.contains("No active watch") || line.contains("Watch refused")),
            "{context} (remove-folder): watch status must not reset or report refusal, got {lines:?}"
        );
        assert!(
            session
                .visual()
                .debug_bounds(spec().card_selector())
                .is_some(),
            "{context} (remove-folder): card must not be reset or closed"
        );
        assert!(
            session.cx.read(file_watch_worker_running_for_tests),
            "{context} (remove-folder): watch worker must stay running"
        );

        // Make the folder again -> folder and note recreated; Rescan arrives.
        session.press(WATCH_MAKE_FOLDER.0);
        watched_paths.extend(tour_files_under(&sandbox.home).into_keys());
        assert!(
            watched_folder.is_dir(),
            "{context}: Make the folder again must recreate the watched folder"
        );
        assert!(
            watched_note.is_file(),
            "{context}: Make the folder again must recreate the watched note"
        );
        assert_eq!(
            fs::read_to_string(&watched_note).ok().as_deref(),
            Some("Note in a new folder"),
            "{context}: recreated note must contain \"Note in a new folder\""
        );
        wait_until(&mut session, rescan_timeout, |_| {
            let snap = snapshot_capture();
            let batches = file_watch_batches(&snap, watch_span_id);
            batches.len() > seen_batches
                && batches[seen_batches..]
                    .iter()
                    .any(|batch| field_u64(batch, "rescan") >= 1)
        });
        {
            let snap = snapshot_capture();
            assert_eq!(
                snap.spans_named("file-watch").len(),
                1,
                "{context}: file-watch group must stay the same across folder recreation"
            );
            let batches = file_watch_batches(&snap, watch_span_id);
            assert!(
                batches[seen_batches..]
                    .iter()
                    .all(|batch| field_u64(batch, "refused") == 0),
                "{context}: recreating the folder must not refuse the subscription"
            );
            seen_batches = batches.len();
        }
        let lines = session.shaped_lines();
        assert!(
            lines.iter().any(|line| line.contains("Rescan")),
            "{context} (make-folder): expected status line containing \"Rescan\", got {lines:?}"
        );

        // Following Change shows Changed on the same subscription.
        session.press(WATCH_CHANGE.0);
        wait_until(&mut session, step_timeout, |_| {
            let snap = snapshot_capture();
            let batches = file_watch_batches(&snap, watch_span_id);
            batches.len() > seen_batches
                && batches[seen_batches..]
                    .iter()
                    .any(|batch| field_u64(batch, "changed") >= 1)
        });
        assert_eq!(
            snapshot_capture().spans_named("file-watch").len(),
            1,
            "{context}: Change after Rescan must use the same file-watch group"
        );
        let lines = session.shaped_lines();
        assert!(
            lines.iter().any(|line| line.contains("Changed")),
            "{context} (change): expected status line containing \"Changed\", got {lines:?}"
        );

        // Close the card -> card disappears, watch ends, and subsequent file writes emit no events.
        session.press(CLOSE_CARD.0);
        assert!(
            session
                .visual()
                .debug_bounds(spec().card_selector())
                .is_none(),
            "{context}: pressing Close the card must close the tour card"
        );
        wait_until(&mut session, Duration::from_secs(3), |session| {
            !session.cx.read(file_watch_worker_running_for_tests)
        });

        let batches_after_close = file_watch_batches(&snapshot_capture(), watch_span_id).len();
        for path in &watched_paths {
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(path, b"mutation after closing card");
        }
        let quiet_window = if polling {
            Duration::from_millis(1400)
        } else {
            Duration::from_millis(350)
        };
        let quiet_until = Instant::now() + quiet_window;
        while Instant::now() < quiet_until {
            session.cx.run_until_parked();
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(
            file_watch_batches(&snapshot_capture(), watch_span_id).len(),
            batches_after_close,
            "{context}: no watch events may arrive after the card closes"
        );
        assert!(
            !session.cx.read(file_watch_worker_running_for_tests),
            "{context}: watch worker must remain stopped after the card closes"
        );

        session.shutdown();
    }

    let snap = snapshot_capture();
    snap.assert_no_errors();
    snap.assert_no_system_dialog_or_reveal_spans(context);
    snap.assert_documents_logs_omit_home(context, &sandbox.home);
    assert_system_recent_seam_empty(context);
    sandbox.assert_nothing_written_outside_home(context);

    let spans = snap.spans_named("file-watch");
    assert_eq!(spans.len(), 1, "{context}: expected one file-watch span");
    let batches = file_watch_batches(&snap, spans[0].id);
    assert!(
        batches
            .iter()
            .any(|batch| field_u64(batch, "folder_removed") >= 1),
        "{context}: trace must record a folder_removed batch"
    );
    assert!(
        batches.iter().any(|batch| field_u64(batch, "rescan") >= 1),
        "{context}: trace must record a rescan batch"
    );
    assert!(
        batches.iter().any(|batch| field_u64(batch, "changed") >= 1),
        "{context}: trace must record a changed batch"
    );
    assert!(
        batches.iter().all(|batch| field_u64(batch, "refused") == 0),
        "{context}: trace must record no refused batch"
    );

    let mut forbidden = Vec::new();
    for path in &watched_paths {
        forbidden.push(path.to_string_lossy().into_owned());
        if let Some(name) = path.file_name() {
            forbidden.push(name.to_string_lossy().into_owned());
        }
        if let Some(parent_name) = path
            .parent()
            .filter(|parent| *parent != sandbox.home)
            .and_then(Path::file_name)
        {
            forbidden.push(parent_name.to_string_lossy().into_owned());
        }
    }
    snap.assert_no_forbidden_substrings(context, &forbidden);
}

#[test]
fn watch_case_native_reports_folder_removed_and_rescan_then_stops_when_card_closes() {
    let _lock = lock_tests();
    exercise_watch_folder_cycle(false);
}

#[test]
fn watch_case_polling_reports_folder_removed_and_rescan_then_stops_when_card_closes() {
    let _lock = lock_tests();
    exercise_watch_folder_cycle(true);
}

// ---------------------------------------------------------------------------
// 6. `data` case.
// ---------------------------------------------------------------------------

#[test]
fn data_case_creates_persists_recreates_and_refuses_file_in_the_way() {
    let _lock = lock_tests();
    install_and_reset_capture();
    reset_shell_recorders();

    let sandbox = Sandbox::new("data");
    let ext_dir = sandbox
        .home
        .join("data")
        .join("extensions")
        .join("ext-documents_tour");

    // --- Run 1: lazy creation -> write marker -> read marker. ---
    let marker_files_run1 = {
        let mut session = sandbox.boot();
        assert!(
            !ext_dir.exists(),
            "extension data folder must not exist before pressing Use the data folder"
        );

        session.press(USE_DATA_DIR.0);
        wait_until(&mut session, Duration::from_secs(3), |_| ext_dir.is_dir());
        assert!(
            snapshot_capture()
                .spans_named("extension-data-dir")
                .iter()
                .any(|span| {
                    span.fields.get("extension").map(String::as_str) == Some("documents_tour")
                        && snapshot_capture().events_in(span.id).iter().any(|event| {
                            event.level == tracing::Level::DEBUG
                                && event.fields.get("result").map(String::as_str) == Some("created")
                        })
                }),
            "first Use the data folder must log extension-data-dir with result=created"
        );

        session.press(WRITE_MARKER.0);
        wait_until(&mut session, Duration::from_secs(3), |_| {
            fs::read_dir(&ext_dir)
                .ok()
                .is_some_and(|mut it| it.next().is_some())
        });
        let marker_files: BTreeMap<PathBuf, Vec<u8>> = fs::read_dir(&ext_dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.is_file())
            .map(|path| {
                let bytes = fs::read(&path).unwrap();
                (path, bytes)
            })
            .collect();
        assert!(
            !marker_files.is_empty(),
            "Write a marker must write a marker file inside ext-documents_tour"
        );

        let before_read = session.shaped_lines();
        session.press(READ_MARKER.0);
        wait_until(&mut session, Duration::from_secs(3), |session| {
            session.shaped_lines() != before_read
        });

        session.shutdown();
        marker_files
    };

    // --- Run 2: restart with the same YARD_HOME -> marker reads back from existing folder. ---
    let lines_with_marker_after_restart = {
        let mut session = sandbox.boot();
        let spans_before = snapshot_capture().spans_named("extension-data-dir").len();
        session.press(READ_MARKER.0);
        wait_until(&mut session, Duration::from_secs(3), |_| {
            let snap = snapshot_capture();
            let spans = snap.spans_named("extension-data-dir");
            spans.len() > spans_before
                && snap
                    .events_in(spans.last().unwrap().id)
                    .iter()
                    .any(|event| {
                        event.level == tracing::Level::DEBUG
                            && event.fields.get("result").map(String::as_str) == Some("existing")
                    })
        });
        for (path, bytes) in &marker_files_run1 {
            assert_eq!(
                fs::read(path).unwrap(),
                *bytes,
                "marker file must persist untouched across restart"
            );
        }
        let lines = session.shaped_lines();
        session.shutdown();
        lines
    };

    // --- Run 3: remove ext-documents_tour -> recreated empty -> put a file in the way -> refused & untouched. ---
    fs::remove_dir_all(&ext_dir).unwrap();
    assert!(!ext_dir.exists());

    let blocking_path = {
        let mut session = sandbox.boot();
        assert!(
            !ext_dir.exists(),
            "deleted ext-documents_tour must not be recreated before Use the data folder"
        );

        let spans_before = snapshot_capture().spans_named("extension-data-dir").len();
        session.press(USE_DATA_DIR.0);
        wait_until(&mut session, Duration::from_secs(3), |_| {
            ext_dir.is_dir()
                && snapshot_capture().spans_named("extension-data-dir").len() > spans_before
        });
        assert!(
            fs::read_dir(&ext_dir).unwrap().next().is_none(),
            "recreated ext-documents_tour must be empty"
        );
        let snap = snapshot_capture();
        let recreate_span = *snap.spans_named("extension-data-dir").last().unwrap();
        assert!(
            snap.events_in(recreate_span.id).iter().any(|event| {
                event.level == tracing::Level::DEBUG
                    && event.fields.get("result").map(String::as_str) == Some("created")
            }),
            "recreating deleted data folder must log result=created"
        );

        // Reading marker in the recreated empty folder differs from the restart read that found it.
        session.press(READ_MARKER.0);
        session.cx.run_until_parked();
        let lines_when_empty = session.shaped_lines();
        assert_ne!(
            lines_with_marker_after_restart, lines_when_empty,
            "Read the marker after restart must show the persisted marker, unlike the empty recreated folder"
        );

        // Put a file in the way -> Use the data folder refuses with typed reason and leaves file untouched.
        session.press(PUT_FILE_IN_WAY.0);
        let extensions_dir = sandbox.home.join("data").join("extensions");
        let blocking = if ext_dir.is_file() {
            ext_dir.clone()
        } else if extensions_dir.is_file() {
            extensions_dir
        } else {
            panic!(
                "Put a file in the way must place a regular file at ext-documents_tour or extensions"
            );
        };
        let blocking_bytes = fs::read(&blocking).unwrap();

        let warns_before = snapshot_capture()
            .diags
            .iter()
            .filter(|d| d.level == log::Level::Warn && d.message.contains("not-a-directory"))
            .count();
        session.press(USE_DATA_DIR.0);
        wait_until(&mut session, Duration::from_secs(3), |_| {
            snapshot_capture()
                .diags
                .iter()
                .filter(|d| d.level == log::Level::Warn && d.message.contains("not-a-directory"))
                .count()
                > warns_before
        });
        assert!(
            blocking.is_file(),
            "refused data_dir call must leave the blocking file as a regular file"
        );
        assert_eq!(
            fs::read(&blocking).unwrap(),
            blocking_bytes,
            "refused data_dir call must leave the blocking file's bytes untouched"
        );
        let lines_after_refusal = session.shaped_lines();
        assert!(
            lines_after_refusal.iter().any(|line| {
                let lower = line.to_ascii_lowercase();
                lower.contains("not-a-directory")
                    || lower.contains("notadirectory")
                    || lower.contains("not a directory")
            }),
            "status line must report the typed not-a-directory refusal, got {lines_after_refusal:?}"
        );

        session.shutdown();
        blocking
    };

    let snap = snapshot_capture();
    snap.assert_no_errors();
    snap.assert_no_system_dialog_or_reveal_spans("data");
    snap.assert_documents_logs_omit_home("data", &sandbox.home);
    assert_system_recent_seam_empty("data");
    sandbox.assert_nothing_written_outside_home("data");

    // Verify refusal diagnostic WARN is inside an `extension-data-dir` span.
    let refusal_in_span = snap.spans_named("extension-data-dir").iter().any(|span| {
        snap.diags_in(span.id)
            .iter()
            .any(|diag| diag.level == log::Level::Warn && diag.message.contains("not-a-directory"))
    });
    assert!(
        refusal_in_span,
        "file-in-the-way diagnostic WARN must run inside an extension-data-dir span"
    );

    let mut forbidden = vec![
        "ext-documents_tour".to_owned(),
        ext_dir.to_string_lossy().into_owned(),
        blocking_path.to_string_lossy().into_owned(),
    ];
    for path in marker_files_run1.keys() {
        forbidden.push(path.to_string_lossy().into_owned());
        if let Some(name) = path.file_name() {
            forbidden.push(name.to_string_lossy().into_owned());
        }
    }
    snap.assert_no_forbidden_substrings("data", &forbidden);
}

// ---------------------------------------------------------------------------
// 7. `drafts` case (C3 batch 6, YARD #172 item 2).
// ---------------------------------------------------------------------------

fn drafts_row_count(data_file: &Path) -> Option<i64> {
    let conn = yard_shell::rusqlite::Connection::open(data_file).ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(50));
    let exists = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'yard.unsaved_drafts'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .ok()?;
    if exists == 0 {
        return Some(0);
    }
    conn.query_row(r#"SELECT count(*) FROM "yard.unsaved_drafts""#, [], |row| {
        row.get::<_, i64>(0)
    })
    .ok()
}

fn wait_for_drafts_row_count(session: &mut Session, data_file: &Path, expected: i64) {
    wait_until(session, Duration::from_secs(5), |_| {
        drafts_row_count(data_file) == Some(expected)
    });
}

#[test]
fn drafts_case_saves_draft_restores_unsaved_and_discards_without_touching_disk() {
    let _lock = lock_tests();
    install_and_reset_capture();
    reset_shell_recorders();

    // --- Restore path: type -> "Draft saved" -> restart -> Restore -> Save All ---
    let sandbox_restore = Sandbox::new("drafts");
    let data_file_restore = sandbox_restore.home.join("data").join("data.sqlite");
    let original_files = {
        let mut session = sandbox_restore.boot();
        let original_files = tour_files_under(&sandbox_restore.home);
        assert!(
            !original_files.is_empty(),
            "drafts case must create an initial note file inside YARD_HOME"
        );
        assert!(
            session.visual().debug_bounds(DRAFTS_ABORT.0).is_some(),
            "drafts case must render the Abort the app button (never pressed in tests)"
        );
        assert!(
            session.visual().debug_bounds(DRAFTS_RESTORE.0).is_none()
                && session.visual().debug_bounds(DRAFTS_DISCARD.0).is_none(),
            "Restore and Discard buttons must not appear when no draft was recovered"
        );

        session.type_in(DRAFTS_NOTE, " recovered-draft-text");
        session
            .cx
            .executor()
            .advance_clock(Duration::from_millis(600));
        wait_for_drafts_row_count(&mut session, &data_file_restore, 1);
        wait_until(&mut session, Duration::from_secs(3), |session| {
            session
                .shaped_lines()
                .iter()
                .any(|line| line.contains("Draft saved"))
        });
        assert_eq!(
            tour_files_under(&sandbox_restore.home),
            original_files,
            "saving a draft must not modify the note file on disk"
        );

        // Shut down directly without closing the window via close guard, leaving the draft row.
        session.shutdown();
        original_files
    };

    // Run 2: restart on the same home -> recovered text + Restore & Discard shown.
    {
        let mut session = sandbox_restore.boot();
        wait_until(&mut session, Duration::from_secs(3), |session| {
            session.visual().debug_bounds(DRAFTS_RESTORE.0).is_some()
                && session.visual().debug_bounds(DRAFTS_DISCARD.0).is_some()
        });
        let lines = session.shaped_lines();
        assert!(
            lines
                .iter()
                .any(|line| line.contains("recovered-draft-text")),
            "card must show the recovered draft text, got {lines:?}"
        );
        assert!(
            lines.iter().any(|line| line == DRAFTS_RESTORE.1)
                && lines.iter().any(|line| line == DRAFTS_DISCARD.1),
            "card must show Restore and Discard labels, got {lines:?}"
        );
        assert_eq!(
            tour_files_under(&sandbox_restore.home),
            original_files,
            "showing a recovered draft must leave the note file on disk unchanged"
        );

        // Press Restore -> text is in the note, still unsaved, disk still unchanged.
        session.press(DRAFTS_RESTORE.0);
        assert!(
            session.is_edited(),
            "restoring a draft must leave the note unsaved (edited)"
        );
        assert_eq!(
            tour_files_under(&sandbox_restore.home),
            original_files,
            "Restore must not write the note file on disk until Save"
        );

        // Save All writes the restored text to disk and deletes the draft row.
        session.request_close();
        assert!(session.cx.has_pending_prompt());
        session.answer_prompt(SAVE_ALL);
        wait_until(&mut session, Duration::from_secs(3), |session| {
            session.cx.windows().is_empty()
        });
        wait_for_drafts_row_count(&mut session, &data_file_restore, 0);

        let saved_contents: Vec<String> = tour_files_under(&sandbox_restore.home)
            .values()
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
            .collect();
        assert!(
            saved_contents
                .iter()
                .any(|text| text.contains("recovered-draft-text")),
            "Save All must write the restored draft text to disk: {saved_contents:?}"
        );
        session.shutdown();
    }

    let snap_restore = snapshot_capture();
    snap_restore.assert_no_errors();
    snap_restore.assert_no_system_dialog_or_reveal_spans("drafts-restore");
    snap_restore.assert_documents_logs_omit_home("drafts-restore", &sandbox_restore.home);
    assert_system_recent_seam_empty("drafts-restore");
    sandbox_restore.assert_nothing_written_outside_home("drafts-restore");
    snap_restore
        .assert_no_forbidden_substrings("drafts-restore", &["recovered-draft-text".to_owned()]);

    // --- Discard path: type -> restart -> Discard -> restart (no draft left) ---
    install_and_reset_capture();
    reset_shell_recorders();
    let sandbox_discard = Sandbox::new("drafts");
    let data_file_discard = sandbox_discard.home.join("data").join("data.sqlite");
    let original_discard_files = {
        let mut session = sandbox_discard.boot();
        let original = tour_files_under(&sandbox_discard.home);
        session.type_in(DRAFTS_NOTE, " discard-this-draft");
        session
            .cx
            .executor()
            .advance_clock(Duration::from_millis(600));
        wait_for_drafts_row_count(&mut session, &data_file_discard, 1);
        session.shutdown();
        original
    };

    {
        let mut session = sandbox_discard.boot();
        wait_until(&mut session, Duration::from_secs(3), |session| {
            session.visual().debug_bounds(DRAFTS_DISCARD.0).is_some()
        });
        assert!(
            session
                .shaped_lines()
                .iter()
                .any(|line| line.contains("discard-this-draft")),
            "card must display the recovered draft text before Discard"
        );
        session.press(DRAFTS_DISCARD.0);
        wait_for_drafts_row_count(&mut session, &data_file_discard, 0);
        assert_eq!(
            tour_files_under(&sandbox_discard.home),
            original_discard_files,
            "Discard must leave the note file on disk unchanged"
        );
        session.shutdown();
    }

    {
        let mut session = sandbox_discard.boot();
        session.cx.run_until_parked();
        session.redraw();
        assert!(
            session.visual().debug_bounds(DRAFTS_RESTORE.0).is_none()
                && session.visual().debug_bounds(DRAFTS_DISCARD.0).is_none(),
            "after Discard and restart, no draft controls should reappear"
        );
        assert_eq!(drafts_row_count(&data_file_discard), Some(0));
        session.shutdown();
    }

    let snap = snapshot_capture();
    snap.assert_no_errors();
    snap.assert_no_system_dialog_or_reveal_spans("drafts");
    snap.assert_documents_logs_omit_home("drafts", &sandbox_discard.home);
    assert_system_recent_seam_empty("drafts");
    sandbox_discard.assert_nothing_written_outside_home("drafts");
    snap.assert_no_forbidden_substrings(
        "drafts",
        &[
            "discard-this-draft".to_owned(),
            "recovered-draft-text".to_owned(),
        ],
    );
}
