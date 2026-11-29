//! Application startup for YARD.

mod startup;
pub use startup::*;

#[cfg(feature = "dev")]
pub mod dev;
