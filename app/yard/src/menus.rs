use gpui::{App, Menu, MenuItem};
use yard_i18n::{t, t_with};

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

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn menus_use_the_product_and_list_every_action_in_order(cx: &mut gpui::TestAppContext) {
        let menus = cx.update(|cx| {
            register_catalogs(cx);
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
            ["Example", "File", "View"]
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
                vec![("Quit Example", "yard::Quit")],
                vec![("New Window", "yard::NewWindow")],
                vec![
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
                ]
            ]
        );
    }
}
