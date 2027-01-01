//! The saved node state format, independent of the user interface.

#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

mod format;
pub use format::*;
mod store;
pub use store::*;
