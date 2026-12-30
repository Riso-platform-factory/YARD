//! With the lifecycle trace off (a build without debug assertions and no
//! `<PREFIX>_LIFECYCLE`), `open_files` still manages `<logs>/<name>.running`,
//! logs one `WARN` when an earlier run did not end cleanly, removes stale
//! `lifecycle.jsonl` and `lifecycle.old.jsonl`, and `finish()` removes the
//! marker.
//!
//! Run with:
//! `cargo test -p yard_log --test log_files_trace_off --config
//! 'profile.dev.package.yard_log.debug-assertions=false'`.
//!
//! Each scenario runs in a child process because `yard_log::start` installs
//! process-wide logging state.

#![cfg(not(debug_assertions))]

use std::{
    fs::{self, File},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const SCENARIO_ENV: &str = "YARD_TEST_TRACE_OFF_LOG_FILES_SCENARIO";
const LOGS_DIR_ENV: &str = "YARD_TEST_TRACE_OFF_LOG_FILES_DIR";
const CHILD_TIMEOUT: Duration = Duration::from_secs(10);
const UNCLEAN_WARN: &str = "the previous run did not end cleanly";

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after unix epoch")
        .as_secs()
}

fn spawn_child(scenario: &str, logs_dir: &Path, stderr: Stdio) -> Child {
    fs::create_dir_all(logs_dir).unwrap();
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_runner", "--nocapture", "--test-threads=1"])
        .env(SCENARIO_ENV, scenario)
        .env(LOGS_DIR_ENV, logs_dir)
        .env_remove("WIDGET_LIFECYCLE")
        .env_remove("WIDGET_LOG")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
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

#[test]
fn child_runner() {
    let Ok(scenario) = std::env::var(SCENARIO_ENV) else {
        return;
    };
    let logs_dir = Path::new(&std::env::var_os(LOGS_DIR_ENV).unwrap()).to_path_buf();
    let running = logs_dir.join("widget.running");

    let before = now_unix_secs();
    yard_log::start(yard_product::Product {
        name: "widget",
        version: "2.0.0",
        identifier: "com.example.widget",
    });
    yard_log::open_files(&logs_dir);
    let after = now_unix_secs();

    assert!(
        !logs_dir.join("lifecycle.jsonl").exists(),
        "trace-off open_files must remove stale lifecycle.jsonl"
    );
    assert!(
        !logs_dir.join("lifecycle.old.jsonl").exists(),
        "trace-off open_files must remove stale lifecycle.old.jsonl"
    );
    assert!(
        running.exists(),
        "trace-off open_files must create widget.running"
    );
    let content = fs::read_to_string(&running).expect("read widget.running");
    assert!(
        content.contains("2.0.0"),
        "widget.running must hold current version: {content:?}"
    );
    let has_ts = content
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| part.len() >= 9)
        .filter_map(|part| part.parse::<u64>().ok())
        .any(|ts| (before..=after).contains(&ts));
    assert!(
        has_ts,
        "widget.running must hold start time in {before}..={after}: {content:?}"
    );
    assert!(
        !content.contains('/') && !content.contains('\\'),
        "widget.running must not contain paths: {content:?}"
    );
    if scenario == "unclean_and_stale" {
        assert!(
            !content.contains("0.9.1") && !content.contains("1700000123"),
            "widget.running must be replaced with current run info: {content:?}"
        );
    }

    yard_log::finish();
    assert!(
        !running.exists(),
        "trace-off finish() must remove widget.running"
    );
}

#[test]
fn unclean_marker_and_stale_lifecycle_old_work_with_trace_off() {
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().join("logs");
    fs::create_dir_all(&logs).unwrap();
    fs::write(
        logs.join("widget.running"),
        "version=0.9.1 started=1700000123\n",
    )
    .unwrap();
    fs::write(
        logs.join("lifecycle.jsonl"),
        "{\"kind\":\"run-start\",\"name\":\"stale\"}\n",
    )
    .unwrap();
    fs::write(
        logs.join("lifecycle.old.jsonl"),
        "{\"kind\":\"run-start\",\"name\":\"stale-old\"}\n",
    )
    .unwrap();

    let stderr_path = dir.path().join("child.stderr");
    let mut child = spawn_child(
        "unclean_and_stale",
        &logs,
        Stdio::from(File::create(&stderr_path).unwrap()),
    );
    let status = wait_for_child(&mut child, "unclean_and_stale");
    let stderr = fs::read_to_string(&stderr_path).unwrap_or_default();
    assert!(status.success(), "child failed ({status}):\n{stderr}");

    assert!(!logs.join("widget.running").exists());
    assert!(!logs.join("lifecycle.jsonl").exists());
    assert!(!logs.join("lifecycle.old.jsonl").exists());

    let diagnostic = fs::read_to_string(logs.join("widget.log")).expect("widget.log");
    let warns: Vec<&str> = diagnostic
        .lines()
        .filter(|line| line.contains(UNCLEAN_WARN))
        .collect();
    assert_eq!(
        warns.len(),
        1,
        "expected exactly one unclean WARN in widget.log:\n{diagnostic}"
    );
    let line = warns[0];
    assert!(line.contains("WARN"), "{line:?}");
    assert!(line.contains("0.9.1"), "{line:?}");
    assert!(line.contains("1700000123"), "{line:?}");
    let logs_str = logs.display().to_string();
    assert!(
        !line.contains(&logs_str),
        "WARN must not leak path: {line:?}"
    );
}

#[test]
fn clean_run_with_trace_off_logs_no_unclean_warning() {
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().join("logs");
    let stderr_path = dir.path().join("child.stderr");
    let mut child = spawn_child(
        "clean",
        &logs,
        Stdio::from(File::create(&stderr_path).unwrap()),
    );
    let status = wait_for_child(&mut child, "clean");
    let stderr = fs::read_to_string(&stderr_path).unwrap_or_default();
    assert!(status.success(), "child failed ({status}):\n{stderr}");

    let diagnostic = fs::read_to_string(logs.join("widget.log")).expect("widget.log");
    assert!(
        !diagnostic.contains(UNCLEAN_WARN),
        "clean trace-off run must not warn:\n{diagnostic}"
    );
}
