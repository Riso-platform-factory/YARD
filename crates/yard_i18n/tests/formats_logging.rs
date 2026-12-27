//! Lifecycle trace, diagnostic warning, and privacy logging tests for `yard_i18n/formats`
//! and `locale-apply`.
//!
//! Installs the process-wide diagnostic logger and serializes every test under one
//! shared lock and scoped tracing subscriber so no parallel test can race on tracing's
//! callsite interest cache.

use chrono::{NaiveDate, NaiveTime};
use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement, Render, SharedString,
    StyleRefinement, Styled, TestAppContext, Window, div,
};
use serde_json::json;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_i18n::{
    DateLength, Decimal, RelativeUnit, TimeLength, format_date, format_date_time, format_list,
    format_number, format_relative, format_relative_amount, format_time, init, locale,
    on_locale_change, register, set_formatter_provider_failure_for_tests,
    set_system_locale_for_tests, t,
};
use yard_settings::WriteOutcome;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-i18n-formats-logging-{}-{}-{nanos:x}",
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

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    level: tracing::Level,
    name: String,
    opening_fields: BTreeMap<String, String>,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct EventRecord {
    level: tracing::Level,
    span_stack: Vec<u64>,
    message: String,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    level: log::Level,
}

struct Step {
    spans: Vec<SpanRecord>,
    events: Vec<EventRecord>,
    diagnostics: Vec<DiagnosticRecord>,
}

#[derive(Default)]
struct Captured {
    next_id: u64,
    spans: BTreeMap<u64, SpanRecord>,
    entered: Vec<u64>,
    entered_spans: BTreeSet<u64>,
    step_span_ids: Vec<u64>,
    step_events: Vec<EventRecord>,
    step_diagnostics: Vec<DiagnosticRecord>,
    all_lines: Vec<String>,
}

static LOGGING_LOCK: Mutex<()> = Mutex::new(());
static ACTIVE_CAPTURE: Mutex<Option<Arc<Mutex<Captured>>>> = Mutex::new(None);

fn lock_logging() -> MutexGuard<'static, ()> {
    let guard = LOGGING_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // Setting a tracing dispatcher before `log::set_logger` keeps `tracing`'s
    // `log` fallback from mirroring trace lines into `log` on Linux.
    tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::default(), || {});
    guard
}

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_i18n")
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let target = ACTIVE_CAPTURE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(captured) = target {
            let mut captured = captured.lock().unwrap_or_else(|e| e.into_inner());
            let message = record.args().to_string();
            captured
                .all_lines
                .push(format!("diag[{}]: {message}", record.level()));
            captured.step_diagnostics.push(DiagnosticRecord {
                level: record.level(),
            });
        }
    }

    fn flush(&self) {}
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

impl Trace {
    fn take_step(&self) -> Step {
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let span_ids = std::mem::take(&mut captured.step_span_ids);
        let spans = span_ids
            .into_iter()
            .filter_map(|id| captured.spans.get(&id).cloned())
            .collect();
        let events = std::mem::take(&mut captured.step_events);
        let diagnostics = std::mem::take(&mut captured.step_diagnostics);
        Step {
            spans,
            events,
            diagnostics,
        }
    }

    fn was_entered(&self, span_id: u64) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entered_spans
            .contains(&span_id)
    }

    fn all_lines(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .all_lines
            .clone()
    }
}

#[derive(Default)]
struct FieldMap(BTreeMap<String, String>);

impl tracing::field::Visit for FieldMap {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_u128(&mut self, field: &tracing::field::Field, value: u128) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_i128(&mut self, field: &tracing::field::Field, value: i128) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(
            field.name().to_owned(),
            format!("{value:?}").trim_matches('"').to_owned(),
        );
    }
}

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

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = FieldMap::default();
        attributes.record(&mut fields);
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        captured.next_id += 1;
        let id = captured.next_id;
        let metadata = attributes.metadata();
        let record = SpanRecord {
            id,
            level: *metadata.level(),
            name: metadata.name().to_owned(),
            opening_fields: fields.0.clone(),
            fields: fields.0,
        };
        if metadata.target().starts_with("yard_i18n") {
            captured.all_lines.push(format!(
                "span[{}] {} {:?}",
                record.level, record.name, record.opening_fields
            ));
            captured.step_span_ids.push(id);
        }
        captured.spans.insert(id, record);
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, span: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = FieldMap::default();
        values.record(&mut fields);
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(record) = captured.spans.get_mut(&span.into_u64()) {
            let name = record.name.clone();
            record.fields.extend(fields.0.clone());
            captured
                .all_lines
                .push(format!("span-record {name} {:?}", fields.0));
        }
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let metadata = event.metadata();
        if !metadata.target().starts_with("yard_i18n") {
            return;
        }
        let mut fields = FieldMap::default();
        event.record(&mut fields);
        let message = fields.0.remove("message").unwrap_or_default();
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let span_stack = captured.entered.clone();
        captured.all_lines.push(format!(
            "event[{}] {message} {:?}",
            metadata.level(),
            fields.0
        ));
        captured.step_events.push(EventRecord {
            level: *metadata.level(),
            span_stack,
            message,
            fields: fields.0,
        });
    }

    fn enter(&self, span: &tracing::span::Id) {
        let id = span.into_u64();
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        captured.entered.push(id);
        captured.entered_spans.insert(id);
    }

    fn exit(&self, span: &tracing::span::Id) {
        let id = span.into_u64();
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = captured.entered.iter().rposition(|&open| open == id) {
            captured.entered.remove(pos);
        }
    }
}

fn assert_no_errors(step: &Step) {
    let trace_errors: Vec<_> = step
        .events
        .iter()
        .filter(|event| event.level == tracing::Level::ERROR)
        .collect();
    let diag_errors: Vec<_> = step
        .diagnostics
        .iter()
        .filter(|record| record.level == log::Level::Error)
        .collect();
    assert!(
        trace_errors.is_empty() && diag_errors.is_empty(),
        "unexpected errors: trace={trace_errors:#?}, diagnostics={diag_errors:#?}"
    );
}

fn assert_init_span<'a>(trace: &Trace, step: &'a Step) -> &'a SpanRecord {
    let init_spans: Vec<_> = step
        .spans
        .iter()
        .filter(|span| span.name == "locale-formatter-init")
        .collect();
    assert_eq!(
        init_spans.len(),
        1,
        "expected exactly one locale-formatter-init span on cache miss, got {init_spans:#?}"
    );
    let span = init_spans[0];
    assert_eq!(span.level, tracing::Level::INFO);
    assert!(
        trace.was_entered(span.id),
        "locale-formatter-init span must be entered while building"
    );
    assert!(
        span.opening_fields
            .get("kind")
            .is_some_and(|value| !value.is_empty()),
        "locale-formatter-init must supply opening field `kind`: {:#?}",
        span.opening_fields
    );
    assert!(
        span.opening_fields
            .get("style")
            .is_some_and(|value| !value.is_empty()),
        "locale-formatter-init must supply opening field `style`: {:#?}",
        span.opening_fields
    );
    span
}

fn assert_no_init_span(step: &Step) {
    let init_spans: Vec<_> = step
        .spans
        .iter()
        .filter(|span| span.name == "locale-formatter-init")
        .collect();
    assert!(
        init_spans.is_empty(),
        "cache hit must not open locale-formatter-init, got {init_spans:#?}"
    );
}

fn assert_trace_format_event(step: &Step, expected_hit: bool) {
    let hit_str = if expected_hit { "true" } else { "false" };
    let matches_event = step.events.iter().any(|event| {
        event.level == tracing::Level::TRACE
            && event
                .fields
                .get("kind")
                .is_some_and(|value| !value.is_empty())
            && event.fields.get("hit").map(String::as_str) == Some(hit_str)
    });
    assert!(
        matches_event,
        "expected TRACE formatting event with `kind` and `hit = {hit_str}`, got {:#?}",
        step.events
    );
}

fn assert_only_trace_events(step: &Step) {
    let non_trace: Vec<_> = step
        .events
        .iter()
        .filter(|event| event.level != tracing::Level::TRACE)
        .collect();
    assert!(
        non_trace.is_empty(),
        "cache-hit formatting must log at trace! only, got {non_trace:#?}"
    );
    assert!(
        step.diagnostics.is_empty(),
        "normal formatting must not emit diagnostics, got {:#?}",
        step.diagnostics
    );
}

fn assert_locale_apply_fixed_status<'a>(
    trace: &Trace,
    step: &'a Step,
    expected_status: &str,
) -> &'a SpanRecord {
    let apply_span = step
        .spans
        .iter()
        .find(|span| span.name == "locale-apply")
        .unwrap_or_else(|| panic!("expected locale-apply span, got {:#?}", step.spans));
    assert_eq!(apply_span.level, tracing::Level::INFO);
    assert!(trace.was_entered(apply_span.id));
    assert!(
        !apply_span.opening_fields.contains_key("requested")
            && !apply_span.fields.contains_key("requested"),
        "locale-apply must no longer log the raw `requested` tag: opening={:#?}, all={:#?}",
        apply_span.opening_fields,
        apply_span.fields
    );
    assert_eq!(
        apply_span.opening_fields.get("status").map(String::as_str),
        Some(expected_status),
        "locale-apply must log fixed opening `status = {expected_status:?}`: {:#?}",
        apply_span.opening_fields
    );
    assert!(
        step.events.iter().any(|event| {
            event.span_stack.contains(&apply_span.id)
                && event.level == tracing::Level::DEBUG
                && event.message == "applied"
        }),
        "expected debug!(\"applied\") inside locale-apply, got {:#?}",
        step.events
    );
    apply_span
}

#[gpui::test]
fn logging_covers_formatter_init_trace_fallback_warnings_and_privacy(cx: &mut TestAppContext) {
    let _guard = lock_logging();

    let trace = Trace::default();
    *ACTIVE_CAPTURE.lock().unwrap_or_else(|e| e.into_inner()) = Some(trace.0.clone());

    let dir = TempDir::new();
    let path = dir.path().join("settings.json");
    fs::write(&path, "{}").unwrap();

    // Planted values that must NEVER appear in any span field, trace event, or diagnostic log.
    let planted_int: i64 = 987_654_321;
    let planted_dec: Decimal = "7654321.75".parse().unwrap();
    let planted_date = NaiveDate::from_ymd_opt(2037, 11, 19).unwrap();
    let planted_time = NaiveTime::from_hms_opt(23, 47, 53).unwrap();
    let planted_dt = planted_date.and_time(planted_time);
    let reference = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let planted_items = ["SENTINEL_ALPHA", "SENTINEL_BETA", "SENTINEL_GAMMA"];

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();

        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, path);
            init(cx);
            set_system_locale_for_tests(cx, None);
            register(cx, "app", "en", r#"{"hello": "Hello"}"#).unwrap();
            register(cx, "app", "vi", r#"{"hello": "Xin chào"}"#).unwrap();
        });
        let _ = trace.take_step();

        // 1. Number: miss opens locale-formatter-init{kind, style} and traces hit = false;
        //    repeat opens no init span and traces hit = true.
        cx.read(|cx| {
            assert_eq!(format_number(cx, planted_int).as_str(), "987,654,321");
        });
        let step = trace.take_step();
        let num_span = assert_init_span(&trace, &step);
        assert_trace_format_event(&step, false);
        assert_no_errors(&step);
        assert!(step.diagnostics.is_empty());

        cx.read(|cx| {
            assert_eq!(
                format_number(cx, planted_dec.clone()).as_str(),
                "7,654,321.75"
            );
        });
        let step = trace.take_step();
        assert_no_init_span(&step);
        assert_trace_format_event(&step, true);
        assert_only_trace_events(&step);

        // 2. Date: distinct lengths open distinct styles in locale-formatter-init; repeat hits cache.
        cx.read(|cx| {
            let _ = format_date(cx, planted_date, DateLength::Short);
        });
        let step = trace.take_step();
        let short_style = assert_init_span(&trace, &step).opening_fields["style"].clone();
        assert_trace_format_event(&step, false);
        assert_no_errors(&step);

        cx.read(|cx| {
            let _ = format_date(cx, planted_date, DateLength::Long);
        });
        let step = trace.take_step();
        let long_style = assert_init_span(&trace, &step).opening_fields["style"].clone();
        assert_ne!(
            short_style, long_style,
            "Short and Long dates must record distinct `style` fields"
        );
        assert_trace_format_event(&step, false);
        assert_no_errors(&step);

        cx.read(|cx| {
            let _ = format_date(cx, planted_date, DateLength::Short);
        });
        let step = trace.take_step();
        assert_no_init_span(&step);
        assert_trace_format_event(&step, true);
        assert_only_trace_events(&step);

        // 3. Time, DateTime, Relative, RelativeAmount, and List: miss then hit.
        cx.read(|cx| {
            let _ = format_time(cx, planted_time, TimeLength::Medium);
        });
        let step = trace.take_step();
        let _ = assert_init_span(&trace, &step);
        assert_trace_format_event(&step, false);
        assert_no_errors(&step);

        cx.read(|cx| {
            let _ = format_time(cx, planted_time, TimeLength::Medium);
        });
        let step = trace.take_step();
        assert_no_init_span(&step);
        assert_trace_format_event(&step, true);
        assert_only_trace_events(&step);

        cx.read(|cx| {
            let _ = format_date_time(cx, planted_dt, DateLength::Medium);
        });
        let step = trace.take_step();
        let _ = assert_init_span(&trace, &step);
        assert_trace_format_event(&step, false);
        assert_no_errors(&step);

        cx.read(|cx| {
            let _ = format_relative(cx, reference - Duration::from_secs(17 * 60), reference);
        });
        let step = trace.take_step();
        let _ = assert_init_span(&trace, &step);
        assert_trace_format_event(&step, false);
        assert_no_errors(&step);

        cx.read(|cx| {
            let _ = format_relative_amount(cx, -19, RelativeUnit::Month);
        });
        let step = trace.take_step();
        let _ = assert_init_span(&trace, &step);
        assert_trace_format_event(&step, false);
        assert_no_errors(&step);

        cx.read(|cx| {
            assert_eq!(
                format_list(cx, &planted_items).as_str(),
                "SENTINEL_ALPHA, SENTINEL_BETA, and SENTINEL_GAMMA"
            );
        });
        let step = trace.take_step();
        let list_span = assert_init_span(&trace, &step);
        assert_ne!(
            num_span.opening_fields["kind"], list_span.opening_fields["kind"],
            "number and list formatters must report distinct `kind` fields"
        );
        assert_trace_format_event(&step, false);
        assert_no_errors(&step);

        cx.read(|cx| {
            let _ = format_list(cx, &planted_items);
        });
        let step = trace.take_step();
        assert_no_init_span(&step);
        assert_trace_format_event(&step, true);
        assert_only_trace_events(&step);

        // 4. Language change (`en` -> `vi`) logs fixed status in `locale-apply` and rebuilds on next format.
        let task =
            cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!("vi")));
        let outcome = settle(cx, task);
        assert_eq!(outcome, WriteOutcome::Written);
        cx.read(|cx| assert_eq!(locale(cx).as_str(), "vi"));
        let step = trace.take_step();
        let _ = assert_locale_apply_fixed_status(&trace, &step, "matched");
        assert_no_errors(&step);

        cx.read(|cx| {
            assert_eq!(format_number(cx, planted_int).as_str(), "987.654.321");
        });
        let step = trace.take_step();
        let _ = assert_init_span(&trace, &step);
        assert_trace_format_event(&step, false);
        assert_no_errors(&step);

        cx.read(|cx| {
            assert_eq!(
                format_number(cx, planted_dec.clone()).as_str(),
                "7.654.321,75"
            );
        });
        let step = trace.take_step();
        assert_no_init_span(&step);
        assert_trace_format_event(&step, true);
        assert_only_trace_events(&step);

        // 5. Failing provider: exactly one WARN per (language, kind) even across multiple styles
        //    and repeated calls, and zero ERRORs.
        cx.update(|cx| {
            set_formatter_provider_failure_for_tests(cx, Some(Box::new(|_, _| true)));
        });
        let _ = trace.take_step();

        // First date call in `vi` (Short): plain ISO + 1 diagnostic WARN.
        cx.read(|cx| {
            assert_eq!(
                format_date(cx, planted_date, DateLength::Short).as_str(),
                "2037-11-19"
            );
        });
        let step = trace.take_step();
        let _ = assert_init_span(&trace, &step);
        let diag_warns = step
            .diagnostics
            .iter()
            .filter(|record| record.level == log::Level::Warn)
            .count();
        assert_eq!(
            diag_warns, 1,
            "first fallback for (vi, date) must emit exactly one diagnostic WARN: {:#?}",
            step.diagnostics
        );
        assert_no_errors(&step);

        // Repeating Short, plus building Medium and Long for the SAME (vi, date) emits 0 new WARNs.
        cx.read(|cx| {
            assert_eq!(
                format_date(cx, planted_date, DateLength::Short).as_str(),
                "2037-11-19"
            );
            assert_eq!(
                format_date(cx, planted_date, DateLength::Medium).as_str(),
                "2037-11-19"
            );
            assert_eq!(
                format_date(cx, planted_date, DateLength::Long).as_str(),
                "2037-11-19"
            );
        });
        let step = trace.take_step();
        let diag_warns = step
            .diagnostics
            .iter()
            .filter(|record| record.level == log::Level::Warn)
            .count();
        assert_eq!(
            diag_warns, 0,
            "subsequent date calls and styles under (vi, date) must not emit another WARN: {:#?}",
            step.diagnostics
        );
        assert_no_errors(&step);

        // Different kind (number) under `vi` emits 1 WARN, then 0 on repeat.
        cx.read(|cx| {
            assert_eq!(format_number(cx, planted_int).as_str(), "987654321");
            assert_eq!(
                format_number(cx, planted_dec.clone()).as_str(),
                "7654321.75"
            );
        });
        let step = trace.take_step();
        let diag_warns = step
            .diagnostics
            .iter()
            .filter(|record| record.level == log::Level::Warn)
            .count();
        assert_eq!(
            diag_warns, 1,
            "fallback for (vi, number) must emit exactly one diagnostic WARN: {:#?}",
            step.diagnostics
        );
        assert_no_errors(&step);

        // Switching to `en` gives one fresh WARN for (en, date), and 0 on further styles.
        let task =
            cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!("en")));
        let outcome = settle(cx, task);
        assert_eq!(outcome, WriteOutcome::Written);
        let _ = trace.take_step();

        cx.read(|cx| {
            assert_eq!(
                format_date(cx, planted_date, DateLength::Short).as_str(),
                "2037-11-19"
            );
            assert_eq!(
                format_date(cx, planted_date, DateLength::Long).as_str(),
                "2037-11-19"
            );
        });
        let step = trace.take_step();
        let diag_warns = step
            .diagnostics
            .iter()
            .filter(|record| record.level == log::Level::Warn)
            .count();
        assert_eq!(
            diag_warns, 1,
            "fallback for (en, date) after language switch must emit one fresh WARN: {:#?}",
            step.diagnostics
        );
        assert_no_errors(&step);

        cx.update(|cx| {
            set_formatter_provider_failure_for_tests(cx, None);
        });
        let _ = trace.take_step();

        // 6. `locale-apply` with planted configured and system tags logs fixed status and never
        //    leaks the raw tag (including in the deferred "no catalog" notice).
        let task = cx.update(|cx| {
            yard_settings::write_value(cx, "language", "locale", json!("vi-x-sntl99"))
        });
        let outcome = settle(cx, task);
        assert_eq!(outcome, WriteOutcome::Written);
        cx.read(|cx| assert_eq!(locale(cx).as_str(), "vi"));
        let step = trace.take_step();
        let _ = assert_locale_apply_fixed_status(&trace, &step, "matched");
        assert_no_errors(&step);

        let task = cx.update(|cx| {
            yard_settings::write_value(cx, "language", "locale", json!("fr-x-secret42"))
        });
        let outcome = settle(cx, task);
        assert_eq!(outcome, WriteOutcome::Written);
        cx.read(|cx| assert_eq!(locale(cx).as_str(), "en"));
        let step = trace.take_step();
        let _ = assert_locale_apply_fixed_status(&trace, &step, "fallback");
        assert!(
            step.events
                .iter()
                .filter(|event| event.level == tracing::Level::INFO)
                .all(|event| !event.fields.contains_key("requested")),
            "deferred no-catalog info! must not log raw `requested`: {:#?}",
            step.events
        );
        assert_no_errors(&step);

        let task = cx.update(|cx| {
            yard_settings::write_value(cx, "language", "locale", json!("not-a-tag-SECRET77"))
        });
        let outcome = settle(cx, task);
        assert_eq!(outcome, WriteOutcome::Written);
        let step = trace.take_step();
        let apply_span = step
            .spans
            .iter()
            .find(|span| span.name == "locale-apply")
            .unwrap_or_else(|| panic!("expected locale-apply span, got {:#?}", step.spans));
        assert!(
            !apply_span.opening_fields.contains_key("requested")
                && !apply_span.fields.contains_key("requested"),
            "locale-apply must not log raw invalid tag: {:#?}",
            apply_span.opening_fields
        );
        let invalid_status = apply_span.opening_fields.get("status").map(String::as_str);
        assert!(
            matches!(invalid_status, Some("invalid" | "fallback")),
            "invalid configured tag must log a fixed status, got {invalid_status:?}"
        );
        assert_no_errors(&step);

        // Reset setting to Follow system with a planted unsupported system tag.
        let task =
            cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!(null)));
        let outcome = settle(cx, task);
        assert_eq!(outcome, WriteOutcome::Written);
        let step = trace.take_step();
        let _ = assert_locale_apply_fixed_status(&trace, &step, "default");
        assert_no_errors(&step);

        cx.update(|cx| set_system_locale_for_tests(cx, Some("xx-x-spriv88")));
        cx.run_until_parked();
        let step = trace.take_step();
        let _ = assert_locale_apply_fixed_status(&trace, &step, "fallback");
        assert_no_errors(&step);

        // Reset system locale to None -> default status.
        cx.update(|cx| set_system_locale_for_tests(cx, None));
        cx.run_until_parked();
        let step = trace.take_step();
        let _ = assert_locale_apply_fixed_status(&trace, &step, "default");
        assert_no_errors(&step);
    });

    // 7. Privacy sweep across every span, trace event, and diagnostic line emitted during the run.
    let all_lines = trace.all_lines();
    let forbidden = [
        // Planted numeric inputs and formatted outputs
        "987654321",
        "987,654,321",
        "987.654.321",
        "7654321",
        "7,654,321",
        "7.654.321",
        // Planted dates, times, and formatted outputs
        "2037",
        "2037-11-19",
        "Nov 19",
        "November 19",
        "tháng 11",
        "thg 11",
        "23:47",
        "11:47",
        "47:53",
        // Planted list items and results
        "SENTINEL_ALPHA",
        "SENTINEL_BETA",
        "SENTINEL_GAMMA",
        // Planted relative time outputs
        "17 minutes",
        "17 phút",
        "19 months",
        "19 tháng",
        // Planted configured and system tags
        "fr-x-secret42",
        "secret42",
        "vi-x-sntl99",
        "sntl99",
        "SECRET77",
        "xx-x-spriv88",
        "spriv88",
    ];
    for line in &all_lines {
        for sentinel in forbidden {
            assert!(
                !line.contains(sentinel),
                "sensitive value or tag {sentinel:?} leaked into log line: {line:?}"
            );
        }
    }

    *ACTIVE_CAPTURE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let captured = trace.0.lock().unwrap_or_else(|e| e.into_inner());
    assert!(
        captured.entered.is_empty(),
        "every entered span must be exited before shutdown, remaining: {:?}",
        captured.entered
    );
}

struct PrivacyLookupView {
    active_locale: SharedString,
    found: SharedString,
    missing: SharedString,
}

impl Render for PrivacyLookupView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.active_locale = locale(cx);
        self.found = t(cx, "app.hello");
        self.missing = t(cx, "app.missing_on_redraw");
        let _ = t(cx, "app.missing_on_redraw");
        div().child(self.found.clone())
    }
}

struct PrivacyRootView {
    child: Entity<PrivacyLookupView>,
}

impl Render for PrivacyRootView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            self.child
                .clone()
                .cached(StyleRefinement::default().size_full()),
        )
    }
}

#[gpui::test]
fn privacy_through_lookups_hides_private_use_active_tag_in_listener_and_redraw(
    cx: &mut TestAppContext,
) {
    let _guard = lock_logging();
    *ACTIVE_CAPTURE.lock().unwrap_or_else(|e| e.into_inner()) = None;

    let dir = TempDir::new();
    let path = dir.path().join("settings.json");
    fs::write(&path, "{}").unwrap();

    // Register the exact private-use catalog before opening the privacy capture
    // (`catalog-register` logs artifact identity, a separate operation).
    let listener_records = Rc::new(RefCell::new(Vec::<(String, String, String, String)>::new()));
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, path);
        init(cx);
        set_system_locale_for_tests(cx, None);
        register(
            cx,
            "app",
            "en",
            r#"{"hello": "Hello", "only_en": "Only English"}"#,
        )
        .unwrap();
        register(cx, "app", "vi-x-sntl99", r#"{"hello": "Xin chào riêng"}"#).unwrap();

        let listener_records = listener_records.clone();
        on_locale_change(cx, move |cx| {
            let hit = t(cx, "app.hello");
            let fallback_miss = t(cx, "app.only_en");
            let _ = t(cx, "app.only_en");
            let nowhere_miss = t(cx, "app.missing_in_listener");
            let _ = t(cx, "app.missing_in_listener");
            listener_records.borrow_mut().push((
                locale(cx).to_string(),
                hit.to_string(),
                fallback_miss.to_string(),
                nowhere_miss.to_string(),
            ));
        });
    });

    let window = cx.add_window(|_, cx| PrivacyRootView {
        child: cx.new(|_| PrivacyLookupView {
            active_locale: SharedString::default(),
            found: SharedString::default(),
            missing: SharedString::default(),
        }),
    });
    let view = cx.read(|cx| window.read(cx).unwrap().child.clone());
    cx.read(|cx| {
        assert_eq!(view.read(cx).active_locale.as_str(), "en");
        assert_eq!(view.read(cx).found.as_str(), "Hello");
    });

    let trace = Trace::default();
    *ACTIVE_CAPTURE.lock().unwrap_or_else(|e| e.into_inner()) = Some(trace.0.clone());

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();

        let task = cx.update(|cx| {
            yard_settings::write_value(cx, "language", "locale", json!("vi-x-sntl99"))
        });
        let outcome = {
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
        };
        assert_eq!(outcome, WriteOutcome::Written);

        cx.read(|cx| {
            assert_eq!(locale(cx).as_str(), "vi-x-sntl99");
            assert_eq!(view.read(cx).active_locale.as_str(), "vi-x-sntl99");
            assert_eq!(view.read(cx).found.as_str(), "Xin chào riêng");
            assert_eq!(view.read(cx).missing.as_str(), "app.missing_on_redraw");
        });
        assert_eq!(
            *listener_records.borrow(),
            [(
                "vi-x-sntl99".to_owned(),
                "Xin chào riêng".to_owned(),
                "Only English".to_owned(),
                "app.missing_in_listener".to_owned(),
            )]
        );

        let step = trace.take_step();
        let _ = assert_locale_apply_fixed_status(&trace, &step, "matched");
        assert!(
            step.events
                .iter()
                .any(|event| event.level == tracing::Level::TRACE && event.message == "translated"),
            "expected successful `t` trace event during locale change and redraw: {:#?}",
            step.events
        );
        assert!(
            step.events.iter().any(|event| {
                event.level == tracing::Level::WARN && event.message == "missing translation"
            }),
            "expected missing `t` trace warning during locale change and redraw: {:#?}",
            step.events
        );
        assert!(
            step.diagnostics
                .iter()
                .any(|record| record.level == log::Level::Warn),
            "expected missing `t` diagnostic warning during locale change and redraw: {:#?}",
            step.diagnostics
        );
        assert_no_errors(&step);
    });

    let all_lines = trace.all_lines();
    assert!(!all_lines.is_empty());
    for line in &all_lines {
        let lower = line.to_lowercase();
        for sentinel in ["vi-x-sntl99", "sntl99"] {
            assert!(
                !lower.contains(sentinel),
                "active private-use tag {sentinel:?} leaked into log line: {line:?}"
            );
        }
    }

    *ACTIVE_CAPTURE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let captured = trace.0.lock().unwrap_or_else(|e| e.into_inner());
    assert!(
        captured.entered.is_empty(),
        "every entered span must exit cleanly: {:?}",
        captured.entered
    );
}

#[gpui::test]
fn pre_init_format_number_logs_uncached_builds_then_miss_and_hit_after_init(
    cx: &mut TestAppContext,
) {
    let _guard = lock_logging();

    let trace = Trace::default();
    *ACTIVE_CAPTURE.lock().unwrap_or_else(|e| e.into_inner()) = Some(trace.0.clone());

    let dir = TempDir::new();
    let path = dir.path().join("settings.json");
    fs::write(&path, "{}").unwrap();

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();

        cx.read(|cx| {
            assert_eq!(format_number(cx, 1_234).as_str(), "1,234");
        });
        let step = trace.take_step();
        let _ = assert_init_span(&trace, &step);
        assert_trace_format_event(&step, false);
        assert_no_errors(&step);
        assert!(step.diagnostics.is_empty());

        cx.read(|cx| {
            assert_eq!(format_number(cx, 5_678).as_str(), "5,678");
        });
        let step = trace.take_step();
        let _ = assert_init_span(&trace, &step);
        assert_trace_format_event(&step, false);
        assert_no_errors(&step);
        assert!(step.diagnostics.is_empty());

        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, path);
            init(cx);
            set_system_locale_for_tests(cx, None);
        });
        let init_step = trace.take_step();
        assert_no_errors(&init_step);

        cx.read(|cx| {
            assert_eq!(format_number(cx, 3_456).as_str(), "3,456");
        });
        let step = trace.take_step();
        let _ = assert_init_span(&trace, &step);
        assert_trace_format_event(&step, false);
        assert_no_errors(&step);
        assert!(step.diagnostics.is_empty());

        cx.read(|cx| {
            assert_eq!(format_number(cx, 7_890).as_str(), "7,890");
        });
        let step = trace.take_step();
        assert_no_init_span(&step);
        assert_trace_format_event(&step, true);
        assert_only_trace_events(&step);
    });

    for line in trace.all_lines() {
        for sentinel in [
            "1234", "1,234", "5678", "5,678", "3456", "3,456", "7890", "7,890",
        ] {
            assert!(
                !line.contains(sentinel),
                "formatted value {sentinel:?} leaked into log line: {line:?}"
            );
        }
    }

    *ACTIVE_CAPTURE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let captured = trace.0.lock().unwrap_or_else(|e| e.into_inner());
    assert!(
        captured.entered.is_empty(),
        "every entered span must exit cleanly: {:?}",
        captured.entered
    );
}

#[gpui::test]
fn locale_apply_logs_deferred_fallback_event_and_invalid_status(cx: &mut TestAppContext) {
    let _guard = lock_logging();

    let trace = Trace::default();
    *ACTIVE_CAPTURE.lock().unwrap_or_else(|e| e.into_inner()) = Some(trace.0.clone());

    let dir = TempDir::new();
    let path = dir.path().join("settings.json");
    fs::write(&path, "{}").unwrap();

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();

        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, path);
            init(cx);
            set_system_locale_for_tests(cx, None);
            register(cx, "app", "en", r#"{"hello": "Hello"}"#).unwrap();
            register(cx, "app", "vi", r#"{"hello": "Xin chào"}"#).unwrap();
        });
        let _ = trace.take_step();

        // 1. Unsupported valid tag: deferred no-catalog INFO event must exist inside
        //    `locale-apply` with `status = "fallback"` and `source = "setting"`.
        let task = cx.update(|cx| {
            yard_settings::write_value(cx, "language", "locale", json!("fr-x-secret91"))
        });
        let outcome = settle(cx, task);
        assert_eq!(outcome, WriteOutcome::Written);
        cx.read(|cx| assert_eq!(locale(cx).as_str(), "en"));

        let step = trace.take_step();
        let apply_span = assert_locale_apply_fixed_status(&trace, &step, "fallback");
        assert_eq!(
            apply_span.opening_fields.get("source").map(String::as_str),
            Some("setting")
        );
        let fallback_notices: Vec<_> = step
            .events
            .iter()
            .filter(|event| {
                event.level == tracing::Level::INFO
                    && event.span_stack.contains(&apply_span.id)
                    && event.fields.get("status").map(String::as_str) == Some("fallback")
                    && event.fields.get("source").map(String::as_str) == Some("setting")
            })
            .collect();
        assert_eq!(
            fallback_notices.len(),
            1,
            "expected one deferred no-catalog INFO event with status=fallback and source=setting inside locale-apply, got {:#?}",
            step.events
        );
        assert!(
            !fallback_notices[0].fields.contains_key("requested")
                && !fallback_notices[0].fields.contains_key("resolved"),
            "deferred no-catalog event must not log raw tags: {:#?}",
            fallback_notices[0]
        );
        assert_no_errors(&step);

        // 2. Malformed tag: `locale-apply` must record `status = "invalid"` and `source = "setting"`.
        let task = cx.update(|cx| {
            yard_settings::write_value(cx, "language", "locale", json!("bad!tag-SECRET92"))
        });
        let outcome = settle(cx, task);
        assert_eq!(outcome, WriteOutcome::Written);
        cx.read(|cx| assert_eq!(locale(cx).as_str(), "en"));

        let step = trace.take_step();
        let invalid_span = assert_locale_apply_fixed_status(&trace, &step, "invalid");
        assert_eq!(
            invalid_span
                .opening_fields
                .get("source")
                .map(String::as_str),
            Some("setting")
        );
        assert!(
            !invalid_span.opening_fields.contains_key("resolved")
                && !invalid_span.fields.contains_key("resolved"),
            "locale-apply must not log `resolved`: {:#?}",
            invalid_span
        );
        assert_no_errors(&step);
    });

    for line in trace.all_lines() {
        for sentinel in ["fr-x-secret91", "secret91", "bad!tag-SECRET92", "SECRET92"] {
            assert!(
                !line.contains(sentinel),
                "configured tag {sentinel:?} leaked into log line: {line:?}"
            );
        }
    }

    *ACTIVE_CAPTURE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let captured = trace.0.lock().unwrap_or_else(|e| e.into_inner());
    assert!(
        captured.entered.is_empty(),
        "every entered span must exit cleanly: {:?}",
        captured.entered
    );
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
