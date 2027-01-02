//! Application startup for YARD.

#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

mod startup;
#[doc(hidden)]
pub use startup::Product;
pub use startup::{
    Application, ApplicationAssets, Backends, Bar, Bars, Click, End, Init, Item, Meet, OpenUrls,
    Packaging, Page, PageBars, PopupView, Region, Side, SideBar, SideBarState, Tab, Tabs, View,
    ViewIcons, WindowDefaults, WindowOpenError, Zone, deliver_urls, init, init_with_backends,
    open_initial_windows, open_pages, open_window, run, run_with_assets, run_with_catalogs,
    side_bar_state, start_logs, try_open_window, window_options, x11_monitor_work_area,
    x11_work_area_bounds,
};
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use startup::{
    X11Screen, open_already_running_window, open_initial_windows_with_completion,
    set_package_identity_probe, x11_screen_work_area, x11_session,
};
#[cfg(all(unix, feature = "test-support"))]
#[doc(hidden)]
pub use startup::{raise_open_file_limit, raise_open_file_limit_with, root_refusal, target_limit};

mod window_creation;
pub use window_creation::install_options_opener;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use window_creation::{
    observe_window_creation, override_visible_area, refuse_next_window_creation_async,
    refuse_window_creation, refuse_window_creations,
};

#[cfg(feature = "dev")]
pub mod dev;

#[cfg(feature = "dev")]
use dev::managed_config;
#[cfg(not(feature = "dev"))]
use startup::managed_config;
