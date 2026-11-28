use gpui::{OwnedMenu, OwnedMenuItem, TestAppContext};
use yard_test::{TestApp, capture_logs};

fn menu_labels(menus: &[OwnedMenu]) -> Vec<(String, Vec<String>)> {
    menus
        .iter()
        .map(|menu| {
            let items = menu
                .items
                .iter()
                .filter_map(|item| match item {
                    OwnedMenuItem::Action { name, .. } => Some(name.clone()),
                    OwnedMenuItem::Submenu(sub) => Some(sub.name.to_string()),
                    OwnedMenuItem::SystemMenu(sys) => Some(sys.name.to_string()),
                    OwnedMenuItem::Separator => None,
                })
                .collect();
            (menu.name.to_string(), items)
        })
        .collect()
}

// Use this test as a starting point for testing your application.
#[gpui::test]
fn opens_one_window_without_errors(cx: &mut TestAppContext) {
    // Capture boot here to include errors logged by extension initializers.
    capture_logs(|trace| {
        let application = {{crate}}::startup::application();
        let mut builder = TestApp::builder().application(application);
        for &(name, init) in {{crate}}::startup::EXTENSIONS {
            builder = builder.extension(name, init);
        }
        cx.update({{crate}}::menus::register_catalogs);
        let app = builder.menus({{crate}}::menus::menus).boot(cx);
        assert_eq!(cx.windows().len(), 1, "startup opens exactly one window");

        let menus = cx.read(|cx| cx.get_menus().expect("GPUI test platform exposes menus"));
        assert_eq!(
            menu_labels(&menus),
            vec![
                (
                    application.product.name.to_owned(),
                    vec![format!("Quit {}", application.product.name)],
                ),
                ("File".to_owned(), vec!["New Window".to_owned()]),
                (
                    "View".to_owned(),
                    vec![
                        "Zoom".to_owned(),
                        "Hide Node".to_owned(),
                        "Select Next Tab".to_owned(),
                        "Select Previous Tab".to_owned(),
                        "Focus Left".to_owned(),
                        "Focus Right".to_owned(),
                        "Focus Up".to_owned(),
                        "Focus Down".to_owned(),
                    ],
                ),
            ],
            "startup menus must use English labels from locales/en.json",
        );

        app.draw(cx);
        trace.assert_no_errors();
    });
}
