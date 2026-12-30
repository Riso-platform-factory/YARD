//! Child-process tests for YARD #232: `yard_log::finish()` and normal exit
//! flush the lifecycle trace file completely, write `run-end` exactly once,
//! and match stderr one for one without retrying or polling.
//!
//! Each scenario re-runs this binary as a child process because
//! `yard_log::start` installs process-wide logging state.

use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const SCENARIO_ENV: &str = "YARD_TEST_FINISH_SCENARIO";
const LOGS_DIR_ENV: &str = "YARD_TEST_FINISH_LOGS_DIR";
const CHILD_TIMEOUT: Duration = Duration::from_secs(10);
const BUF_WRITER_CAPACITY: usize = 8 * 1024;
const BURST_GROUPS: usize = 16;
const STALL_LINE_LEN: usize = 256 * 1024;

fn sample_product() -> yard_product::Product {
    yard_product::Product {
        name: "sample",
        version: "1",
        identifier: "com.example.sample",
    }
}

fn emit_quit_burst() -> Vec<(String, String)> {
    let mut expected = Vec::with_capacity(BURST_GROUPS);
    let names = ["app-quit", "window-close", "view dropped"];
    for i in 0..BURST_GROUPS {
        let name = names[i % names.len()];
        let message = format!("{name} step {i}");
        match name {
            "app-quit" => {
                let _group = tracing::info_span!("app-quit", index = i).entered();
                tracing::info!("{message}");
            }
            "window-close" => {
                let _group = tracing::info_span!("window-close", index = i).entered();
                tracing::info!("{message}");
            }
            _ => {
                let _group = tracing::info_span!("view dropped", index = i).entered();
                tracing::info!("{message}");
            }
        }
        expected.push((name.to_owned(), message));
    }
    expected
}

fn parse_records(text: &str) -> Vec<Value> {
    text.lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("valid lifecycle JSON line"))
        .collect()
}

fn assert_complete_lifecycle(text: &str, expected: &[(String, String)]) -> Vec<Value> {
    assert!(
        text.len() < BUF_WRITER_CAPACITY,
        "test burst must stay smaller than BufWriter capacity ({BUF_WRITER_CAPACITY}), got {} bytes",
        text.len()
    );
    let records = parse_records(text);
    assert_eq!(
        records.first().and_then(|record| record["kind"].as_str()),
        Some("run-start"),
        "lifecycle must start with run-start:\n{text}"
    );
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

    let mut search_from = 0;
    for (name, message) in expected {
        let group_offset = records[search_from..]
            .iter()
            .position(|record| record["kind"] == "group-start" && record["name"] == name.as_str())
            .unwrap_or_else(|| panic!("missing group-start {name:?} in order:\n{text}"));
        search_from += group_offset + 1;
        let line_offset = records[search_from..]
            .iter()
            .position(|record| {
                record["kind"] == "line"
                    && record["message"]
                        .as_str()
                        .is_some_and(|actual| actual == message)
            })
            .unwrap_or_else(|| panic!("missing line {message:?} in order:\n{text}"));
        search_from += line_offset + 1;
    }
    records
}

fn assert_jsonl_matches_stderr(records: &[Value], stderr: &str) {
    let stderr_lines: Vec<&str> = stderr
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    assert_eq!(
        stderr_lines.len(),
        records.len(),
        "JSONL record count ({}) must match stderr lifecycle line count ({})\nstderr:\n{stderr}",
        records.len(),
        stderr_lines.len()
    );
    for (index, (line, record)) in stderr_lines.iter().zip(records.iter()).enumerate() {
        let kind = record["kind"].as_str().unwrap_or("");
        let matches = match kind {
            "run-start" => {
                line.contains("run-start ")
                    && record["name"]
                        .as_str()
                        .is_some_and(|name| line.contains(name))
            }
            "run-end" => line.ends_with("run-end"),
            "group-start" => {
                line.contains("▶ [")
                    && record["name"]
                        .as_str()
                        .is_some_and(|name| line.contains(name))
            }
            "group-end" => {
                line.contains("✓ [")
                    || line.contains("⚠ [")
                    || line.contains("✗ [")
                    || line.contains("⊘ [")
            }
            "line" => {
                let level = record["level"].as_str().unwrap_or("");
                let message = record["message"].as_str().unwrap_or("");
                line.contains(&format!("{level:<5} [")) && line.contains(message)
            }
            _ => false,
        };
        assert!(
            matches,
            "record {index} did not match stderr line\nrecord: {record}\nstderr line: {line:?}"
        );
    }
}

fn spawn_child(scenario: &str, logs_dir: &Path, stderr: Stdio) -> Child {
    fs::create_dir_all(logs_dir).unwrap();
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_runner", "--nocapture", "--test-threads=1"])
        .env(SCENARIO_ENV, scenario)
        .env(LOGS_DIR_ENV, logs_dir)
        .env("SAMPLE_LIFECYCLE", "info")
        .env("SAMPLE_LOG", "info")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(stderr)
        .spawn()
        .unwrap()
}

fn wait_for_child(child: &mut Child, scenario: &str) -> ExitStatus {
    let deadline = Instant::now() + CHILD_TIMEOUT;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if Instant::now() >= deadline {
            child.kill().ok();
            child.wait().ok();
            panic!("child scenario {scenario:?} timed out after {CHILD_TIMEOUT:?}");
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn read_line_with_timeout(rx: &mpsc::Receiver<std::io::Result<String>>, label: &str) -> String {
    rx.recv_timeout(CHILD_TIMEOUT)
        .unwrap_or_else(|_| panic!("timed out waiting for {label}"))
        .unwrap_or_else(|error| panic!("failed reading {label}: {error}"))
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
        "finish_twice" => {
            yard_log::startup_finished();
            // yard_log has no public API to enter Phase::Shutdown without a gpui::App
            // (and this crate has no gpui/test-support dev-dependency), so mimic the
            // shutdown phase with an app-shutdown span around the quit burst.
            let _shutdown = tracing::info_span!("app-shutdown").entered();
            let expected = emit_quit_burst();
            drop(_shutdown);

            yard_log::finish();
            let after_first = fs::read_to_string(logs_dir.join("lifecycle.jsonl"))
                .expect("lifecycle.jsonl must exist immediately after finish()");
            assert_complete_lifecycle(&after_first, &expected);
            fs::write(logs_dir.join("after_first.jsonl"), &after_first).unwrap();

            yard_log::finish();
            let after_second = fs::read_to_string(logs_dir.join("lifecycle.jsonl"))
                .expect("lifecycle.jsonl must exist immediately after second finish()");
            assert_eq!(
                after_second, after_first,
                "a second yard_log::finish() call must add nothing"
            );
        }
        "normal_return" => {
            yard_log::startup_finished();
            // Same Phase::Shutdown caveat as finish_twice above.
            let _shutdown = tracing::info_span!("app-shutdown").entered();
            emit_quit_burst();
        }
        "finish_waits_past_100ms" => {
            yard_log::startup_finished();
            let big = "x".repeat(STALL_LINE_LEN);
            tracing::info!("{big}");
            tracing::info!("after-stall");

            let mut stdout = std::io::stdout().lock();
            writeln!(stdout, "ready").unwrap();
            stdout.flush().unwrap();

            yard_log::finish();
            let text = fs::read_to_string(logs_dir.join("lifecycle.jsonl"))
                .expect("lifecycle.jsonl must exist immediately after finish()");
            let records = parse_records(&text);
            assert!(
                records.iter().any(|record| {
                    record["kind"] == "line" && record["message"] == "after-stall"
                }),
                "finish() returned before flushing records queued behind a stall"
            );
            assert_eq!(
                records.last().and_then(|record| record["kind"].as_str()),
                Some("run-end"),
                "lifecycle must end with run-end after finish()"
            );
            assert_eq!(
                records
                    .iter()
                    .filter(|record| record["kind"] == "run-end")
                    .count(),
                1,
                "lifecycle must contain exactly one run-end"
            );
        }
        "finish_wait_is_bounded" => {
            yard_log::startup_finished();
            let big = "x".repeat(STALL_LINE_LEN);
            tracing::info!("{big}");

            let mut stdout = std::io::stdout().lock();
            writeln!(stdout, "ready").unwrap();
            stdout.flush().unwrap();

            let start = Instant::now();
            yard_log::finish();
            let elapsed = start.elapsed();
            writeln!(stdout, "done:{}", elapsed.as_millis()).unwrap();
            stdout.flush().unwrap();
        }
        other => panic!("unknown child scenario {other:?}"),
    }
}

#[test]
fn finish_flushes_all_records_once_and_exit_adds_no_second_run_end() {
    let dir = tempfile::tempdir().unwrap();
    let stderr_path = dir.path().join("child.stderr");
    let mut child = spawn_child(
        "finish_twice",
        dir.path(),
        Stdio::from(fs::File::create(&stderr_path).unwrap()),
    );
    let status = wait_for_child(&mut child, "finish_twice");
    let stderr = fs::read_to_string(&stderr_path).unwrap_or_default();
    assert!(status.success(), "child failed ({status}):\n{stderr}");

    let after_first = fs::read_to_string(dir.path().join("after_first.jsonl"))
        .expect("child saved after_first.jsonl");
    let after_exit = fs::read_to_string(dir.path().join("lifecycle.jsonl"))
        .expect("lifecycle.jsonl must exist right after exit");
    assert_eq!(
        after_exit, after_first,
        "process exit after yard_log::finish() must add no second run-end or extra records"
    );
    let records = parse_records(&after_exit);
    assert_jsonl_matches_stderr(&records, &stderr);
}

#[test]
fn normal_return_flushes_burst_and_matches_stderr_one_for_one() {
    let dir = tempfile::tempdir().unwrap();
    let stderr_path = dir.path().join("child.stderr");
    let mut child = spawn_child(
        "normal_return",
        dir.path(),
        Stdio::from(fs::File::create(&stderr_path).unwrap()),
    );
    let status = wait_for_child(&mut child, "normal_return");
    let stderr = fs::read_to_string(&stderr_path).unwrap_or_default();
    assert!(status.success(), "child failed ({status}):\n{stderr}");

    let expected: Vec<(String, String)> = {
        let names = ["app-quit", "window-close", "view dropped"];
        (0..BURST_GROUPS)
            .map(|i| {
                let name = names[i % names.len()];
                (name.to_owned(), format!("{name} step {i}"))
            })
            .collect()
    };
    let text = fs::read_to_string(dir.path().join("lifecycle.jsonl"))
        .expect("lifecycle.jsonl must exist right after normal exit");
    let records = assert_complete_lifecycle(&text, &expected);
    assert_jsonl_matches_stderr(&records, &stderr);
}

#[test]
fn finish_waits_for_a_stalled_writer_longer_than_100ms() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = spawn_child("finish_waits_past_100ms", dir.path(), Stdio::piped());
    let stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let (line_tx, line_rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            // With one test thread, libtest prints the test name without a newline.
            let line = line.map(|text| {
                text.strip_prefix("test child_runner ... ")
                    .unwrap_or(&text)
                    .trim()
                    .to_owned()
            });
            if let Ok(text) = &line
                && text != "ready"
                && !text.starts_with("done:")
            {
                continue;
            }
            // Keep draining stdout even if the parent has stopped waiting.
            line_tx.send(line).ok();
        }
    });

    let ready = read_line_with_timeout(&line_rx, "ready line");
    assert_eq!(ready.trim(), "ready");
    thread::sleep(Duration::from_millis(350));

    let drainer = thread::spawn(move || {
        let mut sink = std::io::sink();
        let _ = std::io::copy(&mut stderr, &mut sink);
    });
    let status = wait_for_child(&mut child, "finish_waits_past_100ms");
    drainer.join().unwrap();
    assert!(status.success(), "child failed ({status})");
}

#[test]
fn finish_wait_is_bounded_when_stderr_never_drains() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = spawn_child("finish_wait_is_bounded", dir.path(), Stdio::piped());
    let stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let (line_tx, line_rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            // With one test thread, libtest prints the test name without a newline.
            let line = line.map(|text| {
                text.strip_prefix("test child_runner ... ")
                    .unwrap_or(&text)
                    .trim()
                    .to_owned()
            });
            if let Ok(text) = &line
                && text != "ready"
                && !text.starts_with("done:")
            {
                continue;
            }
            // Keep draining stdout even if the parent has stopped waiting.
            line_tx.send(line).ok();
        }
    });

    let ready = read_line_with_timeout(&line_rx, "ready line");
    assert_eq!(ready.trim(), "ready");
    let done = read_line_with_timeout(&line_rx, "done line");
    let elapsed_ms: u64 = done
        .trim()
        .strip_prefix("done:")
        .expect("done:<ms>")
        .parse()
        .expect("elapsed ms");

    let drainer = thread::spawn(move || {
        let mut sink = std::io::sink();
        let _ = std::io::copy(&mut stderr, &mut sink);
    });
    let status = wait_for_child(&mut child, "finish_wait_is_bounded");
    drainer.join().unwrap();
    assert!(status.success(), "child failed ({status})");
    assert!(
        (500..5_000).contains(&elapsed_ms),
        "expected finish() to wait around 2s (bounded) when stderr never drains, got {elapsed_ms} ms"
    );
}
