//! The application's diagnostic log and lifecycle trace.

mod diagnostic_log;
mod lifecycle_trace;
pub use diagnostic_log::*;

mod result_ext;
pub use result_ext::ResultExt;
