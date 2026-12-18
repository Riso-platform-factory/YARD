//! The settings tour extension, loaded as `settings_tour` and `settings_guest` in `cargo run dev`.
//! Without `SETTINGS_TOUR`, it contributes nothing.
//! `SETTINGS_TOUR=card cargo run dev`: a card showing the values of `settings_tour`.
//! `SETTINGS_TOUR=guest cargo run dev`: `settings_guest` declares `settings_tour` and is refused.
//! `SETTINGS_TOUR=twice cargo run dev`: the second registration of `settings_tour` is refused.
//! `SETTINGS_TOUR=write cargo run dev`: a card with buttons writing a size or a wrong type.

//! `SETTINGS_TOUR=themes cargo run dev`: a card choosing the registered theme.

#![cfg(feature = "dev")]

mod themes;
mod tour;
pub use tour::guest_init;
pub use tour::init;

#[path = "../../tour_page.rs"]
mod tour_page;
