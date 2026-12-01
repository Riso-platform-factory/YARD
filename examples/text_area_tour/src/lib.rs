//! The text-area tour. Its implementation needs the `dev` feature, because
//! `TextArea` is still a dev part of `yard_ui`; without it the crate is empty.

#[cfg(feature = "dev")]
mod tour;
#[cfg(feature = "dev")]
pub use tour::*;
