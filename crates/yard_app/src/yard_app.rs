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
use dev::install_spellcheck;
#[cfg(not(feature = "dev"))]
#[path = "startup/spellcheck_disabled.rs"]
mod spellcheck_disabled;
#[cfg(not(feature = "dev"))]
use spellcheck_disabled::install_spellcheck;
