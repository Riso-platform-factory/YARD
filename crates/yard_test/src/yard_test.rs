//! Headless application and logging helpers for extension tests.

pub mod harness;
pub mod logs;

#[cfg(feature = "dev")]
#[path = "harness/dock_taskbar.rs"]
mod dock_taskbar;
#[cfg(not(feature = "dev"))]
#[path = "harness/dock_taskbar_disabled.rs"]
mod dock_taskbar;

pub use harness::{TestApp, TestAppBuilder, press_key};
pub use logs::{
    DiagnosticRecord, Trace, TraceGroup, TraceLine, capture_logs, capture_logs_on_all_threads,
    capture_trace,
};
