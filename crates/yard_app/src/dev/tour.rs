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
    crate::startup::run_with_preparation(app, extensions, menus, catalogs, prepare, |_| {});
}

/// Runs dev application setup before startup loads the configured extensions.
pub fn run_with_setup(
    app: Application,
    extensions: &[(&'static str, Init)],
    menus: fn(&Product, &App) -> Vec<gpui::Menu>,
    catalogs: &[(&'static str, &'static str)],
    setup: fn(&mut App),
) {
    crate::startup::run_with_preparation(app, extensions, menus, catalogs, |_| {}, setup);
}
