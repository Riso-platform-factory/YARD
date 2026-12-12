//! Application startup for YARD.

mod startup;
pub use startup::*;

mod window_creation;
pub use window_creation::{
    install_options_opener, observe_window_creation, override_visible_area, refuse_window_creation,
};

#[cfg(feature = "dev")]
pub mod dev;

#[cfg(feature = "dev")]
use dev::managed_config;
#[cfg(not(feature = "dev"))]
#[path = "startup/managed_config_disabled.rs"]
mod managed_config;
