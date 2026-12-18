use crate::{Application, Init, Product};
use gpui::App;

/// Runs a development tour's preparation after tracing starts and before the
/// application reads its saved data.
pub fn run_with_preparation(
    app: Application,
    extensions: &[(&'static str, Init)],
    menus: fn(&Product, &App) -> Vec<gpui::Menu>,
    catalogs: &[(&'static str, &'static str)],
    prepare: fn(Product),
) {
    crate::startup::run_with_preparation(
        app,
        extensions,
        menus,
        catalogs,
        prepare,
        crate::ApplicationAssets::default(),
    );
}

/// Runs tour preparation with embedded assets after logging and profile locking.
pub fn run_with_assets_and_preparation(
    app: Application,
    extensions: &[(&'static str, Init)],
    menus: fn(&Product, &App) -> Vec<gpui::Menu>,
    catalogs: &[(&'static str, &'static str)],
    assets: crate::ApplicationAssets,
    prepare: fn(Product),
) {
    crate::startup::run_with_preparation(app, extensions, menus, catalogs, prepare, assets);
}
