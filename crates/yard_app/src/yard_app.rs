//! Application startup for YARD.

mod startup;
pub use startup::*;

#[cfg(feature = "dev")]
#[path = "startup/dock_taskbar.rs"]
mod dock_taskbar_startup;
#[cfg(not(feature = "dev"))]
#[path = "startup/dock_taskbar_disabled.rs"]
mod dock_taskbar_startup;

mod window_creation;
pub use window_creation::{
    install_options_opener, observe_window_creation, override_visible_area, refuse_window_creation,
};

#[cfg(feature = "dev")]
pub mod dev;
