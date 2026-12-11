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
use dev::install_global_shortcuts;
#[cfg(not(feature = "dev"))]
#[path = "startup/global_shortcuts_disabled.rs"]
mod global_shortcuts_disabled;
#[cfg(not(feature = "dev"))]
use global_shortcuts_disabled::install_global_shortcuts;
