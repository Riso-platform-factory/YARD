//! Child-process tests for YARD#173 item 1: an uncaught panic on any thread
//! logs the panic and backtrace, finishes the lifecycle run as failed, flushes,
//! and aborts the process without deadlocking.

use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, ExitStatus, Stdio},
    sync::{
        Arc, Barrier,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const SCENARIO_ENV: &str = "YARD_TEST_PANIC_ABORT_SCENARIO";
const LOGS_DIR_ENV: &str = "YARD_TEST_PANIC_ABORT_LOGS_DIR";
const CHILD_TIMEOUT: Duration = Duration::from_secs(10);

fn sample_product() -> yard_product::Product {
    yard_product::Product {
        name: "sample",
        version: "1",
        identifier: "com.example.sample",
    }
}

fn assert_aborted(status: ExitStatus, context: &str) {
    assert!(
        !status.success(),
        "expected process to abort, got success ({status}): {context}"
    );
    assert_ne!(
        status.code(),
        Some(101),
        "expected abort rather than normal Rust unwind exit 101 ({status}): {context}"
    );
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(
            status.signal(),
            Some(libc::SIGABRT),
            "expected SIGABRT on Unix ({status}): {context}"
        );
    }
}

fn assert_has_backtrace(diagnostic: &str) {
    assert!(
        diagnostic.contains("   0:") && diagnostic.contains("   1:"),
        "expected backtrace frames in diagnostic log:\n{diagnostic}"
    );
}

fn parse_lifecycle(path: &Path) -> (String, Vec<Value>) {
    let text = fs::read_to_string(path).expect("lifecycle.jsonl must exist");
    let records = text
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("valid lifecycle JSON line"))
        .collect();
    (text, records)
}

fn assert_single_run_end_last(records: &[Value], text: &str) {
    assert_eq!(
        records.last().and_then(|record| record["kind"].as_str()),
        Some("run-end"),
        "lifecycle must end with run-end:\n{text}"
    );
    let run_ends = records
        .iter()
        .filter(|record| record["kind"] == "run-end")
        .count();
    assert_eq!(
        run_ends, 1,
        "lifecycle must contain exactly one run-end:\n{text}"
    );
}

fn assert_group_failed_once(records: &[Value], name: &str, text: &str) {
    let start = records
        .iter()
        .find(|record| record["kind"] == "group-start" && record["name"] == name)
        .unwrap_or_else(|| panic!("missing group-start for {name}:\n{text}"));
    let ends: Vec<_> = records
        .iter()
        .filter(|record| record["kind"] == "group-end" && record["id"] == start["id"])
        .collect();
    assert_eq!(
        ends.len(),
        1,
        "expected exactly one group-end for {name}:\n{text}"
    );
    assert_eq!(
        ends[0]["outcome"], "failure",
        "expected failure outcome for {name}:\n{text}"
    );
}

fn run_child(scenario: &str, logs_dir: &Path, lifecycle_filter: &str) -> (ExitStatus, String) {
    let stderr_path = logs_dir.join("child.stderr");
    fs::create_dir_all(logs_dir).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_runner", "--nocapture", "--test-threads=1"])
        .env(SCENARIO_ENV, scenario)
        .env(LOGS_DIR_ENV, logs_dir)
        .env("SAMPLE_LIFECYCLE", lifecycle_filter)
        .env("SAMPLE_LOG", "trace")
        .stdout(Stdio::null())
        .stderr(fs::File::create(&stderr_path).unwrap())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + CHILD_TIMEOUT;
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            let stderr = fs::read_to_string(&stderr_path).unwrap_or_default();
            panic!("child scenario {scenario:?} deadlocked after {CHILD_TIMEOUT:?}:\n{stderr}");
        }
        thread::sleep(Duration::from_millis(10));
    };
    let stderr = fs::read_to_string(&stderr_path).unwrap_or_default();
    (status, stderr)
}

#[test]
fn child_runner() {
    let Ok(scenario) = std::env::var(SCENARIO_ENV) else {
        return;
    };
    let logs_dir = Path::new(&std::env::var_os(LOGS_DIR_ENV).unwrap()).to_path_buf();
    yard_log::start(sample_product());
    yard_log::open_files(&logs_dir);

    match scenario.as_str() {
        "background_thread_panic" => {
            yard_log::startup_finished();
            let handle = thread::spawn(|| {
                let _group = tracing::info_span!("worker-work").entered();
                log::info!("worker before panic");
                panic!("BACKGROUND_ABORT_PAYLOAD");
            });
            let _ = handle.join();
        }
        "start_thread_panic" => {
            let _outer = tracing::info_span!("outer-work").entered();
            let _inner = tracing::info_span!("panic-work").entered();
            panic!("START_ABORT_PAYLOAD");
        }
        "busy_logger_panic" => {
            yard_log::startup_finished();
            let stop = Arc::new(AtomicBool::new(false));
            let ready = Arc::new(Barrier::new(3));
            let mut workers = Vec::new();
            for index in 0..2 {
                let stop = Arc::clone(&stop);
                let ready = Arc::clone(&ready);
                workers.push(thread::spawn(move || {
                    let _group = tracing::info_span!("busy-logger", index).entered();
                    for count in 0..50 {
                        log::info!("busy warmup {index} {count}");
                        tracing::info!(index, count, "busy trace warmup");
                    }
                    ready.wait();
                    let mut count = 0u64;
                    while !stop.load(Ordering::Relaxed) {
                        log::info!("busy spam {index} {count}");
                        tracing::info!(index, count, "busy trace spam");
                        count += 1;
                    }
                }));
            }
            ready.wait();
            let panicker = thread::spawn(|| {
                let _group = tracing::info_span!("busy-panic-work").entered();
                panic!("BUSY_ABORT_PAYLOAD");
            });
            let _ = panicker.join();
            stop.store(true, Ordering::Relaxed);
            for worker in workers {
                let _ = worker.join();
            }
        }
        other => panic!("unknown child scenario {other:?}"),
    }
}

#[test]
fn a_panic_on_a_background_thread_logs_flushes_and_aborts() {
    let dir = tempfile::tempdir().unwrap();
    let (status, stderr) = run_child("background_thread_panic", dir.path(), "info");
    assert_aborted(status, &stderr);

    let diagnostic = fs::read_to_string(dir.path().join("sample.log")).expect("sample.log");
    assert!(
        diagnostic.contains("BACKGROUND_ABORT_PAYLOAD"),
        "{diagnostic}"
    );
    assert_has_backtrace(&diagnostic);

    let (text, records) = parse_lifecycle(&dir.path().join("lifecycle.jsonl"));
    assert!(text.contains("BACKGROUND_ABORT_PAYLOAD"), "{text}");
    assert_single_run_end_last(&records, &text);
    assert_group_failed_once(&records, "worker-work", &text);
    assert_group_failed_once(&records, "app-running", &text);
}

#[test]
fn a_panic_on_the_start_thread_logs_flushes_and_aborts() {
    let dir = tempfile::tempdir().unwrap();
    let (status, stderr) = run_child("start_thread_panic", dir.path(), "info");
    assert_aborted(status, &stderr);

    let diagnostic = fs::read_to_string(dir.path().join("sample.log")).expect("sample.log");
    assert!(diagnostic.contains("START_ABORT_PAYLOAD"), "{diagnostic}");
    assert_has_backtrace(&diagnostic);

    let (text, records) = parse_lifecycle(&dir.path().join("lifecycle.jsonl"));
    assert!(text.contains("START_ABORT_PAYLOAD"), "{text}");
    assert_single_run_end_last(&records, &text);
    for name in ["outer-work", "panic-work", "app-startup"] {
        assert_group_failed_once(&records, name, &text);
    }
}

#[test]
fn the_abort_does_not_deadlock_when_the_logger_is_busy() {
    let dir = tempfile::tempdir().unwrap();
    let (status, stderr) = run_child("busy_logger_panic", dir.path(), "trace");
    assert_aborted(status, &stderr);

    let diagnostic = fs::read_to_string(dir.path().join("sample.log")).expect("sample.log");
    assert!(diagnostic.contains("BUSY_ABORT_PAYLOAD"), "{diagnostic}");
}
