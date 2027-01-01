//! The application's shared HTTP client.

#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

mod client;
pub use client::*;
pub use http_client;

mod streams;
pub use streams::*;
