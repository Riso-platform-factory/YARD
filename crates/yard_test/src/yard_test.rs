//! Headless application and logging helpers for extension tests.

pub mod harness;
pub mod logs;

#[cfg(feature = "dev")]
mod dev;
#[cfg(feature = "dev")]
use dev::{GlobalShortcutsFixture, install_test_global_shortcuts};
#[cfg(not(feature = "dev"))]
#[path = "harness/global_shortcuts_disabled.rs"]
mod global_shortcuts_disabled;
#[cfg(not(feature = "dev"))]
use global_shortcuts_disabled::{GlobalShortcutsFixture, install_test_global_shortcuts};

pub use harness::{TestApp, TestAppBuilder, press_key};
pub use logs::{
    DiagnosticRecord, Trace, TraceGroup, TraceLine, capture_logs, capture_logs_on_all_threads,
    capture_trace,
};
