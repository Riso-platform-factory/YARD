//! This binary alone changes its process-wide soft limit. The hard limit stays intact.
#![cfg(all(unix, feature = "test-support"))]

use std::io;

fn limits() -> libc::rlimit {
    let mut current = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: current is writable for the entire call.
    let result = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut current) };
    assert_eq!(result, 0, "{}", io::Error::last_os_error());
    current
}

#[test]
fn the_soft_limit_is_raised_to_the_target_or_the_hard_limit() {
    let mut low = limits();
    let cap = if cfg!(target_os = "macos") {
        10_240
    } else {
        65_536
    };
    let target = low.rlim_max.min(cap);
    low.rlim_cur = 256.min(target / 2);
    // SAFETY: low is a valid, initialized rlimit and remains live during setrlimit.
    let result = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &low) };
    assert_eq!(result, 0, "{}", io::Error::last_os_error());
    assert_eq!(limits().rlim_cur, low.rlim_cur);
    yard_app::raise_open_file_limit();
    let raised = limits();
    assert_eq!(raised.rlim_cur, target);
    assert_eq!(raised.rlim_max, low.rlim_max);
}
