#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    yard_app::run_with_catalogs(
        pocket_tasks::startup::application(),
        pocket_tasks::startup::EXTENSIONS,
        pocket_tasks::menus::menus,
        pocket_tasks::menus::CATALOGS,
    );
}
