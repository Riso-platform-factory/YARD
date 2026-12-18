//! The Form Controls review tour.

#![cfg(feature = "dev")]

mod controls;
pub use controls::init;

#[path = "../../tour_page.rs"]
mod tour_page;
