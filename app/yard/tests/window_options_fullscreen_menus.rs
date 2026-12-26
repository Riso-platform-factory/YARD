//! Sample application menu and shortcut tests for `window-options` (#68), part C:
//! - on Windows and Linux, `View` includes `yard::ToggleFullScreen` and the drawn title-bar
//!   menu reads **Enter Full Screen** or **Exit Full Screen** from each window's real state
//!   (and translates in `vi`);
//! - on macOS, AppKit adds its own full-screen item to `View`, so YARD adds no duplicate item
//!   while binding `yard::ToggleFullScreen` to `ctrl-cmd-f` per window.

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
#[cfg(target_os = "macos")]
use gpui::OwnedMenuItem;
use gpui::{AnyWindowHandle, App, TestAppContext, VisualTestContext, px, size};
#[cfg(not(target_os = "macos"))]
use gpui::{Modifiers, accesskit::Role};
use serde_json::json;
use yard_test::{TestApp, capture_logs};
#[cfg(not(target_os = "macos"))]
use yard_ui::Menu;

yard_test::install_before_main!();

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

fn is_fullscreen(cx: &mut TestAppContext, window: AnyWindowHandle) -> bool {
    window
        .update(cx, |_, window, _| window.is_fullscreen())
        .unwrap()
}

#[cfg(not(target_os = "macos"))]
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

#[cfg(not(target_os = "macos"))]
fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let at = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} was not drawn"))
        .center();
    visual.simulate_click(at, Modifiers::default());
    draw(visual);
}

#[cfg(not(target_os = "macos"))]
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

#[cfg(not(target_os = "macos"))]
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
        10 => "menu-row-10",
        11 => "menu-row-11",
        12 => "menu-row-12",
        _ => panic!("unexpected menu row index {index}"),
    }
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
#[cfg(target_os = "macos")]
#[gpui::test]
fn macos_sample_app_binds_toggle_fullscreen_without_adding_a_duplicate_view_item(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        let app = boot_sample_app(cx, json!({}));
        let first: AnyWindowHandle = app.window().into();
        cx.simulate_window_resize(first, size(px(1000.), px(640.)));
        app.draw(cx);

        cx.read(|cx| {
            assert_eq!(
                bound_keys_for_name(cx, "yard::ToggleFullScreen"),
                vec!["ctrl-cmd-f".to_owned()],
                "macOS must bind yard::ToggleFullScreen to ctrl-cmd-f"
            );

            let menus = cx.get_menus().expect("GPUI test platform exposes menus");
            for menu in &menus {
                for item in &menu.items {
                    if let OwnedMenuItem::Action { name, action, .. } = item {
                        assert_ne!(
                            action.name(),
                            "yard::ToggleFullScreen",
                            "macOS must not add a YARD ToggleFullScreen item in menu {:?}",
                            menu.name
                        );
                        assert!(
                            !matches!(name.as_str(), "Enter Full Screen" | "Exit Full Screen"),
                            "macOS must leave Enter/Exit Full Screen to AppKit, found {name:?} in {:?}",
                            menu.name
                        );
                    }
                }
            }
        });

        let mut first_visual = app.visual(cx);
        assert!(
            first_visual.debug_bounds("yard-menu-bar").is_none(),
            "macOS must not draw the in-window menu bar by default"
        );

        // Open a second window and verify `ctrl-cmd-f` acts only on the window it is sent to.
        first_visual.simulate_keystrokes("cmd-shift-n");
        first_visual.run_until_parked();
        let windows = cx.windows();
        assert_eq!(windows.len(), 2);
        let second = windows
            .into_iter()
            .find(|&window| window != first)
            .expect("second sample window");

        let mut second_visual = VisualTestContext::from_window(second, cx);
        second_visual.update(|window, _| window.activate_window());
        second_visual.run_until_parked();
        second_visual.simulate_keystrokes("ctrl-cmd-f");
        second_visual.run_until_parked();

        assert!(!is_fullscreen(cx, first));
        assert!(is_fullscreen(cx, second));

        trace.assert_no_errors();
    });
}

#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn windows_and_linux_drawn_view_menu_tracks_each_windows_real_fullscreen_state(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        let app = boot_sample_app(cx, json!({}));
        let first: AnyWindowHandle = app.window().into();
        cx.simulate_window_resize(first, size(px(1000.), px(640.)));
        app.draw(cx);

        cx.read(|cx| {
            assert_eq!(
                bound_keys_for_name(cx, "yard::ToggleFullScreen"),
                vec!["f11".to_owned()],
                "Windows and Linux must bind yard::ToggleFullScreen to f11"
            );
        });

        let mut first_visual = app.visual(cx);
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
            yard_shell::menu_bar_a11y_nodes(window, cx).expect("drawn menu bar on Windows/Linux")
        });
        let view_index = bar_items
            .iter()
            .position(|(_, node)| node.label() == Some("View"))
            .expect("View menu in drawn bar");
        let view_selector = bar_menu_selector(view_index);

        // Windowed: View shows "Enter Full Screen" with its F11 shortcut hint, and not "Exit Full Screen".
        first_visual.update(|window, _| window.activate_window());
        draw(&mut first_visual);
        click(&mut first_visual, view_selector);
        let (_, _, rows) =
            first_visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("open View menu"));
        let enter_index = rows
            .iter()
            .position(|(_, node)| node.label() == Some("Enter Full Screen"))
            .unwrap_or_else(|| panic!("missing Enter Full Screen in View: {rows:#?}"));
        assert!(
            !rows
                .iter()
                .any(|(_, node)| node.label() == Some("Exit Full Screen"))
        );
        assert_eq!(rows[enter_index].1.role(), Role::MenuItem);
        assert!(!rows[enter_index].1.is_disabled());
        assert_eq!(
            rows[enter_index]
                .1
                .keyboard_shortcut()
                .map(str::to_lowercase)
                .as_deref(),
            Some("f11")
        );

        // Clicking "Enter Full Screen" toggles `first` into full screen while `second` stays windowed.
        let row_selector = menu_row_selector(enter_index);
        click(&mut first_visual, row_selector);
        assert!(is_fullscreen(cx, first));
        assert!(!is_fullscreen(cx, second));

        // Reopening View on `first` now reads "Exit Full Screen", while `second` still reads
        // "Enter Full Screen".
        click(&mut first_visual, view_selector);
        let (_, _, first_rows) =
            first_visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("open View menu"));
        assert!(
            first_rows
                .iter()
                .any(|(_, node)| node.label() == Some("Exit Full Screen"))
        );
        assert!(
            !first_rows
                .iter()
                .any(|(_, node)| node.label() == Some("Enter Full Screen"))
        );
        click(&mut first_visual, view_selector);

        second_visual.update(|window, _| window.activate_window());
        draw(&mut second_visual);
        click(&mut second_visual, view_selector);
        let (_, _, second_rows) = second_visual
            .update(|window, cx| Menu::a11y_nodes(window, cx).expect("open View menu"));
        assert!(
            second_rows
                .iter()
                .any(|(_, node)| node.label() == Some("Enter Full Screen"))
        );
        assert!(
            !second_rows
                .iter()
                .any(|(_, node)| node.label() == Some("Exit Full Screen"))
        );
        click(&mut second_visual, view_selector);

        // Switching to Vietnamese translates both states distinctly without falling back to raw keys.
        app.write_settings(cx, json!({ "language": { "locale": "vi" } }));
        draw(&mut first_visual);
        draw(&mut second_visual);

        first_visual.update(|window, _| window.activate_window());
        draw(&mut first_visual);
        click(&mut first_visual, view_selector);
        let (_, _, vi_first_rows) =
            first_visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("open View menu"));
        let vi_exit_label = vi_first_rows[enter_index]
            .1
            .label()
            .expect("translated Exit Full Screen label")
            .to_owned();
        assert_ne!(vi_exit_label, "Exit Full Screen");
        assert!(!vi_exit_label.starts_with("app.") && !vi_exit_label.starts_with("yard_shell."));

        // Clicking the translated exit item leaves full screen on `first`.
        click(&mut first_visual, row_selector);
        assert!(!is_fullscreen(cx, first));

        second_visual.update(|window, _| window.activate_window());
        draw(&mut second_visual);
        click(&mut second_visual, view_selector);
        let (_, _, vi_second_rows) = second_visual
            .update(|window, cx| Menu::a11y_nodes(window, cx).expect("open View menu"));
        let vi_enter_label = vi_second_rows[enter_index]
            .1
            .label()
            .expect("translated Enter Full Screen label")
            .to_owned();
        assert_ne!(vi_enter_label, "Enter Full Screen");
        assert_ne!(vi_enter_label, vi_exit_label);
        assert!(!vi_enter_label.starts_with("app.") && !vi_enter_label.starts_with("yard_shell."));

        trace.assert_no_errors();
    });
}
