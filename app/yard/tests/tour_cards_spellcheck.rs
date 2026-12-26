#![cfg(feature = "dev")]

//! Integration, card-template, interaction, persistence, and logging tests for
//! `examples/spellcheck_tour` (`spellcheck` #78 part D):
//! - unset `SPELLCHECK_TOUR` does nothing (no card, no backend calls, no warning);
//! - unknown `SPELLCHECK_TOUR` logs a `WARN`, draws nothing, and makes no backend calls;
//! - both cases (`fields`, `menu`) draw one card titled `"Spellcheck"` on the shared
//!   tour card template (`docs/src/development/ui-design-rules.md`);
//! - `fields`: draws the text area, an English field, a Vietnamese field, a password
//!   field, a **Spelling** switch, and per-field status lines; underlines the memory
//!   fake's misspellings in the theme's warning colour after `SPELLCHECK_DELAY`, never
//!   underlines or checks the password field, reports Vietnamese unavailable (never
//!   checked as English) when the fake has no Vietnamese dictionary, reports every
//!   checked field unavailable when the backend is `UnsupportedSystem` (Linux), and
//!   removes and restores marks when **Spelling** is toggled off and back on;
//! - `menu`: right-click suggestions (including the slow loading row and 5-suggestion
//!   cap), replace and single-step undo, **Ignore**, **Learn in this app** writing to
//!   the fresh `YARD_HOME`'s word list (`data/spellcheck/en-US.json`, never the
//!   system's dictionary) and surviving a restart on the same `YARD_HOME`, and the
//!   keyboard menu (`shift-f10`, and `menu` on non-macOS) matching the pointer menu;
//! - logging matches `docs/src/development/spellcheck.md` and `sc-tour-README.md`
//!   (`spellcheck-discover{backend}`, `spellcheck-check{backend}` with counts only,
//!   `spellcheck-suggest{backend}`, `spellcheck-word{action}`), with planted words,
//!   passwords, and suggestions absent from every trace and diagnostic line.
//!
//! Alone in this integration test binary: installs a process-wide tracing subscriber
//! and diagnostic logger once (because the spellcheck worker runs on its own thread)
//! and serializes every test under `lock_tests()`, tearing down each `TestAppContext`
//! before releasing the lock.
//!
//! Assumed seams for `examples/spellcheck_tour`:
//! - Workspace wiring (for the coder):
//!   - Create crate `examples/spellcheck_tour` (`#![cfg(feature = "dev")]`, discovered
//!     by root workspace `examples/*` glob) with `README.md` matching
//!     `~/riso-codex/prompts/sc-tour-README.md`;
//!   - Add optional dependency `spellcheck_tour = { path = "../../examples/spellcheck_tour", optional = true }`
//!     in `app/yard/Cargo.toml` and `"dep:spellcheck_tour"` under `[features].dev`;
//!   - Register once in `app/yard/src/dev/review.rs` as
//!     `("spellcheck_tour", spellcheck_tour::init)`;
//!   - Add `"SPELLCHECK_TOUR"` to `ALL_TOUR_ENV_VARS` in
//!     `app/yard/tests/tour_cards_support/mod.rs`.
//! - Public API of `examples/spellcheck_tour` (kept small):
//!   - `pub fn init(cx: &mut gpui::App, extension: &yard_shell::Extension)` (standard
//!     `yard_app::Init` entry point; no extra public API).
//! - Environment variable `SPELLCHECK_TOUR`:
//!   - Unset: returns immediately without registering views, creating editors, opening
//!     spans, calling the spellcheck backend, or logging warnings.
//!   - Unknown value: logs a `WARN` (diagnostic and/or tracing, naming `SPELLCHECK_TOUR`
//!     or `"unknown"`/`"case"`) and draws and checks nothing.
//!   - Valid values: `"fields"` and `"menu"`.
//! - Card template & selectors (both `"fields"` and `"menu"`):
//!   - Root view wrapped in `yard_ui::CardScroll::new(...)`.
//!   - Card prefix `spellcheck-tour`:
//!     - `spellcheck-tour-card` (`yard_ui::Card`)
//!     - `spellcheck-tour-title` (`Headline::new("Spellcheck").size(HeadlineSize::Small)`)
//!     - Contiguous `spellcheck-tour-group-<n>` groups wrapped in
//!       `CardScroll::reveal_group`, each with `spellcheck-tour-group-<n>-heading`
//!       (`SectionHeader`), and at least one group exposing
//!       `spellcheck-tour-group-<n>-status` (`StatusLine`).
//!     - Every `TextArea` sits in `TextField::frame(is_focused, cx)` and
//!       `CardScroll::focus_target(...)`; every `TextField` and `Switch` sits in
//!       `CardScroll::focus_target(...)`.
//! - `fields` case (`SPELLCHECK_TOUR=fields`) selectors & behavior:
//!   - `spellcheck-tour-spelling-switch` — `Switch::new("spellcheck-tour-spelling-switch", "Spelling", on)`
//!     starting `true` (on) with visible `"Spelling"` label; turning it off sets every
//!     spellchecked editor to `Spellcheck::Off` and removes every underline; turning it
//!     back on restores each editor's spellcheck option and underlines.
//!   - `spellcheck-tour-text-area` — framed `TextArea` pre-populated with multi-line
//!     English and Vietnamese sample text containing misspelled words, spellchecked
//!     with `Spellcheck::AppLanguage` (or `Spellcheck::Language("en")` / `"en-US"`).
//!   - `spellcheck-tour-field-english` — `TextField` wrapper (status kept in the
//!     sibling `StatusLine`, not `TextField::help`), pre-populated with English text,
//!     spellchecked with `Spellcheck::Language("en")` (or `"en-US"`).
//!   - `spellcheck-tour-field-vietnamese` — `TextField` wrapper, pre-populated with
//!     Vietnamese text, spellchecked with `Spellcheck::Language("vi")` (or `"vi-VN"`).
//!   - `spellcheck-tour-field-password` — masked `TextField` (`.masked(true)`),
//!     pre-populated with text; never checked or underlined regardless of the switch.
//!   - Per-field status lines (each rendered with `yard_ui::StatusLine` at 12 px muted
//!     inside its group; at least one group also exposes `spellcheck-tour-group-<n>-status`):
//!     - `spellcheck-tour-status-text-area`
//!     - `spellcheck-tour-status-english`
//!     - `spellcheck-tour-status-vietnamese`
//!     - `spellcheck-tour-status-password`
//!   - Status wording: `"Off"` when `SpellcheckStatus::Off`, the resolved language tag
//!     (e.g. `"en-US"`, `"vi-VN"`) when `Available { language }`, and `"Unavailable"`
//!     (with reason) when `Unavailable { reason }`.
//! - `menu` case (`SPELLCHECK_TOUR=menu`) selectors & behavior:
//!   - `spellcheck-tour-menu-editor` — framed `TextArea` or `TextField` wrapper,
//!     pre-populated with non-empty English sample text containing misspelled words,
//!     spellchecked with `Spellcheck::Language("en")` / `"en-US"` or
//!     `Spellcheck::AppLanguage`.
//!   - At least one status line (`spellcheck-tour-group-0-status`) rendering a
//!     `StatusLine` for the editor's spellcheck status.

mod tour_cards_support;

use gpui::{
    AnyWindowHandle, Bounds, Hsla, Modifiers, MouseButton, PaddedBool32, Pixels, Point,
    ScaledPixels, TestAppContext, VisualTestContext, WindowHandle, accesskit::Role, point, px,
};
use serde_json::json;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    env,
    ffi::{OsStr, OsString},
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
    BootedTour, TourSpec, approx, contains_rect, lock_tests, no_menus,
    verify_tour_card_template_with_env,
    window_bars_support::{TextRecorder, bounds, click, draw, resize},
};
use tracing::Level;
use yard_shell::{AutostartBackend, SecretStore, Shell, TrayBackend};
use yard_test::{TestApp, press_key};
use yard_ui::{
    A11yPreferences, Menu, SPELLCHECK_DELAY, SpellcheckBackend, SpellcheckOp,
    SpellcheckUnavailable, TextColor, set_spellcheck_backend, set_system_a11y_preferences_for_test,
};

const ENV: &str = "SPELLCHECK_TOUR";
const EXT_NAME: &str = "spellcheck_tour";
const PREFIX: &str = "spellcheck-tour";
const TITLE: &str = "Spellcheck";

const SWITCH_SPELLING: &str = "spellcheck-tour-spelling-switch";
const TEXT_AREA: &str = "spellcheck-tour-text-area";
const FIELD_ENGLISH: &str = "spellcheck-tour-field-english";
const FIELD_VIETNAMESE: &str = "spellcheck-tour-field-vietnamese";
const FIELD_PASSWORD: &str = "spellcheck-tour-field-password";
const STATUS_TEXT_AREA: &str = "spellcheck-tour-status-text-area";
const STATUS_ENGLISH: &str = "spellcheck-tour-status-english";
const STATUS_VIETNAMESE: &str = "spellcheck-tour-status-vietnamese";
const STATUS_PASSWORD: &str = "spellcheck-tour-status-password";
const MENU_EDITOR: &str = "spellcheck-tour-menu-editor";

const TIMEOUT: Duration = Duration::from_secs(10);

const EXPECTED_EN_DEFAULTS: [&str; 6] = ["Undo", "Redo", "Cut", "Copy", "Paste", "Select All"];
const LOADING_LABEL: &str = "Loading spelling suggestions…";
const IGNORE_LABEL: &str = "Ignore";
const LEARN_LABEL: &str = "Learn in this app";

const MENU_ROW_SELECTORS: [&str; 24] = [
    "menu-row-0",
    "menu-row-1",
    "menu-row-2",
    "menu-row-3",
    "menu-row-4",
    "menu-row-5",
    "menu-row-6",
    "menu-row-7",
    "menu-row-8",
    "menu-row-9",
    "menu-row-10",
    "menu-row-11",
    "menu-row-12",
    "menu-row-13",
    "menu-row-14",
    "menu-row-15",
    "menu-row-16",
    "menu-row-17",
    "menu-row-18",
    "menu-row-19",
    "menu-row-20",
    "menu-row-21",
    "menu-row-22",
    "menu-row-23",
];

#[cfg(target_os = "macos")]
const PRIMARY: &str = "cmd";
#[cfg(not(target_os = "macos"))]
const PRIMARY: &str = "ctrl";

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
// Cross-thread tracing + diagnostic capture (for the `yard-spellcheck` worker).
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    parent_id: Option<u64>,
    name: &'static str,
    level: Level,
    fields: BTreeMap<String, String>,
}

impl SpanRecord {
    fn field(&self, key: &str) -> Option<&str> {
        self.fields.get(key).map(|v| v.trim_matches('"'))
    }
}

#[derive(Clone, Debug)]
struct EventRecord {
    span_id: Option<u64>,
    level: Level,
    target: String,
    message: String,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct DiagnosticRecord {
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

fn is_suppressed_dependency(target: &str) -> bool {
    let crate_name = target.split_once("::").map_or(target, |(name, _)| name);
    matches!(
        crate_name,
        "rustls_platform_verifier" | "rustls_native_certs" | "notify"
    )
}

fn map_log_level(level: log::Level) -> Level {
    match level {
        log::Level::Error => Level::ERROR,
        log::Level::Warn => Level::WARN,
        log::Level::Info => Level::INFO,
        log::Level::Debug => Level::DEBUG,
        log::Level::Trace => Level::TRACE,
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
        let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        guard.diagnostics.push(DiagnosticRecord {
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

fn take_capture() -> CaptureSnapshot {
    let mut guard = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    let taken = std::mem::take(&mut *guard);
    CaptureSnapshot {
        spans: taken.spans,
        events: taken.events,
        diags: taken.diagnostics,
        all_lines: taken.all_lines,
    }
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

    fn filtered_warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        for event in &self.events {
            if event.level == Level::WARN
                && event.message != "Using fake HTTP client with 404 response"
            {
                out.push(format!("{}: {}", event.target, event.message));
            }
        }
        for diag in &self.diags {
            if diag.level == log::Level::Warn
                && diag.message != "Using fake HTTP client with 404 response"
            {
                let formatted = format!("{}: {}", diag.target, diag.message);
                if !out.contains(&formatted) {
                    out.push(formatted);
                }
            }
        }
        out
    }

    fn assert_no_errors(&self, context: &str) {
        let trace_errors: Vec<_> = self
            .events
            .iter()
            .filter(|event| event.level == Level::ERROR)
            .collect();
        let diag_errors: Vec<_> = self
            .diags
            .iter()
            .filter(|diag| diag.level == log::Level::Error)
            .collect();
        assert!(
            trace_errors.is_empty() && diag_errors.is_empty(),
            "{context}: expected no errors; trace={trace_errors:#?}, diag={diag_errors:#?}"
        );
    }

    fn assert_no_warnings(&self, context: &str) {
        let warnings = self.filtered_warnings();
        assert!(
            warnings.is_empty(),
            "{context}: expected no warnings, got {warnings:#?}"
        );
    }

    fn assert_no_canaries(&self, canaries: &[&str], context: &str) {
        let dump = self.all_lines.join("\n");
        let lower = dump.to_ascii_lowercase();
        for &canary in canaries {
            assert!(
                !dump.contains(canary) && !lower.contains(&canary.to_ascii_lowercase()),
                "{context}: planted word/suggestion {canary:?} leaked into logs:\n{dump}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Test guard, environment, and extension lookup.
// ---------------------------------------------------------------------------

struct SpellcheckTourGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl SpellcheckTourGuard {
    fn acquire() -> Self {
        let lock = lock_tests();
        install_and_reset_capture();
        clear_tour_env();
        Self { _lock: lock }
    }
}

impl Drop for SpellcheckTourGuard {
    fn drop(&mut self) {
        clear_tour_env();
    }
}

fn clear_tour_env() {
    // SAFETY: every test in this binary holds `lock_tests()` while mutating env vars.
    unsafe { env::remove_var(ENV) };
}

struct Environment {
    saved: Vec<(&'static str, Option<OsString>)>,
    working_directory: Option<PathBuf>,
}

impl Environment {
    fn new() -> Self {
        Self {
            saved: Vec::new(),
            working_directory: None,
        }
    }

    fn set(&mut self, key: &'static str, value: Option<&OsStr>) {
        self.saved.push((key, env::var_os(key)));
        // SAFETY: every test in this binary holds `lock_tests()` while mutating env vars.
        unsafe {
            match value {
                Some(value) => env::set_var(key, value),
                None => env::remove_var(key),
            }
        }
    }

    fn set_str(&mut self, key: &'static str, value: Option<&str>) {
        self.set(key, value.map(OsStr::new));
    }

    fn set_cwd(&mut self, dir: &Path) {
        if self.working_directory.is_none() {
            self.working_directory = Some(env::current_dir().unwrap());
        }
        env::set_current_dir(dir).unwrap();
    }
}

impl Drop for Environment {
    fn drop(&mut self) {
        if let Some(dir) = &self.working_directory {
            env::set_current_dir(dir).expect("restore working directory");
        }
        // SAFETY: caller still holds `lock_tests()`.
        unsafe {
            for (key, value) in self.saved.drain(..).rev() {
                match value {
                    Some(value) => env::set_var(key, value),
                    None => env::remove_var(key),
                }
            }
        }
    }
}

fn registered_extensions() -> &'static [(&'static str, yard_app::Init)] {
    static EXTENSIONS: OnceLock<Vec<(&'static str, yard_app::Init)>> = OnceLock::new();
    EXTENSIONS.get_or_init(|| {
        let registered: Vec<_> = yard::dev::extensions()
            .into_iter()
            .filter(|(name, _)| *name == EXT_NAME)
            .collect();
        assert_eq!(
            registered.len(),
            1,
            "register examples/spellcheck_tour as \"spellcheck_tour\" exactly once in app/yard/src/dev/review.rs"
        );
        registered
    })
}

fn spec(case: &'static str) -> TourSpec {
    let base = TourSpec::simple(EXT_NAME, PREFIX, ENV, case, registered_extensions())
        .with_expected_titles(&[TITLE])
        .without_buttons();
    match case {
        "fields" => base.with_extra_children(&[
            SWITCH_SPELLING,
            TEXT_AREA,
            FIELD_ENGLISH,
            FIELD_VIETNAMESE,
            FIELD_PASSWORD,
            STATUS_TEXT_AREA,
            STATUS_ENGLISH,
            STATUS_VIETNAMESE,
            STATUS_PASSWORD,
        ]),
        "menu" => base.with_extra_children(&[MENU_EDITOR]),
        _ => base,
    }
}

fn default_test_settings() -> serde_json::Value {
    json!({
        "theme": {
            "ui_font_size": 16.,
            "ui_density": "default",
            "mode": "dark"
        },
        "accessibility": {
            "scale_text": false
        },
        "language": {
            "locale": "en"
        }
    })
}

// ---------------------------------------------------------------------------
// Visual & spellcheck inspection helpers.
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
struct PaintedUnderline {
    bounds: Bounds<Pixels>,
    color: Hsla,
    thickness: Pixels,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MenuItemRow {
    index: usize,
    label: String,
    enabled: bool,
}

fn wavy_underlines(visual: &mut VisualTestContext) -> Vec<PaintedUnderline> {
    visual.update(|window, _| {
        let scale = window.scale_factor();
        let to_px = |value: ScaledPixels| px(value.as_f32() / scale);
        let to_bounds = |bounds: Bounds<ScaledPixels>| {
            Bounds::new(bounds.origin.map(to_px), bounds.size.map(to_px))
        };
        let wavy_true = PaddedBool32::from(true);
        let mut underlines: Vec<_> = window
            .painted_underlines()
            .into_iter()
            .filter(|underline| underline.wavy == wavy_true)
            .map(|underline| PaintedUnderline {
                bounds: to_bounds(underline.bounds),
                color: underline.color,
                thickness: to_px(underline.thickness),
            })
            .collect();
        // Sort in reading order: row band first, then left-to-right.
        underlines.sort_by(|a, b| {
            let row_a = (a.bounds.top().as_f32() / 10.).round() as i32;
            let row_b = (b.bounds.top().as_f32() / 10.).round() as i32;
            row_a.cmp(&row_b).then_with(|| {
                a.bounds
                    .left()
                    .partial_cmp(&b.bounds.left())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
        });
        underlines
    })
}

fn wavy_underlines_in(
    visual: &mut VisualTestContext,
    within: Bounds<Pixels>,
) -> Vec<PaintedUnderline> {
    wavy_underlines(visual)
        .into_iter()
        .filter(|underline| contains_rect(within.dilate(px(2.)), underline.bounds))
        .collect()
}

fn warning_color(visual: &mut VisualTestContext) -> Hsla {
    visual.update(|_, cx| TextColor::Warning.hsla(cx))
}

fn word_hit_point(underline: &PaintedUnderline, container: Bounds<Pixels>) -> Point<Pixels> {
    let x = underline.bounds.center().x;
    let y = (underline.bounds.top() - px(4.))
        .max(container.top() + px(2.))
        .min(container.bottom() - px(2.));
    point(x, y)
}

fn menu_items(visual: &mut VisualTestContext) -> Vec<MenuItemRow> {
    let (_, root, rows) = visual
        .update(|window, cx| Menu::a11y_nodes(window, cx))
        .expect("expected a context menu to be open");
    assert_eq!(root.role(), Role::Menu);
    let mut items = Vec::new();
    for (index, (_, node)) in rows.into_iter().enumerate() {
        match node.role() {
            Role::Splitter => continue,
            Role::MenuItem => items.push(MenuItemRow {
                index,
                label: node.label().expect("menu item has a label").to_owned(),
                enabled: !node.is_disabled(),
            }),
            other => panic!("unexpected menu row role {other:?} at index {index}"),
        }
    }
    items
}

fn selected_menu_label(visual: &mut VisualTestContext) -> Option<String> {
    let (_, root, rows) = visual.update(|window, cx| Menu::a11y_nodes(window, cx))?;
    let active = root.active_descendant()?;
    rows.into_iter()
        .find(|(id, _)| *id == active)
        .and_then(|(_, node)| node.label().map(str::to_owned))
}

fn checks(backend: &SpellcheckBackend) -> Vec<(String, String)> {
    backend
        .calls()
        .into_iter()
        .filter_map(|call| match call.op {
            SpellcheckOp::Check { language, text, .. } => Some((language, text)),
            _ => None,
        })
        .collect()
}

fn assert_no_system_dictionary_call(backend: &SpellcheckBackend, context: &str) {
    let touched: Vec<_> = backend
        .calls()
        .into_iter()
        .filter(|call| matches!(call.op, SpellcheckOp::SystemDictionary))
        .collect();
    assert!(
        touched.is_empty(),
        "{context}: must never touch the system's dictionary: {touched:?}"
    );
}

fn dir_entries(dir: &Path) -> BTreeSet<PathBuf> {
    fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("read_dir({dir:?}): {err}"))
        .map(|entry| entry.unwrap().path())
        .collect()
}

fn wait_until(what: &str, mut step: impl FnMut() -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if step() {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

fn assert_spellcheck_discover_and_check_logs(
    capture: &CaptureSnapshot,
    expect_check: bool,
    context: &str,
) {
    let discovers = capture.spans_named("spellcheck-discover");
    assert!(
        !discovers.is_empty(),
        "{context}: expected at least one spellcheck-discover group"
    );
    for span in &discovers {
        assert_eq!(span.level, Level::INFO);
        assert_eq!(
            span.field("backend"),
            Some("memory"),
            "{context}: spellcheck-discover must run on memory backend: {span:#?}"
        );
        let events = capture.events_in(span.id);
        assert!(
            events
                .iter()
                .any(|event| event.level == Level::DEBUG && event.fields.contains_key("count")),
            "{context}: spellcheck-discover must emit a DEBUG count event: {events:#?}"
        );
    }

    let check_spans = capture.spans_named("spellcheck-check");
    if expect_check {
        assert!(
            !check_spans.is_empty(),
            "{context}: expected at least one spellcheck-check group"
        );
    }
    for span in &check_spans {
        assert_eq!(span.level, Level::INFO);
        assert_eq!(
            span.field("backend"),
            Some("memory"),
            "{context}: spellcheck-check must run on memory backend: {span:#?}"
        );
        let events = capture.events_in(span.id);
        assert!(
            events
                .iter()
                .any(|event| event.level == Level::DEBUG && event.fields.contains_key("count")),
            "{context}: spellcheck-check must emit a DEBUG count event: {events:#?}"
        );
    }
}

// ---------------------------------------------------------------------------
// TestApp-based single-session tour harness (`TestApp::spellcheck_backend()`).
// ---------------------------------------------------------------------------

struct LiveTour {
    _env: Environment,
    cx: TestAppContext,
    app: TestApp,
    text: Arc<TextRecorder>,
}

impl LiveTour {
    fn open(case: Option<&str>, backend: SpellcheckBackend) -> Self {
        let mut env = Environment::new();
        for &var in tour_cards_support::ALL_TOUR_ENV_VARS {
            env.set_str(var, None);
        }
        env.set_str(ENV, case);

        let text = Arc::new(TextRecorder::default());
        let mut cx = TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            text.clone(),
        );
        cx.executor().allow_parking();
        cx.update(|cx| {
            set_system_a11y_preferences_for_test(
                cx,
                A11yPreferences {
                    high_contrast: None,
                    reduce_motion: None,
                    text_scale: Some(1.0),
                },
            );
            yard_i18n::set_system_locale_for_tests(cx, Some("en"));
            set_spellcheck_backend(cx, backend);
        });

        let mut builder = TestApp::builder()
            .application(yard::startup::application())
            .menus(no_menus)
            .settings(default_test_settings());
        for (name, init) in tour_cards_support::instrument_extensions(registered_extensions()) {
            builder = builder.extension(name, init);
        }
        let app = builder.boot(&mut cx);
        tour_cards_support::open_requested_tour_pages(app.window().into(), &mut cx);
        assert!(
            format!("{:?}", app.spellcheck_backend()).contains("memory"),
            "TestApp::spellcheck_backend() must expose the memory fake"
        );
        let window: AnyWindowHandle = app.window().into();
        resize(window, &mut cx, 1400., 1200.);
        let mut tour = Self {
            _env: env,
            cx,
            app,
            text,
        };
        tour.visual().update(|window, _| window.activate_window());
        tour.redraw();
        tour
    }

    fn backend(&self) -> &SpellcheckBackend {
        self.app.spellcheck_backend()
    }

    fn visual(&self) -> VisualTestContext {
        self.app.visual(&self.cx)
    }

    fn redraw(&mut self) {
        let window: AnyWindowHandle = self.app.window().into();
        if self.cx.windows().contains(&window) {
            draw(window, &mut self.cx);
        } else {
            self.cx.run_until_parked();
        }
    }

    fn advance_for_check(&mut self) {
        self.redraw();
        self.cx.executor().advance_clock(SPELLCHECK_DELAY);
        self.redraw();
    }

    fn focus_and_replace_text(&mut self, selector: &'static str, text: &str) {
        let mut visual = self.visual();
        visual.update(|window, _| window.activate_window());
        let rect = bounds(&mut visual, selector);
        // Bottom-left inside the field frame hits both `TextField`'s `text-field-box`
        // (below its label) and a framed `TextArea` viewport.
        let click_at = point(rect.left() + px(16.), rect.bottom() - px(10.));
        visual.simulate_click(click_at, Modifiers::default());
        drop(visual);
        self.redraw();
        let mut visual = self.visual();
        press_key(&mut visual, &format!("{PRIMARY}-a"));
        visual.simulate_input(text);
        drop(visual);
        self.redraw();
    }

    fn click_selector(&mut self, selector: &'static str) {
        self.visual().update(|window, _| window.activate_window());
        self.redraw();
        click(&mut self.visual(), selector);
        self.cx.run_until_parked();
        self.redraw();
    }

    fn shaped_lines(&mut self) -> Vec<String> {
        self.text.lines.lock().unwrap().clear();
        self.text.sized.lock().unwrap().clear();
        self.cx
            .read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
        self.redraw();
        self.text.lines.lock().unwrap().clone()
    }

    fn shaped_12px_lines(&mut self) -> Vec<String> {
        self.text.lines.lock().unwrap().clear();
        self.text.sized.lock().unwrap().clear();
        self.cx
            .read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
        self.redraw();
        self.text
            .sized
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, size)| approx(*size, px(12.)))
            .map(|(text, _)| text.clone())
            .collect()
    }

    fn quit(self) {
        self.cx.quit();
        self.cx.run_until_parked();
    }
}

// ---------------------------------------------------------------------------
// Restartable sandboxed `YARD_HOME` harness for `menu` persistence checks.
// ---------------------------------------------------------------------------

struct Sandbox {
    // Drop `_env` before `home_owner` so cwd is restored before TempDir deletes it.
    _env: Environment,
    home_owner: TestApp,
    home: PathBuf,
    outside: PathBuf,
    working_directory: PathBuf,
}

impl Sandbox {
    fn new(case: Option<&str>) -> Self {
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

        let settings_file = home_owner.paths().settings_file();
        if let Some(parent) = settings_file.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let mut settings_bytes = serde_json::to_vec_pretty(&default_test_settings()).unwrap();
        settings_bytes.push(b'\n');
        fs::write(&settings_file, settings_bytes).unwrap();

        let outside = home.with_file_name("outside-yard-home");
        let mut env = Environment::new();
        for &var in tour_cards_support::ALL_TOUR_ENV_VARS {
            env.set_str(var, None);
        }
        env.set_str(ENV, case);
        env.set("YARD_HOME", Some(home.as_os_str()));
        for key in REDIRECTED_ENV_VARS {
            let dir = outside.join(key);
            fs::create_dir_all(&dir).unwrap();
            env.set(key, Some(dir.as_os_str()));
        }
        let working_directory = outside.join("working-directory");
        fs::create_dir_all(&working_directory).unwrap();
        env.set_cwd(&working_directory);

        Self {
            _env: env,
            home_owner,
            home,
            outside,
            working_directory,
        }
    }

    fn word_list_path(&self, language: &str) -> PathBuf {
        self.home_owner
            .paths()
            .data_dir()
            .join("spellcheck")
            .join(format!("{language}.json"))
    }

    fn boot(&self, backend: SpellcheckBackend) -> SandboxSession {
        let extensions = tour_cards_support::instrument_extensions(registered_extensions());
        let text = Arc::new(TextRecorder::default());
        let mut cx = TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            text.clone(),
        );
        cx.executor().allow_parking();
        cx.update(|cx| {
            set_system_a11y_preferences_for_test(
                cx,
                A11yPreferences {
                    high_contrast: None,
                    reduce_motion: None,
                    text_scale: Some(1.0),
                },
            );
            yard_i18n::set_system_locale_for_tests(cx, Some("en"));
            set_spellcheck_backend(cx, backend.clone());
        });
        let paths = self.home_owner.paths();
        let pending = cx.update(|cx| {
            let app = yard::startup::application();
            cx.set_app_identity(app.product.identifier, app.product.name);
            yard::menus::register_catalogs(cx);
            yard_app::init_with_backends(
                cx,
                app,
                paths,
                &extensions,
                no_menus,
                &RefCell::new(yard_app::OpenUrls::default()),
                yard_app::Backends {
                    tray_backend: Some(TrayBackend::memory()),
                    secret_store: Some(SecretStore::memory()),
                    autostart_backend: Some(AutostartBackend::memory()),
                },
            );
            yard_app::open_window(cx, app, None, None)
        });
        cx.run_until_parked();
        let window: WindowHandle<Shell> = futures::FutureExt::now_or_never(pending)
            .expect("window open completed")
            .downcast::<Shell>()
            .expect("application opened a Shell window");
        cx.update(yard_shell::files_ready);
        let window = AnyWindowHandle::from(window);
        tour_cards_support::open_requested_tour_pages(window, &mut cx);
        resize(window, &mut cx, 1400., 1000.);
        let mut session = SandboxSession {
            cx,
            window,
            text,
            backend,
        };
        session
            .visual()
            .update(|window, _| window.activate_window());
        session.redraw();
        session
    }

    fn assert_nothing_written_outside_home(&self, context: &str) {
        let expected: BTreeSet<_> = REDIRECTED_ENV_VARS
            .into_iter()
            .map(|key| self.outside.join(key))
            .chain([self.working_directory.clone()])
            .collect();
        let actual = dir_entries(&self.outside);
        assert_eq!(actual, expected, "{context}: wrote outside YARD_HOME");
        for dir in actual {
            assert!(
                dir_entries(&dir).is_empty(),
                "{context}: wrote to {dir:?} outside YARD_HOME"
            );
        }
        assert_eq!(
            dir_entries(self.home.parent().unwrap()),
            BTreeSet::from([self.home.clone(), self.outside.clone()]),
            "{context}: wrote next to YARD_HOME"
        );
    }
}

struct SandboxSession {
    cx: TestAppContext,
    window: AnyWindowHandle,
    text: Arc<TextRecorder>,
    backend: SpellcheckBackend,
}

impl SandboxSession {
    fn visual(&self) -> VisualTestContext {
        VisualTestContext::from_window(self.window, &self.cx)
    }

    fn redraw(&mut self) {
        if self.cx.windows().contains(&self.window) {
            draw(self.window, &mut self.cx);
        } else {
            self.cx.run_until_parked();
        }
    }

    fn advance_for_check(&mut self) {
        self.redraw();
        self.cx.executor().advance_clock(SPELLCHECK_DELAY);
        self.redraw();
    }

    fn focus_and_replace_text(&mut self, selector: &'static str, text: &str) {
        let mut visual = self.visual();
        visual.update(|window, _| window.activate_window());
        let rect = bounds(&mut visual, selector);
        let click_at = point(rect.left() + px(16.), rect.bottom() - px(10.));
        visual.simulate_click(click_at, Modifiers::default());
        drop(visual);
        self.redraw();
        let mut visual = self.visual();
        press_key(&mut visual, &format!("{PRIMARY}-a"));
        visual.simulate_input(text);
        drop(visual);
        self.redraw();
    }

    fn right_click(&mut self, at: Point<Pixels>) {
        let mut visual = self.visual();
        visual.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        visual.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        drop(visual);
        self.redraw();
    }

    fn left_click(&mut self, at: Point<Pixels>) {
        let mut visual = self.visual();
        visual.simulate_click(at, Modifiers::default());
        drop(visual);
        self.redraw();
    }

    fn key(&mut self, key: &str) {
        let mut visual = self.visual();
        press_key(&mut visual, key);
        drop(visual);
        self.redraw();
    }

    fn wait_for_menu_items(
        &mut self,
        what: &str,
        mut ready: impl FnMut(&[MenuItemRow]) -> bool,
    ) -> Vec<MenuItemRow> {
        let mut latest = Vec::new();
        wait_until(what, || {
            self.redraw();
            let mut visual = self.visual();
            if visual.debug_bounds("menu-surface").is_none() {
                return false;
            }
            latest = menu_items(&mut visual);
            ready(&latest)
        });
        latest
    }

    fn click_menu_item(&mut self, label: &str) {
        let items = menu_items(&mut self.visual());
        let row = items
            .iter()
            .find(|item| item.label == label)
            .unwrap_or_else(|| panic!("menu item {label:?} not found in {items:?}"));
        let mut visual = self.visual();
        click(&mut visual, MENU_ROW_SELECTORS[row.index]);
        drop(visual);
        self.redraw();
    }

    fn run_menu_item_by_keyboard(&mut self, label: &str) {
        let items = menu_items(&mut self.visual());
        let target = items
            .iter()
            .find(|item| item.label == label)
            .unwrap_or_else(|| panic!("menu item {label:?} not found in {items:?}"));
        assert!(
            target.enabled,
            "cannot activate disabled item {label:?} by keyboard"
        );
        self.key("home");
        for _ in 0..items.len() {
            if selected_menu_label(&mut self.visual()).as_deref() == Some(label) {
                self.key("enter");
                return;
            }
            self.key("down");
        }
        panic!("could not reach menu item {label:?} with keyboard navigation");
    }

    fn assert_menu_closed(&mut self, context: &str) {
        let mut visual = self.visual();
        assert!(
            visual.debug_bounds("menu-surface").is_none(),
            "{context}: expected context menu to be closed"
        );
        assert!(
            visual
                .update(|window, cx| Menu::a11y_nodes(window, cx))
                .is_none(),
            "{context}: expected Menu::a11y_nodes to be None"
        );
    }

    fn shaped_lines(&mut self) -> Vec<String> {
        self.text.lines.lock().unwrap().clear();
        self.text.sized.lock().unwrap().clear();
        self.cx
            .read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
        self.redraw();
        self.text.lines.lock().unwrap().clone()
    }

    fn quit(self) {
        self.cx.quit();
        self.cx.run_until_parked();
    }
}

// ---------------------------------------------------------------------------
// 1. Unset & unknown `SPELLCHECK_TOUR`.
// ---------------------------------------------------------------------------

#[test]
fn unset_spellcheck_tour_does_nothing_makes_no_backend_calls_and_logs_no_warning() {
    let _guard = SpellcheckTourGuard::acquire();
    let mut empty_shell = BootedTour::open_custom(&[], None, &[], 16., 1400., 1200.);
    let baseline_text = empty_shell.shaped_lines();
    empty_shell.cx.quit();
    empty_shell.cx.run_until_parked();
    drop(empty_shell);

    install_and_reset_capture();
    let backend = SpellcheckBackend::memory();
    backend.set_languages(&["en-US", "vi-VN"]);
    let mut tour = LiveTour::open(None, backend.clone());

    let fields_spec = spec("fields");
    {
        let mut visual = tour.visual();
        for selector in [
            fields_spec.card_selector(),
            fields_spec.title_selector(),
            fields_spec.group_selector(0),
            SWITCH_SPELLING,
            TEXT_AREA,
            FIELD_ENGLISH,
            FIELD_VIETNAMESE,
            FIELD_PASSWORD,
            STATUS_TEXT_AREA,
            STATUS_ENGLISH,
            STATUS_VIETNAMESE,
            STATUS_PASSWORD,
            MENU_EDITOR,
        ] {
            assert!(
                visual.debug_bounds(selector).is_none(),
                "unset {ENV} must not draw {selector:?}"
            );
        }
    }
    assert_eq!(
        tour.shaped_lines(),
        baseline_text,
        "unset {ENV} must draw nothing beyond the empty shell"
    );
    assert!(
        tour.backend().calls().is_empty(),
        "unset {ENV} must make zero spellcheck backend calls: {:?}",
        tour.backend().calls()
    );
    assert!(
        wavy_underlines(&mut tour.visual()).is_empty(),
        "unset {ENV} must paint no wavy underlines"
    );

    tour.quit();
    drop(backend);

    let capture = take_capture();
    let spell_spans: Vec<_> = capture
        .spans
        .values()
        .filter(|span| span.name.starts_with("spellcheck"))
        .collect();
    assert!(
        spell_spans.is_empty(),
        "unset {ENV} must open no spellcheck* groups: {spell_spans:#?}"
    );
    let tour_events: Vec<_> = capture
        .events
        .iter()
        .filter(|event| event.target.starts_with(EXT_NAME))
        .collect();
    assert!(
        tour_events.is_empty(),
        "unset {ENV} must emit no {EXT_NAME} log lines: {tour_events:#?}"
    );
    capture.assert_no_warnings("unset-spellcheck-tour");
    capture.assert_no_errors("unset-spellcheck-tour");
}

#[test]
fn unknown_spellcheck_tour_case_warns_draws_nothing_and_makes_no_backend_calls() {
    let _guard = SpellcheckTourGuard::acquire();
    let mut empty_shell = BootedTour::open_custom(&[], None, &[], 16., 1400., 1200.);
    let baseline_text = empty_shell.shaped_lines();
    empty_shell.cx.quit();
    empty_shell.cx.run_until_parked();
    drop(empty_shell);

    install_and_reset_capture();
    let backend = SpellcheckBackend::memory();
    backend.set_languages(&["en-US", "vi-VN"]);
    let mut tour = LiveTour::open(Some("unknown-spellcheck-case"), backend.clone());

    let fields_spec = spec("fields");
    {
        let mut visual = tour.visual();
        for selector in [
            fields_spec.card_selector(),
            fields_spec.title_selector(),
            fields_spec.group_selector(0),
            SWITCH_SPELLING,
            TEXT_AREA,
            FIELD_ENGLISH,
            FIELD_VIETNAMESE,
            FIELD_PASSWORD,
            MENU_EDITOR,
        ] {
            assert!(
                visual.debug_bounds(selector).is_none(),
                "unknown {ENV} case must not draw {selector:?}"
            );
        }
    }
    tour_cards_support::assert_refused_text(
        tour.shaped_lines(),
        &baseline_text,
        "spellcheck_tour",
        true,
    );
    assert!(
        tour.cx
            .read(yard_shell::open_pages)
            .contains(&"tour:spellcheck_tour".into())
    );
    tour.visual().update(yard_ui::debug_enable_production_a11y);
    tour.redraw();
    let frames = tour
        .visual()
        .update(yard_ui::debug_take_production_a11y_updates);
    assert!(
        frames
            .last()
            .unwrap()
            .nodes
            .iter()
            .any(|(_, n)| n.role() == gpui::Role::Tab
                && n.label() == Some("Spellcheck")
                && n.is_selected() == Some(true))
    );
    assert!(
        tour.backend().calls().is_empty(),
        "unknown {ENV} case must make zero spellcheck backend calls: {:?}",
        tour.backend().calls()
    );

    tour.quit();
    drop(backend);

    let capture = take_capture();
    let warnings = capture.filtered_warnings();
    assert!(
        warnings.iter().any(|message| {
            let lower = message.to_ascii_lowercase();
            message.contains(ENV)
                || lower.contains("unknown")
                || lower.contains("unknown-spellcheck-case")
        }),
        "unknown {ENV} case must log a WARN naming {ENV} or unknown case: {warnings:#?}"
    );
    for group in [
        "spellcheck-discover",
        "spellcheck-check",
        "spellcheck-suggest",
        "spellcheck-word",
    ] {
        assert!(
            capture.spans_named(group).is_empty(),
            "unknown {ENV} case must open no {group} groups"
        );
    }
    capture.assert_no_errors("unknown-spellcheck-tour-case");
}

// ---------------------------------------------------------------------------
// 2. Shared tour card template across both cases (`fields` and `menu`).
// ---------------------------------------------------------------------------

#[test]
fn spellcheck_tour_follows_the_shared_card_template_in_both_cases() {
    let _guard = SpellcheckTourGuard::acquire();
    for case in ["fields", "menu"] {
        verify_tour_card_template_with_env(spec(case), case);
        clear_tour_env();
    }
}

// ---------------------------------------------------------------------------
// 3. `fields`: text area, English, Vietnamese, password, Spelling switch,
//    per-field status lines, warning-coloured underlines, switch off/on,
//    and logging without planted words.
// ---------------------------------------------------------------------------

#[test]
fn fields_case_underlines_misspellings_never_password_and_switch_toggles_marks() {
    let _guard = SpellcheckTourGuard::acquire();

    const CANARY_AREA: &str = "zqfieldareatypo1a";
    const CANARY_EN: &str = "zqfieldentypo2b";
    const CANARY_VI: &str = "zqfieldvitypo3c";
    const CANARY_PW: &str = "zqfieldpwtypo4d";
    const CANARY_SUG_AREA: &str = "zqfieldareasug5e";
    const CANARY_SUG_EN: &str = "zqfieldensug6f";
    const CANARY_SUG_VI: &str = "zqfieldvisug7a";
    const CANARY_SUG_PW: &str = "zqfieldpwsug8b";
    const ALL_CANARIES: [&str; 8] = [
        CANARY_AREA,
        CANARY_EN,
        CANARY_VI,
        CANARY_PW,
        CANARY_SUG_AREA,
        CANARY_SUG_EN,
        CANARY_SUG_VI,
        CANARY_SUG_PW,
    ];

    let backend = SpellcheckBackend::memory();
    backend.set_languages(&["en-US", "vi-VN"]);
    backend.misspell("en-US", CANARY_AREA, &[CANARY_SUG_AREA]);
    backend.misspell("en-US", CANARY_EN, &[CANARY_SUG_EN]);
    backend.misspell("vi-VN", CANARY_VI, &[CANARY_SUG_VI]);
    backend.misspell("en-US", CANARY_PW, &[CANARY_SUG_PW]);
    backend.misspell("vi-VN", CANARY_PW, &[CANARY_SUG_PW]);

    let mut tour = LiveTour::open(Some("fields"), backend.clone());
    let fields_spec = spec("fields");

    // Verify card structure, controls, and four distinct per-field status lines.
    let (area_rect, en_rect, vi_rect, pw_rect) = {
        let mut visual = tour.visual();
        let card = bounds(&mut visual, fields_spec.card_selector());
        let title = bounds(&mut visual, fields_spec.title_selector());
        assert!(contains_rect(card, title), "title must sit inside card");

        let switch_rect = bounds(&mut visual, SWITCH_SPELLING);
        let area_rect = bounds(&mut visual, TEXT_AREA);
        let en_rect = bounds(&mut visual, FIELD_ENGLISH);
        let vi_rect = bounds(&mut visual, FIELD_VIETNAMESE);
        let pw_rect = bounds(&mut visual, FIELD_PASSWORD);
        let status_rects = [
            bounds(&mut visual, STATUS_TEXT_AREA),
            bounds(&mut visual, STATUS_ENGLISH),
            bounds(&mut visual, STATUS_VIETNAMESE),
            bounds(&mut visual, STATUS_PASSWORD),
        ];
        for (name, rect) in [
            (SWITCH_SPELLING, switch_rect),
            (TEXT_AREA, area_rect),
            (FIELD_ENGLISH, en_rect),
            (FIELD_VIETNAMESE, vi_rect),
            (FIELD_PASSWORD, pw_rect),
            (STATUS_TEXT_AREA, status_rects[0]),
            (STATUS_ENGLISH, status_rects[1]),
            (STATUS_VIETNAMESE, status_rects[2]),
            (STATUS_PASSWORD, status_rects[3]),
        ] {
            assert!(
                contains_rect(card, rect),
                "{name} ({rect:?}) must sit inside card ({card:?})"
            );
            assert!(
                rect.size.width > px(0.) && rect.size.height > px(0.),
                "{name} must have non-zero size: {rect:?}"
            );
        }
        // The four per-field status lines must be distinct elements.
        for i in 0..status_rects.len() {
            for j in (i + 1)..status_rects.len() {
                assert!(
                    (status_rects[i].top() - status_rects[j].top()).abs() > px(1.)
                        || (status_rects[i].left() - status_rects[j].left()).abs() > px(1.),
                    "per-field status lines #{i} and #{j} must be distinct: {:?}",
                    status_rects
                );
            }
        }
        (area_rect, en_rect, vi_rect, pw_rect)
    };

    // Wait for initial language resolution and initial sample checks on both en-US and vi-VN.
    tour.advance_for_check();
    wait_until("initial en-US and vi-VN checks and status lines", || {
        tour.redraw();
        let seen = checks(tour.backend());
        let has_en = seen
            .iter()
            .any(|(lang, text)| lang == "en-US" && !text.trim().is_empty());
        let has_vi = seen
            .iter()
            .any(|(lang, text)| lang == "vi-VN" && !text.trim().is_empty());
        let status_lines = tour.shaped_12px_lines();
        let en_status = status_lines.iter().filter(|l| l.contains("en-US")).count() >= 2;
        let vi_status = status_lines.iter().any(|l| l.contains("vi-VN"));
        let off_status = status_lines
            .iter()
            .any(|l| l.to_ascii_lowercase().contains("off"));
        has_en && has_vi && en_status && vi_status && off_status
    });

    let lines = tour.shaped_lines();
    assert!(
        lines.iter().any(|line| line.contains(TITLE)),
        "fields card must show title {TITLE:?}; shaped={lines:?}"
    );
    assert!(
        lines.iter().any(|line| line.contains("Spelling")),
        "fields card must label the Spelling switch; shaped={lines:?}"
    );
    let initial_12px = tour.shaped_12px_lines();
    assert!(
        !initial_12px
            .iter()
            .any(|line| line.to_ascii_lowercase().contains("unavailable")),
        "with both en-US and vi-VN installed, no status line should say unavailable: {initial_12px:?}"
    );

    // Type planted misspellings into all four fields (including password).
    tour.focus_and_replace_text(TEXT_AREA, &format!("ok {CANARY_AREA} end"));
    tour.focus_and_replace_text(FIELD_ENGLISH, &format!("ok {CANARY_EN} end"));
    tour.focus_and_replace_text(FIELD_VIETNAMESE, &format!("xin {CANARY_VI} chao"));
    tour.focus_and_replace_text(FIELD_PASSWORD, CANARY_PW);

    // Before `SPELLCHECK_DELAY`, none of the freshly typed misspellings should be underlined yet.
    assert!(
        wavy_underlines(&mut tour.visual()).is_empty(),
        "marks must wait for SPELLCHECK_DELAY after typing stops"
    );

    // After `SPELLCHECK_DELAY`, text area, English, and Vietnamese each show one warning-coloured
    // wavy underline; password NEVER does.
    tour.advance_for_check();
    let expected_warning = warning_color(&mut tour.visual());
    wait_until(
        "wavy underlines in text area, English, and Vietnamese fields",
        || {
            tour.redraw();
            let mut visual = tour.visual();
            wavy_underlines_in(&mut visual, area_rect).len() == 1
                && wavy_underlines_in(&mut visual, en_rect).len() == 1
                && wavy_underlines_in(&mut visual, vi_rect).len() == 1
        },
    );

    {
        let mut visual = tour.visual();
        for (name, rect) in [
            ("text area", area_rect),
            ("English field", en_rect),
            ("Vietnamese field", vi_rect),
        ] {
            let marks = wavy_underlines_in(&mut visual, rect);
            assert_eq!(
                marks.len(),
                1,
                "{name}: expected exactly 1 wavy underline, got {marks:?}"
            );
            assert_eq!(
                marks[0].color, expected_warning,
                "{name}: wavy underline must use the theme's warning colour"
            );
            assert!(
                marks[0].thickness > px(0.),
                "{name}: wavy underline must have positive thickness"
            );
        }
        assert!(
            wavy_underlines_in(&mut visual, pw_rect).is_empty(),
            "password field must NEVER paint wavy underlines"
        );
    }
    assert!(
        checks(tour.backend())
            .iter()
            .all(|(_, text)| !text.contains(CANARY_PW)),
        "password field text must NEVER be sent to the spellcheck backend"
    );

    // Turning **Spelling** off removes every underline and switches statuses to Off.
    tour.click_selector(SWITCH_SPELLING);
    wait_until("Spelling switch off removes every underline", || {
        tour.redraw();
        let status_lines = tour.shaped_12px_lines();
        wavy_underlines(&mut tour.visual()).is_empty()
            && !status_lines
                .iter()
                .any(|l| l.contains("en-US") || l.contains("vi-VN"))
    });
    assert!(
        wavy_underlines(&mut tour.visual()).is_empty(),
        "turning Spelling off must remove every wavy underline"
    );

    // Turning **Spelling** back on restores the underlines (and still never underlines password).
    tour.click_selector(SWITCH_SPELLING);
    tour.advance_for_check();
    wait_until("Spelling switch on restores underlines", || {
        tour.redraw();
        let mut visual = tour.visual();
        wavy_underlines_in(&mut visual, area_rect).len() == 1
            && wavy_underlines_in(&mut visual, en_rect).len() == 1
            && wavy_underlines_in(&mut visual, vi_rect).len() == 1
    });
    assert!(
        wavy_underlines_in(&mut tour.visual(), pw_rect).is_empty(),
        "password field must stay un-underlined after Spelling is turned back on"
    );

    assert_no_system_dictionary_call(tour.backend(), "fields-case");
    tour.quit();
    drop(backend);

    let capture = take_capture();
    assert_spellcheck_discover_and_check_logs(&capture, true, "fields-case");
    capture.assert_no_warnings("fields-case");
    capture.assert_no_errors("fields-case");
    capture.assert_no_canaries(&ALL_CANARIES, "fields-case");
}

#[test]
fn fields_case_vietnamese_unavailable_without_dictionary_never_checked_as_english() {
    let _guard = SpellcheckTourGuard::acquire();

    const CANARY_EN: &str = "zqnoenonly1a";
    const CANARY_VI_NO_FALLBACK: &str = "zqnovifallback2b";
    const ALL_CANARIES: [&str; 2] = [CANARY_EN, CANARY_VI_NO_FALLBACK];

    // Only English installed; plant the Vietnamese word on `en-US` too so any accidental
    // English fallback would immediately check and underline it.
    let backend = SpellcheckBackend::memory();
    backend.set_languages(&["en-US"]);
    backend.misspell("en-US", CANARY_EN, &["fixed"]);
    backend.misspell("en-US", CANARY_VI_NO_FALLBACK, &["wrongfallback"]);

    let mut tour = LiveTour::open(Some("fields"), backend.clone());
    let (en_rect, vi_rect) = {
        let mut visual = tour.visual();
        (
            bounds(&mut visual, FIELD_ENGLISH),
            bounds(&mut visual, FIELD_VIETNAMESE),
        )
    };

    tour.focus_and_replace_text(FIELD_ENGLISH, &format!("ok {CANARY_EN}"));
    tour.focus_and_replace_text(FIELD_VIETNAMESE, &format!("xin {CANARY_VI_NO_FALLBACK}"));
    tour.advance_for_check();

    wait_until(
        "English underlined and Vietnamese status unavailable",
        || {
            tour.redraw();
            let status_lines = tour.shaped_12px_lines();
            let has_en = status_lines.iter().any(|l| l.contains("en-US"));
            let has_unavail = status_lines
                .iter()
                .any(|l| l.to_ascii_lowercase().contains("unavailable"));
            has_en && has_unavail && wavy_underlines_in(&mut tour.visual(), en_rect).len() == 1
        },
    );

    assert!(
        wavy_underlines_in(&mut tour.visual(), vi_rect).is_empty(),
        "Vietnamese field must paint no underlines when no Vietnamese dictionary is installed"
    );
    let all_checks = checks(tour.backend());
    assert!(
        all_checks
            .iter()
            .all(|(_, text)| !text.contains(CANARY_VI_NO_FALLBACK)),
        "Vietnamese field must NEVER be checked as English: {all_checks:?}"
    );
    assert_no_system_dictionary_call(tour.backend(), "fields-no-vietnamese");

    tour.quit();
    drop(backend);

    let capture = take_capture();
    assert_spellcheck_discover_and_check_logs(&capture, true, "fields-no-vietnamese");
    let has_info_unavailable = capture
        .spans_named("spellcheck-discover")
        .into_iter()
        .any(|span| {
            capture
                .events_in(span.id)
                .into_iter()
                .any(|event| event.level == Level::INFO && event.message.contains("unavailable"))
        });
    assert!(
        has_info_unavailable,
        "missing Vietnamese dictionary must log unavailability at INFO inside spellcheck-discover"
    );
    capture.assert_no_warnings("fields-no-vietnamese");
    capture.assert_no_errors("fields-no-vietnamese");
    capture.assert_no_canaries(&ALL_CANARIES, "fields-no-vietnamese");
}

#[test]
fn fields_case_unsupported_system_reports_every_checked_field_unavailable() {
    let _guard = SpellcheckTourGuard::acquire();

    let backend = SpellcheckBackend::memory();
    backend.set_unavailable(Some(SpellcheckUnavailable::UnsupportedSystem));

    let mut tour = LiveTour::open(Some("fields"), backend.clone());
    tour.advance_for_check();

    wait_until("all three checked fields report unavailable", || {
        tour.redraw();
        let status_lines = tour.shaped_12px_lines();
        let unavailable_count = status_lines
            .iter()
            .filter(|line| line.to_ascii_lowercase().contains("unavailable"))
            .count();
        let has_off = status_lines
            .iter()
            .any(|line| line.to_ascii_lowercase().contains("off"));
        unavailable_count >= 3 && has_off
    });

    assert!(
        wavy_underlines(&mut tour.visual()).is_empty(),
        "UnsupportedSystem must paint no wavy underlines"
    );
    assert!(
        checks(tour.backend()).is_empty(),
        "UnsupportedSystem must run no text checks"
    );
    assert_no_system_dictionary_call(tour.backend(), "fields-unsupported");

    tour.quit();
    drop(backend);

    let capture = take_capture();
    assert_spellcheck_discover_and_check_logs(&capture, false, "fields-unsupported");
    capture.assert_no_warnings("fields-unsupported");
    capture.assert_no_errors("fields-unsupported");
}

// ---------------------------------------------------------------------------
// 4. `menu`: right-click suggestions (slow loading + 5 cap), replace & undo,
//    Ignore, Learn writing fresh `YARD_HOME`'s word list & surviving restart,
//    keyboard menu, and logging with planted words absent.
// ---------------------------------------------------------------------------

#[test]
fn menu_case_right_click_replace_undo_ignore_learn_restart_and_keyboard_menu() {
    let _guard = SpellcheckTourGuard::acquire();

    const WORD_REPLACE: &str = "zqrep1a";
    const SUG_1: &str = "zqfix1a";
    const SUG_2: &str = "zqalt1b";
    const SUG_3: &str = "zqalt1c";
    const SUG_4: &str = "zqalt1d";
    const SUG_5: &str = "zqalt1e";
    const SUG_6_DROPPED: &str = "zqalt1f";

    const WORD_IGNORE: &str = "zqign2b";
    const SUG_IGNORE: &str = "zqfix2b";

    const WORD_LEARN: &str = "zqlrn3c";
    const SUG_LEARN: &str = "zqfix3c";

    const WORD_KEYBOARD: &str = "zqkbd4d";
    const SUG_KBD_1: &str = "zqfix4d";
    const SUG_KBD_2: &str = "zqalt4e";

    const ALL_CANARIES: [&str; 14] = [
        WORD_REPLACE,
        SUG_1,
        SUG_2,
        SUG_3,
        SUG_4,
        SUG_5,
        SUG_6_DROPPED,
        WORD_IGNORE,
        SUG_IGNORE,
        WORD_LEARN,
        SUG_LEARN,
        WORD_KEYBOARD,
        SUG_KBD_1,
        SUG_KBD_2,
    ];

    let make_backend = || {
        let backend = SpellcheckBackend::memory();
        backend.set_languages(&["en-US"]);
        backend.misspell(
            "en-US",
            WORD_REPLACE,
            &[SUG_1, SUG_2, SUG_3, SUG_4, SUG_5, SUG_6_DROPPED],
        );
        backend.misspell("en-US", WORD_IGNORE, &[SUG_IGNORE]);
        backend.misspell("en-US", WORD_LEARN, &[SUG_LEARN]);
        backend.misspell("en-US", WORD_KEYBOARD, &[SUG_KBD_1, SUG_KBD_2]);
        backend
    };

    let sandbox = Sandbox::new(Some("menu"));
    let word_list = sandbox.word_list_path("en-US");
    assert!(
        !word_list.exists(),
        "fresh YARD_HOME must start with no learned word list"
    );

    // ---- Session 1 ----
    {
        let backend = make_backend();
        let mut session = sandbox.boot(backend.clone());
        let menu_spec = spec("menu");
        let editor_rect = {
            let mut visual = session.visual();
            let card = bounds(&mut visual, menu_spec.card_selector());
            let title = bounds(&mut visual, menu_spec.title_selector());
            let editor = bounds(&mut visual, MENU_EDITOR);
            assert!(contains_rect(card, title));
            assert!(contains_rect(card, editor));
            editor
        };

        let sentence = format!("a {WORD_REPLACE} b {WORD_IGNORE} c {WORD_LEARN} d {WORD_KEYBOARD}");
        session.focus_and_replace_text(MENU_EDITOR, &sentence);
        session.advance_for_check();

        let expected_warning = warning_color(&mut session.visual());
        wait_until("4 wavy underlines in menu editor", || {
            session.redraw();
            wavy_underlines_in(&mut session.visual(), editor_rect).len() == 4
        });
        let underlines = wavy_underlines_in(&mut session.visual(), editor_rect);
        assert!(
            underlines.iter().all(|u| u.color == expected_warning),
            "every underline in menu editor must use the theme's warning colour"
        );

        // 1. Right-click first misspelled word while worker is paused -> loading row, then
        //    in-place update capped at 5 suggestions -> replace -> single-step undo.
        let resume = session.backend.pause_worker();
        session.right_click(word_hit_point(&underlines[0], editor_rect));
        let loading_items = session.wait_for_menu_items("loading spelling row", |items| {
            items.first().is_some_and(|row| row.label == LOADING_LABEL)
        });
        assert!(
            !loading_items[0].enabled,
            "loading row must be disabled while suggestions load: {loading_items:?}"
        );
        let loading_labels: Vec<&str> = loading_items.iter().map(|r| r.label.as_str()).collect();
        let mut expected_loading = vec![LOADING_LABEL, IGNORE_LABEL, LEARN_LABEL];
        expected_loading.extend_from_slice(&EXPECTED_EN_DEFAULTS);
        assert_eq!(loading_labels, expected_loading);

        drop(resume);
        let loaded_items = session.wait_for_menu_items("5 suggestions in place", |items| {
            items.first().is_some_and(|row| row.label == SUG_1)
        });
        let loaded_labels: Vec<&str> = loaded_items.iter().map(|r| r.label.as_str()).collect();
        let mut expected_loaded =
            vec![SUG_1, SUG_2, SUG_3, SUG_4, SUG_5, IGNORE_LABEL, LEARN_LABEL];
        expected_loaded.extend_from_slice(&EXPECTED_EN_DEFAULTS);
        assert_eq!(
            loaded_labels, expected_loaded,
            "menu must cap suggestions at 5 (omitting {SUG_6_DROPPED:?}), followed by Ignore, Learn in this app, and usual items"
        );
        assert!(
            loaded_items[..7].iter().all(|row| row.enabled),
            "suggestions, Ignore, and Learn in this app must be enabled"
        );

        // Choose first suggestion -> replaces only that word.
        session.click_menu_item(SUG_1);
        session.assert_menu_closed("after clicking suggestion");
        let after_replace = session.shaped_lines().join("\n");
        assert!(
            after_replace.contains(SUG_1) && !after_replace.contains(WORD_REPLACE),
            "choosing {SUG_1:?} must replace {WORD_REPLACE:?}; shaped={after_replace:?}"
        );
        assert!(
            after_replace.contains(WORD_IGNORE)
                && after_replace.contains(WORD_LEARN)
                && after_replace.contains(WORD_KEYBOARD),
            "replacing one word must leave neighbouring words intact; shaped={after_replace:?}"
        );
        session.advance_for_check();
        wait_until("3 wavy underlines after replacing first word", || {
            session.redraw();
            wavy_underlines_in(&mut session.visual(), editor_rect).len() == 3
        });

        // One undo restores the original misspelled word.
        session.key(&format!("{PRIMARY}-z"));
        let after_undo = session.shaped_lines().join("\n");
        assert!(
            after_undo.contains(WORD_REPLACE) && !after_undo.contains(SUG_1),
            "one undo must restore {WORD_REPLACE:?}; shaped={after_undo:?}"
        );
        session.advance_for_check();
        wait_until("4 wavy underlines restored after undo", || {
            session.redraw();
            wavy_underlines_in(&mut session.visual(), editor_rect).len() == 4
        });

        // 2. Right-click second misspelled word -> Ignore.
        let underlines = wavy_underlines_in(&mut session.visual(), editor_rect);
        session.right_click(word_hit_point(&underlines[1], editor_rect));
        session.wait_for_menu_items("Ignore target suggestions", |items| {
            items.first().is_some_and(|row| row.label == SUG_IGNORE)
        });
        session.click_menu_item(IGNORE_LABEL);
        session.assert_menu_closed("after Ignore");
        wait_until("3 wavy underlines after Ignore", || {
            session.redraw();
            wavy_underlines_in(&mut session.visual(), editor_rect).len() == 3
        });
        assert!(
            !word_list.exists()
                || !fs::read_to_string(&word_list)
                    .unwrap_or_default()
                    .contains(WORD_IGNORE),
            "Ignore must not write {WORD_IGNORE:?} to the app's word list"
        );

        // 3. Right-click third misspelled word (now index 1 among remaining 3) -> Learn in this app.
        let underlines = wavy_underlines_in(&mut session.visual(), editor_rect);
        assert_eq!(underlines.len(), 3);
        session.right_click(word_hit_point(&underlines[1], editor_rect));
        session.wait_for_menu_items("Learn target suggestions", |items| {
            items.first().is_some_and(|row| row.label == SUG_LEARN)
        });
        session.click_menu_item(LEARN_LABEL);
        session.assert_menu_closed("after Learn in this app");
        wait_until("Learn removes underline and writes word list", || {
            session.redraw();
            wavy_underlines_in(&mut session.visual(), editor_rect).len() == 2
                && word_list.exists()
                && fs::read_to_string(&word_list)
                    .map(|s| s.contains(WORD_LEARN))
                    .unwrap_or(false)
        });
        let saved_words = fs::read_to_string(&word_list).expect("read learned word list");
        assert!(
            saved_words.contains(WORD_LEARN),
            "YARD_HOME word list must contain {WORD_LEARN:?}: {saved_words:?}"
        );
        assert!(
            !saved_words.contains(WORD_IGNORE),
            "YARD_HOME word list must not contain ignored word {WORD_IGNORE:?}: {saved_words:?}"
        );

        // 4. Keyboard menu (`shift-f10`, and `menu` on non-macOS) on the fourth word (now index 1).
        let underlines = wavy_underlines_in(&mut session.visual(), editor_rect);
        assert_eq!(underlines.len(), 2);
        let kbd_point = word_hit_point(&underlines[1], editor_rect);

        // First confirm the pointer menu labels for comparison.
        session.right_click(kbd_point);
        let pointer_items = session.wait_for_menu_items("pointer menu for kbd word", |items| {
            items.first().is_some_and(|row| row.label == SUG_KBD_1)
        });
        let pointer_labels: Vec<String> = pointer_items.into_iter().map(|r| r.label).collect();
        session.key("escape");
        session.assert_menu_closed("after closing pointer menu");

        // Place caret inside the misspelled word and open via `shift-f10`.
        session.left_click(kbd_point);
        session.key("shift-f10");
        let keyboard_items = session.wait_for_menu_items("shift-f10 spelling menu", |items| {
            items.first().is_some_and(|row| row.label == SUG_KBD_1)
        });
        let keyboard_labels: Vec<String> = keyboard_items.into_iter().map(|r| r.label).collect();
        assert_eq!(
            keyboard_labels, pointer_labels,
            "keyboard menu (shift-f10) must match the pointer menu"
        );

        #[cfg(not(target_os = "macos"))]
        {
            session.key("escape");
            session.assert_menu_closed("after closing shift-f10 menu");
            session.key("menu");
            let menu_key_items = session.wait_for_menu_items("menu key spelling menu", |items| {
                items.first().is_some_and(|row| row.label == SUG_KBD_1)
            });
            let menu_key_labels: Vec<String> =
                menu_key_items.into_iter().map(|r| r.label).collect();
            assert_eq!(
                menu_key_labels, pointer_labels,
                "keyboard menu (menu key) must match the pointer menu"
            );
        }

        session.run_menu_item_by_keyboard(SUG_KBD_1);
        session.assert_menu_closed("after keyboard suggestion replacement");
        let after_kbd_replace = session.shaped_lines().join("\n");
        assert!(
            after_kbd_replace.contains(SUG_KBD_1) && !after_kbd_replace.contains(WORD_KEYBOARD),
            "activating {SUG_KBD_1:?} from keyboard menu must replace {WORD_KEYBOARD:?}; shaped={after_kbd_replace:?}"
        );

        assert_no_system_dictionary_call(&session.backend, "menu-session-1");
        sandbox.assert_nothing_written_outside_home("menu-session-1");
        session.quit();
        drop(backend);
    }

    // Verify session 1 logging: discover, check, suggest, word(ignore), word(learn), no canaries.
    let capture_1 = take_capture();
    assert_spellcheck_discover_and_check_logs(&capture_1, true, "menu-session-1");
    let suggest_spans = capture_1.spans_named("spellcheck-suggest");
    assert!(
        !suggest_spans.is_empty(),
        "menu session must open spellcheck-suggest groups"
    );
    for span in &suggest_spans {
        assert_eq!(span.level, Level::INFO);
        assert_eq!(span.field("backend"), Some("memory"));
        let events = capture_1.events_in(span.id);
        assert!(
            events
                .iter()
                .any(|event| event.level == Level::DEBUG && event.fields.contains_key("count")),
            "spellcheck-suggest must emit a DEBUG count event: {events:#?}"
        );
    }
    let word_spans = capture_1.spans_named("spellcheck-word");
    assert!(
        word_spans
            .iter()
            .any(|span| span.level == Level::INFO && span.field("action") == Some("ignore")),
        "Ignore must open spellcheck-word{{action=\"ignore\"}}: {word_spans:#?}"
    );
    assert!(
        word_spans
            .iter()
            .any(|span| span.level == Level::INFO && span.field("action") == Some("learn")),
        "Learn in this app must open spellcheck-word{{action=\"learn\"}}: {word_spans:#?}"
    );
    capture_1.assert_no_warnings("menu-session-1");
    capture_1.assert_no_errors("menu-session-1");
    capture_1.assert_no_canaries(&ALL_CANARIES, "menu-session-1");

    // ---- Session 2: restart on the SAME `YARD_HOME` ----
    install_and_reset_capture();
    {
        let backend = make_backend();
        let mut session = sandbox.boot(backend.clone());
        let editor_rect = bounds(&mut session.visual(), MENU_EDITOR);

        // Enter both the learned word and the previously-ignored word.
        let restart_text = format!("a {WORD_LEARN} b {WORD_IGNORE}");
        session.focus_and_replace_text(MENU_EDITOR, &restart_text);
        session.advance_for_check();

        wait_until(
            "restarted session underlines only the non-learned word",
            || {
                session.redraw();
                let saw_restart_check = checks(&session.backend)
                    .iter()
                    .any(|(lang, text)| lang == "en-US" && text.contains(WORD_LEARN));
                saw_restart_check
                    && wavy_underlines_in(&mut session.visual(), editor_rect).len() == 1
            },
        );

        // Prove the single remaining underline is `WORD_IGNORE` (not `WORD_LEARN`).
        let remaining = wavy_underlines_in(&mut session.visual(), editor_rect);
        assert_eq!(
            remaining.len(),
            1,
            "learned word {WORD_LEARN:?} must survive restart while ignored word {WORD_IGNORE:?} returns"
        );
        session.right_click(word_hit_point(&remaining[0], editor_rect));
        let items = session.wait_for_menu_items("restarted underline suggestions", |items| {
            items.first().is_some_and(|row| row.label == SUG_IGNORE)
        });
        assert_eq!(
            items[0].label, SUG_IGNORE,
            "the only remaining underline after restart must belong to {WORD_IGNORE:?}"
        );
        session.key("escape");
        session.assert_menu_closed("after verifying restarted underline");

        assert_no_system_dictionary_call(&session.backend, "menu-session-2");
        sandbox.assert_nothing_written_outside_home("menu-session-2");
        session.quit();
        drop(backend);
    }

    let capture_2 = take_capture();
    assert_spellcheck_discover_and_check_logs(&capture_2, true, "menu-session-2");
    capture_2.assert_no_warnings("menu-session-2");
    capture_2.assert_no_errors("menu-session-2");
    capture_2.assert_no_canaries(&ALL_CANARIES, "menu-session-2");
}

#[test]
fn menu_case_learning_initial_word_survives_restart_without_retyping() {
    let _guard = SpellcheckTourGuard::acquire();
    const PLANTED_SUGGESTION: &str = "zqinitialrestartfix9a";

    // Probe the `menu` case's initial visible English text so this test works with whatever
    // sample prose the tour renders.
    let initial_word = {
        let probe_sandbox = Sandbox::new(Some("menu"));
        let probe_backend = SpellcheckBackend::memory();
        probe_backend.set_languages(&["en-US"]);
        let mut session = probe_sandbox.boot(probe_backend.clone());
        session.advance_for_check();
        let mut initial_text = String::new();
        wait_until("initial menu editor check", || {
            session.redraw();
            if let Some((_, text)) = checks(&session.backend)
                .into_iter()
                .find(|(lang, text)| lang == "en-US" && !text.trim().is_empty())
            {
                initial_text = text;
                true
            } else {
                false
            }
        });
        session.quit();
        drop(probe_backend);

        initial_text
            .split(|ch: char| !ch.is_alphabetic())
            .find(|word| word.chars().count() >= 4)
            .unwrap_or_else(|| {
                panic!(
                    "menu case must pre-populate English text with at least one word; got {initial_text:?}"
                )
            })
            .to_owned()
    };

    install_and_reset_capture();
    let sandbox = Sandbox::new(Some("menu"));
    let word_list = sandbox.word_list_path("en-US");

    // Session 1: learn the tour's own initial word without typing anything.
    {
        let backend = SpellcheckBackend::memory();
        backend.set_languages(&["en-US"]);
        backend.misspell("en-US", &initial_word, &[PLANTED_SUGGESTION]);
        let mut session = sandbox.boot(backend.clone());
        let editor_rect = bounds(&mut session.visual(), MENU_EDITOR);
        session.advance_for_check();

        wait_until("initial word underlined on boot", || {
            session.redraw();
            !wavy_underlines_in(&mut session.visual(), editor_rect).is_empty()
        });
        let underlines = wavy_underlines_in(&mut session.visual(), editor_rect);
        session.right_click(word_hit_point(&underlines[0], editor_rect));
        session.wait_for_menu_items("initial word suggestion", |items| {
            items
                .first()
                .is_some_and(|row| row.label == PLANTED_SUGGESTION)
        });
        session.click_menu_item(LEARN_LABEL);
        session.assert_menu_closed("after learning initial word");

        wait_until("initial word underline cleared and saved", || {
            session.redraw();
            wavy_underlines_in(&mut session.visual(), editor_rect).is_empty()
                && word_list.exists()
                && fs::read_to_string(&word_list)
                    .map(|s| s.contains(&initial_word))
                    .unwrap_or(false)
        });
        assert_no_system_dictionary_call(&session.backend, "menu-initial-session-1");
        sandbox.assert_nothing_written_outside_home("menu-initial-session-1");
        session.quit();
        drop(backend);
    }

    // Session 2: restart on the SAME `YARD_HOME`; without typing anything, the learned initial
    // word must no longer be underlined.
    {
        let backend = SpellcheckBackend::memory();
        backend.set_languages(&["en-US"]);
        backend.misspell("en-US", &initial_word, &[PLANTED_SUGGESTION]);
        let mut session = sandbox.boot(backend.clone());
        let editor_rect = bounds(&mut session.visual(), MENU_EDITOR);
        session.advance_for_check();

        wait_until("restarted initial text checked", || {
            session.redraw();
            checks(&session.backend)
                .iter()
                .any(|(lang, text)| lang == "en-US" && text.contains(&initial_word))
        });
        // Pump a few frames to be certain no delayed underline arrives.
        for _ in 0..5 {
            session.redraw();
            thread::sleep(Duration::from_millis(2));
        }
        assert!(
            wavy_underlines_in(&mut session.visual(), editor_rect).is_empty(),
            "learned initial word {initial_word:?} must stay un-underlined after restarting on the same YARD_HOME"
        );
        assert_no_system_dictionary_call(&session.backend, "menu-initial-session-2");
        sandbox.assert_nothing_written_outside_home("menu-initial-session-2");
        session.quit();
        drop(backend);
    }

    let capture = take_capture();
    capture.assert_no_warnings("menu-initial-restart");
    capture.assert_no_errors("menu-initial-restart");
    capture.assert_no_canaries(&[PLANTED_SUGGESTION], "menu-initial-restart");
}
