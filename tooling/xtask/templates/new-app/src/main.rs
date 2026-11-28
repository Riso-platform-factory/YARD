#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    yard_app::run_with_catalogs(
        {{crate}}::startup::application(),
        {{crate}}::startup::EXTENSIONS,
        {{crate}}::menus::menus,
        {{crate}}::menus::CATALOGS,
    );
}
