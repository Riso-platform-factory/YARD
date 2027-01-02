//! Lifecycle trace, diagnostic log, and privacy tests for the spellcheck
//! context menu (#78 part C): verifies `spellcheck-suggest{backend}` and
//! `spellcheck-word{action}` groups when opened and activated through
//! `TextInput`, `TextArea`, and `TextField`, and asserts that no planted
//! text, word, suggestion, or learned word ever appears in any trace or
//! diagnostic line.
//!
//! Captures worker-thread work across all threads and drops each app before release.
//!
//! Assumed API and seams are documented in `support/spellcheck_menu.rs`.

#[allow(dead_code)]
#[path = "support/spellcheck_menu.rs"]
mod support;

use gpui::{TestAppContext, TestDispatcher};
use std::{collections::BTreeMap, fs};
use support::*;
use tempfile::TempDir;
use tracing::Level;
yard_log_capture::install_before_main!();
use yard_ui::{Spellcheck, SpellcheckBackend, TextArea, TextField, TextInput};

const CANARY_CONTEXT: &str = "menucanaryctx10a1";
const CANARY_INPUT_TYPO: &str = "menucanaryinput21b2";
const CANARY_AREA_TYPO: &str = "menucanaryarea32c3";
const CANARY_FIELD_TYPO: &str = "menucanaryfield43d4";
const CANARY_SUGGEST_ONE: &str = "menucanarysugone54e5";
const CANARY_SUGGEST_TWO: &str = "menucanarysugtwo65f6";
const CANARY_IGNORED: &str = "menucanaryign76a7";
const CANARY_LEARNED: &str = "menucanarylrn87b8";
const CANARY_FAILED_LEARN: &str = "menucanaryfail98c9";
const CANARY_STALE: &str = "menucanarystale09d0";

const ALL_CANARIES: [&str; 10] = [
    CANARY_CONTEXT,
    CANARY_INPUT_TYPO,
    CANARY_AREA_TYPO,
    CANARY_FIELD_TYPO,
    CANARY_SUGGEST_ONE,
    CANARY_SUGGEST_TWO,
    CANARY_IGNORED,
    CANARY_LEARNED,
    CANARY_FAILED_LEARN,
    CANARY_STALE,
];

#[derive(Clone, Debug, Default)]
struct Fields {
    values: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    name: String,
    #[allow(dead_code)]
    target: String,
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
    target: String,
    level: Level,
    stack: Vec<u64>,
    fields: Fields,
}

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    target: String,
    level: log::Level,
    #[allow(dead_code)]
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

    fn ui_warn_or_error_events(&self) -> Vec<&EventRecord> {
        self.events
            .iter()
            .filter(|event| {
                event.target.starts_with("yard_ui")
                    && matches!(event.level, Level::WARN | Level::ERROR)
            })
            .collect()
    }

    fn ui_warn_or_error_diagnostics(&self) -> Vec<&DiagnosticRecord> {
        self.diagnostics
            .iter()
            .filter(|record| {
                record.target.starts_with("yard_ui")
                    && matches!(record.level, log::Level::Warn | log::Level::Error)
            })
            .collect()
    }

    fn assert_no_canaries(&self) {
        let dump = format!(
            "SPANS: {:?}\nEVENTS: {:?}\nDIAGNOSTICS: {:?}",
            self.spans, self.events, self.diagnostics
        );
        for canary in ALL_CANARIES {
            assert!(
                !dump.contains(canary),
                "planted user content or suggestion {canary:?} leaked into logs:\n{dump}"
            );
        }
    }

    fn assert_no_warn_or_error(&self) {
        let bad_events = self.ui_warn_or_error_events();
        assert!(
            bad_events.is_empty(),
            "unexpected WARN/ERROR tracing events: {bad_events:#?}"
        );
        let bad_diags = self.ui_warn_or_error_diagnostics();
        assert!(
            bad_diags.is_empty(),
            "unexpected WARN/ERROR diagnostic logs: {bad_diags:#?}"
        );
    }
}

fn canary_backend() -> SpellcheckBackend {
    let backend = memory(&["en-US"]);
    backend.misspell(
        "en-US",
        CANARY_INPUT_TYPO,
        &[CANARY_SUGGEST_ONE, CANARY_SUGGEST_TWO],
    );
    backend.misspell("en-US", CANARY_AREA_TYPO, &[CANARY_SUGGEST_ONE]);
    backend.misspell("en-US", CANARY_FIELD_TYPO, &[CANARY_SUGGEST_TWO]);
    backend.misspell("en-US", CANARY_IGNORED, &[CANARY_SUGGEST_ONE]);
    backend.misspell("en-US", CANARY_LEARNED, &[CANARY_SUGGEST_TWO]);
    backend.misspell("en-US", CANARY_FAILED_LEARN, &[CANARY_SUGGEST_ONE]);
    backend.misspell("en-US", CANARY_STALE, &[CANARY_SUGGEST_TWO]);
    backend
}

fn has_count_field(fields: &Fields) -> bool {
    fields
        .values
        .iter()
        .any(|(key, value)| key != "message" && value.trim().parse::<u64>().is_ok())
}

#[test]
fn menu_suggestions_and_replacement_log_suggest_group_and_hide_all_words_and_suggestions() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let since = std::cell::Cell::new(0);
        let backend = canary_backend();

        // 1. TextInput: open on misspelled word, choose suggestion, and open on correct word.
        {
            let mut cx = TestAppContext::build(TestDispatcher::new(0), None);
            let mut h = MenuHarness::open(&mut cx, backend.clone(), |window, cx| {
                TextInput::new(window, cx).spellcheck(language("en-US"))
            });
            let input = h.entity.clone();
            h.focus_editor();
            wait_for_input_ready(&mut h, "en-US");

            let text = format!("{CANARY_CONTEXT} {CANARY_INPUT_TYPO}");
            h.update(|e, _, cx| e.set_text(text.clone(), cx));
            advance_for_check(&mut h.view);
            wait_until_visual(&mut h.view, "TextInput canary underline", |view| {
                wavy_underlines(view).len() == 1
            });

            let pt = input_word_point(&mut h.view, &input, "editor-host", CANARY_INPUT_TYPO);
            h.right_click(pt);
            h.wait_for_menu_items("TextInput canary suggestion", |items| {
                items
                    .first()
                    .is_some_and(|row| row.label == CANARY_SUGGEST_ONE)
            });
            h.click_menu_item(CANARY_SUGGEST_ONE);
            h.assert_menu_closed();
            assert_eq!(
                h.read(|e| e.text().to_owned()),
                format!("{CANARY_CONTEXT} {CANARY_SUGGEST_ONE}")
            );

            // Opening menu on a correct word must not open a new spellcheck-suggest group.
            let ok_pt = input_word_point(&mut h.view, &input, "editor-host", CANARY_CONTEXT);
            h.right_click(ok_pt);
            h.assert_default_items_only("correct canary word");
            h.close_menu();
            settle_visual(&mut h.view);
        }

        // 2. TextArea: keyboard menu on misspelled word + choose suggestion.
        {
            let mut cx = TestAppContext::build(TestDispatcher::new(1), None);
            let mut h = MenuHarness::open(&mut cx, backend.clone(), |window, cx| {
                TextArea::new(window, cx)
                    .rows(2)
                    .spellcheck(language("en-US"))
            });
            let area = h.entity.clone();
            h.focus_editor();
            wait_for_area_ready(&mut h, "en-US");

            let text = format!("{CANARY_CONTEXT}\n{CANARY_AREA_TYPO}");
            h.update(|e, _, cx| e.set_text(text.clone(), cx));
            advance_for_check(&mut h.view);
            wait_until_visual(&mut h.view, "TextArea canary underline", |view| {
                wavy_underlines(view).len() == 1
            });

            let mid = word_middle_utf16(&text, CANARY_AREA_TYPO);
            set_area_selection(&mut h.view, &area, mid..mid);
            h.draw();
            h.open_via_keyboard();
            h.wait_for_menu_items("TextArea canary suggestion", |items| {
                items
                    .first()
                    .is_some_and(|row| row.label == CANARY_SUGGEST_ONE)
            });
            h.run_menu_item_by_keyboard(CANARY_SUGGEST_ONE);
            h.assert_menu_closed();
            settle_visual(&mut h.view);
        }

        // 3. TextField: pointer menu on misspelled word + choose suggestion + Spellcheck::Off.
        {
            let mut cx = TestAppContext::build(TestDispatcher::new(2), None);
            let mut h = MenuHarness::open(&mut cx, backend.clone(), |window, cx| {
                TextField::new(window, cx)
                    .label("Note")
                    .spellcheck(language("en-US"))
            });
            let inner = h.read(|f| f.input().clone());
            h.focus_editor();
            wait_for_field_ready(&mut h, "en-US");

            h.update(|e, _, cx| e.set_text(CANARY_FIELD_TYPO, cx));
            advance_for_check(&mut h.view);
            wait_until_visual(&mut h.view, "TextField canary underline", |view| {
                wavy_underlines(view).len() == 1
            });

            let pt = input_word_point(&mut h.view, &inner, "text-field-box", CANARY_FIELD_TYPO);
            h.right_click(pt);
            h.wait_for_menu_items("TextField canary suggestion", |items| {
                items
                    .first()
                    .is_some_and(|row| row.label == CANARY_SUGGEST_TWO)
            });
            h.click_menu_item(CANARY_SUGGEST_TWO);
            h.assert_menu_closed();

            h.update(|e, _, cx| e.set_spellcheck(Spellcheck::Off, cx));
            h.draw();
            h.open_via_keyboard();
            h.assert_default_items_only("TextField Off");
            h.close_menu();
            settle_visual(&mut h.view);
        }

        let captured = {
            let captured = snapshot(trace, since.get());
            since.set(mark(trace));
            captured
        };
        let suggests = captured.groups("spellcheck-suggest");
        assert_eq!(
            suggests.len(),
            3,
            "expected exactly 3 spellcheck-suggest groups (one per misspelled menu open, none on correct/Off): {suggests:#?}"
        );
        for span in &suggests {
            assert_eq!(span.level, Level::INFO);
            assert!(
                span.entered,
                "spellcheck-suggest must be entered while running"
            );
            assert_eq!(span.field("backend"), Some("memory"));
            let debug_events: Vec<_> = captured
                .events_in(span)
                .into_iter()
                .filter(|e| e.level == Level::DEBUG)
                .collect();
            assert!(
                !debug_events.is_empty(),
                "spellcheck-suggest must log a DEBUG step inside the group"
            );
            assert!(
                debug_events.iter().any(|e| has_count_field(&e.fields)),
                "spellcheck-suggest DEBUG event must record counts only: {debug_events:#?}"
            );
        }

        let menu_runs = captured.groups("menu-run");
        assert_eq!(menu_runs.len(), 3, "three suggestion activations");
        for run in &menu_runs {
            assert!(
                run.field("item")
                    .is_some_and(|v| v.parse::<usize>().is_ok()),
                "menu-run must log numeric item index, never the suggestion label: {run:#?}"
            );
        }

        captured.assert_no_warn_or_error();
        captured.assert_no_canaries();
        trace.assert_absent(&ALL_CANARIES, "spellcheck privacy");
    });
}

#[test]
fn ignore_learn_and_stale_menu_actions_log_word_groups_and_hide_planted_words() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let since = std::cell::Cell::new(0);
        let backend = canary_backend();

        {
            let mut cx = TestAppContext::build(TestDispatcher::new(3), None);
            let mut h = MenuHarness::open(&mut cx, backend.clone(), |window, cx| {
                TextInput::new(window, cx).spellcheck(language("en-US"))
            });
            let input = h.entity.clone();
            h.focus_editor();
            wait_for_input_ready(&mut h, "en-US");

            let text = format!("{CANARY_IGNORED} {CANARY_LEARNED} {CANARY_STALE}");
            h.update(|e, _, cx| e.set_text(text.clone(), cx));
            advance_for_check(&mut h.view);
            wait_until_visual(&mut h.view, "three canary underlines", |view| {
                wavy_underlines(view).len() == 3
            });

            // 1. Ignore via menu -> opens spellcheck-word{action = "ignore"}.
            let ign_pt = input_word_point(&mut h.view, &input, "editor-host", CANARY_IGNORED);
            h.right_click(ign_pt);
            h.wait_for_menu_items("Ignore row", |items| {
                items.iter().any(|i| i.label == "Ignore")
            });
            h.click_menu_item("Ignore");
            wait_until_visual(&mut h.view, "ignored underline removed", |view| {
                wavy_underlines(view).len() == 2
            });

            // 2. Learn via menu -> opens spellcheck-word{action = "learn"}.
            let lrn_pt = input_word_point(&mut h.view, &input, "editor-host", CANARY_LEARNED);
            h.right_click(lrn_pt);
            h.wait_for_menu_items("Learn row", |items| {
                items.iter().any(|i| i.label == "Learn in this app")
            });
            h.click_menu_item("Learn in this app");
            wait_until_visual(&mut h.view, "learned underline removed", |view| {
                wavy_underlines(view).len() == 1
            });

            // 3. Stale Ignore after text edit -> must NOT open spellcheck-word.
            let stale_pt = input_word_point(&mut h.view, &input, "editor-host", CANARY_STALE);
            h.right_click(stale_pt);
            h.wait_for_menu_items("Ignore row before stale edit", |items| {
                items.iter().any(|i| i.label == "Ignore")
            });
            h.update(|e, _, cx| e.set_text(format!("{text}!"), cx));
            h.draw();
            h.click_menu_item("Ignore");
            settle_visual(&mut h.view);
        }

        let captured = {
            let captured = snapshot(trace, since.get());
            since.set(mark(trace));
            captured
        };
        let word_groups = captured.groups("spellcheck-word");
        assert_eq!(
            word_groups.len(),
            2,
            "expected exactly 2 spellcheck-word groups (ignore + learn, none for stale): {word_groups:#?}"
        );
        let ignore_span = word_groups
            .iter()
            .find(|s| s.field("action") == Some("ignore"))
            .expect("spellcheck-word{action = \"ignore\"} group");
        assert_eq!(ignore_span.level, Level::INFO);
        assert!(ignore_span.entered);
        assert!(
            captured
                .events_in(ignore_span)
                .iter()
                .any(|e| e.level == Level::DEBUG),
            "ignore group must log a DEBUG event inside"
        );

        let learn_span = word_groups
            .iter()
            .find(|s| s.field("action") == Some("learn"))
            .expect("spellcheck-word{action = \"learn\"} group");
        assert_eq!(learn_span.level, Level::INFO);
        assert!(learn_span.entered);
        assert!(
            captured
                .events_in(learn_span)
                .iter()
                .any(|e| e.level == Level::DEBUG),
            "learn group must log a DEBUG event inside"
        );

        captured.assert_no_warn_or_error();
        captured.assert_no_canaries();
        trace.assert_absent(&ALL_CANARIES, "spellcheck privacy");
    });
}

#[test]
fn failed_learn_from_menu_logs_error_in_trace_and_diagnostics_without_leaking_word() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let since = std::cell::Cell::new(0);
        let backend = canary_backend();
        let parent = TempDir::new().unwrap();
        let blocker = parent.path().join("blocked-data-dir");
        fs::write(&blocker, b"untouched").unwrap();

        {
            let mut cx = TestAppContext::build(TestDispatcher::new(4), None);
            let mut h = MenuHarness::open_with_data_dir(
                &mut cx,
                backend.clone(),
                blocker.clone(),
                |window, cx| TextInput::new(window, cx).spellcheck(language("en-US")),
            );
            let input = h.entity.clone();
            h.focus_editor();
            wait_for_input_ready(&mut h, "en-US");

            h.update(|e, _, cx| e.set_text(CANARY_FAILED_LEARN, cx));
            advance_for_check(&mut h.view);
            wait_until_visual(&mut h.view, "failed-learn underline", |view| {
                wavy_underlines(view).len() == 1
            });

            let pt = input_word_point(&mut h.view, &input, "editor-host", CANARY_FAILED_LEARN);
            h.right_click(pt);
            h.wait_for_menu_items("Learn row for failed write", |items| {
                items.iter().any(|i| i.label == "Learn in this app")
            });
            h.click_menu_item("Learn in this app");
            settle_visual(&mut h.view);
        }

        let captured = {
            let captured = snapshot(trace, since.get());
            since.set(mark(trace));
            captured
        };
        let learn_groups: Vec<_> = captured
            .groups("spellcheck-word")
            .into_iter()
            .filter(|s| s.field("action") == Some("learn"))
            .collect();
        assert_eq!(
            learn_groups.len(),
            1,
            "failed Learn must still open spellcheck-word{{action = \"learn\"}}: {learn_groups:#?}"
        );
        let span = learn_groups[0];
        assert_eq!(span.level, Level::INFO);
        assert!(span.entered);
        assert!(
            captured
                .events_in(span)
                .iter()
                .any(|e| e.level == Level::ERROR),
            "failed Learn must emit a tracing ERROR inside spellcheck-word{{action = \"learn\"}}"
        );
        assert!(
            captured
                .diagnostics
                .iter()
                .any(|d| d.target.starts_with("yard_ui") && d.level == log::Level::Error),
            "failed Learn must emit a diagnostic log::error! record: {:#?}",
            captured.diagnostics
        );

        captured.assert_no_canaries();
        trace.assert_absent(&ALL_CANARIES, "spellcheck privacy");
    });
}

fn snapshot(trace: &yard_log_capture::Trace, since: u64) -> Captured {
    trace.assert_absent(&ALL_CANARIES, "spellcheck privacy");
    let groups = trace.groups();
    Captured {
        spans: groups
            .iter()
            .filter(|g| g.order > since)
            .cloned()
            .map(|g| SpanRecord {
                id: g.id,
                name: g.name.clone(),
                target: g.target.clone(),
                level: g.level,
                entered: g.entered,
                fields: Fields { values: g.fields },
            })
            .collect(),
        events: trace
            .lines()
            .into_iter()
            .filter(|l| l.order > since)
            .map(|l| EventRecord {
                target: l.target,
                level: l.level,
                fields: Fields {
                    values: {
                        let mut fields = l.fields;
                        fields.insert("message".into(), l.message);
                        fields
                    },
                },
                stack: ancestors(&groups, l.group),
            })
            .collect(),
        diagnostics: trace
            .records()
            .into_iter()
            .filter(|r| r.order > since)
            .map(|r| DiagnosticRecord {
                target: r.target,
                level: r.level,
                message: r.message,
            })
            .collect(),
    }
}

fn mark(trace: &yard_log_capture::Trace) -> u64 {
    trace
        .groups()
        .iter()
        .map(|g| g.order)
        .chain(trace.lines().iter().map(|l| l.order))
        .chain(trace.records().iter().map(|r| r.order))
        .max()
        .unwrap_or(0)
}

fn ancestors(groups: &[yard_log_capture::TraceGroup], mut id: Option<u64>) -> Vec<u64> {
    let mut stack = Vec::new();
    while let Some(current) = id {
        stack.push(current);
        id = groups
            .iter()
            .find(|g| g.id == current)
            .and_then(|g| g.parent);
    }
    stack
}
