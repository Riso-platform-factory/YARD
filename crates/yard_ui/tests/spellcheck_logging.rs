#![cfg(feature = "dev")]
#![allow(clippy::single_range_in_vec_init)] // A single misspelling is a one-element range list.
//! Lifecycle trace, diagnostic log, and privacy tests for `yard_ui/spellcheck`
//! (#78 part A).
//!
//! Alone in this integration test binary: installs a process-wide tracing
//! subscriber and diagnostic logger once (because the spellcheck worker runs on
//! its own thread) and serializes every test under one lock, tearing down each
//! `TestAppContext` before releasing the lock so 20 consecutive runs never race.
//!
//! Contract (`docs/src/development/spellcheck.md`):
//! - `spellcheck-discover{backend}` when languages are listed
//! - `spellcheck-check{backend}` when a check runs (counts only)
//! - `spellcheck-suggest{backend}` when suggestions are asked for
//! - `spellcheck-word{action}` on Ignore or Learn
//! - Unavailable language logs at `info` (not `warn` or `error`)
//! - Waiting (debounce), cache hits, and dropped late results log at `trace`
//! - No text, word, suggestion, or learned word appears in any line.
//!
//! The assumed API and seams are listed in `support/spellcheck.rs`.

#[allow(dead_code)]
#[path = "support/spellcheck.rs"]
mod support;

use gpui::{TestAppContext, TestDispatcher};
use std::{
    collections::BTreeMap,
    fmt::Debug,
    fs,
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
use yard_ui::{SPELLCHECK_DELAY, SpellcheckBackend, SpellcheckUnavailable};

const CANARY_PREFIX: &str = "canaryprefix71a3";
const CANARY_TYPO: &str = "canarytypo82b4";
const CANARY_IGNORED: &str = "canaryignored93c5";
const CANARY_LEARNED: &str = "canarylearned44d6";
const CANARY_SUGGEST_ONE: &str = "canarysuggestone11f8";
const CANARY_SUGGEST_TWO: &str = "canarysuggesttwo22a9";
const CANARY_WAIT_WORD: &str = "canarywait33e0";
const CANARY_OTHER_WORD: &str = "canaryother55f1";
const CANARY_STALE_WORD: &str = "canarystale66a2";
const CANARY_FRESH_WORD: &str = "canaryfresh77b3";
const CANARY_FAIL_WORD: &str = "canaryfail88c4";
const CANARY_FAILED_LEARN: &str = "canaryfailedlearn99d5";

const ALL_CANARIES: [&str; 12] = [
    CANARY_PREFIX,
    CANARY_TYPO,
    CANARY_IGNORED,
    CANARY_LEARNED,
    CANARY_SUGGEST_ONE,
    CANARY_SUGGEST_TWO,
    CANARY_WAIT_WORD,
    CANARY_OTHER_WORD,
    CANARY_STALE_WORD,
    CANARY_FRESH_WORD,
    CANARY_FAIL_WORD,
    CANARY_FAILED_LEARN,
];

#[derive(Clone, Debug, Default)]
struct Fields {
    values: BTreeMap<String, String>,
    numeric_keys: Vec<String>,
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
    id: Id,
    name: &'static str,
    #[allow(dead_code)] // Included in the privacy assertion's debug dump.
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
    stack: Vec<Id>,
    fields: Fields,
}

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    target: String,
    level: log::Level,
    #[allow(dead_code)] // Included in the privacy assertion's debug dump.
    message: String,
}

#[derive(Clone, Debug, Default)]
struct Captured {
    spans: Vec<SpanRecord>,
    events: Vec<EventRecord>,
    diagnostics: Vec<DiagnosticRecord>,
}

impl Captured {
    fn groups(&self, name: &str) -> Vec<&SpanRecord> {
        self.spans.iter().filter(|span| span.name == name).collect()
    }

    fn events_in(&self, span: &SpanRecord) -> Vec<&EventRecord> {
        self.events
            .iter()
            .filter(|event| event.stack.contains(&span.id))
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

    fn assert_no_canaries(&self, extra: &str) {
        let dump = format!(
            "SPANS: {:?}\nEVENTS: {:?}\nDIAGNOSTICS: {:?}\nEXTRA: {extra}",
            self.spans, self.events, self.diagnostics
        );
        for canary in ALL_CANARIES {
            assert!(
                !dump.contains(canary),
                "planted user content {canary:?} leaked into logs:\n{dump}"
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
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, _: Context<'_, S>) {
        let mut fields = Fields::default();
        attrs.record(&mut fields);
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .spans
            .push(SpanRecord {
                id: id.clone(),
                name: attrs.metadata().name(),
                target: attrs.metadata().target(),
                level: *attrs.metadata().level(),
                fields,
                entered: false,
            });
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, _: Context<'_, S>) {
        let mut data = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(span) = data.spans.iter_mut().rev().find(|span| span.id == *id) {
            values.record(&mut span.fields);
        }
    }

    fn on_enter(&self, id: &Id, _: Context<'_, S>) {
        let mut data = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(span) = data.spans.iter_mut().rev().find(|span| span.id == *id) {
            span.entered = true;
        }
    }

    fn on_event(&self, event: &Event<'_>, cx: Context<'_, S>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let stack = cx
            .event_scope(event)
            .into_iter()
            .flatten()
            .map(|span| span.id())
            .collect();
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .events
            .push(EventRecord {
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
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .diagnostics
            .push(DiagnosticRecord {
                target: record.target().to_owned(),
                level: record.level(),
                message: record.args().to_string(),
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

#[test]
fn discover_check_suggest_and_word_groups_log_fields_and_counts_without_user_text() {
    let (_guard, trace) = capture();
    let data = TempDir::new().unwrap();
    let backend = memory(&["en-US"]);
    backend.misspell(
        "en-US",
        CANARY_TYPO,
        &[CANARY_SUGGEST_ONE, CANARY_SUGGEST_TWO],
    );
    backend.misspell("en-US", CANARY_IGNORED, &[]);
    backend.misspell("en-US", CANARY_LEARNED, &[]);

    {
        let mut cx = new_app(0, &backend, data.path());
        assert_eq!(languages(&mut cx), Ok(tags(&["en-US"])));

        let field = ready_field(&mut cx, "en-US");
        let text = format!("{CANARY_PREFIX} {CANARY_TYPO} {CANARY_IGNORED} {CANARY_LEARNED}");
        let typo_start = CANARY_PREFIX.len() + 1;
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
        assert_eq!(suggested, tags(&[CANARY_SUGGEST_ONE, CANARY_SUGGEST_TWO]));

        ignore_word(&mut cx, &field, ignored_start..ignored_end);
        wait_for_misspellings(
            &mut cx,
            &field,
            &[typo_start..typo_end, learned_start..learned_end],
        );

        learn_word(&mut cx, &field, learned_start..learned_end).unwrap();
        wait_for_misspellings(&mut cx, &field, &[typo_start..typo_end]);

        settle(&mut cx);
        no_system_dictionary_call(&backend);
    }

    let captured = trace.take();

    // spellcheck-discover{backend}
    let discovers = captured.groups("spellcheck-discover");
    assert!(
        !discovers.is_empty(),
        "expected a spellcheck-discover group: {:#?}",
        captured.spans
    );
    for span in &discovers {
        assert_eq!(span.level, Level::INFO);
        assert!(span.entered, "spellcheck-discover must be entered");
        assert_eq!(span.field("backend"), Some("memory"));
        assert!(
            captured
                .events_in(span)
                .iter()
                .any(|event| event.level == Level::DEBUG),
            "spellcheck-discover must log at least one DEBUG step: {span:#?}"
        );
    }

    // spellcheck-check{backend} with counts only
    let check_groups = captured.groups("spellcheck-check");
    assert!(
        !check_groups.is_empty(),
        "expected a spellcheck-check group: {:#?}",
        captured.spans
    );
    for span in &check_groups {
        assert_eq!(span.level, Level::INFO);
        assert!(span.entered, "spellcheck-check must be entered");
        assert_eq!(span.field("backend"), Some("memory"));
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

    // spellcheck-suggest{backend}
    let suggest_groups = captured.groups("spellcheck-suggest");
    assert!(
        !suggest_groups.is_empty(),
        "expected a spellcheck-suggest group: {:#?}",
        captured.spans
    );
    for span in &suggest_groups {
        assert_eq!(span.level, Level::INFO);
        assert!(span.entered, "spellcheck-suggest must be entered");
        assert_eq!(span.field("backend"), Some("memory"));
        assert!(
            captured
                .events_in(span)
                .iter()
                .any(|event| event.level == Level::DEBUG),
            "spellcheck-suggest must log at least one DEBUG step: {span:#?}"
        );
    }

    // spellcheck-word{action} for Ignore and Learn
    let word_groups = captured.groups("spellcheck-word");
    assert!(
        word_groups.iter().any(|span| {
            span.level == Level::INFO
                && span.entered
                && span.field("action") == Some("ignore")
                && captured
                    .events_in(span)
                    .iter()
                    .any(|event| event.level == Level::DEBUG)
        }),
        "expected an entered spellcheck-word{{action=\"ignore\"}} group with DEBUG: {word_groups:#?}"
    );
    assert!(
        word_groups.iter().any(|span| {
            span.level == Level::INFO
                && span.entered
                && span.field("action") == Some("learn")
                && captured
                    .events_in(span)
                    .iter()
                    .any(|event| event.level == Level::DEBUG)
        }),
        "expected an entered spellcheck-word{{action=\"learn\"}} group with DEBUG: {word_groups:#?}"
    );

    captured.assert_no_warn_or_error();
    captured.assert_no_canaries("");
}

#[test]
fn unavailable_language_logs_at_info_without_warn_or_error() {
    let (_guard, trace) = capture();
    let data = TempDir::new().unwrap();
    let backend = memory(&["en-US"]);

    {
        let mut cx = new_app(1, &backend, data.path());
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
        captured.ui_events().any(|event| event.level == Level::INFO),
        "an unavailable language must log an INFO event: {:#?}",
        captured.events
    );
    captured.assert_no_warn_or_error();
}

#[test]
fn waiting_cache_hits_and_dropped_results_log_at_trace_without_user_text() {
    let (_guard, trace) = capture();
    let data = TempDir::new().unwrap();
    let backend = memory(&["en-US"]);
    backend.misspell("en-US", CANARY_WAIT_WORD, &[]);
    backend.misspell("en-US", CANARY_OTHER_WORD, &[]);
    backend.misspell("en-US", CANARY_STALE_WORD, &[]);
    backend.misspell("en-US", CANARY_FRESH_WORD, &[]);

    let waiting;
    let cache_hit;
    let dropped;

    {
        let mut cx = new_app(2, &backend, data.path());
        let field = ready_field(&mut cx, "en-US");

        // 1. Waiting (debounce before the 250 ms delay elapses).
        trace.clear();
        set_text(&mut cx, &field, CANARY_WAIT_WORD);
        settle(&mut cx);
        waiting = trace.take();

        cx.executor().advance_clock(SPELLCHECK_DELAY);
        wait_for_checks(&mut cx, &backend, 1);
        wait_for_misspellings(&mut cx, &field, &[0..CANARY_WAIT_WORD.len()]);

        // 2. Cache hit: move to other text, then return to the previously checked text.
        type_and_wait(&mut cx, &field, CANARY_OTHER_WORD);
        wait_for_checks(&mut cx, &backend, 2);
        wait_for_misspellings(&mut cx, &field, &[0..CANARY_OTHER_WORD.len()]);

        trace.clear();
        type_and_wait(&mut cx, &field, CANARY_WAIT_WORD);
        wait_for_misspellings(&mut cx, &field, &[0..CANARY_WAIT_WORD.len()]);
        settle(&mut cx);
        cache_hit = trace.take();
        assert_eq!(
            checks(&backend).len(),
            2,
            "returning to recently checked text should hit the cache without a new backend check"
        );

        // 3. Dropped late result for older text.
        backend.set_manual(true);
        type_and_wait(&mut cx, &field, CANARY_STALE_WORD);
        let stale = take_pending(&mut cx, &backend);
        set_text(&mut cx, &field, CANARY_FRESH_WORD);
        cx.run_until_parked();

        trace.clear();
        stale.reply_utf16(vec![0..CANARY_STALE_WORD.len()]);
        settle(&mut cx);
        dropped = trace.take();

        // Drain the replacement check so the worker exits cleanly before teardown.
        cx.executor().advance_clock(SPELLCHECK_DELAY);
        if let Some(fresh) = backend.take_pending_check() {
            fresh.reply_utf16(vec![0..CANARY_FRESH_WORD.len()]);
        }
        settle(&mut cx);
    }

    // Waiting: trace only, no check group yet.
    assert!(
        waiting.groups("spellcheck-check").is_empty(),
        "debounce waiting must not open spellcheck-check early"
    );
    assert!(
        waiting.ui_events().any(|event| event.level == Level::TRACE),
        "debounce waiting must log at TRACE: {:#?}",
        waiting.events
    );
    waiting.assert_no_warn_or_error();
    waiting.assert_no_canaries("");

    // Cache hit: trace only, no backend check group.
    assert!(
        cache_hit.groups("spellcheck-check").is_empty(),
        "a cache hit must not open a new spellcheck-check group"
    );
    assert!(
        cache_hit
            .ui_events()
            .any(|event| event.level == Level::TRACE),
        "a cache hit must log at TRACE: {:#?}",
        cache_hit.events
    );
    cache_hit.assert_no_warn_or_error();
    cache_hit.assert_no_canaries("");

    // Dropped late result: trace only, no warn or error.
    assert!(
        dropped.ui_events().any(|event| event.level == Level::TRACE),
        "a dropped late result must log at TRACE: {:#?}",
        dropped.events
    );
    dropped.assert_no_warn_or_error();
    dropped.assert_no_canaries("");
}

#[test]
fn check_and_learn_failures_log_without_leaking_text_or_words() {
    let (_guard, trace) = capture();
    let parent = TempDir::new().unwrap();
    let blocker = parent.path().join("blocked-data-dir");
    fs::write(&blocker, b"untouched").unwrap();

    let backend = memory(&["en-US"]);
    backend.misspell("en-US", CANARY_FAIL_WORD, &[]);
    backend.misspell("en-US", CANARY_FAILED_LEARN, &[]);

    let error_dump;
    {
        let mut cx = new_app(3, &backend, &blocker);
        let field = ready_field(&mut cx, "en-US");

        // 1. Failed Learn write.
        type_and_wait(&mut cx, &field, CANARY_FAILED_LEARN);
        wait_for_misspellings(&mut cx, &field, &[0..CANARY_FAILED_LEARN.len()]);
        let err = learn_word(&mut cx, &field, 0..CANARY_FAILED_LEARN.len())
            .expect_err("unwritable data dir must fail Learn");
        error_dump = format!("{err} / {err:?}");

        // 2. Failed backend check: status stays Available and no marks are kept.
        backend.fail_next_check();
        type_and_wait(&mut cx, &field, CANARY_FAIL_WORD);
        wait_for_checks(&mut cx, &backend, 2);
        settle(&mut cx);
        assert_eq!(
            status(&mut cx, &field),
            available("en-US"),
            "a failed check must not change the resolved Available status"
        );
        assert!(misspellings(&mut cx, &field).is_empty());
        no_system_dictionary_call(&backend);
    }

    let captured = trace.take();
    assert!(
        captured
            .groups("spellcheck-word")
            .iter()
            .any(|span| span.field("action") == Some("learn")),
        "a failed Learn must still open spellcheck-word{{action=\"learn\"}}"
    );
    assert!(
        captured
            .ui_diagnostics()
            .any(|record| matches!(record.level, log::Level::Warn | log::Level::Error)),
        "failures must be reported to the diagnostic log: {:#?}",
        captured.diagnostics
    );
    captured.assert_no_canaries(&error_dump);
}
