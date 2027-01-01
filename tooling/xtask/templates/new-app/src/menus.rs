use gpui::{App, Menu, MenuItem, OsAction};
use yard_i18n::{t, t_with};
use yard_ui::text_input;

pub const CATALOGS: &[(&str, &str)] = &[
    ("en", include_str!("../locales/en.json")),
    ("vi", include_str!("../locales/vi.json")),
];

pub fn register_catalogs(cx: &mut App) {
    for &(locale, catalog) in CATALOGS {
        let _ = yard_i18n::register(cx, "app", locale, catalog);
    }
}

pub fn menus(product: &yard_product::Product, cx: &App) -> Vec<Menu> {
    let app_items = {
        let mut items = Vec::new();
        if crate::startup::EXTENSIONS
            .iter()
            .any(|(name, _)| *name == "settings_editor")
        {
            items.extend([
                MenuItem::action(t(cx, "app.menu.settings"), settings_editor::Open),
                MenuItem::separator(),
            ]);
        }
        items.extend([
            // TODO(app-lifecycle): Add Services when GPUI can register the native submenu.
            // https://github.com/Riso-platform-factory/YARD/issues/50
            #[cfg(target_os = "macos")]
            MenuItem::action(
                t_with(cx, "app.menu.hide_app", &[("name", product.name)]),
                yard_shell::HideApp,
            ),
            #[cfg(target_os = "macos")]
            MenuItem::action(t(cx, "app.menu.hide_others"), yard_shell::HideOthers),
            #[cfg(target_os = "macos")]
            MenuItem::action(t(cx, "app.menu.show_all"), yard_shell::ShowAll),
            #[cfg(target_os = "macos")]
            MenuItem::separator(),
            MenuItem::action(
                t_with(cx, "app.menu.quit", &[("name", product.name)]),
                yard_shell::Quit,
            ),
        ]);
        items
    };
    #[cfg(target_os = "macos")]
    let window_menu = Menu::new("Window");
    #[cfg(not(target_os = "macos"))]
    let window_menu = Menu::new(t(cx, "app.menu.window"));

    vec![
        Menu::new(product.name).items(app_items),
        Menu::new(t(cx, "app.menu.file")).items(vec![
            MenuItem::action(t(cx, "app.menu.new_window"), yard_shell::NewWindow),
            MenuItem::action(t(cx, "app.menu.close_window"), yard_shell::CloseWindow),
        ]),
        Menu::new(t(cx, "app.menu.edit")).items(vec![
            MenuItem::os_action(t(cx, "app.menu.undo"), text_input::Undo, OsAction::Undo),
            MenuItem::os_action(t(cx, "app.menu.redo"), text_input::Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action(t(cx, "app.menu.cut"), text_input::Cut, OsAction::Cut),
            MenuItem::os_action(t(cx, "app.menu.copy"), text_input::Copy, OsAction::Copy),
            MenuItem::os_action(t(cx, "app.menu.paste"), text_input::Paste, OsAction::Paste),
            MenuItem::separator(),
            MenuItem::os_action(
                t(cx, "app.menu.select_all"),
                text_input::SelectAll,
                OsAction::SelectAll,
            ),
        ]),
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
        window_menu.items(vec![
            MenuItem::action(t(cx, "app.menu.next_page"), yard_shell::SelectNextPage),
            MenuItem::action(
                t(cx, "app.menu.previous_page"),
                yard_shell::SelectPreviousPage,
            ),
            MenuItem::action(t(cx, "app.menu.close_tab"), yard_shell::CloseTab),
            MenuItem::action(
                t(cx, "app.menu.reopen_closed_tab"),
                yard_shell::ReopenClosedTab,
            ),
            MenuItem::separator(),
            MenuItem::action(t(cx, "app.menu.minimize"), yard_shell::Minimize),
            MenuItem::action(t(cx, "app.menu.zoom_window"), yard_shell::Zoom),
        ]),
    ]
}
