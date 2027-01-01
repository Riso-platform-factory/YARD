//! In-process tracing and diagnostic log capture for tests.

#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

mod capture;

pub use capture::*;
