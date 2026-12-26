#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "support/keyboard_layouts.rs"]
mod support;

#[allow(dead_code)]
#[path = "support/keyboard_layout_trace.rs"]
mod trace;

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
use gpui::{KeyBinding, Menu, MenuItem, OwnedMenuItem, TestAppContext};
use std::cell::RefCell;
use support::{Late, TestPaths, bindings};
use trace::Trace;
use yard_app::{Application, Backends, OpenUrls};
use yard_keymap::rebuild_bindings;
use yard_product::Product;
use yard_shell::{AutostartBackend, SecretStore, TrayBackend};

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
#[gpui::test]
fn rebuild_refreshes_menus_for_a_direct_binding_added_since_the_last_install(
    cx: &mut TestAppContext,
) {
    let test = TestPaths::with_keymap("[]");
    let trace = Trace::default();

    tracing::subscriber::with_default(trace.clone(), || {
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
            let menus = cx.get_menus().expect("the test platform stores its menus");
            assert_eq!(menus.len(), 1);
            assert!(matches!(
                menus[0].items.as_slice(),
                [OwnedMenuItem::Action { action, .. }] if action.name() == "layout_late::Late"
            ));

            let keymap = cx.key_bindings();
            assert_eq!(keymap.borrow().bindings_for_action(&Late).count(), 0);
        });
        cx.run_until_parked();

        let mark = trace.0.lock().unwrap().groups.len();
        let with_shortcut = cx.update(|cx| {
            cx.bind_keys([KeyBinding::new("ctrl-alt-q", Late, Some("Shell"))]);
            bindings(cx)
        });
        assert_eq!(trace.0.lock().unwrap().menu_installs_since(mark), 0);

        cx.update(|cx| {
            rebuild_bindings(cx);
            assert_eq!(bindings(cx), with_shortcut);
        });
        let installs_after_rebuild = trace.0.lock().unwrap().menu_installs_since(mark);

        cx.update(rebuild_bindings);
        let installs_after_second_rebuild = trace.0.lock().unwrap().menu_installs_since(mark);

        assert_eq!(
            (installs_after_rebuild, installs_after_second_rebuild),
            (1, 1),
            "the first rebuild installs the shortcut and the second leaves the menus alone"
        );
    });
}
