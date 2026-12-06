//! The application's shared HTTP client.

mod client;
pub use client::*;
pub use http_client;

mod streams;
pub use streams::*;
