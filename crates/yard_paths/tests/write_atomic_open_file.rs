//! Measure Windows replacement while a different process owns the open handle.
#![cfg(windows)]

use std::{env, fs, os::windows::fs::OpenOptionsExt, path::Path, process::Command};

const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_WRITE: u32 = 2;
const FILE_SHARE_DELETE: u32 = 4;
const CHILD_PATH: &str = "YARD_TEST_OPEN_FILE_CHILD_PATH";

fn measure(test: &str, share: u32) {
    // Re-enter just this test as the writer. The parent holds the reader until
    // the writer has exited, so no timing or readiness handshake is needed.
    if let Some(path) = env::var_os(CHILD_PATH) {
        let path = Path::new(&path);
        let result = yard_paths::write_atomic(path, b"new");
        eprintln!("share_mode={share:#x}, write_atomic={result:?}");
        let bytes = fs::read(path).unwrap();
        match result {
            Ok(()) => assert_eq!(bytes, b"new"),
            Err(error) => {
                assert_eq!(bytes, b"old");
                assert_eq!(share & FILE_SHARE_DELETE, 0, "{error:?}");
                // ERROR_ACCESS_DENIED or ERROR_SHARING_VIOLATION.
                assert!(matches!(error.raw_os_error(), Some(5 | 32)), "{error:?}");
            }
        }
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("open.json");
    fs::write(&path, b"old").unwrap();
    let reader = fs::OpenOptions::new()
        .read(true)
        .share_mode(share)
        .open(&path)
        .unwrap();
    let status = Command::new(env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env(CHILD_PATH, &path)
        .status()
        .unwrap();
    drop(reader);
    assert!(status.success(), "writer exited with {status}");
    assert_eq!(
        fs::read_dir(dir.path()).unwrap().count(),
        1,
        "temporary file left behind"
    );
}

#[test]
fn a_file_open_with_delete_sharing_is_replaced() {
    measure(
        "a_file_open_with_delete_sharing_is_replaced",
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
    );
}

#[test]
fn a_file_open_without_delete_sharing_is_reported_not_corrupted() {
    measure(
        "a_file_open_without_delete_sharing_is_reported_not_corrupted",
        FILE_SHARE_READ | FILE_SHARE_WRITE,
    );
}
