#![allow(clippy::disallowed_methods, reason = "test harness setup and teardown")]

//! Headless application and logging helpers for extension tests.

pub mod harness;
pub mod logs;

pub use harness::{TestApp, TestAppBuilder, press_key};
pub use logs::{
    __ctor, __install_before_main, DiagnosticRecord, Trace, TraceGroup, TraceLine, capture_logs,
    capture_logs_on_all_threads, capture_trace,
};
