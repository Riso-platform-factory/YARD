#![cfg(all(unix, feature = "test-support"))]

use yard_app::{root_refusal, target_limit};

#[test]
fn only_exact_true_allows_an_effective_root_user() {
    for value in [
        None,
        Some(""),
        Some("1"),
        Some("false"),
        Some("TRUE"),
        Some("True"),
        Some(" true"),
        Some("true "),
        Some("true\n"),
    ] {
        assert!(root_refusal(true, value), "{value:?}");
        assert!(!root_refusal(false, value), "{value:?}");
    }
    assert!(!root_refusal(true, Some("true")));
    assert!(!root_refusal(false, Some("true")));
}

#[test]
fn the_soft_limit_is_capped_by_platform_and_hard_limit_and_never_lowered() {
    for (macos, cap) in [(true, 10_240), (false, 65_536)] {
        assert_eq!(target_limit(256, u64::MAX, macos), Some(cap));
        assert_eq!(target_limit(256, 1_024, macos), Some(1_024));
        assert_eq!(target_limit(1_024, 1_024, macos), None);
        assert_eq!(target_limit(cap, u64::MAX, macos), None);
        assert_eq!(target_limit(cap + 1, u64::MAX, macos), None);
        assert_eq!(target_limit(u64::MAX, u64::MAX, macos), None);
    }
}

// Exercise the real refusal and exit without requiring a privileged runner.
// Only the effective uid is substituted in this copy of the startup module.
#[allow(dead_code)]
mod root {
    mod libc {
        pub use ::libc::*;
        pub unsafe fn geteuid() -> uid_t {
            0
        }
    }
    include!("../src/startup/limits.rs");
}

#[test]
fn root_refusal_exits_one_even_when_stderr_has_no_reader() {
    use std::{
        os::{fd::OwnedFd, unix::net::UnixStream},
        process::{Command, Stdio},
    };
    const CHILD: &str = "YARD_TEST_ROOT_REFUSAL_CHILD";
    if std::env::var_os(CHILD).is_some() {
        root::refuse_root(yard_product::Product::new("sample", "1", "test.sample"));
        return;
    }

    let (writer, reader) = UnixStream::pair().unwrap();
    drop(reader);
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "root_refusal_exits_one_even_when_stderr_has_no_reader",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .env_remove("SAMPLE_ALLOW_ROOT")
        .stdout(Stdio::null())
        .stderr(Stdio::from(OwnedFd::from(writer)))
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(1), "root refusal panicked or returned");
}
