//! Each panic scenario runs in a subprocess with fresh logger statics.

use std::{
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const CHILD: &str = "YARD_TEST_EARLY_PANIC_PATH";

#[test]
fn panic_child() {
    let Some(path) = std::env::var_os(CHILD) else {
        return;
    };
    yard_log::start(yard_product::Product {
        name: "early-panic",
        version: "1",
        identifier: "test.early-panic",
    });
    // The paths engine supplies this safe path before normal open_files.
    yard_log::set_emergency_log_path(&PathBuf::from(path));
    log::warn!("EARLY_BUFFERED_MARKER");
    panic!("EARLY_PANIC_PAYLOAD");
}

fn run_child(path: &std::path::Path) {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "panic_child", "--nocapture"])
        .env(CHILD, path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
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
            return;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("pre-open panic hook deadlocked");
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn pre_open_panic_persists_buffer_and_payload() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("logs/early-panic.log");
    run_child(&file);
    let text = std::fs::read_to_string(file).expect("pre-open panic must persist diagnostics");
    assert!(text.contains("EARLY_BUFFERED_MARKER"), "{text}");
    assert!(text.contains("EARLY_PANIC_PAYLOAD"), "{text}");
}

#[test]
fn unavailable_emergency_directory_does_not_recursively_panic_or_hang() {
    let dir = tempfile::tempdir().unwrap();
    let blocker = dir.path().join("regular-file");
    std::fs::write(&blocker, "not a directory").unwrap();
    run_child(&blocker.join("early-panic.log"));
}
