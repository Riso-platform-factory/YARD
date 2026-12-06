//! The application's shared HTTP client.

mod client;
pub use client::*;
pub use http_client;

#[cfg(feature = "dev")]
mod dev;
#[cfg(feature = "dev")]
pub use dev::*;
