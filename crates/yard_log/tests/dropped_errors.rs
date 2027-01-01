//! `ResultExt::warn_on_err` turns a `Result` into an
//! `Option`, writes one record on `Err` with the caller's file name and line,
//! keeps the error's own text out of both logs, and attaches lifecycle lines to
//! the open group.
//!
//! This file installs the process-wide logger and subscriber.

use serde_json::Value;
use std::{fmt, path::Path, sync::OnceLock, time::Duration};
use yard_log::ResultExt;

const OK_WARN_WHAT: &str = "kept warn check";
const ERR_WARN_WHAT: &str = "load cache";
const OPAQUE_WARN_WHAT: &str = "opaque notice";
const PRIVATE_WARN_WHAT: &str = "preview private note";
const PLACE_A_WARN_WHAT: &str = "first warning site";
const PLACE_B_WARN_WHAT: &str = "second warning site";
const CHAIN_WARN_WHAT: &str = "chained warning";
const DONE_MARKER: &str = "dropped-errors-records-finished";

const WARN_GROUP: &str = "drop-warn-group";

const PRIVATE_PATH: &str = "/Users/alice/Documents/secret-budget.txt";
const PRIVATE_URL: &str = "https://alice:hunter2-secret-pass@private.example/token";
const PRIVATE_TYPED_TEXT: &str = "typed secret note for client";
const PRIVATE_FRAGMENTS: &[&str] = &[
    "secret-budget.txt",
    "/Users/alice/Documents",
    "hunter2-secret-pass",
    "private.example",
    "typed secret note for client",
];

struct OpaqueError;

struct PrivateError {
    path: &'static str,
    url: &'static str,
    typed: &'static str,
}

impl fmt::Debug for PrivateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "path={} url={} typed={}",
            self.path, self.url, self.typed
        )
    }
}

impl fmt::Display for PrivateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "path={} url={} typed={}",
            self.path, self.url, self.typed
        )
    }
}

struct Captured {
    _home: tempfile::TempDir,
    diagnostic: String,
    lifecycle: String,
    ok_warn: Option<&'static str>,
    err_warn: Option<()>,
    err_warn_line: u32,
    opaque_warn: Option<()>,
    opaque_warn_line: u32,
    private_warn: Option<()>,
    private_warn_line: u32,
    place_a_warn: Option<()>,
    place_a_line: u32,
    place_b_warn: Option<()>,
    place_b_line: u32,
    chain_warn: Option<i32>,
    chain_warn_line: u32,
}

fn wait_for(path: &Path, marker: &str) -> String {
    for _ in 0..200 {
        if let Ok(content) = std::fs::read_to_string(path)
            && content.contains(marker)
        {
            return content;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("{} never held {marker:?}", path.display());
}

fn private_error() -> PrivateError {
    PrivateError {
        path: PRIVATE_PATH,
        url: PRIVATE_URL,
        typed: PRIVATE_TYPED_TEXT,
    }
}

fn captured() -> &'static Captured {
    static CAPTURED: OnceLock<Captured> = OnceLock::new();
    CAPTURED.get_or_init(|| {
        let home = tempfile::tempdir().unwrap();
        // SAFETY: initialization is serialized by OnceLock and no test in this
        // binary reads the environment or starts logging threads before this.
        unsafe {
            std::env::set_var("SAMPLE_LIFECYCLE", "trace");
            std::env::set_var("SAMPLE_LOG", "trace");
        }
        yard_log::start(yard_product::Product {
            name: "sample",
            version: "9.9.9",
            identifier: "com.example.sample",
        });
        let directory = home.path().join("logs");
        yard_log::open_files(&directory);

        let ok_warn = Ok::<&'static str, OpaqueError>("kept").warn_on_err(OK_WARN_WHAT);

        let opaque = || Err::<(), _>(OpaqueError);
        let private = || Err::<(), _>(private_error());
        let fail = || Err::<i32, _>(OpaqueError);

        let (err_warn_line, err_warn) = {
            let _group = tracing::info_span!(WARN_GROUP).entered();
            (line!(), opaque().warn_on_err(ERR_WARN_WHAT))
        };

        let (opaque_warn_line, opaque_warn) = (line!(), opaque().warn_on_err(OPAQUE_WARN_WHAT));

        let (private_warn_line, private_warn) = (line!(), private().warn_on_err(PRIVATE_WARN_WHAT));

        let (place_a_line, place_a_warn) = (line!(), opaque().warn_on_err(PLACE_A_WARN_WHAT));
        let (place_b_line, place_b_warn) = (line!(), opaque().warn_on_err(PLACE_B_WARN_WHAT));

        let (chain_warn_line, chain_warn) = {
            let line = line!();
            let res = Ok(1).and_then(|_| fail()).warn_on_err(CHAIN_WARN_WHAT);
            (line + 1, res)
        };

        log::info!("{DONE_MARKER}");

        Captured {
            diagnostic: wait_for(&directory.join("sample.log"), DONE_MARKER),
            lifecycle: wait_for(&directory.join("lifecycle.jsonl"), DONE_MARKER),
            _home: home,
            ok_warn,
            err_warn,
            err_warn_line,
            opaque_warn,
            opaque_warn_line,
            private_warn,
            private_warn_line,
            place_a_warn,
            place_a_line,
            place_b_warn,
            place_b_line,
            chain_warn,
            chain_warn_line,
        }
    })
}

fn expected_message(what: &str, line: u32) -> String {
    format!("{what} failed (dropped_errors.rs:{line})")
}

fn lifecycle_records(content: &str) -> Vec<Value> {
    content
        .lines()
        .map(|entry| serde_json::from_str(entry).unwrap())
        .collect()
}

fn group_id(records: &[Value], name: &str) -> u64 {
    records
        .iter()
        .find_map(|record| {
            (record["kind"] == "group-start" && record["name"] == name)
                .then(|| record["id"].as_u64())
                .flatten()
        })
        .unwrap_or_else(|| panic!("missing group-start for {name:?} in {records:#?}"))
}

fn assert_diagnostic_once(content: &str, level: &str, what: &str, line: u32) {
    let expected = expected_message(what, line);
    assert_eq!(
        content.matches(what).count(),
        1,
        "expected {what:?} once in diagnostic log:\n{content}"
    );
    let matches: Vec<_> = content
        .lines()
        .filter(|entry| entry.contains(level) && entry.ends_with(&expected))
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "expected one {level} line ending with {expected:?} in diagnostic log:\n{content}"
    );
}

fn assert_lifecycle_once(records: &[Value], level: &str, what: &str, line: u32) -> Value {
    let expected = expected_message(what, line);
    let matches: Vec<_> = records
        .iter()
        .filter(|record| {
            record["kind"] == "line"
                && record["message"]
                    .as_str()
                    .is_some_and(|message| message.contains(what))
        })
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "expected {what:?} once in lifecycle trace, got {matches:#?}"
    );
    let record = matches[0];
    assert_eq!(
        record["level"], level,
        "wrong level for {what:?}: {record:#?}"
    );
    assert_eq!(
        record["message"], expected,
        "wrong message for {what:?}: {record:#?}"
    );
    record.clone()
}

#[test]
fn ok_returns_some_and_writes_nothing() {
    let run = captured();
    assert_eq!(run.ok_warn, Some("kept"));
    let what = OK_WARN_WHAT;
    assert!(
        !run.diagnostic.contains(what),
        "Ok must write nothing to diagnostic log:\n{}",
        run.diagnostic
    );
    assert!(
        !run.lifecycle.contains(what),
        "Ok must write nothing to lifecycle trace:\n{}",
        run.lifecycle
    );
}

#[test]
fn warn_on_err_returns_none_and_writes_one_warn_with_caller_file_and_line() {
    let run = captured();
    assert_eq!(run.err_warn, None);
    assert_diagnostic_once(&run.diagnostic, "WARN", ERR_WARN_WHAT, run.err_warn_line);
    let records = lifecycle_records(&run.lifecycle);
    assert_lifecycle_once(&records, "WARN", ERR_WARN_WHAT, run.err_warn_line);
}

#[test]
fn errors_without_debug_or_display_are_supported() {
    let run = captured();
    assert_eq!(run.opaque_warn, None);
    assert_diagnostic_once(
        &run.diagnostic,
        "WARN",
        OPAQUE_WARN_WHAT,
        run.opaque_warn_line,
    );
    let records = lifecycle_records(&run.lifecycle);
    assert_lifecycle_once(&records, "WARN", OPAQUE_WARN_WHAT, run.opaque_warn_line);
}

#[test]
fn error_text_never_appears_in_either_log() {
    let run = captured();
    assert_eq!(run.private_warn, None);
    for fragment in PRIVATE_FRAGMENTS {
        assert!(
            !run.diagnostic.contains(fragment),
            "private error text {fragment:?} leaked into diagnostic log:\n{}",
            run.diagnostic
        );
        assert!(
            !run.lifecycle.contains(fragment),
            "private error text {fragment:?} leaked into lifecycle trace:\n{}",
            run.lifecycle
        );
    }
    assert_diagnostic_once(
        &run.diagnostic,
        "WARN",
        PRIVATE_WARN_WHAT,
        run.private_warn_line,
    );
    let records = lifecycle_records(&run.lifecycle);
    assert_lifecycle_once(&records, "WARN", PRIVATE_WARN_WHAT, run.private_warn_line);
}

#[test]
fn failures_at_different_places_report_different_lines() {
    let run = captured();
    assert_eq!(run.place_a_warn, None);
    assert_eq!(run.place_b_warn, None);
    assert_ne!(run.place_a_line, run.place_b_line);
    assert_diagnostic_once(&run.diagnostic, "WARN", PLACE_A_WARN_WHAT, run.place_a_line);
    assert_diagnostic_once(&run.diagnostic, "WARN", PLACE_B_WARN_WHAT, run.place_b_line);
    let records = lifecycle_records(&run.lifecycle);
    let a = assert_lifecycle_once(&records, "WARN", PLACE_A_WARN_WHAT, run.place_a_line);
    let b = assert_lifecycle_once(&records, "WARN", PLACE_B_WARN_WHAT, run.place_b_line);
    assert_ne!(a["message"], b["message"]);
}

#[test]
fn and_then_chain_reports_caller_line() {
    let run = captured();
    assert_eq!(run.chain_warn, None);
    assert_diagnostic_once(
        &run.diagnostic,
        "WARN",
        CHAIN_WARN_WHAT,
        run.chain_warn_line,
    );
    let records = lifecycle_records(&run.lifecycle);
    assert_lifecycle_once(&records, "WARN", CHAIN_WARN_WHAT, run.chain_warn_line);
}

#[test]
fn trace_records_belong_to_open_group() {
    let run = captured();
    let records = lifecycle_records(&run.lifecycle);
    let warn_group = group_id(&records, WARN_GROUP);

    let warn_record = assert_lifecycle_once(&records, "WARN", ERR_WARN_WHAT, run.err_warn_line);
    assert_eq!(
        warn_record["group"].as_u64(),
        Some(warn_group),
        "warn_on_err record must belong to {WARN_GROUP} ({warn_group}): {warn_record:#?}"
    );
}
