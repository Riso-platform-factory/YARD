//! Loading and migrating versioned JSON files.

#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

mod migrate;
pub use migrate::*;
