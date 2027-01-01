// A production build on Windows opens no console, as Zed's does.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

fn main() {
    #[cfg(feature = "dev")]
    if yard::dev::run() {
        return;
    }
    yard_app::run_with_catalogs(
        yard::startup::application(),
        yard::startup::EXTENSIONS,
        yard::menus::menus,
        yard::menus::CATALOGS,
    );
}
