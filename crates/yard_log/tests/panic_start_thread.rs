//! Child-process test: a start-thread panic finishes the lifecycle run as failed,
//! logs the panic and backtrace, flushes, and aborts the process.

use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

const CHILD_LOGS_DIR: &str = "YARD_TEST_PANIC_START_THREAD";
const CHILD_TIMEOUT: Duration = Duration::from_secs(10);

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

#[test]
fn panic_child() {
    let Some(logs_dir) = std::env::var_os(CHILD_LOGS_DIR) else {
        return;
    };
    yard_log::start(yard_product::Product {
        name: "sample",
        version: "1",
        identifier: "com.example.sample",
    });
    yard_log::open_files(Path::new(&logs_dir));
    let outer = tracing::info_span!("outer-work");
    let _outer = outer.enter();
    let inner = tracing::info_span!("panic-work");
    let _inner = inner.enter();
    panic!("start thread panic");
}

#[test]
fn panic_on_start_thread_finishes_failed_and_aborts() {
    let home = tempfile::tempdir().unwrap();
    let stderr_path = home.path().join("child.stderr");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "panic_child", "--nocapture", "--test-threads=1"])
        .env(CHILD_LOGS_DIR, home.path())
        .env("SAMPLE_LIFECYCLE", "info")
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
            panic!("start-thread panic hook deadlocked");
        }
        thread::sleep(Duration::from_millis(10));
    };
    let stderr = fs::read_to_string(&stderr_path).unwrap_or_default();
    assert_aborted(status, &stderr);

    let text = fs::read_to_string(home.path().join("lifecycle.jsonl")).unwrap();
    let records: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(records.last().unwrap()["kind"], "run-end", "{text}");
    assert_eq!(
        records.iter().filter(|r| r["kind"] == "run-end").count(),
        1,
        "{text}"
    );
    for name in ["outer-work", "panic-work", "app-startup"] {
        let start = records
            .iter()
            .find(|r| r["kind"] == "group-start" && r["name"] == name)
            .unwrap();
        let ends: Vec<_> = records
            .iter()
            .filter(|r| r["kind"] == "group-end" && r["id"] == start["id"])
            .collect();
        assert_eq!(ends.len(), 1, "{text}");
        assert_eq!(ends[0]["outcome"], "failure", "{text}");
    }
    let diagnostic = fs::read_to_string(home.path().join("sample.log")).unwrap();
    assert!(diagnostic.contains("start thread panic"), "{diagnostic}");
    assert!(
        diagnostic.contains("   0:") && diagnostic.contains("   1:"),
        "expected backtrace frames in diagnostic log:\n{diagnostic}"
    );
}
