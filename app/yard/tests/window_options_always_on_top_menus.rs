//! Sample application Window menu tests for `window-options` (#68), part D (always on top):
//! - on every desktop platform, `Window` includes **Always on Top** (`yard::ToggleAlwaysOnTop`)
//!   with no default key;
//! - the drawn `Window` menu checks the row from the active window's real state, follows the
//!   active window across two windows, disables it and announces unavailability where the native
//!   seam reports unavailable (as on Wayland), and translates both the label and unavailable
//!   announcement in `vi`.

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
use gpui::{
    AnyWindowHandle, App, Modifiers, OwnedMenuItem, TestAppContext, VisualTestContext, Window,
    WindowId, WindowOptions,
    accesskit::{Action as A11yAction, Role, Toggled},
    px, size,
};
use serde_json::json;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    future::Future,
    rc::Rc,
    task::{Context, Poll, Waker},
};
use yard_shell::{
    AlwaysOnTopBackend, AlwaysOnTopResult, AlwaysOnTopState, Extension, ToggleAlwaysOnTop,
    install_always_on_top, set_always_on_top_backend,
};
use yard_test::{TestApp, capture_logs};
use yard_ui::Menu;

yard_test::install_before_main!();

#[derive(Default)]
struct FakeNativeState {
    unavailable: bool,
    topmost: BTreeMap<WindowId, bool>,
}

#[derive(Clone, Default)]
struct FakeAlwaysOnTopBackend {
    inner: Rc<RefCell<FakeNativeState>>,
}

impl FakeAlwaysOnTopBackend {
    fn new() -> Self {
        Self::default()
    }

    fn set_unavailable(&self, unavailable: bool) {
        self.inner.borrow_mut().unavailable = unavailable;
    }

    fn is_on(&self, id: WindowId) -> bool {
        self.inner
            .borrow()
            .topmost
            .get(&id)
            .copied()
            .unwrap_or(false)
    }
}

impl AlwaysOnTopBackend for FakeAlwaysOnTopBackend {
    fn state(&self, window: &Window, _: &App) -> AlwaysOnTopState {
        let id = window.window_handle().window_id();
        let inner = self.inner.borrow();
        if inner.unavailable {
            return AlwaysOnTopState::Unavailable;
        }
        if inner.topmost.get(&id).copied().unwrap_or(false) {
            AlwaysOnTopState::On
        } else {
            AlwaysOnTopState::Off
        }
    }

    fn set(&self, window: &mut Window, on: bool, _: &mut App) -> AlwaysOnTopResult {
        let id = window.window_handle().window_id();
        let mut inner = self.inner.borrow_mut();
        if inner.unavailable {
            return AlwaysOnTopResult::Unavailable;
        }
        inner.topmost.insert(id, on);
        if on {
            AlwaysOnTopResult::On
        } else {
            AlwaysOnTopResult::Off
        }
    }
}

fn boot_sample_app(cx: &mut TestAppContext, settings: serde_json::Value) -> TestApp {
    let application = yard::startup::application();
    let mut builder = TestApp::builder()
        .application(application)
        .settings(settings);
    for &(name, init) in yard::startup::EXTENSIONS {
        builder = builder.extension(name, init);
    }
    cx.update(yard::menus::register_catalogs);
    builder.menus(yard::menus::menus).boot(cx)
}

fn bound_keys_for_name(cx: &App, action_name: &str) -> Vec<String> {
    let action = cx
        .build_action(action_name, None)
        .unwrap_or_else(|_| panic!("action {action_name} is not registered"));
    let os = cx.platform_info().os;
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    keymap
        .bindings_for_action(action.as_ref())
        .map(|binding| {
            binding
                .keystrokes()
                .iter()
                .map(|keystroke| keystroke.unparse(os))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

fn draw(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..2 {
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    }
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let at = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} was not drawn"))
        .center();
    visual.simulate_click(at, Modifiers::default());
    draw(visual);
}

fn bar_menu_selector(index: usize) -> &'static str {
    match index {
        0 => "app-menu-0",
        1 => "app-menu-1",
        2 => "app-menu-2",
        3 => "app-menu-3",
        4 => "app-menu-4",
        5 => "app-menu-5",
        _ => panic!("unexpected top-level menu index {index}"),
    }
}

fn menu_row_selector(index: usize) -> &'static str {
    match index {
        0 => "menu-row-0",
        1 => "menu-row-1",
        2 => "menu-row-2",
        3 => "menu-row-3",
        4 => "menu-row-4",
        5 => "menu-row-5",
        6 => "menu-row-6",
        7 => "menu-row-7",
        8 => "menu-row-8",
        9 => "menu-row-9",
        _ => panic!("unexpected menu row index {index}"),
    }
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
#[gpui::test]
fn sample_app_window_menu_tracks_always_on_top_across_windows_unavailability_and_locale(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        let backend = FakeAlwaysOnTopBackend::new();
        let app = boot_sample_app(cx, json!({}));
        cx.update(|cx| {
            set_always_on_top_backend(cx, Box::new(backend.clone()));
            #[cfg(target_os = "macos")]
            yard_shell::force_menu_bar(cx, true);
        });

        let first: AnyWindowHandle = app.window().into();
        cx.simulate_window_resize(first, size(px(1000.), px(640.)));
        app.draw(cx);

        // On every platform, Window has Always on Top (`yard::ToggleAlwaysOnTop`) with no default key.
        cx.read(|cx| {
            assert!(
                bound_keys_for_name(cx, "yard::ToggleAlwaysOnTop").is_empty(),
                "yard::ToggleAlwaysOnTop must have no default key on any platform"
            );
            let menus = cx.get_menus().expect("GPUI test platform exposes menus");
            let window_menu = menus
                .iter()
                .find(|menu| menu.name == "Window")
                .expect("sample app Window menu");
            assert!(
                window_menu.items.iter().any(|item| matches!(
                    item,
                    OwnedMenuItem::Action { name, action, .. }
                        if name == "Always on Top" && action.name() == "yard::ToggleAlwaysOnTop"
                )),
                "Window menu must include Always on Top (yard::ToggleAlwaysOnTop)"
            );
        });

        let mut first_visual = app.visual(cx);
        #[cfg(target_os = "macos")]
        first_visual.simulate_keystrokes("cmd-shift-n");
        #[cfg(not(target_os = "macos"))]
        first_visual.simulate_keystrokes("ctrl-shift-n");
        first_visual.run_until_parked();

        let windows = cx.windows();
        assert_eq!(windows.len(), 2);
        let second = windows
            .into_iter()
            .find(|&window| window != first)
            .expect("second sample window");
        cx.simulate_window_resize(second, size(px(1000.), px(640.)));

        let mut second_visual = VisualTestContext::from_window(second, cx);
        draw(&mut first_visual);
        draw(&mut second_visual);

        let (_, _, bar_items) = first_visual.update(|window, cx| {
            yard_shell::menu_bar_a11y_nodes(window, cx).expect("drawn menu bar nodes")
        });
        let window_index = bar_items
            .iter()
            .position(|(_, node)| node.label() == Some("Window"))
            .expect("Window menu in drawn bar");
        let window_selector = bar_menu_selector(window_index);

        // 1. Open Window menu on `first`: Always on Top is checkable, unchecked, enabled, no key.
        first_visual.update(|window, _| window.activate_window());
        draw(&mut first_visual);
        click(&mut first_visual, window_selector);
        let (_, _, rows) = first_visual
            .update(|window, cx| Menu::a11y_nodes(window, cx).expect("open Window menu"));
        let topmost_index = rows
            .iter()
            .position(|(_, node)| node.label() == Some("Always on Top"))
            .unwrap_or_else(|| panic!("missing Always on Top in Window menu: {rows:#?}"));
        assert_eq!(rows[topmost_index].1.role(), Role::MenuItemCheckBox);
        assert_eq!(rows[topmost_index].1.toggled(), Some(Toggled::False));
        assert!(!rows[topmost_index].1.is_disabled());
        assert!(rows[topmost_index].1.supports_action(A11yAction::Click));
        assert_eq!(rows[topmost_index].1.keyboard_shortcut(), None);

        // 2. Click Always on Top on `first`: checks `first` alone, `second` stays unchecked.
        let row_selector = menu_row_selector(topmost_index);
        click(&mut first_visual, row_selector);
        assert!(backend.is_on(first.window_id()));
        assert!(!backend.is_on(second.window_id()));

        click(&mut first_visual, window_selector);
        let (_, _, first_rows) = first_visual
            .update(|window, cx| Menu::a11y_nodes(window, cx).expect("open Window menu"));
        assert_eq!(first_rows[topmost_index].1.toggled(), Some(Toggled::True));
        click(&mut first_visual, window_selector);

        second_visual.update(|window, _| window.activate_window());
        draw(&mut second_visual);
        click(&mut second_visual, window_selector);
        let (_, _, second_rows) = second_visual
            .update(|window, cx| Menu::a11y_nodes(window, cx).expect("open Window menu"));
        assert_eq!(second_rows[topmost_index].1.toggled(), Some(Toggled::False));
        click(&mut second_visual, window_selector);

        // 3. Unavailable seam (as on Wayland): disabled and announced as unavailable.
        backend.set_unavailable(true);
        first_visual.update(|window, _| window.activate_window());
        draw(&mut first_visual);
        click(&mut first_visual, window_selector);
        let (_, _, en_unavailable_rows) = first_visual
            .update(|window, cx| Menu::a11y_nodes(window, cx).expect("open Window menu"));
        let en_unavailable = &en_unavailable_rows[topmost_index].1;
        assert_eq!(en_unavailable.role(), Role::MenuItemCheckBox);
        assert_eq!(en_unavailable.toggled(), Some(Toggled::False));
        assert!(en_unavailable.is_disabled());
        assert!(!en_unavailable.supports_action(A11yAction::Click));
        let en_description = en_unavailable
            .description()
            .expect("unavailable Always on Top row must have an accessible description")
            .to_owned();
        assert!(
            en_description.to_ascii_lowercase().contains("unavailable"),
            "English unavailable description should say unavailable, got {en_description:?}"
        );
        click(&mut first_visual, window_selector);

        // 4. Vietnamese locale translates both the label and the unavailable description while
        //    keeping macOS's literal "Window" menu name in OwnedMenu.
        app.write_settings(cx, json!({ "language": { "locale": "vi" } }));
        draw(&mut first_visual);

        #[cfg(target_os = "macos")]
        cx.read(|cx| {
            let menus = cx.get_menus().expect("GPUI test platform exposes menus");
            assert_eq!(
                menus[4].name.as_ref(),
                "Window",
                "macOS Window menu must keep literal \"Window\" in vi"
            );
        });

        click(&mut first_visual, window_selector);
        let (_, _, vi_rows) = first_visual
            .update(|window, cx| Menu::a11y_nodes(window, cx).expect("open Window menu"));
        let vi_node = &vi_rows[topmost_index].1;
        let vi_label = vi_node
            .label()
            .expect("translated Always on Top label")
            .to_owned();
        assert_ne!(vi_label, "Always on Top");
        assert!(!vi_label.starts_with("app.") && !vi_label.starts_with("yard_shell."));
        assert!(vi_node.is_disabled());
        let vi_description = vi_node
            .description()
            .expect("translated unavailable description")
            .to_owned();
        assert_ne!(vi_description, en_description);
        assert!(!vi_description.starts_with("app.") && !vi_description.starts_with("yard_shell."));

        trace.assert_no_errors();
    });
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
fn topmost_menu_state(cx: &App) -> Option<(bool, bool)> {
    fn find_item(items: &[OwnedMenuItem]) -> Option<(bool, bool)> {
        items.iter().find_map(|item| match item {
            OwnedMenuItem::Action {
                action,
                checked,
                disabled,
                ..
            } if action.name() == "yard::ToggleAlwaysOnTop" => Some((*checked, *disabled)),
            OwnedMenuItem::Submenu(menu) => find_item(&menu.items),
            _ => None,
        })
    }

    cx.get_menus()
        .expect("GPUI test platform exposes menus")
        .iter()
        .find_map(|menu| find_item(&menu.items))
}

#[gpui::test]
fn gpui_menus_track_active_window_always_on_top_state(cx: &mut TestAppContext) {
    let backend = FakeAlwaysOnTopBackend::new();
    let app = boot_sample_app(cx, json!({}));
    let task = cx.update(|cx| {
        set_always_on_top_backend(cx, Box::new(backend.clone()));
        cx.open_window(WindowOptions::default(), yard_shell::new_shell)
    });
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let second = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    let mut first = app.visual(cx);
    let mut second = VisualTestContext::from_window(second.into(), cx);

    first.update(|window, _| window.activate_window());
    draw(&mut first);
    assert_eq!(cx.read(topmost_menu_state), Some((false, false)));

    first.update(|window, cx| window.dispatch_action(Box::new(ToggleAlwaysOnTop), cx));
    draw(&mut first);
    assert_eq!(cx.read(topmost_menu_state), Some((true, false)));

    second.update(|window, _| window.activate_window());
    draw(&mut second);
    assert_eq!(cx.read(topmost_menu_state), Some((false, false)));

    backend.set_unavailable(true);
    first.update(|window, _| window.activate_window());
    draw(&mut first);
    assert_eq!(cx.read(topmost_menu_state), Some((false, true)));
}

#[gpui::test]
fn always_on_top_menu_and_command_require_the_part(cx: &mut TestAppContext) {
    let task = cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);
        yard::menus::register_catalogs(cx);
        let palette = Extension::new(cx, "command_palette").unwrap();
        command_palette::init(cx, &palette);
        yard_shell::set_menus(
            cx,
            yard::menus::menus(&yard::startup::application().product, cx),
        );
        cx.open_window(WindowOptions::default(), yard_shell::new_shell)
    });
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    let menu_before = cx.read(topmost_menu_state);
    cx.simulate_window_resize(window.into(), size(px(1000.), px(640.)));
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, _| window.activate_window());
    draw(&mut visual);
    let action_available =
        visual.update(|window, cx| window.is_action_available(&ToggleAlwaysOnTop, cx));

    visual.update(|window, cx| {
        let toggle_palette = cx.build_action("command_palette::Toggle", None).unwrap();
        window.dispatch_action(toggle_palette, cx);
    });
    draw(&mut visual);
    assert!(visual.update(|window, cx| yard_shell::has_modal(window, cx)));
    assert!(
        visual.debug_bounds("PALETTE-ROW-0").is_some(),
        "the palette must draw commands before filtering"
    );
    visual.simulate_input("toggle always on top");
    draw(&mut visual);
    let palette_has_match = visual.debug_bounds("PALETTE-ROW-0").is_some();

    cx.update(install_always_on_top);
    cx.run_until_parked();
    assert_eq!(menu_before, None, "the menu item requires the part");
    assert!(!action_available, "the window action requires the part");
    assert!(
        !palette_has_match,
        "the palette must have no matching command"
    );
    assert!(
        cx.read(topmost_menu_state).is_some(),
        "installing the part must restore the menu item"
    );
}

#[gpui::test(iterations = 20)]
fn open_time_always_on_top_logs_one_request_without_the_title(cx: &mut TestAppContext) {
    const TITLE: &str = "/private/yard/open-topmost-J9H6";

    let _app = boot_sample_app(cx, json!({}));
    let extension = cx.update(|cx| {
        set_always_on_top_backend(cx, Box::new(FakeAlwaysOnTopBackend::new()));
        Extension::new(cx, "open-always-on-top-log-probe").unwrap()
    });

    capture_logs(|trace| {
        let pending = cx.update(|cx| {
            extension
                .open_window(
                    cx,
                    yard_shell::WindowOptions {
                        always_on_top: Some(true),
                        title: Some(TITLE.into()),
                        ..Default::default()
                    },
                )
                .unwrap()
        });
        cx.run_until_parked();
        let Poll::Ready(window) =
            std::pin::pin!(pending).poll(&mut Context::from_waker(Waker::noop()))
        else {
            panic!("deferred window creation must finish");
        };
        let window = window.unwrap();
        let groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "window-always-on-top")
            .collect();
        assert_eq!(groups.len(), 1, "{groups:#?}");
        let window_id = window.window_id().as_u64().to_string();
        assert_eq!(groups[0].fields.get("window"), Some(&window_id));
        assert_eq!(groups[0].fields.get("on").map(String::as_str), Some("true"));
        assert_eq!(
            trace
                .lines_in(&groups[0])
                .last()
                .and_then(|line| line.fields.get("result"))
                .map(|value| value.trim_matches('"')),
            Some("on")
        );
        assert!(!format!("{:?} {:?}", trace.groups(), trace.lines()).contains(TITLE));
        assert!(!format!("{:?}", trace.records()).contains(TITLE));
        trace.assert_no_errors();
    });
}
