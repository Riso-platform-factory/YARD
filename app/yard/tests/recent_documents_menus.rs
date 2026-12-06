#![cfg(feature = "dev")]

//! Sample application File and Dock menu gating tests for `documents` (#70) part A:
//! - without the `documents` part installed, `yard::menus::menus` through
//!   `yard_shell::set_menus` omits Open Recent from File and `install_dock_menu`
//!   installs no Dock menu item;
//! - with the part installed through the hidden test installer, File includes
//!   enabled `Open Recent…` (`yard::OpenRecent`) and on macOS the Dock menu
//!   receives `Open Recent…` (`yard::OpenRecent`), both translated in `vi`.

use gpui::{MenuItem, OwnedMenu, OwnedMenuItem, TestAppContext};
use serde_json::json;
use std::{cell::RefCell, rc::Rc};
use yard_test::{TestApp, capture_logs};

type DockCalls = Rc<RefCell<Vec<Vec<(String, &'static str, bool)>>>>;

fn file_menu_actions(menus: &[OwnedMenu]) -> Vec<(String, &'static str, bool)> {
    let file_menu = &menus[1];
    file_menu
        .items
        .iter()
        .filter_map(|item| match item {
            OwnedMenuItem::Action {
                name,
                action,
                disabled,
                ..
            } => Some((name.clone(), action.name(), *disabled)),
            OwnedMenuItem::Separator => None,
            OwnedMenuItem::Submenu(sub) => panic!("unexpected submenu {:?}", sub.name),
            OwnedMenuItem::SystemMenu(sys) => panic!("unexpected system menu {:?}", sys.name),
        })
        .collect()
}

fn dock_items_signature(items: &[MenuItem]) -> Vec<(String, &'static str, bool)> {
    items
        .iter()
        .filter_map(|item| match item {
            MenuItem::Action {
                name,
                action,
                disabled,
                ..
            } => Some((name.to_string(), action.name(), *disabled)),
            MenuItem::Separator => None,
            MenuItem::Submenu(sub) => panic!("unexpected submenu {:?}", sub.name),
            MenuItem::SystemMenu(sys) => panic!("unexpected system menu {:?}", sys.name),
        })
        .collect()
}

fn init_menus_app(cx: &mut TestAppContext) -> TestApp {
    cx.update(yard::menus::register_catalogs);
    TestApp::builder()
        .application(yard::startup::application())
        .settings(json!({}))
        .menus(yard::menus::menus)
        .boot(cx)
}

fn record_dock_calls(cx: &mut gpui::App, dock_calls: &DockCalls) {
    let recorded = dock_calls.clone();
    yard_shell::set_dock_menu_recorder(cx, move |items| {
        recorded.borrow_mut().push(dock_items_signature(items));
    });
}

#[gpui::test]
fn without_documents_installed_file_and_dock_menus_omit_open_recent(cx: &mut TestAppContext) {
    let _app = init_menus_app(cx);
    let dock_calls = DockCalls::default();
    cx.update(|cx| {
        let product = yard::startup::application().product;
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        record_dock_calls(cx, &dock_calls);
        yard_shell::set_menus(cx, yard::menus::menus(&product, cx));
        yard_shell::install_dock_menu(cx);
    });

    cx.read(|cx| {
        let menus = cx.get_menus().expect("GPUI test platform exposes menus");
        let file_actions = file_menu_actions(&menus);
        assert_eq!(
            file_actions,
            vec![
                ("New Window".to_owned(), "yard::NewWindow", false),
                ("Close Window".to_owned(), "yard::CloseWindow", false),
            ],
            "without documents installed, File menu must not contain Open Recent (even disabled)"
        );
    });

    assert!(
        dock_calls.borrow().is_empty(),
        "without documents installed, install_dock_menu must install no Dock item: {:?}",
        *dock_calls.borrow()
    );
}

#[gpui::test]
fn plain_sample_app_boot_omits_open_recent_in_file_menu(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let application = yard::startup::application();
        let mut builder = TestApp::builder()
            .application(application)
            .settings(json!({}));
        for &(name, init) in yard::startup::EXTENSIONS {
            builder = builder.extension(name, init);
        }
        cx.update(yard::menus::register_catalogs);
        let _app = builder.menus(yard::menus::menus).boot(cx);

        cx.read(|cx| {
            let menus = cx.get_menus().expect("GPUI test platform exposes menus");
            let file_actions = file_menu_actions(&menus);
            assert!(
                file_actions
                    .iter()
                    .all(|(_, action, _)| *action != "yard::OpenRecent"),
                "plain sample app boot without documents installed must not expose yard::OpenRecent: {file_actions:?}"
            );
        });

        trace.assert_no_errors();
    });
}

#[gpui::test]
fn with_documents_installed_file_and_dock_menus_include_open_recent(cx: &mut TestAppContext) {
    let _app = init_menus_app(cx);
    let dock_calls = DockCalls::default();
    cx.update(|cx| {
        let product = yard::startup::application().product;
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        yard_shell::install_recent_documents_for_tests(cx);
        record_dock_calls(cx, &dock_calls);
        yard_shell::set_menus(cx, yard::menus::menus(&product, cx));
        yard_shell::install_dock_menu(cx);
    });

    cx.read(|cx| {
        let menus = cx.get_menus().expect("GPUI test platform exposes menus");
        let file_actions = file_menu_actions(&menus);
        assert_eq!(
            file_actions,
            vec![
                ("New Window".to_owned(), "yard::NewWindow", false),
                ("Open Recent…".to_owned(), "yard::OpenRecent", false),
                ("Close Window".to_owned(), "yard::CloseWindow", false),
            ],
            "with documents installed, File menu must include enabled Open Recent…"
        );
    });

    #[cfg(target_os = "macos")]
    {
        let recorded = dock_calls.borrow();
        assert_eq!(
            recorded.len(),
            1,
            "with documents installed, install_dock_menu must install the Dock menu once"
        );
        assert_eq!(
            recorded[0],
            vec![("Open Recent…".to_owned(), "yard::OpenRecent", false)],
            "Dock menu must include enabled Open Recent…"
        );
    }

    // Rebuilding after a locale switch translates both File and Dock items.
    cx.update(|cx| {
        yard_i18n::set_system_locale_for_tests(cx, Some("vi"));
    });

    cx.read(|cx| {
        assert_eq!(yard_i18n::locale(cx).as_str(), "vi");
        let menus = cx.get_menus().expect("GPUI test platform exposes menus");
        let file_actions = file_menu_actions(&menus);
        let (vi_label, action, disabled) = &file_actions[1];
        assert_eq!(*action, "yard::OpenRecent");
        assert!(!disabled);
        assert_ne!(vi_label, "Open Recent…");
        assert!(!vi_label.starts_with("yard_shell."));

        #[cfg(target_os = "macos")]
        {
            let recorded = dock_calls.borrow();
            assert_eq!(recorded.len(), 2);
            assert_eq!(
                recorded[1],
                vec![(vi_label.clone(), "yard::OpenRecent", false)],
                "Dock menu Open Recent label must match the translated File menu label"
            );
        }
    });
}
