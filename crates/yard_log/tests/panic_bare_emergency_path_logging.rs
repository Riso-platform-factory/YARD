//! A bare relative emergency filename is resolved in the child's private directory.
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
const CHILD: &str = "YARD_TEST_BARE_EMERGENCY";
#[test]
fn panic_child() {
    if std::env::var_os(CHILD).is_none() {
        return;
    }
    yard_log::start(yard_product::Product {
        name: "bare-emergency",
        version: "1",
        identifier: "test.bare-emergency",
    });
    yard_log::set_emergency_log_path(Path::new("crash.log"));
    log::warn!("BARE_EARLY_MARKER");
    panic!("BARE_PANIC_MARKER");
}
#[test]
fn bare_emergency_path_persists_early_lines_and_panic() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "panic_child", "--nocapture"])
        .env(CHILD, "1")
        .current_dir(dir.path())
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
            break;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("panic hook deadlocked");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let text =
        fs::read_to_string(dir.path().join("crash.log")).expect("bare path must be writable");
    assert!(text.contains("BARE_EARLY_MARKER"), "{text}");
    assert!(text.contains("BARE_PANIC_MARKER"), "{text}");
}
