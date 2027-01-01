//! The application's diagnostic log and lifecycle trace.

#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

mod diagnostic_log;
mod lifecycle_trace;
pub use diagnostic_log::*;

mod result_ext;
pub use result_ext::ResultExt;
