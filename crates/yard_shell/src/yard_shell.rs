//! The window shell and extension component registry.

#[cfg(feature = "dev")]
mod dev;
#[cfg(feature = "dev")]
pub use dev::*;

mod autostart;
pub use autostart::*;

mod background_jobs;
pub use background_jobs::*;

mod cache;
pub use cache::*;

mod clipboard;
pub use clipboard::*;

mod close_guard;
pub use close_guard::*;

mod context_menu;

mod data;
pub use data::*;

mod editable_settings;

mod external_open;
pub use external_open::*;

mod file_dialog;
mod notification;

mod http;
pub use http::*;
pub use yard_http;

mod http_streams;
pub use http_streams::*;

mod instance;
pub use instance::*;

mod menu_bar;
pub use menu_bar::{
    force_menu_bar, menu_bar_a11y_nodes, register_menu_bar, set_menu_bar_always_underline,
    set_menu_bar_system_always_underline,
};

mod prompt;
pub use prompt::*;

mod register_strings;

mod rich_text;
pub use rich_text::init;

mod secrets;
pub use secrets::*;

mod shell;
pub use shell::*;

mod session;
pub use session::*;

mod tray;
pub use tray::*;

mod window_bounds;
pub use window_bounds::*;

mod window_options;
pub use window_options::*;
