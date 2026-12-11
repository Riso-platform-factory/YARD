//! Headless application and logging helpers for extension tests.

pub mod harness;
pub mod logs;

#[cfg(feature = "dev")]
mod dev;
#[cfg(feature = "dev")]
use dev::{SpellcheckFixture, install_test_spellcheck};
#[cfg(not(feature = "dev"))]
#[path = "harness/spellcheck_disabled.rs"]
mod spellcheck_disabled;
#[cfg(not(feature = "dev"))]
use spellcheck_disabled::{SpellcheckFixture, install_test_spellcheck};

pub use harness::{TestApp, TestAppBuilder, press_key};
pub use logs::{
    DiagnosticRecord, Trace, TraceGroup, TraceLine, capture_logs, capture_logs_on_all_threads,
    capture_trace,
};
