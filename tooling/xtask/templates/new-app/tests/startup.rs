use gpui::{Menu, MenuItem, OsAction, TestAppContext};
use yard_test::{TestApp, capture_logs};

yard_test::install_before_main!();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuOsAction {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

impl From<OsAction> for MenuOsAction {
    fn from(action: OsAction) -> Self {
        match action {
            OsAction::Undo => Self::Undo,
            OsAction::Redo => Self::Redo,
            OsAction::Cut => Self::Cut,
            OsAction::Copy => Self::Copy,
            OsAction::Paste => Self::Paste,
            OsAction::SelectAll => Self::SelectAll,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum MenuEntry {
    Separator,
    Action(String, &'static str, Option<MenuOsAction>),
}

fn menu_entries(menu: &Menu) -> Vec<MenuEntry> {
    menu.items
        .iter()
        .map(|item| match item {
            MenuItem::Separator => MenuEntry::Separator,
            MenuItem::Action {
                name,
                action,
                os_action,
                ..
            } => MenuEntry::Action(
                name.clone(),
                action.name(),
                os_action.map(MenuOsAction::from),
            ),
            MenuItem::Submenu(sub) => panic!("unexpected submenu {:?}", sub.name),
            MenuItem::SystemMenu(sys) => panic!("unexpected system menu {:?}", sys.name),
        })
        .collect()
}

fn action_entries(entries: &[MenuEntry]) -> Vec<MenuEntry> {
    entries
        .iter()
        .filter(|entry| !matches!(entry, MenuEntry::Separator))
        .cloned()
        .collect()
}

// Use this test as a starting point for testing your application.
#[gpui::test]
fn opens_one_window_without_errors(cx: &mut TestAppContext) {
    // Capture boot here to include errors logged by extension initializers.
    capture_logs(|trace| {
        let application = {{crate}}::startup::application();
        let product_name = application.product.name;
        let mut builder = TestApp::builder().application(application);
        for &(name, init) in {{crate}}::startup::EXTENSIONS {
            builder = builder.extension(name, init);
        }
        cx.update({{crate}}::menus::register_catalogs);
        let app = builder.menus({{crate}}::menus::menus).boot(cx);
        assert_eq!(cx.windows().len(), 1, "startup opens exactly one window");

        let menus = cx.read(|cx| cx.get_menus().expect("GPUI App stores the menus"));
        let names: Vec<&str> = menus.iter().map(|menu| menu.name.as_ref()).collect();
        assert_eq!(
            names,
            [product_name, "File", "Edit", "View", "Window"],
            "startup menus must use English labels from locales/en.json",
        );

        #[cfg(target_os = "macos")]
        assert_eq!(
            menu_entries(&menus[0]),
            vec![
                MenuEntry::Action("Settings…".to_owned(), "settings_editor::Open", None),
                MenuEntry::Separator,
                MenuEntry::Action(format!("Hide {product_name}"), "yard::HideApp", None),
                MenuEntry::Action("Hide Others".to_owned(), "yard::HideOthers", None),
                MenuEntry::Action("Show All".to_owned(), "yard::ShowAll", None),
                MenuEntry::Separator,
                MenuEntry::Action(format!("Quit {product_name}"), "yard::Quit", None),
            ],
        );
        #[cfg(not(target_os = "macos"))]
        assert_eq!(
            menu_entries(&menus[0]),
            vec![
                MenuEntry::Action("Settings…".to_owned(), "settings_editor::Open", None),
                MenuEntry::Separator,
                MenuEntry::Action(format!("Quit {product_name}"), "yard::Quit", None),
            ],
        );

        assert_eq!(
            action_entries(&menu_entries(&menus[1])),
            vec![
                MenuEntry::Action("New Window".to_owned(), "yard::NewWindow", None),
                MenuEntry::Action("Close Window".to_owned(), "yard::CloseWindow", None),
            ],
        );

        assert_eq!(
            action_entries(&menu_entries(&menus[2])),
            vec![
                MenuEntry::Action("Undo".to_owned(), "yard::Undo", Some(MenuOsAction::Undo)),
                MenuEntry::Action("Redo".to_owned(), "yard::Redo", Some(MenuOsAction::Redo)),
                MenuEntry::Action("Cut".to_owned(), "text_input::Cut", Some(MenuOsAction::Cut)),
                MenuEntry::Action(
                    "Copy".to_owned(),
                    "text_input::Copy",
                    Some(MenuOsAction::Copy)
                ),
                MenuEntry::Action(
                    "Paste".to_owned(),
                    "text_input::Paste",
                    Some(MenuOsAction::Paste),
                ),
                MenuEntry::Action(
                    "Select All".to_owned(),
                    "text_input::SelectAll",
                    Some(MenuOsAction::SelectAll),
                ),
            ],
        );

        assert_eq!(
            menu_entries(&menus[3]),
            vec![
                MenuEntry::Action("Zoom".to_owned(), "yard::ToggleZoom", None),
                MenuEntry::Action("Hide Node".to_owned(), "yard::Hide", None),
                MenuEntry::Separator,
                MenuEntry::Action("Select Next Tab".to_owned(), "yard::SelectNextTab", None),
                MenuEntry::Action(
                    "Select Previous Tab".to_owned(),
                    "yard::SelectPreviousTab",
                    None,
                ),
                MenuEntry::Separator,
                MenuEntry::Action("Focus Left".to_owned(), "yard::FocusLeft", None),
                MenuEntry::Action("Focus Right".to_owned(), "yard::FocusRight", None),
                MenuEntry::Action("Focus Up".to_owned(), "yard::FocusUp", None),
                MenuEntry::Action("Focus Down".to_owned(), "yard::FocusDown", None),
            ],
        );

        let window_entries = menu_entries(&menus[4]);
        for (expected, action_name) in [
            ("Select Next Page", "yard::SelectNextPage"),
            ("Select Previous Page", "yard::SelectPreviousPage"),
            ("Close Tab", "yard::CloseTab"),
            ("Reopen Closed Tab", "yard::ReopenClosedTab"),
        ] {
            assert!(window_entries.contains(&MenuEntry::Action(
                expected.to_owned(),
                action_name,
                None
            )));
        }
        assert_eq!(
            action_entries(&window_entries).into_iter().filter(|entry| !matches!(entry, MenuEntry::Action(_, action, _) if ["yard::SelectNextPage", "yard::SelectPreviousPage", "yard::CloseTab", "yard::ReopenClosedTab"].contains(action))).collect::<Vec<_>>(),
            vec![
                MenuEntry::Action("Minimize".to_owned(), "yard::Minimize", None),
                MenuEntry::Action("Zoom".to_owned(), "yard::Zoom", None),
            ],
        );

        app.draw(cx);

        // Switch settings to Vietnamese and confirm the menus rebuild in Vietnamese
        // while keeping the macOS Window menu's literal name `"Window"`.
        std::fs::write(
            app.paths().settings_file(),
            "{\"language\":{\"locale\":\"vi\"}}\n",
        )
        .expect("write Vietnamese locale setting");
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();

        cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "vi"));
        let vi_menus = cx.read(|cx| cx.get_menus().expect("GPUI App stores the menus"));
        let vi_names: Vec<&str> = vi_menus.iter().map(|menu| menu.name.as_ref()).collect();
        #[cfg(target_os = "macos")]
        assert_eq!(
            vi_names,
            [product_name, "Tệp", "Sửa", "Xem", "Window"],
            "Vietnamese menus must use locales/vi.json while keeping macOS Window menu named \"Window\"",
        );
        #[cfg(not(target_os = "macos"))]
        assert_eq!(
            vi_names,
            [product_name, "Tệp", "Sửa", "Xem", "Cửa sổ"],
            "Vietnamese menus must use locales/vi.json",
        );

        #[cfg(target_os = "macos")]
        assert_eq!(
            menu_entries(&vi_menus[0]),
            vec![
                MenuEntry::Action("Cài đặt…".to_owned(), "settings_editor::Open", None),
                MenuEntry::Separator,
                MenuEntry::Action(format!("Ẩn {product_name}"), "yard::HideApp", None),
                MenuEntry::Action("Ẩn ứng dụng khác".to_owned(), "yard::HideOthers", None),
                MenuEntry::Action("Hiện tất cả".to_owned(), "yard::ShowAll", None),
                MenuEntry::Separator,
                MenuEntry::Action(format!("Thoát {product_name}"), "yard::Quit", None),
            ],
        );
        #[cfg(not(target_os = "macos"))]
        assert_eq!(
            menu_entries(&vi_menus[0]),
            vec![
                MenuEntry::Action("Cài đặt…".to_owned(), "settings_editor::Open", None),
                MenuEntry::Separator,
                MenuEntry::Action(format!("Thoát {product_name}"), "yard::Quit", None),
            ],
        );

        assert_eq!(
            action_entries(&menu_entries(&vi_menus[1])),
            vec![
                MenuEntry::Action("Cửa sổ mới".to_owned(), "yard::NewWindow", None),
                MenuEntry::Action("Đóng cửa sổ".to_owned(), "yard::CloseWindow", None),
            ],
        );

        assert_eq!(
            action_entries(&menu_entries(&vi_menus[2])),
            vec![
                MenuEntry::Action(
                    "Hoàn tác".to_owned(),
                    "yard::Undo",
                    Some(MenuOsAction::Undo),
                ),
                MenuEntry::Action("Làm lại".to_owned(), "yard::Redo", Some(MenuOsAction::Redo),),
                MenuEntry::Action("Cắt".to_owned(), "text_input::Cut", Some(MenuOsAction::Cut)),
                MenuEntry::Action(
                    "Sao chép".to_owned(),
                    "text_input::Copy",
                    Some(MenuOsAction::Copy),
                ),
                MenuEntry::Action(
                    "Dán".to_owned(),
                    "text_input::Paste",
                    Some(MenuOsAction::Paste),
                ),
                MenuEntry::Action(
                    "Chọn tất cả".to_owned(),
                    "text_input::SelectAll",
                    Some(MenuOsAction::SelectAll),
                ),
            ],
        );

        assert_eq!(
            menu_entries(&vi_menus[3]),
            vec![
                MenuEntry::Action("Thu phóng".to_owned(), "yard::ToggleZoom", None),
                MenuEntry::Action("Ẩn khung".to_owned(), "yard::Hide", None),
                MenuEntry::Separator,
                MenuEntry::Action("Chọn thẻ tiếp theo".to_owned(), "yard::SelectNextTab", None),
                MenuEntry::Action("Chọn thẻ trước".to_owned(), "yard::SelectPreviousTab", None,),
                MenuEntry::Separator,
                MenuEntry::Action(
                    "Chuyển tiêu điểm sang trái".to_owned(),
                    "yard::FocusLeft",
                    None,
                ),
                MenuEntry::Action(
                    "Chuyển tiêu điểm sang phải".to_owned(),
                    "yard::FocusRight",
                    None,
                ),
                MenuEntry::Action(
                    "Chuyển tiêu điểm lên trên".to_owned(),
                    "yard::FocusUp",
                    None,
                ),
                MenuEntry::Action(
                    "Chuyển tiêu điểm xuống dưới".to_owned(),
                    "yard::FocusDown",
                    None,
                ),
            ],
        );

        let vi_window = menu_entries(&vi_menus[4]);
        for action_name in [
            "yard::SelectNextPage",
            "yard::SelectPreviousPage",
            "yard::CloseTab",
            "yard::ReopenClosedTab",
        ] {
            assert!(vi_window.iter().any(|entry| matches!(entry, MenuEntry::Action(label, action, _) if *action == action_name && !label.is_empty() && !label.starts_with("app."))));
        }
        assert_eq!(
            action_entries(&vi_window).into_iter().filter(|entry| !matches!(entry, MenuEntry::Action(_, action, _) if ["yard::SelectNextPage", "yard::SelectPreviousPage", "yard::CloseTab", "yard::ReopenClosedTab"].contains(action))).collect::<Vec<_>>(),
            vec![
                MenuEntry::Action("Thu nhỏ".to_owned(), "yard::Minimize", None),
                MenuEntry::Action("Phóng to".to_owned(), "yard::Zoom", None),
            ],
        );

        trace.assert_no_errors();
    });
}
