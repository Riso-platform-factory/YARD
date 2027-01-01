#![allow(
    clippy::disallowed_methods,
    reason = "build-time product configuration"
)]
#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

//! The application's build config, `product.toml`, read and checked into
//! Rust types at build time, without GPUI.

pub mod build_script;
mod config;
pub use config::*;
