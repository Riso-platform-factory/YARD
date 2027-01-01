//! Application startup for YARD.

#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

mod startup;
pub use startup::*;

mod window_creation;
pub use window_creation::{
    install_options_opener, observe_window_creation, override_visible_area,
    refuse_next_window_creation_async, refuse_window_creation, refuse_window_creations,
};

#[cfg(feature = "dev")]
pub mod dev;

#[cfg(feature = "dev")]
use dev::managed_config;
#[cfg(not(feature = "dev"))]
use startup::managed_config;
