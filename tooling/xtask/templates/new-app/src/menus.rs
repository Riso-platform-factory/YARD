use gpui::{App, Menu, MenuItem};
use yard_i18n::{t, t_with};

pub const CATALOGS: &[(&str, &str)] = &[("en", include_str!("../locales/en.json"))];

pub fn register_catalogs(cx: &mut App) {
    for &(locale, catalog) in CATALOGS {
        let _ = yard_i18n::register(cx, "app", locale, catalog);
    }
}

pub fn menus(product: &yard_product::Product, cx: &App) -> Vec<Menu> {
    vec![
        Menu::new(product.name).items(vec![MenuItem::action(
            t_with(cx, "app.menu.quit", &[("name", product.name)]),
            yard_shell::Quit,
        )]),
        Menu::new(t(cx, "app.menu.file")).items(vec![MenuItem::action(
            t(cx, "app.menu.new_window"),
            yard_shell::NewWindow,
        )]),
        Menu::new(t(cx, "app.menu.view")).items(vec![
            MenuItem::action(t(cx, "app.menu.zoom"), yard_shell::ToggleZoom),
            MenuItem::action(t(cx, "app.menu.hide"), yard_shell::Hide),
            MenuItem::separator(),
            MenuItem::action(t(cx, "app.menu.next_tab"), yard_shell::SelectNextTab),
            MenuItem::action(
                t(cx, "app.menu.previous_tab"),
                yard_shell::SelectPreviousTab,
            ),
            MenuItem::separator(),
            MenuItem::action(t(cx, "app.menu.focus_left"), yard_shell::FocusLeft),
            MenuItem::action(t(cx, "app.menu.focus_right"), yard_shell::FocusRight),
            MenuItem::action(t(cx, "app.menu.focus_up"), yard_shell::FocusUp),
            MenuItem::action(t(cx, "app.menu.focus_down"), yard_shell::FocusDown),
        ]),
    ]
}
