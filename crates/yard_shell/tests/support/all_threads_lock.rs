//! File-level binary lock for integration tests that use
//! `yard_test::capture_logs_on_all_threads`.
//!
//! Each integration test file compiles as its own binary, so importing this
//! helper gives that binary one shared lock that serializes every test across
//! its entire body, background work, and `TestAppContext` shutdown.
#![allow(dead_code)]

use gpui::TestAppContext;
use std::{
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    sync::{Condvar, Mutex},
};

struct BinaryLock {
    held: Mutex<bool>,
    ready: Condvar,
}

static LOCK: BinaryLock = BinaryLock {
    held: Mutex::new(false),
    ready: Condvar::new(),
};

/// Releases the binary lock when dropped, even if the test panics.
///
/// Backed by `Mutex<bool>` + `Condvar` rather than holding a `MutexGuard`, so
/// `async` tests may hold it across `.await` points without triggering
/// `clippy::await_holding_lock`.
pub struct TestLockGuard {
    _private: (),
}

impl Drop for TestLockGuard {
    fn drop(&mut self) {
        let mut held = LOCK
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *held = false;
        LOCK.ready.notify_one();
    }
}

/// Acquires the binary lock for the duration of the returned guard.
pub fn lock_binary() -> TestLockGuard {
    let mut held = LOCK
        .held
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    while *held {
        held = LOCK
            .ready
            .wait(held)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
    }
    *held = true;
    TestLockGuard { _private: () }
}

/// Runs a `#[gpui::test]` body under the binary lock and shuts down `cx` while
/// the lock is still held so background workers and backends finish before the
/// next test can start a capture.
pub fn run_locked_gpui(cx: &mut TestAppContext, body: impl FnOnce(&mut TestAppContext)) {
    let _lock = lock_binary();
    let result = catch_unwind(AssertUnwindSafe(|| body(cx)));
    cx.quit();
    cx.run_until_parked();
    if let Err(payload) = result {
        resume_unwind(payload);
    }
}
