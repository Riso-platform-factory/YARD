#![allow(clippy::disallowed_methods, reason = "tour fixtures")]
#![cfg(feature = "dev")]

mod tour;
pub use tour::init;

#[path = "../../tour_page.rs"]
mod tour_page;
