//! Fresh process per panic: lifecycle and diagnostic globals never share a test process.
use std::{
    fs,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
const CHILD: &str = "YARD_TEST_PREOPEN_LIFECYCLE";

#[test]
fn panic_child() {
    if std::env::var_os(CHILD).is_none() {
        return;
    }
    yard_log::start(yard_product::Product {
        name: "lifecycle-panic",
        version: "1",
        identifier: "test.lifecycle-panic",
    });
    log::warn!("UNIQUE_EARLY_LINE");
    panic!("UNIQUE_PANIC_PAYLOAD");
}

fn stderr_from_panic() -> String {
    let dir = tempfile::tempdir().unwrap();
    let stderr = dir.path().join("stderr");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "panic_child", "--nocapture"])
        .env(CHILD, "1")
        .env("LIFECYCLE_PANIC_LIFECYCLE", "trace")
        .stdout(Stdio::null())
        .stderr(fs::File::create(&stderr).unwrap())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(
                !status.success(),
                "expected pre-open panic to abort, got success ({status})"
            );
            assert_ne!(
                status.code(),
                Some(101),
                "expected abort rather than normal unwind exit 101 ({status})"
            );
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                assert_eq!(
                    status.signal(),
                    Some(libc::SIGABRT),
                    "expected SIGABRT on Unix ({status})"
                );
            }
            return fs::read_to_string(stderr).unwrap();
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("panic hook deadlocked");
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn pre_open_panic_records_error_in_lifecycle() {
    let stderr = stderr_from_panic();
    assert!(
        stderr
            .lines()
            .any(|line| line.contains("ERROR") && line.contains("panicked at")),
        "missing lifecycle panic ERROR: {stderr}"
    );
    assert!(
        stderr
            .split("run-end")
            .next()
            .unwrap()
            .contains("UNIQUE_PANIC_PAYLOAD"),
        "panic payload must precede lifecycle run-end: {stderr}"
    );
}

#[test]
fn pre_open_panic_prints_early_lines_once() {
    let stderr = stderr_from_panic();
    assert_eq!(
        stderr.matches("UNIQUE_EARLY_LINE").count(),
        1,
        "early line printed twice: {stderr}"
    );
}
