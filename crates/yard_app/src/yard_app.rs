//! Application startup for YARD.

mod startup;
pub use startup::*;

mod window_creation;
pub use window_creation::{
    install_options_opener, observe_window_creation, override_visible_area, refuse_window_creation,
};

#[cfg(feature = "dev")]
pub mod dev;

#[cfg(not(feature = "dev"))]
use startup::ignore_data_dir as set_data_dir;
#[cfg(feature = "dev")]
use yard_shell::set_data_dir;
