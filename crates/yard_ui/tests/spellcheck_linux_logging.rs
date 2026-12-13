#![cfg(any(target_os = "linux", feature = "test-support"))]
#![allow(clippy::single_range_in_vec_init)] // A single misspelling is a one-element range list.
//! Lifecycle trace, diagnostic log, lazy-load-once, warning-count, and privacy
//! tests for the Linux Spellbook reader (`yard_ui/spellcheck`, #78 part E).
//!
//! Alone in this integration test binary: installs a process-wide tracing
//! subscriber and diagnostic logger once (because the spellcheck worker runs on
//! its own thread) and serializes every test under one lock, dropping each
//! `TestAppContext` and `SpellcheckBackend` before taking the capture so 20
//! consecutive runs never race.
//!
//! Contract (`docs/src/development/spellcheck.md`):
//! - `spellcheck-discover{backend="linux"}` when languages are listed
//! - `spellcheck-load{backend="linux"}` when Linux reads a dictionary (only
//!   when a field first needs that language, and once per run), logging its
//!   result and the time it took
//! - `spellcheck-check{backend="linux"}` when a check runs (counts only)
//! - `spellcheck-suggest{backend="linux"}` when suggestions are asked for
//! - `spellcheck-word{action}` on Ignore or Learn
//! - Each unusable dictionary (unknown encoding, invalid bytes, >64 MiB, or
//!   refused by Spellbook) makes only that language unavailable (`Failed`) for
//!   the run, with exactly one `WARN` (emitted via `log::warn!` inside
//!   `spellcheck-load`, which `yard_log` bridges into the lifecycle trace, and
//!   no separate `tracing::warn!` event) naming the language and reason, never
//!   a path or a word
//! - Unavailable (`NoLanguage`) logs at `INFO` without `WARN` or `ERROR`
//! - No text, word, suggestion, learned word, or dictionary path appears in any line.

#[allow(dead_code)]
#[path = "support/spellcheck.rs"]
mod support;

#[allow(dead_code)]
#[path = "support/spellcheck_linux.rs"]
mod fixtures;

use fixtures::*;
use gpui::{TestAppContext, TestDispatcher};
use std::{
    collections::{BTreeMap, HashMap},
    fmt::Debug,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
};
use support::*;
use tempfile::TempDir;
use tracing::{
    Event, Level, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
};
use tracing_subscriber::{Layer, layer::Context, prelude::*, registry::LookupSpan};
use yard_ui::{SpellcheckBackend, SpellcheckUnavailable};

// Pure-letter words so Spellbook checks and suggests them cleanly without
// digit-token special cases.
const CANARY_VALID: &str = "quuxvalidword";
const CANARY_SUGGEST: &str = "quuxsuggesttarget";
const CANARY_TYPO: &str = "quuxsuggesttarge";
const CANARY_IGNORED: &str = "quuxignoredword";
const CANARY_LEARNED: &str = "quuxlearnedword";
const CANARY_BROKEN_WORD: &str = "quuxbrokenword";
const CANARY_DICT_PATH: &str = "quuxdictpathcanary";

const ALL_CANARIES: [&str; 7] = [
    CANARY_VALID,
    CANARY_SUGGEST,
    CANARY_TYPO,
    CANARY_IGNORED,
    CANARY_LEARNED,
    CANARY_BROKEN_WORD,
    CANARY_DICT_PATH,
];

#[derive(Clone, Debug, Default)]
struct Fields {
    values: BTreeMap<String, String>,
    numeric_keys: Vec<String>,
}

impl Fields {
    fn joined(&self) -> String {
        self.values
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.values
            .insert(field.name().to_owned(), value.to_owned());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.numeric_keys.push(field.name().to_owned());
        self.values
            .insert(field.name().to_owned(), value.to_string());
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.numeric_keys.push(field.name().to_owned());
        self.values
            .insert(field.name().to_owned(), value.to_string());
    }

    fn record_u128(&mut self, field: &Field, value: u128) {
        self.numeric_keys.push(field.name().to_owned());
        self.values
            .insert(field.name().to_owned(), value.to_string());
    }

    fn record_i128(&mut self, field: &Field, value: i128) {
        self.numeric_keys.push(field.name().to_owned());
        self.values
            .insert(field.name().to_owned(), value.to_string());
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        self.numeric_keys.push(field.name().to_owned());
        self.values
            .insert(field.name().to_owned(), value.to_string());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.values
            .insert(field.name().to_owned(), value.to_string());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.values
            .insert(field.name().to_owned(), format!("{value:?}"));
    }
}

#[derive(Clone, Debug)]
struct SpanRecord {
    index: usize,
    parent: Option<usize>,
    name: &'static str,
    #[allow(dead_code)] // Included in privacy failure dumps.
    target: &'static str,
    level: Level,
    fields: Fields,
    entered: bool,
}

impl SpanRecord {
    fn field(&self, key: &str) -> Option<&str> {
        self.fields
            .values
            .get(key)
            .map(|value| value.trim_matches('"'))
    }
}

#[derive(Clone, Debug)]
struct EventRecord {
    target: &'static str,
    level: Level,
    stack: Vec<usize>,
    fields: Fields,
}

impl EventRecord {
    fn field(&self, key: &str) -> Option<&str> {
        self.fields
            .values
            .get(key)
            .map(|value| value.trim_matches('"'))
    }
}

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    target: String,
    level: log::Level,
    stack: Vec<usize>,
    message: String,
}

#[derive(Clone, Debug, Default)]
struct Captured {
    active: HashMap<Id, usize>,
    spans: Vec<SpanRecord>,
    events: Vec<EventRecord>,
    diagnostics: Vec<DiagnosticRecord>,
}

impl Captured {
    fn span_stack(&self, leaf: Option<usize>) -> Vec<usize> {
        let mut stack = Vec::new();
        let mut cursor = leaf;
        while let Some(index) = cursor {
            if stack.contains(&index) {
                break;
            }
            stack.push(index);
            cursor = self.spans.get(index).and_then(|span| span.parent);
        }
        stack
    }

    fn groups(&self, name: &str) -> Vec<&SpanRecord> {
        self.spans.iter().filter(|span| span.name == name).collect()
    }

    fn events_in(&self, span: &SpanRecord) -> Vec<&EventRecord> {
        self.events
            .iter()
            .filter(|event| event.stack.contains(&span.index))
            .collect()
    }

    fn ui_events(&self) -> impl Iterator<Item = &EventRecord> {
        self.events
            .iter()
            .filter(|event| event.target.starts_with("yard_ui"))
    }

    fn ui_diagnostics(&self) -> impl Iterator<Item = &DiagnosticRecord> {
        self.diagnostics
            .iter()
            .filter(|record| record.target.starts_with("yard_ui"))
    }

    /// WARN lines that appear inside `span` in the live lifecycle trace: direct
    /// `tracing::warn!` events plus `log::warn!` records emitted while `span` is
    /// entered (which `yard_log::Logger::write` bridges via `tracing_log`).
    fn live_trace_warns_in(&self, span: &SpanRecord) -> Vec<String> {
        let direct = self
            .events_in(span)
            .into_iter()
            .filter(|event| event.target.starts_with("yard_ui") && event.level == Level::WARN)
            .map(|event| format!("tracing: {}", event.fields.joined()));
        let bridged = self
            .ui_diagnostics()
            .filter(|record| record.level == log::Level::Warn && record.stack.contains(&span.index))
            .map(|record| format!("log: {}", record.message));
        direct.chain(bridged).collect()
    }

    fn assert_no_canaries(&self, extra_forbidden: &[&str]) {
        let dump = format!(
            "SPANS: {:?}\nEVENTS: {:?}\nDIAGNOSTICS: {:?}",
            self.spans, self.events, self.diagnostics
        );
        for canary in ALL_CANARIES
            .iter()
            .copied()
            .chain(extra_forbidden.iter().copied())
        {
            assert!(
                !canary.is_empty() && !dump.contains(canary),
                "planted content or path {canary:?} leaked into logs:\n{dump}"
            );
        }
    }

    fn assert_no_warn_or_error(&self) {
        let bad_events: Vec<_> = self
            .ui_events()
            .filter(|event| matches!(event.level, Level::WARN | Level::ERROR))
            .collect();
        assert!(
            bad_events.is_empty(),
            "unexpected WARN/ERROR tracing events: {bad_events:#?}"
        );
        let bad_diags: Vec<_> = self
            .ui_diagnostics()
            .filter(|record| matches!(record.level, log::Level::Warn | log::Level::Error))
            .collect();
        assert!(
            bad_diags.is_empty(),
            "unexpected WARN/ERROR diagnostic logs: {bad_diags:#?}"
        );
    }

    fn assert_no_error(&self) {
        let bad_events: Vec<_> = self
            .ui_events()
            .filter(|event| event.level == Level::ERROR)
            .collect();
        assert!(
            bad_events.is_empty(),
            "unexpected ERROR tracing events: {bad_events:#?}"
        );
        let bad_diags: Vec<_> = self
            .ui_diagnostics()
            .filter(|record| record.level == log::Level::Error)
            .collect();
        assert!(
            bad_diags.is_empty(),
            "unexpected ERROR diagnostic logs: {bad_diags:#?}"
        );
    }
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

impl Trace {
    fn clear(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Captured::default();
    }

    fn take(&self) -> Captured {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl<S: Subscriber + for<'lookup> LookupSpan<'lookup>> Layer<S> for Trace {
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, cx: Context<'_, S>) {
        let mut fields = Fields::default();
        attrs.record(&mut fields);
        let parent_id = cx.span(id).and_then(|span| span.parent()).map(|p| p.id());
        let mut data = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let parent = parent_id.and_then(|pid| data.active.get(&pid).copied());
        let index = data.spans.len();
        data.spans.push(SpanRecord {
            index,
            parent,
            name: attrs.metadata().name(),
            target: attrs.metadata().target(),
            level: *attrs.metadata().level(),
            fields,
            entered: false,
        });
        data.active.insert(id.clone(), index);
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, _: Context<'_, S>) {
        let mut data = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&index) = data.active.get(id)
            && let Some(span) = data.spans.get_mut(index)
        {
            values.record(&mut span.fields);
        }
    }

    fn on_enter(&self, id: &Id, _: Context<'_, S>) {
        let mut data = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&index) = data.active.get(id)
            && let Some(span) = data.spans.get_mut(index)
        {
            span.entered = true;
        }
    }

    fn on_close(&self, id: Id, _: Context<'_, S>) {
        let mut data = self.0.lock().unwrap_or_else(|e| e.into_inner());
        data.active.remove(&id);
    }

    fn on_event(&self, event: &Event<'_>, cx: Context<'_, S>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let ids: Vec<Id> = cx
            .event_scope(event)
            .into_iter()
            .flatten()
            .map(|span| span.id())
            .collect();
        let mut data = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let stack = ids
            .iter()
            .filter_map(|id| data.active.get(id).copied())
            .collect();
        data.events.push(EventRecord {
            target: event.metadata().target(),
            level: *event.metadata().level(),
            stack,
            fields,
        });
    }
}

struct Diagnostics(Arc<Mutex<Captured>>);

impl log::Log for Diagnostics {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        let current_span = tracing::Span::current().id();
        let message = record.args().to_string();
        let mut data = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let leaf = current_span.and_then(|id| data.active.get(&id).copied());
        let stack = data.span_stack(leaf);
        data.diagnostics.push(DiagnosticRecord {
            target: record.target().to_owned(),
            level: record.level(),
            stack,
            message,
        });
    }

    fn flush(&self) {}
}

static LOGGER: OnceLock<Diagnostics> = OnceLock::new();
static TRACE: OnceLock<Trace> = OnceLock::new();
static CAPTURE: Mutex<()> = Mutex::new(());

fn capture() -> (MutexGuard<'static, ()>, &'static Trace) {
    let guard = CAPTURE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let trace = TRACE.get_or_init(|| {
        let trace = Trace::default();
        tracing::subscriber::set_global_default(tracing_subscriber::registry().with(trace.clone()))
            .expect("dedicated logging binary installs the global tracing subscriber");
        log::set_logger(LOGGER.get_or_init(|| Diagnostics(trace.0.clone())))
            .expect("dedicated logging binary installs the diagnostic logger");
        log::set_max_level(log::LevelFilter::Trace);
        trace
    });
    trace.clear();
    (guard, trace)
}

fn new_app(seed: u64, backend: &SpellcheckBackend, data_dir: &Path) -> TestAppContext {
    let mut cx = TestAppContext::build(TestDispatcher::new(seed), None);
    install(&mut cx, backend, data_dir);
    cx
}

fn has_count_field(fields: &Fields) -> bool {
    !fields.numeric_keys.is_empty()
        || fields
            .values
            .iter()
            .any(|(key, value)| key != "message" && value.trim().parse::<u64>().is_ok())
}

fn is_timing_field_name(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    let has_elapsed_stem = k.starts_with("elapsed_")
        || k.starts_with("duration_")
        || k.contains("_elapsed_")
        || k.contains("_duration_")
        || k.ends_with("_time_ns")
        || k.ends_with("_time_us")
        || k.ends_with("_time_ms")
        || k.ends_with("_time_s");
    let has_unit_suffix = k.ends_with("_ns")
        || k.ends_with("_us")
        || k.ends_with("_ms")
        || k.ends_with("_s")
        || k.ends_with("_nanos")
        || k.ends_with("_micros")
        || k.ends_with("_millis")
        || k.ends_with("_secs");
    has_elapsed_stem && has_unit_suffix
}

fn has_timing_field(fields: &Fields) -> bool {
    fields.values.iter().any(|(key, value)| {
        is_timing_field_name(key)
            && (fields.numeric_keys.iter().any(|k| k == key)
                || value.trim().parse::<u64>().is_ok()
                || value.trim().parse::<f64>().is_ok())
    })
}

fn load_result<'a>(captured: &'a Captured, load: &SpanRecord) -> Option<&'a str> {
    captured
        .events_in(load)
        .into_iter()
        .filter(|event| event.level == Level::DEBUG)
        .find_map(|event| event.field("result"))
}

fn assert_load_group(captured: &Captured, load: &SpanRecord, expected_result: &str, context: &str) {
    assert_eq!(load.level, Level::INFO, "{context}: {load:#?}");
    assert!(
        load.entered,
        "{context}: spellcheck-load must be entered: {load:#?}"
    );
    assert_eq!(
        load.field("backend"),
        Some("linux"),
        "{context}: spellcheck-load must record backend=\"linux\": {load:#?}"
    );
    let debug_events: Vec<_> = captured
        .events_in(load)
        .into_iter()
        .filter(|event| event.level == Level::DEBUG)
        .collect();
    assert!(
        debug_events
            .iter()
            .any(|event| event.field("result") == Some(expected_result)),
        "{context}: spellcheck-load must record result={expected_result:?} at DEBUG: {debug_events:#?}"
    );
    assert!(
        has_timing_field(&load.fields)
            || debug_events
                .iter()
                .any(|event| has_timing_field(&event.fields)),
        "{context}: spellcheck-load must log elapsed duration with a unit at DEBUG: {load:#?} / {debug_events:#?}"
    );
}

#[test]
fn timing_field_helper_requires_named_duration_with_unit() {
    let mut count_only = Fields::default();
    count_only.numeric_keys.push("count".to_owned());
    count_only.values.insert("count".to_owned(), "1".to_owned());
    assert!(
        !has_timing_field(&count_only),
        "count=1 alone must not satisfy has_timing_field"
    );

    let mut unitless = Fields::default();
    unitless.numeric_keys.push("elapsed".to_owned());
    unitless
        .values
        .insert("elapsed".to_owned(), "12".to_owned());
    assert!(
        !has_timing_field(&unitless),
        "unitless elapsed field must not satisfy has_timing_field"
    );

    let mut non_numeric = Fields::default();
    non_numeric
        .values
        .insert("elapsed_us".to_owned(), "fast".to_owned());
    assert!(
        !has_timing_field(&non_numeric),
        "non-numeric elapsed_us field must not satisfy has_timing_field"
    );

    for name in ["elapsed_us", "elapsed_ms", "duration_us", "duration_ms"] {
        let mut timing = Fields::default();
        timing.numeric_keys.push(name.to_owned());
        timing.values.insert(name.to_owned(), "42".to_owned());
        assert!(
            has_timing_field(&timing),
            "{name}=42 must satisfy has_timing_field"
        );
    }
}

fn mentions_language(text: &str, native: &str, bcp47: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains(&native.to_ascii_lowercase()) || lower.contains(&bcp47.to_ascii_lowercase())
}

fn mentions_reason(text: &str, keywords: &[&str]) -> bool {
    let lower = text.to_ascii_lowercase();
    keywords.iter().any(|word| lower.contains(word))
}

#[test]
fn linux_groups_levels_and_privacy_never_leak_text_words_suggestions_or_paths() {
    let (_guard, trace) = capture();
    let root = TempDir::new().unwrap();
    let data = TempDir::new().unwrap();
    let dict_dir = root.path().join(CANARY_DICT_PATH);
    let dict_dir_str = dict_dir.to_string_lossy().into_owned();

    write_word_list(&dict_dir, "en_US", &[CANARY_VALID, CANARY_SUGGEST]);
    write_vietnamese(&dict_dir, "vi_VN");

    {
        let backend = SpellcheckBackend::hunspell(vec![dict_dir.clone()], &[]);
        let mut cx = new_app(0, &backend, data.path());

        assert_eq!(languages(&mut cx), Ok(tags(&["en-US", "vi-VN"])));

        let field = ready_field(&mut cx, "en-US");
        let text = format!("{CANARY_VALID} {CANARY_TYPO} {CANARY_IGNORED} {CANARY_LEARNED}");
        let typo_start = CANARY_VALID.len() + 1;
        let typo_end = typo_start + CANARY_TYPO.len();
        let ignored_start = typo_end + 1;
        let ignored_end = ignored_start + CANARY_IGNORED.len();
        let learned_start = ignored_end + 1;
        let learned_end = learned_start + CANARY_LEARNED.len();

        type_and_wait(&mut cx, &field, &text);
        wait_for_misspellings(
            &mut cx,
            &field,
            &[
                typo_start..typo_end,
                ignored_start..ignored_end,
                learned_start..learned_end,
            ],
        );

        let suggested = suggestions(&mut cx, &field, typo_start..typo_end);
        assert!(
            suggested.iter().any(|word| word.as_str() == CANARY_SUGGEST),
            "expected suggestion {CANARY_SUGGEST:?} for {CANARY_TYPO:?}, got {suggested:?}"
        );

        ignore_word(&mut cx, &field, ignored_start..ignored_end);
        wait_for_misspellings(
            &mut cx,
            &field,
            &[typo_start..typo_end, learned_start..learned_end],
        );

        learn_word(&mut cx, &field, learned_start..learned_end).unwrap();
        wait_for_misspellings(&mut cx, &field, &[typo_start..typo_end]);

        settle(&mut cx);
    }

    let captured = trace.take();

    // spellcheck-discover{backend="linux"}
    let discovers = captured.groups("spellcheck-discover");
    assert!(
        !discovers.is_empty(),
        "expected spellcheck-discover group: {:#?}",
        captured.spans
    );
    for span in &discovers {
        assert_eq!(span.level, Level::INFO);
        assert!(span.entered, "spellcheck-discover must be entered");
        assert_eq!(span.field("backend"), Some("linux"));
        assert!(
            captured
                .events_in(span)
                .iter()
                .any(|event| event.level == Level::DEBUG),
            "spellcheck-discover must log at least one DEBUG step: {span:#?}"
        );
    }

    // spellcheck-load{backend="linux"} with result and timing
    let loads = captured.groups("spellcheck-load");
    assert_eq!(
        loads.len(),
        1,
        "expected exactly one spellcheck-load group for en-US: {loads:#?}"
    );
    assert_load_group(&captured, loads[0], "available", "en-US load");

    // spellcheck-check{backend="linux"} with counts only
    let checks = captured.groups("spellcheck-check");
    assert!(
        !checks.is_empty(),
        "expected spellcheck-check group: {:#?}",
        captured.spans
    );
    for span in &checks {
        assert_eq!(span.level, Level::INFO);
        assert!(span.entered, "spellcheck-check must be entered");
        assert_eq!(span.field("backend"), Some("linux"));
        let debug_events: Vec<_> = captured
            .events_in(span)
            .into_iter()
            .filter(|event| event.level == Level::DEBUG)
            .collect();
        assert!(
            !debug_events.is_empty(),
            "spellcheck-check must log at least one DEBUG step: {span:#?}"
        );
        assert!(
            debug_events
                .iter()
                .any(|event| has_count_field(&event.fields)),
            "spellcheck-check must log counts at DEBUG: {debug_events:#?}"
        );
    }

    // spellcheck-suggest{backend="linux"}
    let suggests = captured.groups("spellcheck-suggest");
    assert!(
        !suggests.is_empty(),
        "expected spellcheck-suggest group: {:#?}",
        captured.spans
    );
    for span in &suggests {
        assert_eq!(span.level, Level::INFO);
        assert!(span.entered, "spellcheck-suggest must be entered");
        assert_eq!(span.field("backend"), Some("linux"));
        assert!(
            captured
                .events_in(span)
                .iter()
                .any(|event| event.level == Level::DEBUG),
            "spellcheck-suggest must log at least one DEBUG step: {span:#?}"
        );
    }

    // spellcheck-word{action="ignore" | "learn"}
    let words = captured.groups("spellcheck-word");
    assert!(
        words.iter().any(|span| {
            span.level == Level::INFO
                && span.entered
                && span.field("action") == Some("ignore")
                && captured
                    .events_in(span)
                    .iter()
                    .any(|event| event.level == Level::DEBUG)
        }),
        "expected spellcheck-word{{action=\"ignore\"}} with DEBUG: {words:#?}"
    );
    assert!(
        words.iter().any(|span| {
            span.level == Level::INFO
                && span.entered
                && span.field("action") == Some("learn")
                && captured
                    .events_in(span)
                    .iter()
                    .any(|event| event.level == Level::DEBUG)
        }),
        "expected spellcheck-word{{action=\"learn\"}} with DEBUG: {words:#?}"
    );

    captured.assert_no_warn_or_error();
    captured.assert_no_canaries(&[&dict_dir_str]);
}

#[test]
fn linux_loads_lazily_on_first_need_and_only_once_per_run() {
    let (_guard, trace) = capture();
    let dicts = TempDir::new().unwrap();
    let data = TempDir::new().unwrap();
    write_english(dicts.path(), "en_US");
    write_vietnamese(dicts.path(), "vi_VN");

    let after_list;
    let after_first_en;
    let after_second_en;
    let after_vi;

    {
        let backend = SpellcheckBackend::hunspell(vec![dicts.path().to_path_buf()], &[]);
        let mut cx = new_app(1, &backend, data.path());

        // 1. Listing languages must never load any dictionary.
        assert_eq!(languages(&mut cx), Ok(tags(&["en-US", "vi-VN"])));
        settle(&mut cx);
        after_list = trace.take();

        // 2. First en-US field loads en-US once (and does not load vi-VN).
        let first_en = ready_field(&mut cx, "en-US");
        type_and_wait(&mut cx, &first_en, "hello wrld");
        wait_for_misspellings(&mut cx, &first_en, &[6..10]);
        settle(&mut cx);
        after_first_en = trace.take();

        // 3. Second en-US field, checks, and suggestions reuse the loaded dictionary.
        let second_en = ready_field(&mut cx, "en-US");
        type_and_wait(&mut cx, &second_en, "books helo");
        wait_for_misspellings(&mut cx, &second_en, &[6..10]);
        let _ = suggestions(&mut cx, &second_en, 6..10);
        settle(&mut cx);
        after_second_en = trace.take();

        // 4. First vi-VN field now loads vi-VN once.
        let vi = ready_field(&mut cx, "vi-VN");
        let text = format!("{TOI_NFC} {VUONN_NFC}");
        let start = TOI_NFC.len() + 1;
        type_and_wait(&mut cx, &vi, &text);
        wait_for_misspellings(&mut cx, &vi, &[start..text.len()]);
        settle(&mut cx);
        after_vi = trace.take();
    }

    assert!(
        !after_list.groups("spellcheck-discover").is_empty(),
        "listing must open spellcheck-discover"
    );
    assert!(
        after_list.groups("spellcheck-load").is_empty(),
        "listing must never load any dictionary: {:#?}",
        after_list.groups("spellcheck-load")
    );
    after_list.assert_no_warn_or_error();

    let first_loads = after_first_en.groups("spellcheck-load");
    assert_eq!(
        first_loads.len(),
        1,
        "first en-US field must load en-US exactly once: {first_loads:#?}"
    );
    assert_load_group(&after_first_en, first_loads[0], "available", "first en-US");
    after_first_en.assert_no_warn_or_error();

    assert!(
        after_second_en.groups("spellcheck-load").is_empty(),
        "second en-US field and suggestions must not reload en-US: {:#?}",
        after_second_en.groups("spellcheck-load")
    );
    after_second_en.assert_no_warn_or_error();

    let vi_loads = after_vi.groups("spellcheck-load");
    assert_eq!(
        vi_loads.len(),
        1,
        "first vi-VN field must load vi-VN exactly once: {vi_loads:#?}"
    );
    assert_load_group(&after_vi, vi_loads[0], "available", "first vi-VN");
    after_vi.assert_no_warn_or_error();
}

#[test]
fn linux_failure_modes_emit_exactly_one_warn_naming_language_and_reason_without_path_or_word() {
    let (_guard, trace) = capture();

    struct Case {
        label: &'static str,
        native: &'static str,
        bcp47: &'static str,
        reason_keywords: &'static [&'static str],
        write_broken: fn(&Path, &str),
    }

    fn write_unknown(dir: &Path, stem: &str) {
        write_unknown_encoding(dir, stem, CANARY_BROKEN_WORD);
    }
    fn write_invalid(dir: &Path, stem: &str) {
        write_invalid_utf8(dir, stem, CANARY_BROKEN_WORD);
    }
    fn write_large(dir: &Path, stem: &str) {
        write_oversized_dic(dir, stem);
    }
    fn write_refused(dir: &Path, stem: &str) {
        write_refused_by_spellbook(dir, stem, CANARY_BROKEN_WORD);
    }

    let cases = [
        Case {
            label: "unknown encoding",
            native: "de_DE",
            bcp47: "de-DE",
            reason_keywords: &["encoding", "charset", "unknown", "unsupported", "set"],
            write_broken: write_unknown,
        },
        Case {
            label: "invalid bytes in declared encoding",
            native: "fr_FR",
            bcp47: "fr-FR",
            reason_keywords: &["encoding", "utf", "invalid", "decode", "byte", "malformed"],
            write_broken: write_invalid,
        },
        Case {
            label: "file larger than 64 MiB",
            native: "es_ES",
            bcp47: "es-ES",
            reason_keywords: &["large", "size", "limit", "64", "mib", "mb", "big", "too"],
            write_broken: write_large,
        },
        Case {
            label: "dictionary refused by Spellbook",
            native: "it_IT",
            bcp47: "it-IT",
            reason_keywords: &[
                "parse",
                "spellbook",
                "invalid",
                "refuse",
                "malformed",
                "corrupt",
                "flag",
                "syntax",
                "format",
                "dic",
                "aff",
            ],
            write_broken: write_refused,
        },
    ];

    for (index, case) in cases.iter().enumerate() {
        let root = TempDir::new().unwrap();
        let data = TempDir::new().unwrap();
        let dict_dir = root.path().join(CANARY_DICT_PATH);
        let dict_dir_str = dict_dir.to_string_lossy().into_owned();

        write_english(&dict_dir, "en_US");
        (case.write_broken)(&dict_dir, case.native);

        trace.clear();
        {
            let backend = SpellcheckBackend::hunspell(vec![dict_dir.clone()], &[]);
            let mut cx = new_app(20 + index as u64, &backend, data.path());

            // First field triggers loading and fails.
            let broken_first = field(&mut cx, language(case.bcp47));
            wait_for_status(
                &mut cx,
                &broken_first,
                unavailable(SpellcheckUnavailable::Failed),
            );

            // Second field for the same broken language stays Failed without reloading or warning again.
            let broken_second = field(&mut cx, language(case.bcp47));
            wait_for_status(
                &mut cx,
                &broken_second,
                unavailable(SpellcheckUnavailable::Failed),
            );

            // Another language in the same folder still works.
            let english = ready_field(&mut cx, "en-US");
            type_and_wait(&mut cx, &english, "hello wrld");
            wait_for_misspellings(&mut cx, &english, &[6..10]);
            settle(&mut cx);
        }

        let captured = trace.take();
        captured.assert_no_error();
        captured.assert_no_canaries(&[&dict_dir_str]);

        // Exactly two loads total: once for the broken language (result="failed"),
        // once for en-US (result="available"), each with a named duration field at DEBUG.
        let loads = captured.groups("spellcheck-load");
        assert_eq!(
            loads.len(),
            2,
            "case {:?}: expected 1 load for broken {} and 1 for en-US, got {loads:#?}",
            case.label,
            case.bcp47
        );
        let failed_loads: Vec<_> = loads
            .iter()
            .copied()
            .filter(|load| load_result(&captured, load) == Some("failed"))
            .collect();
        let available_loads: Vec<_> = loads
            .iter()
            .copied()
            .filter(|load| load_result(&captured, load) == Some("available"))
            .collect();
        assert_eq!(
            failed_loads.len(),
            1,
            "case {:?}: expected 1 spellcheck-load with result=\"failed\" at DEBUG, got {loads:#?} / events={:#?}",
            case.label,
            captured.events
        );
        assert_eq!(
            available_loads.len(),
            1,
            "case {:?}: expected 1 spellcheck-load with result=\"available\" at DEBUG, got {loads:#?} / events={:#?}",
            case.label,
            captured.events
        );
        let failed_load = failed_loads[0];
        let available_load = available_loads[0];
        assert_load_group(&captured, failed_load, "failed", case.label);
        assert_load_group(&captured, available_load, "available", case.label);

        // Exactly one diagnostic `log::warn!` emitted inside the failed
        // `spellcheck-load` group, naming the language and the reason.
        let diag_warns: Vec<_> = captured
            .ui_diagnostics()
            .filter(|record| record.level == log::Level::Warn)
            .collect();
        assert_eq!(
            diag_warns.len(),
            1,
            "case {:?}: expected exactly one diagnostic WARN, got {diag_warns:#?}",
            case.label
        );
        assert!(
            diag_warns[0].stack.contains(&failed_load.index),
            "case {:?}: diagnostic WARN must be emitted inside the failed spellcheck-load group so yard_log bridges it there: {diag_warns:#?}",
            case.label
        );
        let warn_message = &diag_warns[0].message;
        assert!(
            mentions_language(warn_message, case.native, case.bcp47),
            "case {:?}: diagnostic WARN must name language {}: {warn_message:?}",
            case.label,
            case.bcp47
        );
        assert!(
            mentions_reason(warn_message, case.reason_keywords),
            "case {:?}: diagnostic WARN must name the reason ({:?}): {warn_message:?}",
            case.label,
            case.reason_keywords
        );

        // No separate `tracing::warn!` event: `yard_log` already bridges `log::warn!`
        // into the lifecycle trace, so a second `tracing::warn!` would produce two WARNs.
        let tracing_warns: Vec<_> = captured
            .ui_events()
            .filter(|event| event.level == Level::WARN)
            .collect();
        assert!(
            tracing_warns.is_empty(),
            "case {:?}: expected no separate tracing WARN event (log::warn! is bridged into the live trace), got {tracing_warns:#?}",
            case.label
        );

        // Live lifecycle trace view: exactly one WARN inside the failed load group
        // (from the bridged `log::warn!`), and none inside the successful en-US load.
        let live_failed_warns = captured.live_trace_warns_in(failed_load);
        assert_eq!(
            live_failed_warns.len(),
            1,
            "case {:?}: live lifecycle trace must show exactly one WARN inside failed spellcheck-load, got {live_failed_warns:#?}",
            case.label
        );
        let live_available_warns = captured.live_trace_warns_in(available_load);
        assert!(
            live_available_warns.is_empty(),
            "case {:?}: live lifecycle trace must show no WARN inside successful spellcheck-load, got {live_available_warns:#?}",
            case.label
        );
    }
}

#[test]
fn linux_unavailable_no_language_logs_at_info_without_warn_or_error() {
    let (_guard, trace) = capture();
    let root = TempDir::new().unwrap();
    let data = TempDir::new().unwrap();
    let dict_dir = root.path().join(CANARY_DICT_PATH);
    let dict_dir_str = dict_dir.to_string_lossy().into_owned();
    write_english(&dict_dir, "en_US");

    {
        let backend = SpellcheckBackend::hunspell(vec![dict_dir.clone()], &["en-US"]);
        let mut cx = new_app(30, &backend, data.path());

        let vietnamese = field(&mut cx, language("vi-VN"));
        wait_for_status(
            &mut cx,
            &vietnamese,
            unavailable(SpellcheckUnavailable::NoLanguage),
        );
        settle(&mut cx);
    }

    let captured = trace.take();
    assert!(
        captured.groups("spellcheck-load").is_empty(),
        "an uninstalled language must not open spellcheck-load: {:#?}",
        captured.groups("spellcheck-load")
    );
    assert!(
        captured.ui_events().any(|event| event.level == Level::INFO),
        "an unavailable language must log at INFO: {:#?}",
        captured.events
    );
    captured.assert_no_warn_or_error();
    captured.assert_no_canaries(&[&dict_dir_str]);
}
