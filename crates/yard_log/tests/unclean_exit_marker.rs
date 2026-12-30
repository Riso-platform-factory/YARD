//! Child-process tests for YARD #173 item 3: `<logs>/<name>.running` marks a
//! run that has not ended cleanly, is removed by `finish()` (and `exit()`),
//! stays after a panic abort or kill, and causes the next `open_files` to log
//! one `WARN` in both the diagnostic log and the `log-open` trace group without
//! leaking any path.
//!
//! Each scenario runs in a child process because `yard_log::start` installs
//! process-wide logging state.

use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const SCENARIO_ENV: &str = "YARD_TEST_RUNNING_SCENARIO";
const LOGS_DIR_ENV: &str = "YARD_TEST_RUNNING_LOGS_DIR";
const PRODUCT_NAME_ENV: &str = "YARD_TEST_RUNNING_NAME";
const PRODUCT_VERSION_ENV: &str = "YARD_TEST_RUNNING_VERSION";
const CHILD_TIMEOUT: Duration = Duration::from_secs(10);
const UNCLEAN_WARN: &str = "the previous run did not end cleanly";

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after unix epoch")
        .as_secs()
}

fn product_from_env() -> yard_product::Product {
    let name: &'static str = Box::leak(std::env::var(PRODUCT_NAME_ENV).unwrap().into_boxed_str());
    let version: &'static str =
        Box::leak(std::env::var(PRODUCT_VERSION_ENV).unwrap().into_boxed_str());
    let identifier: &'static str = Box::leak(format!("com.example.{name}").into_boxed_str());
    yard_product::Product {
        name,
        version,
        identifier,
    }
}

fn spawn_child(
    scenario: &str,
    logs_dir: &Path,
    name: &str,
    version: &str,
    stdin: Stdio,
    stdout: Stdio,
    stderr: Stdio,
) -> Child {
    fs::create_dir_all(logs_dir).unwrap();
    let prefix = name.to_ascii_uppercase();
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_runner", "--nocapture", "--test-threads=1"])
        .env(SCENARIO_ENV, scenario)
        .env(LOGS_DIR_ENV, logs_dir)
        .env(PRODUCT_NAME_ENV, name)
        .env(PRODUCT_VERSION_ENV, version)
        .env(format!("{prefix}_LIFECYCLE"), "info")
        .env(format!("{prefix}_LOG"), "info")
        .stdin(stdin)
        .stdout(stdout)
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

fn parse_started_timestamp(content: &str, before_secs: u64, after_secs: u64) -> u64 {
    content
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| part.len() >= 9)
        .filter_map(|part| part.parse::<u64>().ok())
        .find(|ts| (before_secs..=after_secs).contains(ts))
        .unwrap_or_else(|| {
            panic!(
                "expected unix-seconds start time in {before_secs}..={after_secs} inside running marker: {content:?}"
            )
        })
}

fn assert_running_marker(
    content: &str,
    expected_version: &str,
    before_secs: u64,
    after_secs: u64,
    logs_dir: &Path,
) -> u64 {
    assert!(
        content.contains(expected_version),
        "running marker must contain version {expected_version:?}, got {content:?}"
    );
    let started = parse_started_timestamp(content, before_secs, after_secs);
    let logs_str = logs_dir.display().to_string();
    assert!(
        !content.contains(&logs_str),
        "running marker must not contain logs path {logs_str:?}: {content:?}"
    );
    assert!(
        !content.contains('/') && !content.contains('\\'),
        "running marker must not contain path separators: {content:?}"
    );
    started
}

fn assert_no_path(text: &str, logs_dir: &Path, name: &str, label: &str) {
    let logs_str = logs_dir.display().to_string();
    let running_str = logs_dir
        .join(format!("{name}.running"))
        .display()
        .to_string();
    assert!(
        !text.contains(&logs_str) && !text.contains(&running_str),
        "{label} must not contain any path ({logs_str:?}): {text:?}"
    );
    if let Some(parent) = logs_dir.parent() {
        let parent_str = parent.display().to_string();
        assert!(
            !text.contains(&parent_str),
            "{label} must not contain parent path ({parent_str:?}): {text:?}"
        );
    }
}

fn assert_unclean_warn(logs_dir: &Path, name: &str, expected_version: &str, expected_started: u64) {
    let started_str = expected_started.to_string();
    let diagnostic = fs::read_to_string(logs_dir.join(format!("{name}.log")))
        .expect("diagnostic log must exist");
    let diag_warns: Vec<&str> = diagnostic
        .lines()
        .filter(|line| line.contains(UNCLEAN_WARN))
        .collect();
    assert_eq!(
        diag_warns.len(),
        1,
        "expected exactly one {UNCLEAN_WARN:?} in diagnostic log:\n{diagnostic}"
    );
    let warn_line = diag_warns[0];
    assert!(
        warn_line.contains("WARN"),
        "expected WARN level for unclean exit in diagnostic log: {warn_line:?}"
    );
    assert!(
        warn_line.contains(expected_version),
        "expected previous version {expected_version:?} in diagnostic WARN: {warn_line:?}"
    );
    assert!(
        warn_line.contains(&started_str),
        "expected previous start time {started_str:?} in diagnostic WARN: {warn_line:?}"
    );
    assert_no_path(warn_line, logs_dir, name, "diagnostic WARN");

    let lifecycle =
        fs::read_to_string(logs_dir.join("lifecycle.jsonl")).expect("lifecycle.jsonl must exist");
    let records: Vec<Value> = lifecycle
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("valid lifecycle JSON line"))
        .collect();
    let log_open = records
        .iter()
        .find(|record| record["kind"] == "group-start" && record["name"] == "log-open")
        .unwrap_or_else(|| panic!("missing log-open group in:\n{lifecycle}"));
    let trace_warns: Vec<&Value> = records
        .iter()
        .filter(|record| {
            record["kind"] == "line"
                && record["message"]
                    .as_str()
                    .is_some_and(|message| message.contains(UNCLEAN_WARN))
        })
        .collect();
    assert_eq!(
        trace_warns.len(),
        1,
        "expected exactly one {UNCLEAN_WARN:?} in lifecycle.jsonl:\n{lifecycle}"
    );
    let record = trace_warns[0];
    assert_eq!(record["level"], "WARN", "trace record: {record}");
    assert_eq!(
        record["group"], log_open["id"],
        "unclean exit WARN must be inside log-open: {record}"
    );
    let message = record["message"].as_str().unwrap_or("");
    let fields_text = record["fields"].to_string();
    assert!(
        message.contains(expected_version) || fields_text.contains(expected_version),
        "expected previous version {expected_version:?} in trace WARN message or fields: {record}"
    );
    assert!(
        message.contains(&started_str) || fields_text.contains(&started_str),
        "expected previous start time {started_str:?} in trace WARN message or fields: {record}"
    );
    assert_no_path(message, logs_dir, name, "trace WARN message");
    assert_no_path(&fields_text, logs_dir, name, "trace WARN fields");
}

#[test]
fn child_runner() {
    let Ok(scenario) = std::env::var(SCENARIO_ENV) else {
        return;
    };
    let logs_dir = Path::new(&std::env::var_os(LOGS_DIR_ENV).unwrap()).to_path_buf();
    let product = product_from_env();
    let name = product.name;
    let version = product.version;
    let running = logs_dir.join(format!("{name}.running"));

    let before = now_unix_secs();
    yard_log::start(product);
    yard_log::open_files(&logs_dir);
    let after = now_unix_secs();

    match scenario.as_str() {
        "clean_finish" => {
            assert!(
                running.exists(),
                "expected {} to exist right after open_files",
                running.display()
            );
            let content = fs::read_to_string(&running).expect("read running marker");
            assert_running_marker(&content, version, before, after, &logs_dir);
            assert!(
                !logs_dir.join(".running").exists(),
                "marker must be <name>.running, not .running"
            );
            yard_log::finish();
            assert!(
                !running.exists(),
                "expected {} to be removed by finish()",
                running.display()
            );
        }
        "exit_clean" => {
            assert!(
                running.exists(),
                "expected {} to exist right after open_files",
                running.display()
            );
            yard_log::exit(0);
        }
        "panic_abort" => {
            assert!(
                running.exists(),
                "expected {} to exist before panic",
                running.display()
            );
            panic!("intentional unclean panic");
        }
        "wait_for_kill" => {
            assert!(
                running.exists(),
                "expected {} to exist before waiting for kill",
                running.display()
            );
            let mut stdout = std::io::stdout().lock();
            writeln!(stdout, "ready").unwrap();
            stdout.flush().unwrap();
            let mut buf = [0u8; 1];
            let _ = std::io::stdin().read(&mut buf);
        }
        other => panic!("unknown running marker scenario {other:?}"),
    }
}

#[test]
fn clean_run_creates_and_removes_running_marker() {
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().join("logs");
    let stderr_path = dir.path().join("child.stderr");
    let mut child = spawn_child(
        "clean_finish",
        &logs,
        "widget",
        "1.2.3",
        Stdio::null(),
        Stdio::null(),
        Stdio::from(fs::File::create(&stderr_path).unwrap()),
    );
    let status = wait_for_child(&mut child, "clean_finish");
    let stderr = fs::read_to_string(&stderr_path).unwrap_or_default();
    assert!(status.success(), "child failed ({status}):\n{stderr}");

    assert!(!logs.join("widget.running").exists());
    let diagnostic = fs::read_to_string(logs.join("widget.log")).expect("widget.log");
    assert!(
        !diagnostic.contains(UNCLEAN_WARN),
        "clean start must not warn about previous unclean run:\n{diagnostic}"
    );
    let lifecycle = fs::read_to_string(logs.join("lifecycle.jsonl")).expect("lifecycle.jsonl");
    assert!(
        !lifecycle.contains(UNCLEAN_WARN),
        "clean start must not warn in lifecycle trace:\n{lifecycle}"
    );
}

#[test]
fn exit_removes_running_marker() {
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().join("logs");
    let stderr_path = dir.path().join("child.stderr");
    let mut child = spawn_child(
        "exit_clean",
        &logs,
        "sample",
        "1.0.0",
        Stdio::null(),
        Stdio::null(),
        Stdio::from(fs::File::create(&stderr_path).unwrap()),
    );
    let status = wait_for_child(&mut child, "exit_clean");
    let stderr = fs::read_to_string(&stderr_path).unwrap_or_default();
    assert!(status.success(), "child failed ({status}):\n{stderr}");
    assert!(
        !logs.join("sample.running").exists(),
        "yard_log::exit must remove sample.running"
    );
}

#[test]
fn panic_leaves_running_marker_and_next_run_warns_once() {
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().join("logs");
    let stderr_one = dir.path().join("run1.stderr");
    let before_one = now_unix_secs();
    let mut run1 = spawn_child(
        "panic_abort",
        &logs,
        "sample",
        "1.2.3",
        Stdio::null(),
        Stdio::null(),
        Stdio::from(fs::File::create(&stderr_one).unwrap()),
    );
    let status1 = wait_for_child(&mut run1, "panic_abort");
    let after_one = now_unix_secs();
    let stderr1 = fs::read_to_string(&stderr_one).unwrap_or_default();
    assert_aborted(status1, &stderr1);

    let running = logs.join("sample.running");
    assert!(
        running.exists(),
        "panic abort must leave sample.running behind"
    );
    let marker1 = fs::read_to_string(&running).expect("read marker after panic");
    let started1 = assert_running_marker(&marker1, "1.2.3", before_one, after_one, &logs);

    let stderr_two = dir.path().join("run2.stderr");
    let mut run2 = spawn_child(
        "clean_finish",
        &logs,
        "sample",
        "2.0.0",
        Stdio::null(),
        Stdio::null(),
        Stdio::from(fs::File::create(&stderr_two).unwrap()),
    );
    let status2 = wait_for_child(&mut run2, "clean_finish");
    let stderr2 = fs::read_to_string(&stderr_two).unwrap_or_default();
    assert!(status2.success(), "run2 failed ({status2}):\n{stderr2}");
    assert!(!running.exists(), "clean run2 must remove sample.running");

    assert_unclean_warn(&logs, "sample", "1.2.3", started1);
}

#[test]
fn kill_leaves_running_marker_and_next_run_warns_once() {
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().join("logs");
    let before_one = now_unix_secs();
    let mut run1 = spawn_child(
        "wait_for_kill",
        &logs,
        "sample",
        "0.8.4",
        Stdio::piped(),
        Stdio::piped(),
        Stdio::null(),
    );
    let stdout = run1.stdout.take().unwrap();
    let (ready_tx, ready_rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(text) = line else {
                break;
            };
            let trimmed = text
                .strip_prefix("test child_runner ... ")
                .unwrap_or(&text)
                .trim();
            if trimmed == "ready" {
                ready_tx.send(()).ok();
                break;
            }
        }
    });
    ready_rx
        .recv_timeout(CHILD_TIMEOUT)
        .expect("timed out waiting for child ready line");

    let running = logs.join("sample.running");
    assert!(running.exists(), "sample.running must exist before kill");
    let _ = run1.kill();
    let _ = wait_for_child(&mut run1, "wait_for_kill");
    let after_one = now_unix_secs();

    assert!(running.exists(), "kill must leave sample.running behind");
    let marker1 = fs::read_to_string(&running).expect("read marker after kill");
    let started1 = assert_running_marker(&marker1, "0.8.4", before_one, after_one, &logs);

    let stderr_two = dir.path().join("run2.stderr");
    let mut run2 = spawn_child(
        "clean_finish",
        &logs,
        "sample",
        "0.8.5",
        Stdio::null(),
        Stdio::null(),
        Stdio::from(fs::File::create(&stderr_two).unwrap()),
    );
    let status2 = wait_for_child(&mut run2, "clean_finish");
    let stderr2 = fs::read_to_string(&stderr_two).unwrap_or_default();
    assert!(status2.success(), "run2 failed ({status2}):\n{stderr2}");
    assert!(!running.exists(), "clean run2 must remove sample.running");

    assert_unclean_warn(&logs, "sample", "0.8.4", started1);
}
