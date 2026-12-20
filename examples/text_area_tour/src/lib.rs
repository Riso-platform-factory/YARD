//! The text-area tour.
//! `TEXT_AREA_TOUR=complete` shows people and thread suggestions in a chat composer.
//! `TEXT_AREA_TOUR=grow` shows a growing message composer and unlimited notes.

#![cfg(feature = "dev")]

mod complete;
mod grow;
mod tour;
pub use tour::*;

#[path = "../../tour_page.rs"]
mod tour_page;
