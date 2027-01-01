#![allow(clippy::disallowed_methods, reason = "test harness setup and teardown")]
#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

//! Headless application and logging helpers for extension tests.

pub mod harness;
pub use yard_log_capture as logs;

pub use harness::{TestApp, TestAppBuilder, press_key};
pub use yard_log_capture::{
    __ctor, __install_before_main, DiagnosticRecord, Trace, TraceGroup, TraceLine, capture_logs,
    capture_logs_on_all_threads, capture_trace, install_before_main,
};
