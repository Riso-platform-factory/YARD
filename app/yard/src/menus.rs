use gpui::{App, Menu, MenuItem, OsAction};
use yard_i18n::{t, t_with};
use yard_shell::text_input;

pub const CATALOGS: &[(&str, &str)] = &[
    ("en", include_str!("../locales/en.json")),
    ("vi", include_str!("../locales/vi.json")),
];

pub fn register_catalogs(cx: &mut App) {
    for &(locale, catalog) in CATALOGS {
        // register logs a catalog it cannot read.
        yard_i18n::register(cx, "app", locale, catalog).ok();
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
    #[cfg(target_os = "macos")]
    let help_menu = Menu::new("Help");
    #[cfg(not(target_os = "macos"))]
    let help_menu = Menu::new(t(cx, "app.menu.help"));

    vec![
        Menu::new(product.name).items(app_items),
        Menu::new(t(cx, "app.menu.file")).items(vec![
            MenuItem::action(t(cx, "app.menu.new_window"), yard_shell::NewWindow),
            yard_shell::open_recent_menu_item(cx),
            MenuItem::action(t(cx, "app.menu.close_window"), yard_shell::CloseWindow),
        ]),
        // TODO(undo-menu-titles): Name native undo and redo items once GPUI
        // exposes a menu presentation hook.
        // https://github.com/Riso-platform-factory/YARD/issues/76
        Menu::new(t(cx, "app.menu.edit")).items(vec![
            MenuItem::os_action(t(cx, "app.menu.undo"), yard_shell::Undo, OsAction::Undo),
            MenuItem::os_action(t(cx, "app.menu.redo"), yard_shell::Redo, OsAction::Redo),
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
            #[cfg(not(target_os = "macos"))]
            MenuItem::action(
                t(cx, "yard_shell.menu_bar.enter_full_screen"),
                yard_shell::ToggleFullScreen,
            ),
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
            MenuItem::separator(),
            MenuItem::action(
                t(cx, "yard_shell.action.increase_interface_size"),
                yard_shell::IncreaseInterfaceSize,
            ),
            MenuItem::action(
                t(cx, "yard_shell.action.decrease_interface_size"),
                yard_shell::DecreaseInterfaceSize,
            ),
            MenuItem::action(
                t(cx, "yard_shell.action.reset_interface_size"),
                yard_shell::ResetInterfaceSize,
            ),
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
            MenuItem::action(
                t(cx, "yard_shell.menu_bar.always_on_top"),
                yard_shell::ToggleAlwaysOnTop,
            ),
        ]),
        help_menu.items(vec![MenuItem::action(
            t(cx, "yard_shell.system_info.copy"),
            yard_shell::CopySystemInfo,
        )]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn menus_use_the_product_and_list_every_action_in_order(cx: &mut gpui::TestAppContext) {
        let menus = cx.update(|cx| {
            register_catalogs(cx);
            yard_shell::init(cx);
            menus(
                &yard_product::Product {
                    name: "Example",
                    version: "1",
                    identifier: "com.example.app",
                },
                cx,
            )
        });
        assert_eq!(
            menus
                .iter()
                .map(|menu| menu.name.as_ref())
                .collect::<Vec<_>>(),
            ["Example", "File", "Edit", "View", "Window", "Help"]
        );
        assert!(menus.iter().all(|menu| !menu.disabled));
        let actual: Vec<Vec<(&str, &str)>> = menus
            .iter()
            .map(|menu| {
                menu.items
                    .iter()
                    .map(|item| match item {
                        MenuItem::Action { name, action, .. } => (name.as_ref(), action.name()),
                        MenuItem::Separator => ("", ""),
                        _ => panic!("unexpected menu item"),
                    })
                    .collect()
            })
            .collect();
        assert_eq!(
            actual,
            vec![
                vec![
                    ("Settings…", "settings_editor::Open"),
                    ("", ""),
                    #[cfg(target_os = "macos")]
                    ("Hide Example", "yard::HideApp"),
                    #[cfg(target_os = "macos")]
                    ("Hide Others", "yard::HideOthers"),
                    #[cfg(target_os = "macos")]
                    ("Show All", "yard::ShowAll"),
                    #[cfg(target_os = "macos")]
                    ("", ""),
                    ("Quit Example", "yard::Quit"),
                ],
                vec![
                    ("New Window", "yard::NewWindow"),
                    ("Open Recent…", "yard::OpenRecent"),
                    ("Close Window", "yard::CloseWindow"),
                ],
                vec![
                    ("Undo", "yard::Undo"),
                    ("Redo", "yard::Redo"),
                    ("", ""),
                    ("Cut", "text_input::Cut"),
                    ("Copy", "text_input::Copy"),
                    ("Paste", "text_input::Paste"),
                    ("", ""),
                    ("Select All", "text_input::SelectAll"),
                ],
                vec![
                    #[cfg(not(target_os = "macos"))]
                    ("Enter Full Screen", "yard::ToggleFullScreen"),
                    ("Zoom", "yard::ToggleZoom"),
                    ("Hide Node", "yard::Hide"),
                    ("", ""),
                    ("Select Next Tab", "yard::SelectNextTab"),
                    ("Select Previous Tab", "yard::SelectPreviousTab"),
                    ("", ""),
                    ("Focus Left", "yard::FocusLeft"),
                    ("Focus Right", "yard::FocusRight"),
                    ("Focus Up", "yard::FocusUp"),
                    ("Focus Down", "yard::FocusDown"),
                    ("", ""),
                    ("Increase Interface Size", "yard::IncreaseInterfaceSize"),
                    ("Decrease Interface Size", "yard::DecreaseInterfaceSize"),
                    ("Reset Interface Size", "yard::ResetInterfaceSize"),
                ],
                vec![
                    ("Select Next Page", "yard::SelectNextPage"),
                    ("Select Previous Page", "yard::SelectPreviousPage"),
                    ("Close Tab", "yard::CloseTab"),
                    ("Reopen Closed Tab", "yard::ReopenClosedTab"),
                    ("", ""),
                    ("Minimize", "yard::Minimize"),
                    ("Zoom", "yard::Zoom"),
                    ("Always on Top", "yard::ToggleAlwaysOnTop"),
                ],
                vec![("Copy System Information", "yard::CopySystemInfo")],
            ]
        );
    }
}
