#![allow(clippy::single_range_in_vec_init)] // A single misspelling is a one-element range list.
//! Lifecycle trace, diagnostic log, and privacy tests for `yard_ui/spellcheck`
//! (#78 part A).
//!
//! Captures worker-thread work across all threads and drops each app before release.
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
use std::{collections::BTreeMap, fs, path::Path};
use support::*;
use tempfile::TempDir;
use tracing::Level;
yard_log_capture::install_before_main!();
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
}

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    name: String,
    #[allow(dead_code)] // Included in the privacy assertion's debug dump.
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

fn new_app(seed: u64, backend: &SpellcheckBackend, data_dir: &Path) -> TestAppContext {
    let mut cx = TestAppContext::build(TestDispatcher::new(seed), None);
    install(&mut cx, backend, data_dir);
    cx
}

fn has_count_field(fields: &Fields) -> bool {
    fields
        .values
        .iter()
        .any(|(key, value)| key != "message" && value.trim().parse::<u64>().is_ok())
}

#[test]
fn discover_check_suggest_and_word_groups_log_fields_and_counts_without_user_text() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let since = std::cell::Cell::new(0);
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

        let captured = {
            let captured = snapshot(trace, since.get());
            since.set(mark(trace));
            captured
        };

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
    });
}

#[test]
fn unavailable_language_logs_at_info_without_warn_or_error() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let since = std::cell::Cell::new(0);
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

        let captured = {
            let captured = snapshot(trace, since.get());
            since.set(mark(trace));
            captured
        };
        assert!(
            captured.ui_events().any(|event| event.level == Level::INFO),
            "an unavailable language must log an INFO event: {:#?}",
            captured.events
        );
        captured.assert_no_warn_or_error();
    });
}

#[test]
fn waiting_cache_hits_and_dropped_results_log_at_trace_without_user_text() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let since = std::cell::Cell::new(0);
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
            since.set(mark(trace));
            set_text(&mut cx, &field, CANARY_WAIT_WORD);
            settle(&mut cx);
            waiting = {
                let captured = snapshot(trace, since.get());
                since.set(mark(trace));
                captured
            };

            cx.executor().advance_clock(SPELLCHECK_DELAY);
            wait_for_checks(&mut cx, &backend, 1);
            wait_for_misspellings(&mut cx, &field, &[0..CANARY_WAIT_WORD.len()]);

            // 2. Cache hit: move to other text, then return to the previously checked text.
            type_and_wait(&mut cx, &field, CANARY_OTHER_WORD);
            wait_for_checks(&mut cx, &backend, 2);
            wait_for_misspellings(&mut cx, &field, &[0..CANARY_OTHER_WORD.len()]);

            since.set(mark(trace));
            type_and_wait(&mut cx, &field, CANARY_WAIT_WORD);
            wait_for_misspellings(&mut cx, &field, &[0..CANARY_WAIT_WORD.len()]);
            settle(&mut cx);
            cache_hit = {
                let captured = snapshot(trace, since.get());
                since.set(mark(trace));
                captured
            };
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

            since.set(mark(trace));
            stale.reply_utf16(vec![0..CANARY_STALE_WORD.len()]);
            settle(&mut cx);
            dropped = {
                let captured = snapshot(trace, since.get());
                since.set(mark(trace));
                captured
            };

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
    });
}

#[test]
fn check_and_learn_failures_log_without_leaking_text_or_words() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let since = std::cell::Cell::new(0);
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

        let captured = {
            let captured = snapshot(trace, since.get());
            since.set(mark(trace));
            captured
        };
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
        let blocker_path = blocker.display().to_string();
        let path_secrets = ["blocked-data-dir", "en-US.json", blocker_path.as_str()];
        trace.assert_absent(&path_secrets, "failed learn path privacy");
        for secret in path_secrets {
            assert!(
                !error_dump.contains(secret),
                "error output leaked path {secret:?}: {error_dump}"
            );
        }
    });
}

#[cfg(unix)]
#[test]
fn a_failed_word_list_update_keeps_the_old_list_and_leaks_no_word_or_path() {
    use std::os::unix::fs::PermissionsExt as _;

    struct RestorePermissions(Vec<std::path::PathBuf>);
    impl Drop for RestorePermissions {
        fn drop(&mut self) {
            for dir in self.0.iter().rev() {
                let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o755));
            }
        }
    }

    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let since = std::cell::Cell::new(mark(trace));
        let parent = TempDir::new().unwrap();
        let data_dir = parent.path().join("secret-dict-dir-7e2f");
        let list_dir = data_dir.join("spellcheck");
        let list_path = list_dir.join("en-US.json");

        let backend = memory(&["en-US"]);
        backend.misspell("en-US", CANARY_LEARNED, &[]);
        backend.misspell("en-US", CANARY_FAILED_LEARN, &[]);

        let before;
        let error_dump;
        let skipped;
        {
            let mut cx = new_app(4, &backend, &data_dir);
            let field = ready_field(&mut cx, "en-US");

            let text = format!("{CANARY_LEARNED} {CANARY_FAILED_LEARN}");
            let second_start = CANARY_LEARNED.len() + 1;
            type_and_wait(&mut cx, &field, &text);
            wait_for_misspellings(
                &mut cx,
                &field,
                &[0..CANARY_LEARNED.len(), second_start..text.len()],
            );

            learn_word(&mut cx, &field, 0..CANARY_LEARNED.len()).unwrap();
            before = fs::read(&list_path).unwrap();

            let _restore = RestorePermissions(vec![data_dir.clone(), list_dir.clone()]);
            fs::set_permissions(&list_dir, fs::Permissions::from_mode(0o555)).unwrap();
            fs::set_permissions(&data_dir, fs::Permissions::from_mode(0o555)).unwrap();

            let probe = data_dir.join(".write-probe");
            if fs::File::create(&probe).is_ok() {
                let _ = fs::remove_file(&probe);
                error_dump = String::new();
                skipped = true;
            } else {
                skipped = false;
                let err = learn_word(&mut cx, &field, second_start..text.len())
                    .expect_err("updating a read-only word-list folder must fail");
                error_dump = format!("{err} / {err:?}");
                settle(&mut cx);
                assert_eq!(
                    misspellings(&mut cx, &field),
                    vec![second_start..text.len()]
                );
            }
            no_system_dictionary_call(&backend);
        }

        if skipped {
            return;
        }

        assert_eq!(fs::read(&list_path).unwrap(), before);
        for entry in fs::read_dir(&list_dir).unwrap() {
            let name = entry.unwrap().file_name();
            let name = name.to_str().unwrap_or("");
            assert!(
                !name.ends_with(".tmp") && !name.ends_with(".part") && !name.starts_with('.'),
                "no temporary file should remain after failed update: {name}"
            );
        }

        let captured = snapshot(trace, since.get());
        captured.assert_no_canaries(&error_dump);
        let list_path_str = list_path.display().to_string();
        let data_dir_str = data_dir.display().to_string();
        let path_secrets = [
            "secret-dict-dir-7e2f",
            "en-US.json",
            data_dir_str.as_str(),
            list_path_str.as_str(),
        ];
        trace.assert_absent(&path_secrets, "failed word-list update path privacy");
        for secret in path_secrets {
            assert!(
                !error_dump.contains(secret),
                "error output leaked path {secret:?}: {error_dump}"
            );
        }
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
