//! The application's config, data, and logs directories.

#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

mod directories;
mod file_check;
mod profile_lock;
mod write_atomic;
pub use directories::*;
pub use file_check::*;
pub use profile_lock::*;
pub use write_atomic::*;
