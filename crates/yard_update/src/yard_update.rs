//! Checks the product's update address for a newer version.

#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

mod check;
mod install;
pub use check::*;
pub use install::*;
