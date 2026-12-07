//! Headless application and logging helpers for extension tests.

pub mod harness;
pub mod logs;

#[cfg(feature = "dev")]
mod dev;
#[cfg(feature = "dev")]
use dev::{SystemEventsFixture, install_test_system_events};
#[cfg(not(feature = "dev"))]
#[path = "harness/system_events_disabled.rs"]
mod system_events_disabled;
#[cfg(not(feature = "dev"))]
use system_events_disabled::{SystemEventsFixture, install_test_system_events};

pub use harness::{TestApp, TestAppBuilder, press_key};
pub use logs::{
    DiagnosticRecord, Trace, TraceGroup, TraceLine, capture_logs, capture_logs_on_all_threads,
    capture_trace,
};
