//! Full-screen acceptance tests for `window-options` (#68), part C.
//!
//! `yard_shell` seams:
//! - `yard_shell::ToggleFullScreen` (`gpui::Action` named `"yard::ToggleFullScreen"`),
//!   bound by `yard_shell::bind_default_keys` to `"ctrl-cmd-f"` on macOS and `"f11"` on
//!   Windows and Linux, acting only on the window it is dispatched to;
//! - `yard_shell::defer_fullscreen_transitions(cx: &mut App, defer: bool)` and
//!   `yard_shell::complete_fullscreen_transition(window: &mut Window, cx: &mut App)` to
//!   hold a window's fullscreen transition in progress and confirm it on demand (and let an
//!   unconfirmed transition time out after 2 seconds as `unconfirmed`, or end as `closed`
//!   when the window closes);
//! - `yard_shell::simulate_x11_fullscreen_bounds(window: &mut Window, bounds: Bounds<Pixels>, cx: &mut App)`
//!   to report ordinary `WindowBounds::Windowed(bounds)` while `window.is_fullscreen()` is
//!   `true` (as pinned X11 GPUI does) and trigger bounds tracking;
//! - simulation seams having no effect unless a test installs them;
//! - `yard_shell`'s drawn menu bar dynamically rendering any `yard::ToggleFullScreen` menu
//!   action item as `"Enter Full Screen"` or `"Exit Full Screen"` from that window's
//!   confirmed fullscreen state.

use gpui::{
    Action, AnyWindowHandle, App, Bounds, Keystroke, Modifiers, Pixels, TestAppContext,
    VisualTestContext, WindowBounds, WindowHandle, WindowOptions, accesskit::Role, point, px, size,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_shell::{
    Shell, ToggleFullScreen, bind_default_keys, complete_fullscreen_transition,
    defer_fullscreen_transitions, dispatch_action, force_menu_bar, kept_session_window,
    menu_bar_a11y_nodes, new_session_shell, new_shell, saved_session, saved_window_bounds,
    set_menus, simulate_x11_fullscreen_bounds, track_session, track_window_bounds,
};
use yard_ui::Menu;

#[cfg(target_os = "macos")]
const FULLSCREEN_KEY: &str = "ctrl-cmd-f";
#[cfg(not(target_os = "macos"))]
const FULLSCREEN_KEY: &str = "f11";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-window-options-fullscreen-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn bound_keys(cx: &App, action: &dyn Action) -> Vec<String> {
    let os = cx.platform_info().os;
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    keymap
        .bindings_for_action(action)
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

fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
}

fn setup_shell(app: &mut TestAppContext) {
    app.update(|cx| {
        yard_ui::init(cx);
        yard_shell::init(cx);
        bind_default_keys(cx);
    });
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

fn open_shell_at(app: &mut TestAppContext, bounds: Bounds<Pixels>) -> WindowHandle<Shell> {
    let window = {
        let __yard_open = app.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..WindowOptions::default()
                },
                new_shell,
            )
        });
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        app.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        app.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    let mut visual = VisualTestContext::from_window(window.into(), app);
    visual.update(|window, _| window.activate_window());
    draw(&mut visual);
    window
}

fn is_fullscreen(app: &mut TestAppContext, window: WindowHandle<Shell>) -> bool {
    AnyWindowHandle::from(window)
        .update(app, |_, window, _| window.is_fullscreen())
        .unwrap()
}

fn window_bounds(app: &mut TestAppContext, window: WindowHandle<Shell>) -> Bounds<Pixels> {
    AnyWindowHandle::from(window)
        .update(app, |_, window, _| window.bounds())
        .unwrap()
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let at = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} was not drawn"))
        .center();
    visual.simulate_click(at, Modifiers::default());
    draw(visual);
}

fn settle_saves(app: &mut TestAppContext) {
    app.run_until_parked();
    app.executor().advance_clock(Duration::from_millis(200));
    app.run_until_parked();
}

#[gpui::test]
fn toggle_fullscreen_action_name_and_default_platform_keys(cx: &mut TestAppContext) {
    assert_eq!(ToggleFullScreen.name(), "yard::ToggleFullScreen");

    cx.update(|cx| {
        bind_default_keys(cx);
        assert_eq!(
            bound_keys(cx, &ToggleFullScreen),
            vec![FULLSCREEN_KEY.to_owned()],
            "ToggleFullScreen must bind only to {FULLSCREEN_KEY} by default"
        );
    });
}

#[gpui::test]
fn toggle_fullscreen_action_and_shortcut_act_only_on_the_target_window_of_two(
    cx: &mut TestAppContext,
) {
    let mut app = cx.new_app();
    setup_shell(&mut app);

    // Windowless dispatch is a clean no-op.
    app.update(|cx| dispatch_action(cx, &ToggleFullScreen));
    app.run_until_parked();
    assert!(app.read(|cx| cx.windows().is_empty()));

    let first = open_shell_at(&mut app, rect(80., 60., 900., 640.));
    let second = open_shell_at(&mut app, rect(160., 120., 800., 560.));
    assert!(!is_fullscreen(&mut app, first));
    assert!(!is_fullscreen(&mut app, second));

    // Keep `second` active while dispatching directly to `first`.
    second
        .update(&mut app, |_, window, _| window.activate_window())
        .unwrap();
    app.run_until_parked();
    first
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
        })
        .unwrap();
    app.run_until_parked();
    assert!(
        is_fullscreen(&mut app, first),
        "ToggleFullScreen sent to the first window must put it in full screen"
    );
    assert!(
        !is_fullscreen(&mut app, second),
        "ToggleFullScreen sent to the first window must leave the second windowed"
    );

    // Platform shortcut on `second` enters full screen on `second` alone.
    let mut second_visual = VisualTestContext::from_window(second.into(), &app);
    second_visual.simulate_keystrokes(FULLSCREEN_KEY);
    second_visual.run_until_parked();
    assert!(is_fullscreen(&mut app, first));
    assert!(
        is_fullscreen(&mut app, second),
        "pressing {FULLSCREEN_KEY} in the second window must put it in full screen"
    );

    // Platform shortcut on `first` leaves full screen on `first` while `second` stays full screen.
    let mut first_visual = VisualTestContext::from_window(first.into(), &app);
    first_visual.update(|window, _| window.activate_window());
    draw(&mut first_visual);
    first_visual.simulate_keystrokes(FULLSCREEN_KEY);
    first_visual.run_until_parked();
    assert!(
        !is_fullscreen(&mut app, first),
        "pressing {FULLSCREEN_KEY} again in the first window must leave full screen"
    );
    assert!(
        is_fullscreen(&mut app, second),
        "leaving full screen in the first window must keep the second in full screen"
    );

    // Closing both windows and dispatching with a stale active handle stays windowless.
    first
        .update(&mut app, |_, window, _| window.remove_window())
        .unwrap();
    second
        .update(&mut app, |_, window, _| window.remove_window())
        .unwrap();
    app.run_until_parked();
    assert!(app.read(|cx| cx.windows().is_empty()));
    app.update(|cx| dispatch_action(cx, &ToggleFullScreen));
    app.run_until_parked();
    assert!(app.read(|cx| cx.windows().is_empty()));
}

#[gpui::test]
fn drawn_view_menu_reads_enter_and_exit_full_screen_from_each_windows_state(
    cx: &mut TestAppContext,
) {
    let mut app = cx.new_app();
    setup_shell(&mut app);
    app.update(|cx| {
        force_menu_bar(cx, true);
        set_menus(
            cx,
            vec![gpui::Menu::new("View").items(vec![gpui::MenuItem::action(
                "Enter Full Screen",
                ToggleFullScreen,
            )])],
        );
    });

    let first = open_shell_at(&mut app, rect(80., 60., 1000., 640.));
    let second = open_shell_at(&mut app, rect(140., 100., 1000., 640.));
    let mut first_visual = VisualTestContext::from_window(first.into(), &app);
    let mut second_visual = VisualTestContext::from_window(second.into(), &app);
    draw(&mut first_visual);
    draw(&mut second_visual);

    let expected_shortcut = first_visual.read(|cx| {
        let os = cx.platform_info().os;
        Keystroke::parse_with_os(FULLSCREEN_KEY, os)
            .unwrap()
            .display(os)
            .to_string()
    });

    let (_, _, bar_items) = first_visual
        .update(|window, cx| menu_bar_a11y_nodes(window, cx).expect("drawn menu bar nodes"));
    assert_eq!(bar_items[0].1.label(), Some("View"));

    // Windowed: View reads "Enter Full Screen" with its shortcut hint.
    click(&mut first_visual, "app-menu-0");
    let (_, _, rows) =
        first_visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("open View menu"));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1.role(), Role::MenuItem);
    assert_eq!(rows[0].1.toggled(), None);
    assert!(!rows[0].1.is_disabled());
    assert_eq!(rows[0].1.label(), Some("Enter Full Screen"));
    assert_eq!(
        rows[0].1.keyboard_shortcut(),
        Some(expected_shortcut.as_str())
    );

    // Clicking the menu item enters full screen on `first` alone.
    click(&mut first_visual, "menu-row-0");
    assert!(is_fullscreen(&mut app, first));
    assert!(!is_fullscreen(&mut app, second));

    // Reopening View on `first` now reads "Exit Full Screen", while `second` still reads
    // "Enter Full Screen" without calling `set_menus` again.
    click(&mut first_visual, "app-menu-0");
    let (_, _, first_rows) =
        first_visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("open View menu"));
    assert_eq!(first_rows[0].1.label(), Some("Exit Full Screen"));
    click(&mut first_visual, "app-menu-0");

    second_visual.update(|window, _| window.activate_window());
    draw(&mut second_visual);
    click(&mut second_visual, "app-menu-0");
    let (_, _, second_rows) =
        second_visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("open View menu"));
    assert_eq!(second_rows[0].1.label(), Some("Enter Full Screen"));
    click(&mut second_visual, "app-menu-0");

    // An external OS/WM transition on `second` also updates View's label from real window state.
    second_visual.update(|window, _| window.toggle_fullscreen());
    draw(&mut second_visual);
    click(&mut second_visual, "app-menu-0");
    let (_, _, second_rows) =
        second_visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("open View menu"));
    assert_eq!(second_rows[0].1.label(), Some("Exit Full Screen"));
    click(&mut second_visual, "app-menu-0");

    // Clicking "Exit Full Screen" on `first` leaves full screen and returns the label to
    // "Enter Full Screen".
    first_visual.update(|window, _| window.activate_window());
    draw(&mut first_visual);
    click(&mut first_visual, "app-menu-0");
    click(&mut first_visual, "menu-row-0");
    assert!(!is_fullscreen(&mut app, first));
    assert!(is_fullscreen(&mut app, second));

    click(&mut first_visual, "app-menu-0");
    let (_, _, first_rows) =
        first_visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("open View menu"));
    assert_eq!(first_rows[0].1.label(), Some("Enter Full Screen"));
}

#[gpui::test]
fn a_request_while_a_fullscreen_change_is_in_progress_is_ignored(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    setup_shell(&mut app);
    app.update(|cx| {
        force_menu_bar(cx, true);
        set_menus(
            cx,
            vec![gpui::Menu::new("View").items(vec![gpui::MenuItem::action(
                "Enter Full Screen",
                ToggleFullScreen,
            )])],
        );
        defer_fullscreen_transitions(cx, true);
    });

    let first = open_shell_at(&mut app, rect(80., 60., 1000., 640.));
    let second = open_shell_at(&mut app, rect(140., 100., 1000., 640.));
    let mut first_visual = VisualTestContext::from_window(first.into(), &app);
    first_visual.update(|window, _| window.activate_window());
    draw(&mut first_visual);

    // Start entering full screen on `first`; until confirmed, `first` stays windowed and View
    // still reflects the confirmed windowed state.
    first_visual.update(|window, cx| window.dispatch_action(Box::new(ToggleFullScreen), cx));
    first_visual.run_until_parked();
    assert!(
        !is_fullscreen(&mut app, first),
        "deferred transition must keep confirmed fullscreen false until settled"
    );
    click(&mut first_visual, "app-menu-0");
    let (_, _, rows) =
        first_visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("open View menu"));
    assert_eq!(rows[0].1.label(), Some("Enter Full Screen"));
    click(&mut first_visual, "app-menu-0");

    // Repeated requests on `first` (action and shortcut) while the change is in progress are ignored.
    first_visual.update(|window, cx| window.dispatch_action(Box::new(ToggleFullScreen), cx));
    first_visual.simulate_keystrokes(FULLSCREEN_KEY);
    first_visual.run_until_parked();
    assert!(!is_fullscreen(&mut app, first));

    // Another window is independent: `second` can enter and finish its own transition.
    second
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
            complete_fullscreen_transition(window, cx);
        })
        .unwrap();
    app.run_until_parked();
    assert!(is_fullscreen(&mut app, second));
    assert!(!is_fullscreen(&mut app, first));

    // Completing `first`'s transition enters full screen once; a second completion call is a no-op
    // because the duplicate requests were ignored rather than queued.
    first_visual.update(complete_fullscreen_transition);
    first_visual.run_until_parked();
    assert!(is_fullscreen(&mut app, first));
    first_visual.update(complete_fullscreen_transition);
    first_visual.run_until_parked();
    assert!(
        is_fullscreen(&mut app, first),
        "duplicate requests while entering must not queue an immediate exit"
    );

    // Leaving full screen also ignores requests while its transition is in progress.
    first_visual.simulate_keystrokes(FULLSCREEN_KEY);
    first_visual.run_until_parked();
    assert!(
        is_fullscreen(&mut app, first),
        "confirmed fullscreen stays true until the exit transition settles"
    );
    first_visual.update(|window, cx| window.dispatch_action(Box::new(ToggleFullScreen), cx));
    first_visual.run_until_parked();
    assert!(is_fullscreen(&mut app, first));

    first_visual.update(complete_fullscreen_transition);
    first_visual.run_until_parked();
    assert!(!is_fullscreen(&mut app, first));
}

#[gpui::test]
fn fullscreen_window_saves_with_last_normal_size_under_x11_bounds_and_returns_to_it_on_exit(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let window_file = temp.path().join("window.json");
    let session_file = temp.path().join("session.json");
    let mut app = cx.new_app();
    setup_shell(&mut app);
    app.update(|cx| track_session(cx, session_file.clone()));

    let (display_id, display_uuid) = app.update(|cx| {
        let display = cx.displays().into_iter().next().unwrap();
        (display.id(), display.uuid().unwrap().to_string())
    });

    let first = open_shell_at(&mut app, rect(110., 70., 800., 600.));
    let tracked = window_file.clone();
    first
        .update(&mut app, move |_, window, cx| {
            track_window_bounds(window, cx, tracked);
            window.activate_window();
        })
        .unwrap();
    settle_saves(&mut app);

    // Resize `first` while windowed so its last normal bounds become 880 x 640 at (110, 70),
    // and open a second windowed window at 720 x 520.
    app.simulate_window_resize(first.into(), size(px(880.), px(640.)));
    let second = open_shell_at(&mut app, rect(240., 120., 720., 520.));
    first
        .update(&mut app, |_, window, _| window.activate_window())
        .unwrap();
    settle_saves(&mut app);

    let expected_normal = rect(110., 70., 880., 640.);
    assert_eq!(window_bounds(&mut app, first), expected_normal);

    // Enter full screen on `first`, then simulate X11 reporting ordinary full-monitor bounds
    // (0, 0, 1920, 1080) as `WindowBounds::Windowed` while `is_fullscreen()` is true.
    first
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
        })
        .unwrap();
    app.run_until_parked();
    assert!(is_fullscreen(&mut app, first));

    first
        .update(&mut app, |_, window, cx| {
            simulate_x11_fullscreen_bounds(window, rect(0., 0., 1920., 1080.), cx);
        })
        .unwrap();
    settle_saves(&mut app);
    assert!(is_fullscreen(&mut app, first));

    // Both `window.json` and `session.json` capture fullscreen via `is_fullscreen()` and
    // preserve the last normal bounds (110, 70, 880, 640), not X11's 1920 x 1080 monitor bounds.
    let saved_window_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&window_file).unwrap()).unwrap();
    assert_eq!(saved_window_json["display"], display_uuid);
    assert_eq!(saved_window_json["bounds"]["state"], "fullscreen");
    assert_eq!(saved_window_json["bounds"]["x"], 110.);
    assert_eq!(saved_window_json["bounds"]["y"], 70.);
    assert_eq!(saved_window_json["bounds"]["width"], 880.);
    assert_eq!(saved_window_json["bounds"]["height"], 640.);

    let saved_session_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&session_file).unwrap()).unwrap();
    let session_windows = saved_session_json["windows"].as_array().unwrap();
    assert_eq!(session_windows.len(), 2);
    assert_eq!(session_windows[0]["display"], display_uuid);
    assert_eq!(session_windows[0]["bounds"]["state"], "fullscreen");
    assert_eq!(session_windows[0]["bounds"]["x"], 110.);
    assert_eq!(session_windows[0]["bounds"]["y"], 70.);
    assert_eq!(session_windows[0]["bounds"]["width"], 880.);
    assert_eq!(session_windows[0]["bounds"]["height"], 640.);
    assert_eq!(session_windows[1]["bounds"]["state"], "windowed");
    assert_eq!(session_windows[1]["bounds"]["width"], 720.);
    assert_eq!(session_windows[1]["bounds"]["height"], 520.);

    assert_eq!(
        app.update(|cx| saved_window_bounds(cx, &window_file)),
        Some((WindowBounds::Fullscreen(expected_normal), Some(display_id)))
    );
    let restored_session = app
        .update(|cx| saved_session(cx, &session_file))
        .expect("saved session");
    assert_eq!(
        restored_session[0].bounds,
        Some(WindowBounds::Fullscreen(expected_normal))
    );
    assert_eq!(restored_session[0].display, Some(display_id));

    // Leaving full screen returns `first` to its last normal size (880 x 640), and saves
    // windowed bounds again.
    first
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
        })
        .unwrap();
    settle_saves(&mut app);
    assert!(!is_fullscreen(&mut app, first));
    assert_eq!(window_bounds(&mut app, first).size, expected_normal.size);

    let after_exit_window: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&window_file).unwrap()).unwrap();
    assert_eq!(after_exit_window["bounds"]["state"], "windowed");
    assert_eq!(after_exit_window["bounds"]["width"], 880.);
    assert_eq!(after_exit_window["bounds"]["height"], 640.);

    let after_exit_session: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&session_file).unwrap()).unwrap();
    assert_eq!(
        after_exit_session["windows"][0]["bounds"]["state"],
        "windowed"
    );
    assert_eq!(after_exit_session["windows"][0]["bounds"]["width"], 880.);
    assert_eq!(after_exit_session["windows"][0]["bounds"]["height"], 640.);

    // Reopen from the earlier fullscreen `SessionWindow`: opens full screen, keeps its normal
    // size across X11 fullscreen configure bounds and last-window close, and exits back to it.
    second
        .update(&mut app, |_, window, _| window.remove_window())
        .unwrap();
    first
        .update(&mut app, |_, window, _| window.remove_window())
        .unwrap();
    app.run_until_parked();

    let saved_fullscreen = &restored_session[0];
    let reopened = {
        let __yard_open = app.update(|cx| {
            let saved_fullscreen = saved_fullscreen.clone();
            cx.open_window(
                WindowOptions {
                    window_bounds: saved_fullscreen.bounds,
                    display_id: saved_fullscreen.display,
                    ..WindowOptions::default()
                },
                move |window, cx| new_session_shell(window, cx, &saved_fullscreen),
            )
        });
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        app.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        app.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    reopened
        .update(&mut app, |_, window, cx| {
            window.activate_window();
            simulate_x11_fullscreen_bounds(window, rect(0., 0., 1920., 1080.), cx);
        })
        .unwrap();
    settle_saves(&mut app);
    assert!(is_fullscreen(&mut app, reopened));

    reopened
        .update(&mut app, |_, window, _| window.remove_window())
        .unwrap();
    app.run_until_parked();
    let kept = app
        .read(kept_session_window)
        .expect("last closed fullscreen window kept");
    assert_eq!(kept.bounds, Some(WindowBounds::Fullscreen(expected_normal)));

    let reopened_again = {
        let __yard_open = app.update(|cx| {
            let kept = kept.clone();
            cx.open_window(
                WindowOptions {
                    window_bounds: kept.bounds,
                    display_id: kept.display,
                    ..WindowOptions::default()
                },
                move |window, cx| new_session_shell(window, cx, &kept),
            )
        });
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        app.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        app.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    reopened_again
        .update(&mut app, |_, window, cx| {
            window.activate_window();
            simulate_x11_fullscreen_bounds(window, rect(0., 0., 1920., 1080.), cx);
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
        })
        .unwrap();
    app.run_until_parked();
    assert!(!is_fullscreen(&mut app, reopened_again));
    assert_eq!(
        window_bounds(&mut app, reopened_again).size,
        expected_normal.size
    );
}

fn assert_saved_placement(
    window_file: &Path,
    session_file: &Path,
    expected_state: &str,
    expected: Bounds<Pixels>,
) {
    let expected_x: f64 = f32::from(expected.origin.x).into();
    let expected_y: f64 = f32::from(expected.origin.y).into();
    let expected_w: f64 = f32::from(expected.size.width).into();
    let expected_h: f64 = f32::from(expected.size.height).into();

    let saved_window: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(window_file).unwrap()).unwrap();
    assert_eq!(saved_window["bounds"]["state"], expected_state);
    assert_eq!(saved_window["bounds"]["x"], expected_x);
    assert_eq!(saved_window["bounds"]["y"], expected_y);
    assert_eq!(saved_window["bounds"]["width"], expected_w);
    assert_eq!(saved_window["bounds"]["height"], expected_h);

    let saved_session: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(session_file).unwrap()).unwrap();
    let windows = saved_session["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0]["bounds"]["state"], expected_state);
    assert_eq!(windows[0]["bounds"]["x"], expected_x);
    assert_eq!(windows[0]["bounds"]["y"], expected_y);
    assert_eq!(windows[0]["bounds"]["width"], expected_w);
    assert_eq!(windows[0]["bounds"]["height"], expected_h);
}

#[gpui::test]
fn unconfirmed_deferred_fullscreen_transition_times_out_and_allows_a_following_request(
    cx: &mut TestAppContext,
) {
    let mut app = cx.new_app();
    setup_shell(&mut app);
    app.update(|cx| defer_fullscreen_transitions(cx, true));

    let window = open_shell_at(&mut app, rect(90., 70., 860., 620.));
    assert!(!is_fullscreen(&mut app, window));

    // Start entering full screen and never confirm it.
    window
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
        })
        .unwrap();
    app.run_until_parked();
    assert!(!is_fullscreen(&mut app, window));

    // Before the 2s timeout elapses, the change is still pending and a repeat request is ignored.
    app.executor().advance_clock(Duration::from_millis(1900));
    app.run_until_parked();
    window
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
        })
        .unwrap();
    app.run_until_parked();
    assert!(!is_fullscreen(&mut app, window));

    // Advancing past 2 seconds clears the unconfirmed transition without entering full screen.
    app.executor().advance_clock(Duration::from_millis(200));
    app.run_until_parked();
    assert!(
        !is_fullscreen(&mut app, window),
        "timed-out enter transition must leave the window windowed"
    );

    // A following request starts cleanly and enters full screen when confirmed.
    window
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
        })
        .unwrap();
    app.run_until_parked();
    assert!(!is_fullscreen(&mut app, window));
    window
        .update(&mut app, |_, window, cx| {
            complete_fullscreen_transition(window, cx);
        })
        .unwrap();
    app.run_until_parked();
    assert!(
        is_fullscreen(&mut app, window),
        "following fullscreen request must work after an unconfirmed timeout"
    );

    // The same timeout clears an unconfirmed exit transition so a subsequent exit works.
    window
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
        })
        .unwrap();
    app.run_until_parked();
    app.executor().advance_clock(Duration::from_millis(2100));
    app.run_until_parked();
    assert!(
        is_fullscreen(&mut app, window),
        "timed-out exit transition must keep the window in full screen"
    );

    app.update(|cx| defer_fullscreen_transitions(cx, false));
    window
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
        })
        .unwrap();
    app.run_until_parked();
    assert!(
        !is_fullscreen(&mut app, window),
        "following exit request must work after an unconfirmed exit timeout"
    );
}

#[gpui::test]
fn closing_a_window_during_a_fullscreen_change_cleans_up_without_affecting_other_windows(
    cx: &mut TestAppContext,
) {
    let mut app = cx.new_app();
    setup_shell(&mut app);
    app.update(|cx| defer_fullscreen_transitions(cx, true));

    let first = open_shell_at(&mut app, rect(80., 60., 840., 600.));
    let second = open_shell_at(&mut app, rect(140., 100., 800., 560.));

    first
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
        })
        .unwrap();
    app.run_until_parked();
    assert!(!is_fullscreen(&mut app, first));

    // Close `first` mid-transition and advance past the 2s poll deadline.
    first
        .update(&mut app, |_, window, _| window.remove_window())
        .unwrap();
    app.run_until_parked();
    for _ in 0..10 {
        app.executor().advance_clock(Duration::from_millis(300));
        app.run_until_parked();
    }
    assert_eq!(app.read(|cx| cx.windows().len()), 1);
    assert!(!is_fullscreen(&mut app, second));

    // Remaining windows continue to enter and exit full screen cleanly.
    app.update(|cx| defer_fullscreen_transitions(cx, false));
    second
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
        })
        .unwrap();
    app.run_until_parked();
    assert!(is_fullscreen(&mut app, second));
    second
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
        })
        .unwrap();
    app.run_until_parked();
    assert!(!is_fullscreen(&mut app, second));
}

#[gpui::test]
fn x11_entering_resize_before_fullscreen_flag_never_saves_monitor_size(cx: &mut TestAppContext) {
    let initial = rect(110., 70., 800., 600.);
    let normal = rect(110., 70., 880., 640.);
    let monitor = size(px(1920.), px(1080.));

    // 1. Save timer fires after the monitor-sized resize arrives and before the fullscreen flag
    //    is set, then the flag arrives.
    {
        let temp = TempDir::new();
        let window_file = temp.path().join("window.json");
        let session_file = temp.path().join("session.json");
        let mut app = cx.new_app();
        setup_shell(&mut app);
        app.update(|cx| {
            track_session(cx, session_file.clone());
            defer_fullscreen_transitions(cx, true);
        });

        let window = open_shell_at(&mut app, initial);
        let tracked = window_file.clone();
        window
            .update(&mut app, move |_, window, cx| {
                track_window_bounds(window, cx, tracked);
                window.activate_window();
            })
            .unwrap();
        app.simulate_window_resize(window.into(), normal.size);
        settle_saves(&mut app);
        assert_saved_placement(&window_file, &session_file, "windowed", normal);

        // Request full screen, then deliver X11's monitor-sized ConfigureNotify before PropertyNotify.
        window
            .update(&mut app, |_, window, cx| {
                window.dispatch_action(Box::new(ToggleFullScreen), cx);
            })
            .unwrap();
        app.run_until_parked();
        app.simulate_window_resize(window.into(), monitor);
        assert!(!is_fullscreen(&mut app, window));
        assert_eq!(window_bounds(&mut app, window).size, monitor);

        // Save timer fires in between (200ms < 2s timeout): neither file records 1920 x 1080.
        settle_saves(&mut app);
        assert!(!is_fullscreen(&mut app, window));
        assert_saved_placement(&window_file, &session_file, "windowed", normal);

        // Fullscreen flag arrives: both files now save fullscreen with the preserved normal size.
        window
            .update(&mut app, |_, window, cx| {
                complete_fullscreen_transition(window, cx);
            })
            .unwrap();
        settle_saves(&mut app);
        assert!(is_fullscreen(&mut app, window));
        assert_saved_placement(&window_file, &session_file, "fullscreen", normal);
    }

    // 2. Window closes after the monitor-sized resize arrives and before the fullscreen flag
    //    or debounced save timer fires.
    {
        let temp = TempDir::new();
        let window_file = temp.path().join("window.json");
        let session_file = temp.path().join("session.json");
        let mut app = cx.new_app();
        setup_shell(&mut app);
        app.update(|cx| {
            track_session(cx, session_file.clone());
            defer_fullscreen_transitions(cx, true);
        });

        let window = open_shell_at(&mut app, initial);
        let tracked = window_file.clone();
        window
            .update(&mut app, move |_, window, cx| {
                track_window_bounds(window, cx, tracked);
                window.activate_window();
            })
            .unwrap();
        app.simulate_window_resize(window.into(), normal.size);
        settle_saves(&mut app);
        assert_saved_placement(&window_file, &session_file, "windowed", normal);

        window
            .update(&mut app, |_, window, cx| {
                window.dispatch_action(Box::new(ToggleFullScreen), cx);
            })
            .unwrap();
        app.run_until_parked();
        app.simulate_window_resize(window.into(), monitor);
        assert!(!is_fullscreen(&mut app, window));
        assert_eq!(window_bounds(&mut app, window).size, monitor);

        // Close mid-transition before the flag or save timer fires.
        window
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        settle_saves(&mut app);

        assert_saved_placement(&window_file, &session_file, "windowed", normal);
        let kept = app
            .read(kept_session_window)
            .expect("closed window kept in session");
        assert_eq!(kept.bounds, Some(WindowBounds::Windowed(normal)));
    }
}

#[gpui::test]
fn x11_leaving_flag_before_restore_resize_never_saves_monitor_size(cx: &mut TestAppContext) {
    let normal = rect(110., 70., 880., 640.);
    let monitor_rect = rect(0., 0., 1920., 1080.);
    let monitor = monitor_rect.size;

    // 1. Save timer fires after the fullscreen flag clears and before the restore resize arrives,
    //    then the restore resize and a later user resize arrive.
    {
        let temp = TempDir::new();
        let window_file = temp.path().join("window.json");
        let session_file = temp.path().join("session.json");
        let mut app = cx.new_app();
        setup_shell(&mut app);
        app.update(|cx| track_session(cx, session_file.clone()));

        let window = open_shell_at(&mut app, normal);
        let tracked = window_file.clone();
        window
            .update(&mut app, move |_, window, cx| {
                track_window_bounds(window, cx, tracked);
                window.activate_window();
            })
            .unwrap();
        settle_saves(&mut app);

        // Enter full screen with X11 monitor-sized ordinary bounds.
        window
            .update(&mut app, |_, window, cx| {
                window.dispatch_action(Box::new(ToggleFullScreen), cx);
            })
            .unwrap();
        app.run_until_parked();
        window
            .update(&mut app, |_, window, cx| {
                simulate_x11_fullscreen_bounds(window, monitor_rect, cx);
            })
            .unwrap();
        settle_saves(&mut app);
        assert!(is_fullscreen(&mut app, window));
        assert_eq!(window_bounds(&mut app, window).size, monitor);
        assert_saved_placement(&window_file, &session_file, "fullscreen", normal);

        // Start a deferred exit and clear the fullscreen flag before the restore resize arrives.
        app.update(|cx| defer_fullscreen_transitions(cx, true));
        window
            .update(&mut app, |_, window, cx| {
                window.dispatch_action(Box::new(ToggleFullScreen), cx);
            })
            .unwrap();
        app.run_until_parked();
        window
            .update(&mut app, |_, window, _| window.toggle_fullscreen())
            .unwrap();
        app.executor().advance_clock(Duration::from_millis(25));
        app.run_until_parked();
        assert!(!is_fullscreen(&mut app, window));
        assert_eq!(window_bounds(&mut app, window).size, monitor);

        // Save timer fires before the restore resize arrives: neither file records 1920 x 1080.
        settle_saves(&mut app);
        assert_saved_placement(&window_file, &session_file, "windowed", normal);

        // Restore resize arrives, followed by a real windowed resize that must save normally.
        app.simulate_window_resize(window.into(), normal.size);
        settle_saves(&mut app);
        assert_saved_placement(&window_file, &session_file, "windowed", normal);

        let resized = rect(110., 70., 920., 660.);
        app.simulate_window_resize(window.into(), resized.size);
        settle_saves(&mut app);
        assert_saved_placement(&window_file, &session_file, "windowed", resized);
    }

    // 2. Window closes after the fullscreen flag clears and before the restore resize or save
    //    timer fires.
    {
        let temp = TempDir::new();
        let window_file = temp.path().join("window.json");
        let session_file = temp.path().join("session.json");
        let mut app = cx.new_app();
        setup_shell(&mut app);
        app.update(|cx| track_session(cx, session_file.clone()));

        let window = open_shell_at(&mut app, normal);
        let tracked = window_file.clone();
        window
            .update(&mut app, move |_, window, cx| {
                track_window_bounds(window, cx, tracked);
                window.activate_window();
            })
            .unwrap();
        settle_saves(&mut app);

        window
            .update(&mut app, |_, window, cx| {
                window.dispatch_action(Box::new(ToggleFullScreen), cx);
            })
            .unwrap();
        app.run_until_parked();
        window
            .update(&mut app, |_, window, cx| {
                simulate_x11_fullscreen_bounds(window, monitor_rect, cx);
            })
            .unwrap();
        settle_saves(&mut app);
        assert!(is_fullscreen(&mut app, window));
        assert_eq!(window_bounds(&mut app, window).size, monitor);

        app.update(|cx| defer_fullscreen_transitions(cx, true));
        window
            .update(&mut app, |_, window, cx| {
                window.dispatch_action(Box::new(ToggleFullScreen), cx);
            })
            .unwrap();
        app.run_until_parked();
        window
            .update(&mut app, |_, window, _| window.toggle_fullscreen())
            .unwrap();
        app.executor().advance_clock(Duration::from_millis(25));
        app.run_until_parked();
        assert!(!is_fullscreen(&mut app, window));
        assert_eq!(window_bounds(&mut app, window).size, monitor);

        // Close before the restore resize or 100ms save timer fires.
        window
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        settle_saves(&mut app);

        assert_saved_placement(&window_file, &session_file, "windowed", normal);
        let kept = app
            .read(kept_session_window)
            .expect("closed window kept in session");
        assert_eq!(kept.bounds, Some(WindowBounds::Windowed(normal)));
    }
}

#[gpui::test]
fn fullscreen_simulation_seams_have_no_effect_unless_installed(cx: &mut TestAppContext) {
    // Installing the simulation seam in one app defers transitions there, without leaking into
    // another app where the seams were never installed.
    let mut installed = cx.new_app();
    setup_shell(&mut installed);
    installed.update(|cx| defer_fullscreen_transitions(cx, true));
    let deferred_window = open_shell_at(&mut installed, rect(80., 60., 800., 600.));
    deferred_window
        .update(&mut installed, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
        })
        .unwrap();
    installed.run_until_parked();
    assert!(
        !is_fullscreen(&mut installed, deferred_window),
        "installed deferred seam must hold transition until confirmed"
    );

    // Fresh app with no simulation seams installed:
    // - `complete_fullscreen_transition` is a no-op;
    // - `ToggleFullScreen` drives GPUI's `window.toggle_fullscreen()` directly without deferral
    //   or synthetic restore resizing.
    let mut app = cx.new_app();
    setup_shell(&mut app);
    let initial = rect(100., 80., 820., 600.);
    let window = open_shell_at(&mut app, initial);

    window
        .update(&mut app, |_, window, cx| {
            complete_fullscreen_transition(window, cx);
        })
        .unwrap();
    app.run_until_parked();
    assert!(!is_fullscreen(&mut app, window));
    assert_eq!(window_bounds(&mut app, window).size, initial.size);

    window
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
        })
        .unwrap();
    app.run_until_parked();
    assert!(
        is_fullscreen(&mut app, window),
        "without installed seams, ToggleFullScreen must enter full screen immediately"
    );

    let monitor = size(px(1920.), px(1080.));
    app.simulate_window_resize(window.into(), monitor);
    window
        .update(&mut app, |_, window, cx| {
            complete_fullscreen_transition(window, cx);
        })
        .unwrap();
    app.run_until_parked();
    assert!(
        is_fullscreen(&mut app, window),
        "complete_fullscreen_transition must be a no-op when seams were never installed"
    );
    assert_eq!(window_bounds(&mut app, window).size, monitor);

    window
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleFullScreen), cx);
        })
        .unwrap();
    app.run_until_parked();
    assert!(
        !is_fullscreen(&mut app, window),
        "without installed seams, ToggleFullScreen must exit full screen immediately"
    );
    assert_eq!(
        window_bounds(&mut app, window).size,
        monitor,
        "without installed seams, exiting full screen must not synthesize a simulated resize"
    );
}
