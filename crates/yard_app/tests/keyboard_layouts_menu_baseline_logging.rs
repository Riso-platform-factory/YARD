#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "support/keyboard_layouts.rs"]
mod support;

use gpui::{KeyBinding, Menu, MenuItem, TestAppContext};
use std::cell::RefCell;
use support::{Late, TestPaths, bindings};
use yard_app::{Application, Backends, OpenUrls};
use yard_keymap::rebuild_bindings;
use yard_product::Product;
use yard_shell::{AutostartBackend, SecretStore, TrayBackend};

yard_log_capture::install_before_main!();

#[gpui::test]
fn rebuild_refreshes_menus_for_a_direct_binding_added_since_the_last_install(
    cx: &mut TestAppContext,
) {
    let test = TestPaths::with_keymap("[]");

    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            yard_app::init_with_backends(
                cx,
                Application {
                    product: Product {
                        name: "Menu Baseline Test",
                        version: "0.1.0",
                        identifier: "test.yard.menubaseline",
                    },
                    url_scheme: "menubaseline",
                    update_url: "",
                    packaging: "",
                    window_icon: None,
                    bars: Default::default(),
                    window: Default::default(),
                },
                &test.paths,
                &[],
                |_, _| vec![Menu::new("Actions").items([MenuItem::action("Late", Late)])],
                &RefCell::new(OpenUrls::default()),
                Backends {
                    tray_backend: Some(TrayBackend::memory()),
                    autostart_backend: Some(AutostartBackend::memory()),
                    secret_store: Some(SecretStore::memory()),
                },
            );
            let menus = cx.get_menus().expect("GPUI App stores the menus");
            assert_eq!(menus.len(), 1);
            assert!(matches!(
                menus[0].items.as_slice(),
                [MenuItem::Action { action, .. }] if action.name() == "layout_late::Late"
            ));

            let keymap = cx.key_bindings();
            assert_eq!(keymap.borrow().bindings_for_action(&Late).count(), 0);
        });
        cx.run_until_parked();

        let mark = trace.groups().len();
        let with_shortcut = cx.update(|cx| {
            cx.bind_keys([KeyBinding::new("ctrl-alt-q", Late, Some("Shell"))]);
            bindings(cx)
        });
        let installs = trace.groups()[mark..]
            .iter()
            .filter(|g| g.name == "menus-set")
            .count();
        assert_eq!(installs, 0);

        cx.update(|cx| {
            rebuild_bindings(cx);
            assert_eq!(bindings(cx), with_shortcut);
        });
        let installs_after_rebuild = trace.groups()[mark..]
            .iter()
            .filter(|g| g.name == "menus-set")
            .count();

        cx.update(rebuild_bindings);
        let installs_after_second_rebuild = trace.groups()[mark..]
            .iter()
            .filter(|g| g.name == "menus-set")
            .count();

        assert_eq!(
            (installs_after_rebuild, installs_after_second_rebuild),
            (1, 1),
            "the first rebuild installs the shortcut and the second leaves the menus alone"
        );
    });
}
