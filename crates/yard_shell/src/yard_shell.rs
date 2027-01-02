//! The window shell and extension component registry.

#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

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

mod dock_taskbar;
pub use dock_taskbar::*;

mod documents;
pub use documents::{
    DocumentRevision, RecentDocument, RecoveredDraft, SaveResult, TrackedDocument,
    clear_recent_documents, install_recent_documents, open_recent_document, recent_documents,
};
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use documents::{
    RecentFileCheck, RecentPickerItem, RecentPickerSnapshot, SystemRecentCall,
    install_recent_documents_for_tests, recent_picker_snapshot, set_dock_menu_recorder,
    set_recent_file_checker, set_system_recent_recorder,
};

mod editable_settings;

mod extension_data;
pub use extension_data::*;

mod extension_store;
pub use extension_store::*;

mod external_open;
pub use external_open::*;

mod file_dialog;
pub use yard_ui::FileDialogError;

mod file_notice;
pub use file_notice::{install_keymap_notice, install_settings_notice};

mod file_watch;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use file_watch::{
    FileWatchBackend, FileWatchClock, FileWatchProbe, RawWatchEvent, file_watch_ready_for_tests,
    file_watch_translate_native_for_tests, file_watch_worker_running_for_tests,
    set_file_watch_for_tests,
};
pub use file_watch::{FileWatchEvent, FileWatchRefusal, FileWatchSubscription};

mod node_state;
pub use node_state::*;

mod notification;

mod global_shortcuts;
pub use global_shortcuts::*;

mod http;
pub use http::*;
pub use yard_http;

mod http_streams;
pub use http_streams::*;

mod instance;
pub use instance::*;

mod menu_bar;
pub use menu_bar::{force_menu_bar, register_menu_bar};
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use menu_bar::{
    menu_bar_a11y_nodes, set_menu_bar_always_underline, set_menu_bar_system_always_underline,
    simulate_window_hover,
};

mod printing;
pub use printing::*;

mod prompt;
pub use prompt::*;

mod hide_action;

mod register_strings;

mod rich_text;
pub use rich_text::init;

mod save_queue;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use save_queue::{SaveWriteGate, hold_save_writes};
pub use save_queue::{commit_saves, prepare_to_quit};

mod secrets;
pub use secrets::*;

mod shell;
pub use shell::*;

mod session;
pub use session::*;

mod spellcheck;
pub use spellcheck::install_spellcheck_error_toast;

mod system_events;
pub use system_events::*;

mod tray;
pub use tray::*;

mod undo_stack;
pub use undo_stack::*;

mod window_bounds;
pub use window_bounds::*;

mod window_options;
pub use window_options::*;

pub use editable_settings::ExtensionSettings;
