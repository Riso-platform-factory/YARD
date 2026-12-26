//! Child-process tests for registered intentional panic boundaries in `yard_log`.
//!
//! Uses the proposed seam `yard_log::register_panic_boundary(fn() -> bool)` so
//! `panic_abort_child.rs` can compile and run tests 1, 2, and 5 before the seam lands.

use serde_json::Value;
use std::{
    cell::Cell,
    fmt, fs,
    panic::{AssertUnwindSafe, catch_unwind, panic_any},
    path::Path,
    process::{Command, ExitStatus, Stdio},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    thread,
    time::{Duration, Instant},
};

const SCENARIO_ENV: &str = "YARD_TEST_PANIC_BOUNDARY_SCENARIO";
const LOGS_DIR_ENV: &str = "YARD_TEST_PANIC_BOUNDARY_LOGS_DIR";
const CHILD_TIMEOUT: Duration = Duration::from_secs(10);

const CAUGHT_MESSAGE: &str = "BOUNDARY_CAUGHT_PANIC";
const SECRET_DISPLAY_DEBUG: &str = "SECRET_DISPLAY_DEBUG_SENTINEL";
const SECRET_STRING_PAYLOAD: &str = "SECRET_STRING_PANIC_PAYLOAD";

thread_local! {
    static IN_TEST_BOUNDARY: Cell<bool> = const { Cell::new(false) };
}

static PREVIOUS_HOOK_CALLS: AtomicUsize = AtomicUsize::new(0);
static PAYLOAD_FORMATTED: AtomicBool = AtomicBool::new(false);

fn in_test_boundary() -> bool {
    IN_TEST_BOUNDARY.get()
}

fn with_test_boundary<R>(f: impl FnOnce() -> R) -> R {
    IN_TEST_BOUNDARY.with(|flag| {
        let previous = flag.replace(true);
        let result = f();
        flag.set(previous);
        result
    })
}

struct SecretPayload;

impl fmt::Display for SecretPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        PAYLOAD_FORMATTED.store(true, Ordering::SeqCst);
        f.write_str(SECRET_DISPLAY_DEBUG)
    }
}

impl fmt::Debug for SecretPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        PAYLOAD_FORMATTED.store(true, Ordering::SeqCst);
        f.write_str(SECRET_DISPLAY_DEBUG)
    }
}

fn sample_product() -> yard_product::Product {
    yard_product::Product {
        name: "sample",
        version: "1",
        identifier: "com.example.sample",
    }
}

fn run_child(scenario: &str, logs_dir: &Path) -> (ExitStatus, String) {
    let stderr_path = logs_dir.join("child.stderr");
    fs::create_dir_all(logs_dir).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_runner", "--nocapture", "--test-threads=1"])
        .env(SCENARIO_ENV, scenario)
        .env(LOGS_DIR_ENV, logs_dir)
        .env("SAMPLE_LIFECYCLE", "info")
        .env("SAMPLE_LOG", "info")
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
    let emergency = logs_dir.join("emergency.log");

    std::panic::set_hook(Box::new(|_| {
        PREVIOUS_HOOK_CALLS.fetch_add(1, Ordering::SeqCst);
    }));
    yard_log::start(sample_product());
    yard_log::set_emergency_log_path(&emergency);
    yard_log::open_files(&logs_dir);
    yard_log::register_panic_boundary(in_test_boundary);

    match scenario.as_str() {
        "caught_boundary_does_not_abort" => {
            let group = tracing::info_span!("boundary-work").entered();
            let result = with_test_boundary(|| {
                catch_unwind(AssertUnwindSafe(|| panic!("{CAUGHT_MESSAGE}")))
            });
            assert!(result.is_err(), "expected boundary panic to be caught");
            assert_eq!(
                PREVIOUS_HOOK_CALLS.load(Ordering::SeqCst),
                0,
                "previous hook must not be called for a registered boundary panic"
            );
            log::info!("AFTER_BOUNDARY_PANIC");
            tracing::info!("after-boundary-lifecycle");
            drop(group);
        }
        "boundary_payload_never_formatted" => {
            let custom =
                with_test_boundary(|| catch_unwind(AssertUnwindSafe(|| panic_any(SecretPayload))));
            assert!(
                custom.is_err(),
                "expected custom payload panic to be caught"
            );
            let text = with_test_boundary(|| {
                catch_unwind(AssertUnwindSafe(|| panic!("{SECRET_STRING_PAYLOAD}")))
            });
            assert!(text.is_err(), "expected string payload panic to be caught");
            assert!(
                !PAYLOAD_FORMATTED.load(Ordering::SeqCst),
                "boundary panic payload Display/Debug must never be called"
            );
            assert_eq!(
                PREVIOUS_HOOK_CALLS.load(Ordering::SeqCst),
                0,
                "previous hook must not be called for a registered boundary panic"
            );
            log::info!("AFTER_SECRET_BOUNDARY_PANICS");
        }
        other => panic!("unknown child scenario {other:?}"),
    }
}

#[test]
fn a_panic_caught_inside_a_registered_boundary_does_not_abort() {
    let dir = tempfile::tempdir().unwrap();
    let (status, stderr) = run_child("caught_boundary_does_not_abort", dir.path());
    assert!(
        status.success(),
        "boundary panic must not abort (status {status}):\n{stderr}"
    );

    let diagnostic = fs::read_to_string(dir.path().join("sample.log")).expect("sample.log");
    assert!(
        diagnostic.contains("AFTER_BOUNDARY_PANIC"),
        "expected normal log after caught panic:\n{diagnostic}"
    );
    assert!(
        !diagnostic.contains(CAUGHT_MESSAGE),
        "boundary panic must not be logged by yard_log:\n{diagnostic}"
    );

    let lifecycle =
        fs::read_to_string(dir.path().join("lifecycle.jsonl")).expect("lifecycle.jsonl");
    assert!(
        lifecycle.contains("after-boundary-lifecycle"),
        "expected lifecycle event after caught panic:\n{lifecycle}"
    );
    assert!(
        !lifecycle.contains(CAUGHT_MESSAGE),
        "boundary panic must not appear in lifecycle.jsonl:\n{lifecycle}"
    );
    let records: Vec<Value> = lifecycle
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        records.last().and_then(|record| record["kind"].as_str()),
        Some("run-end"),
        "{lifecycle}"
    );
    assert!(
        records
            .iter()
            .filter(|record| record["kind"] == "group-end")
            .all(|record| record["outcome"] != "failure"),
        "registered boundary panic must not mark any group failed:\n{lifecycle}"
    );
}

#[test]
fn a_boundary_panic_payload_is_never_formatted() {
    let dir = tempfile::tempdir().unwrap();
    let (status, stderr) = run_child("boundary_payload_never_formatted", dir.path());
    assert!(
        status.success(),
        "boundary panic must not abort (status {status}):\n{stderr}"
    );

    let diagnostic = fs::read_to_string(dir.path().join("sample.log")).expect("sample.log");
    assert!(
        diagnostic.contains("AFTER_SECRET_BOUNDARY_PANICS"),
        "{diagnostic}"
    );
    let lifecycle =
        fs::read_to_string(dir.path().join("lifecycle.jsonl")).expect("lifecycle.jsonl");
    let emergency = fs::read_to_string(dir.path().join("emergency.log")).unwrap_or_default();

    for (label, content) in [
        ("sample.log", diagnostic.as_str()),
        ("lifecycle.jsonl", lifecycle.as_str()),
        ("emergency.log", emergency.as_str()),
        ("stderr", stderr.as_str()),
    ] {
        for secret in [SECRET_DISPLAY_DEBUG, SECRET_STRING_PAYLOAD] {
            assert!(
                !content.contains(secret),
                "{label} leaked boundary panic secret {secret:?}:\n{content}"
            );
        }
    }
}
