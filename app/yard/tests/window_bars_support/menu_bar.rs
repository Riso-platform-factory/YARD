use super::window_bars_support::{builder, populated, resize, text_item};
use gpui::{App, TestAppContext};
use yard_app::{Bar, Bars, Side};
use yard_shell::Extension;
use yard_test::TestApp;

/// The sample application's menus must also be drawn on macOS in these tests.
pub fn fixture(cx: &mut App, ext: &Extension) {
    yard_shell::force_menu_bar(cx, true);
    yard::menus::register_catalogs(cx);
    populated(cx, ext);
    text_item(
        cx,
        ext,
        "menu-title-left",
        Bar::Title(Side::Left),
        "Title Bar · Left",
    );
    text_item(
        cx,
        ext,
        "menu-title-center",
        Bar::Title(Side::Center),
        "Title Bar · Middle",
    );
}

pub fn app(cx: &mut TestAppContext, bars: Bars) -> TestApp {
    let app = builder(bars, fixture)
        .menus(yard::menus::menus)
        .settings(serde_json::json!({"theme":{"mode":"light","ui_font_size":16}}))
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    app
}
