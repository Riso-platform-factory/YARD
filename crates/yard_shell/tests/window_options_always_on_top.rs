//! Always-on-top acceptance and pure platform-mapping tests for `window-options` (#68), part D.
//!
//! `yard_shell` seams:
//! - `yard_shell::ToggleAlwaysOnTop` (`gpui::Action` named `"yard::ToggleAlwaysOnTop"`), with no
//!   default key binding in `yard_shell::bind_default_keys`, acting only on the window it is sent
//!   to;
//! - `yard_shell::AlwaysOnTopState` (`Off`, `On`, `Unavailable`) and
//!   `yard_shell::AlwaysOnTopResult` (`On`, `Off`, `Unavailable`, `Failed`);
//! - `Extension::set_always_on_top(&self, window: &mut Window, on: bool, cx: &mut App) -> AlwaysOnTopResult`
//!   and `Extension::always_on_top(&self, window: &Window, cx: &App) -> AlwaysOnTopState`;
//! - `yard_shell::AlwaysOnTopBackend` (`fn state(&self, window: &Window, cx: &App) -> AlwaysOnTopState`
//!   and `fn set(&self, window: &mut Window, on: bool, cx: &mut App) -> AlwaysOnTopResult`)
//!   installed via `yard_shell::set_always_on_top_backend(cx: &mut App, backend: Box<dyn AlwaysOnTopBackend>)`;
//! - `yard_shell`'s drawn menu bar dynamically rendering any `yard::ToggleAlwaysOnTop` action row
//!   from that window's real `AlwaysOnTopState` as a checkable menu item (`Role::MenuItemCheckBox`,
//!   `Toggled::True` / `Toggled::False`), and when `Unavailable`, disabling the row
//!   (`is_disabled()`, no `Click` action) and setting an accessible description announcing
//!   unavailability;
//! - cross-platform pure platform-mapping functions:
//!   - `yard_shell::always_on_top_appkit_level(on: bool) -> isize`
//!   - `yard_shell::always_on_top_from_appkit_level(level: isize) -> bool`
//!   - `yard_shell::always_on_top_win32_pos(on: bool) -> (isize, u32)`
//!   - `yard_shell::always_on_top_from_win32_ex_style(ex_style: u32) -> bool`
//!   - `yard_shell::always_on_top_ewmh_message(above_atom: u32, on: bool) -> [u32; 5]`
//!   - `yard_shell::always_on_top_ewmh_supported(supported_atoms: &[u32], net_wm_state_atom: u32, above_atom: u32, allowed_actions: Option<&[u32]>, action_above_atom: u32) -> bool`
//!   - `yard_shell::always_on_top_from_ewmh_state(state_atoms: &[u32], above_atom: u32) -> bool`

use gpui::{
    Action, AnyWindowHandle, App, Bounds, KeyBinding, Modifiers, Pixels, TestAppContext,
    VisualTestContext, Window, WindowBounds, WindowHandle, WindowId, WindowOptions,
    accesskit::{Action as A11yAction, Role, Toggled},
    point, px, size,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_shell::{
    AlwaysOnTopBackend, AlwaysOnTopResult, AlwaysOnTopState, Extension, Shell, ToggleAlwaysOnTop,
    always_on_top_appkit_level, always_on_top_ewmh_message, always_on_top_ewmh_supported,
    always_on_top_from_appkit_level, always_on_top_from_ewmh_state,
    always_on_top_from_win32_ex_style, always_on_top_win32_pos, bind_default_keys, dispatch_action,
    force_menu_bar, menu_bar_a11y_nodes, new_shell, set_always_on_top_backend, set_menus,
    track_session, track_window_bounds,
};
use yard_ui::Menu;

#[derive(Default)]
struct FakeNativeState {
    unavailable_globally: bool,
    unavailable_windows: BTreeSet<WindowId>,
    topmost: BTreeMap<WindowId, bool>,
    fail_next: bool,
    report_opposite_state: bool,
    calls: Vec<(WindowId, bool)>,
}

#[derive(Clone, Default)]
struct FakeAlwaysOnTopBackend {
    inner: Rc<RefCell<FakeNativeState>>,
}

impl FakeAlwaysOnTopBackend {
    fn new() -> Self {
        Self::default()
    }

    fn set_unavailable_globally(&self, unavailable: bool) {
        self.inner.borrow_mut().unavailable_globally = unavailable;
    }

    fn set_window_unavailable(&self, id: WindowId, unavailable: bool) {
        let mut inner = self.inner.borrow_mut();
        if unavailable {
            inner.unavailable_windows.insert(id);
            inner.topmost.remove(&id);
        } else {
            inner.unavailable_windows.remove(&id);
        }
    }

    /// Simulates an external OS or window manager changing the window's level/state.
    fn set_external_state(&self, id: WindowId, on: bool) {
        self.inner.borrow_mut().topmost.insert(id, on);
    }

    fn fail_next(&self) {
        self.inner.borrow_mut().fail_next = true;
    }

    fn calls(&self) -> Vec<(WindowId, bool)> {
        self.inner.borrow().calls.clone()
    }

    fn clear_calls(&self) {
        self.inner.borrow_mut().calls.clear();
    }
}

impl AlwaysOnTopBackend for FakeAlwaysOnTopBackend {
    fn state(&self, window: &Window, _: &App) -> AlwaysOnTopState {
        let id = window.window_handle().window_id();
        let inner = self.inner.borrow();
        if inner.unavailable_globally || inner.unavailable_windows.contains(&id) {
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
        inner.calls.push((id, on));
        if inner.unavailable_globally || inner.unavailable_windows.contains(&id) {
            return AlwaysOnTopResult::Unavailable;
        }
        if std::mem::take(&mut inner.fail_next) {
            return AlwaysOnTopResult::Failed;
        }
        let on = on ^ inner.report_opposite_state;
        inner.topmost.insert(id, on);
        if on {
            AlwaysOnTopResult::On
        } else {
            AlwaysOnTopResult::Off
        }
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-window-options-always-on-top-{}-{}-{nanos:x}",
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

fn setup_shell(app: &mut TestAppContext, backend: FakeAlwaysOnTopBackend) -> Extension {
    app.update(|cx| {
        yard_ui::init(cx);
        yard_shell::init(cx);
        bind_default_keys(cx);
        set_always_on_top_backend(cx, Box::new(backend));
        Extension::new(cx, "always-on-top-probe").unwrap()
    })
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

fn always_on_top_state(
    app: &mut TestAppContext,
    ext: &Extension,
    window: WindowHandle<Shell>,
) -> AlwaysOnTopState {
    AnyWindowHandle::from(window)
        .update(app, |_, window, cx| ext.always_on_top(window, cx))
        .unwrap()
}

fn set_always_on_top(
    app: &mut TestAppContext,
    ext: &Extension,
    window: WindowHandle<Shell>,
    on: bool,
) -> AlwaysOnTopResult {
    AnyWindowHandle::from(window)
        .update(app, |_, window, cx| ext.set_always_on_top(window, on, cx))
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

#[gpui::test]
fn toggle_always_on_top_has_no_default_key_and_acts_only_on_the_target_window(
    cx: &mut TestAppContext,
) {
    assert_eq!(ToggleAlwaysOnTop.name(), "yard::ToggleAlwaysOnTop");

    let backend = FakeAlwaysOnTopBackend::new();
    let mut app = cx.new_app();
    let ext = setup_shell(&mut app, backend.clone());

    app.read(|cx| {
        assert!(
            bound_keys(cx, &ToggleAlwaysOnTop).is_empty(),
            "yard::ToggleAlwaysOnTop must have no default key on any platform"
        );
    });

    // Windowless dispatch is a clean no-op and never touches the native seam.
    app.update(|cx| dispatch_action(cx, &ToggleAlwaysOnTop));
    app.run_until_parked();
    assert!(app.read(|cx| cx.windows().is_empty()));
    assert!(backend.calls().is_empty());

    let first = open_shell_at(&mut app, rect(80., 60., 900., 640.));
    let second = open_shell_at(&mut app, rect(160., 120., 800., 560.));
    let first_id = AnyWindowHandle::from(first).window_id();
    let second_id = AnyWindowHandle::from(second).window_id();

    assert_eq!(
        always_on_top_state(&mut app, &ext, first),
        AlwaysOnTopState::Off
    );
    assert_eq!(
        always_on_top_state(&mut app, &ext, second),
        AlwaysOnTopState::Off
    );

    // Keep `second` active while dispatching `ToggleAlwaysOnTop` directly to `first`.
    second
        .update(&mut app, |_, window, _| window.activate_window())
        .unwrap();
    app.run_until_parked();
    first
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleAlwaysOnTop), cx);
        })
        .unwrap();
    app.run_until_parked();

    assert_eq!(
        always_on_top_state(&mut app, &ext, first),
        AlwaysOnTopState::On,
        "ToggleAlwaysOnTop sent to the first window must enable it"
    );
    assert_eq!(
        always_on_top_state(&mut app, &ext, second),
        AlwaysOnTopState::Off,
        "ToggleAlwaysOnTop sent to the first window must leave the second unchanged"
    );
    assert_eq!(backend.calls(), vec![(first_id, true)]);

    // Still bindable by users/extensions: a custom key binding toggles only the focused window.
    app.update(|cx| {
        cx.bind_keys([KeyBinding::new(
            "alt-shift-t",
            ToggleAlwaysOnTop,
            Some("Shell"),
        )]);
    });
    let mut second_visual = VisualTestContext::from_window(second.into(), &app);
    second_visual.update(|window, _| window.activate_window());
    draw(&mut second_visual);
    second_visual.simulate_keystrokes("alt-shift-t");
    second_visual.run_until_parked();

    assert_eq!(
        always_on_top_state(&mut app, &ext, first),
        AlwaysOnTopState::On
    );
    assert_eq!(
        always_on_top_state(&mut app, &ext, second),
        AlwaysOnTopState::On,
        "a user binding for ToggleAlwaysOnTop must toggle the focused window"
    );

    // Dispatching again to `first` turns `first` off while `second` stays on.
    first
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleAlwaysOnTop), cx);
        })
        .unwrap();
    app.run_until_parked();
    assert_eq!(
        always_on_top_state(&mut app, &ext, first),
        AlwaysOnTopState::Off
    );
    assert_eq!(
        always_on_top_state(&mut app, &ext, second),
        AlwaysOnTopState::On
    );
    assert_eq!(
        backend.calls(),
        vec![(first_id, true), (second_id, true), (first_id, false)]
    );

    // Closing both windows and dispatching with a stale active handle stays a no-op.
    backend.clear_calls();
    first
        .update(&mut app, |_, window, _| window.remove_window())
        .unwrap();
    second
        .update(&mut app, |_, window, _| window.remove_window())
        .unwrap();
    app.run_until_parked();
    app.update(|cx| dispatch_action(cx, &ToggleAlwaysOnTop));
    app.run_until_parked();
    assert!(backend.calls().is_empty());
}

#[gpui::test]
fn opposite_always_on_top_readback_is_a_failure(cx: &mut TestAppContext) {
    let backend = FakeAlwaysOnTopBackend::new();
    backend.inner.borrow_mut().report_opposite_state = true;
    let ext = setup_shell(cx, backend);
    let window = open_shell_at(cx, rect(80., 60., 900., 640.));

    let turn_on = set_always_on_top(cx, &ext, window, true);
    let turn_off = set_always_on_top(cx, &ext, window, false);
    assert_eq!(
        (turn_on, turn_off),
        (AlwaysOnTopResult::Failed, AlwaysOnTopResult::Failed)
    );
}

#[gpui::test]
fn extension_set_always_on_top_returns_on_off_unavailable_and_failed_and_preserves_state_on_failure(
    cx: &mut TestAppContext,
) {
    let backend = FakeAlwaysOnTopBackend::new();
    let mut app = cx.new_app();
    let ext = setup_shell(&mut app, backend.clone());

    let window = open_shell_at(&mut app, rect(80., 60., 900., 640.));
    let window_id = AnyWindowHandle::from(window).window_id();

    assert_eq!(
        always_on_top_state(&mut app, &ext, window),
        AlwaysOnTopState::Off
    );

    // On and idempotent On.
    assert_eq!(
        set_always_on_top(&mut app, &ext, window, true),
        AlwaysOnTopResult::On
    );
    assert_eq!(
        always_on_top_state(&mut app, &ext, window),
        AlwaysOnTopState::On
    );
    assert_eq!(
        set_always_on_top(&mut app, &ext, window, true),
        AlwaysOnTopResult::On
    );
    assert_eq!(
        always_on_top_state(&mut app, &ext, window),
        AlwaysOnTopState::On
    );

    // Failure while On leaves state On.
    backend.fail_next();
    assert_eq!(
        set_always_on_top(&mut app, &ext, window, false),
        AlwaysOnTopResult::Failed
    );
    assert_eq!(
        always_on_top_state(&mut app, &ext, window),
        AlwaysOnTopState::On,
        "a failed turn-off must leave always-on-top On"
    );

    // Off and idempotent Off succeed once failure clears.
    assert_eq!(
        set_always_on_top(&mut app, &ext, window, false),
        AlwaysOnTopResult::Off
    );
    assert_eq!(
        always_on_top_state(&mut app, &ext, window),
        AlwaysOnTopState::Off
    );
    assert_eq!(
        set_always_on_top(&mut app, &ext, window, false),
        AlwaysOnTopResult::Off
    );
    assert_eq!(
        always_on_top_state(&mut app, &ext, window),
        AlwaysOnTopState::Off
    );

    // Failure while Off leaves state Off.
    backend.fail_next();
    assert_eq!(
        set_always_on_top(&mut app, &ext, window, true),
        AlwaysOnTopResult::Failed
    );
    assert_eq!(
        always_on_top_state(&mut app, &ext, window),
        AlwaysOnTopState::Off,
        "a failed turn-on must leave always-on-top Off"
    );

    // ToggleAlwaysOnTop also leaves state unchanged on failure.
    backend.fail_next();
    window
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleAlwaysOnTop), cx);
        })
        .unwrap();
    app.run_until_parked();
    assert_eq!(
        always_on_top_state(&mut app, &ext, window),
        AlwaysOnTopState::Off
    );

    // External WM change is read directly from the seam, and toggling acts from that real state.
    backend.set_external_state(window_id, true);
    assert_eq!(
        always_on_top_state(&mut app, &ext, window),
        AlwaysOnTopState::On
    );
    backend.clear_calls();
    window
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleAlwaysOnTop), cx);
        })
        .unwrap();
    app.run_until_parked();
    assert_eq!(backend.calls(), vec![(window_id, false)]);
    assert_eq!(
        always_on_top_state(&mut app, &ext, window),
        AlwaysOnTopState::Off
    );

    // Unavailable seam (e.g. Wayland or X11 without _NET_WM_STATE_ABOVE) returns Unavailable.
    backend.set_unavailable_globally(true);
    assert_eq!(
        always_on_top_state(&mut app, &ext, window),
        AlwaysOnTopState::Unavailable
    );
    assert_eq!(
        set_always_on_top(&mut app, &ext, window, true),
        AlwaysOnTopResult::Unavailable
    );
    assert_eq!(
        set_always_on_top(&mut app, &ext, window, false),
        AlwaysOnTopResult::Unavailable
    );
    assert_eq!(
        always_on_top_state(&mut app, &ext, window),
        AlwaysOnTopState::Unavailable
    );
}

#[gpui::test]
fn drawn_window_menu_always_on_top_tracks_active_window_real_state_and_handles_failure_and_unavailability(
    cx: &mut TestAppContext,
) {
    let backend = FakeAlwaysOnTopBackend::new();
    let mut app = cx.new_app();
    let ext = setup_shell(&mut app, backend.clone());

    app.update(|cx| {
        force_menu_bar(cx, true);
        set_menus(
            cx,
            vec![gpui::Menu::new("Window").items(vec![gpui::MenuItem::action(
                "Always on Top",
                ToggleAlwaysOnTop,
            )])],
        );
    });

    let first = open_shell_at(&mut app, rect(80., 60., 1000., 640.));
    let second = open_shell_at(&mut app, rect(140., 100., 1000., 640.));
    let second_id = AnyWindowHandle::from(second).window_id();
    let mut first_visual = VisualTestContext::from_window(first.into(), &app);
    let mut second_visual = VisualTestContext::from_window(second.into(), &app);
    draw(&mut first_visual);
    draw(&mut second_visual);

    let (_, _, bar_items) = first_visual
        .update(|window, cx| menu_bar_a11y_nodes(window, cx).expect("drawn menu bar nodes"));
    assert_eq!(bar_items[0].1.label(), Some("Window"));

    // 1. Initially Off: checkable row is unchecked (Role::MenuItemCheckBox, Toggled::False),
    //    enabled, has no default shortcut, and has no unavailable description.
    first_visual.update(|window, _| window.activate_window());
    draw(&mut first_visual);
    click(&mut first_visual, "app-menu-0");
    let (_, _, rows) =
        first_visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("open Window menu"));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1.label(), Some("Always on Top"));
    assert_eq!(rows[0].1.role(), Role::MenuItemCheckBox);
    assert_eq!(rows[0].1.toggled(), Some(Toggled::False));
    assert!(!rows[0].1.is_disabled());
    assert!(rows[0].1.supports_action(A11yAction::Click));
    assert_eq!(rows[0].1.keyboard_shortcut(), None);
    assert_eq!(rows[0].1.description(), None);

    // 2. Clicking Always on Top turns `first` on while `second` stays off.
    click(&mut first_visual, "menu-row-0");
    assert!(first_visual.debug_bounds("menu-surface").is_none());
    assert_eq!(
        always_on_top_state(&mut app, &ext, first),
        AlwaysOnTopState::On
    );
    assert_eq!(
        always_on_top_state(&mut app, &ext, second),
        AlwaysOnTopState::Off
    );

    // 3. Reopening Window on `first` shows checked (Toggled::True).
    click(&mut first_visual, "app-menu-0");
    let (_, _, first_rows) =
        first_visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("open Window menu"));
    assert_eq!(first_rows[0].1.role(), Role::MenuItemCheckBox);
    assert_eq!(first_rows[0].1.toggled(), Some(Toggled::True));
    assert!(!first_rows[0].1.is_disabled());
    click(&mut first_visual, "app-menu-0");

    // 4. Activating `second` follows the active window: Window on `second` shows unchecked
    //    without rebuilding `set_menus`.
    second_visual.update(|window, _| window.activate_window());
    draw(&mut second_visual);
    click(&mut second_visual, "app-menu-0");
    let (_, _, second_rows) =
        second_visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("open Window menu"));
    assert_eq!(second_rows[0].1.role(), Role::MenuItemCheckBox);
    assert_eq!(second_rows[0].1.toggled(), Some(Toggled::False));
    assert!(!second_rows[0].1.is_disabled());
    click(&mut second_visual, "app-menu-0");

    // 5. An external WM state change on `second` is reflected immediately when Window opens.
    backend.set_external_state(second_id, true);
    click(&mut second_visual, "app-menu-0");
    let (_, _, second_rows) =
        second_visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("open Window menu"));
    assert_eq!(second_rows[0].1.role(), Role::MenuItemCheckBox);
    assert_eq!(second_rows[0].1.toggled(), Some(Toggled::True));
    click(&mut second_visual, "app-menu-0");

    // 6. Clicking Always on Top when the native seam fails leaves `first` On and checked.
    first_visual.update(|window, _| window.activate_window());
    draw(&mut first_visual);
    backend.fail_next();
    click(&mut first_visual, "app-menu-0");
    click(&mut first_visual, "menu-row-0");
    assert_eq!(
        always_on_top_state(&mut app, &ext, first),
        AlwaysOnTopState::On
    );

    click(&mut first_visual, "app-menu-0");
    let (_, _, after_failure) =
        first_visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("open Window menu"));
    assert_eq!(after_failure[0].1.toggled(), Some(Toggled::True));
    assert!(!after_failure[0].1.is_disabled());
    click(&mut first_visual, "app-menu-0");

    // 7. Per-window unavailability (e.g. X11 _NET_WM_ALLOWED_ACTIONS omitting ABOVE on `second`):
    //    `first` remains enabled and checked while `second` is disabled and announced as
    //    unavailable.
    backend.set_window_unavailable(second_id, true);
    second_visual.update(|window, _| window.activate_window());
    draw(&mut second_visual);
    backend.clear_calls();
    click(&mut second_visual, "app-menu-0");
    let (_, _, unavailable_rows) =
        second_visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("open Window menu"));
    assert_eq!(unavailable_rows[0].1.label(), Some("Always on Top"));
    assert_eq!(unavailable_rows[0].1.role(), Role::MenuItemCheckBox);
    assert_eq!(unavailable_rows[0].1.toggled(), Some(Toggled::False));
    assert!(
        unavailable_rows[0].1.is_disabled(),
        "unavailable Always on Top row must be disabled"
    );
    assert!(
        !unavailable_rows[0].1.supports_action(A11yAction::Click),
        "unavailable Always on Top row must not expose Click action"
    );
    assert!(
        unavailable_rows[0]
            .1
            .description()
            .is_some_and(|desc| desc.to_ascii_lowercase().contains("unavailable")),
        "unavailable Always on Top row must announce unavailability to screen readers, got {:#?}",
        unavailable_rows[0].1
    );

    // Clicking the disabled row does nothing and leaves the menu open.
    click(&mut second_visual, "menu-row-0");
    assert!(
        backend.calls().is_empty(),
        "clicking disabled Always on Top must not invoke the native seam"
    );
    assert!(second_visual.debug_bounds("menu-surface").is_some());
    click(&mut second_visual, "app-menu-0");

    // Global unavailability (as on Wayland) disables `first` too.
    backend.set_unavailable_globally(true);
    first_visual.update(|window, _| window.activate_window());
    draw(&mut first_visual);
    click(&mut first_visual, "app-menu-0");
    let (_, _, wayland_rows) =
        first_visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("open Window menu"));
    assert_eq!(wayland_rows[0].1.role(), Role::MenuItemCheckBox);
    assert_eq!(wayland_rows[0].1.toggled(), Some(Toggled::False));
    assert!(wayland_rows[0].1.is_disabled());
    assert!(!wayland_rows[0].1.supports_action(A11yAction::Click));
    assert!(
        wayland_rows[0]
            .1
            .description()
            .is_some_and(|desc| desc.to_ascii_lowercase().contains("unavailable")),
        "Wayland-unavailable Always on Top row must announce unavailability, got {:#?}",
        wayland_rows[0].1
    );
}

#[gpui::test]
fn always_on_top_is_never_written_to_window_or_session_files(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let window_file = temp.path().join("window.json");
    let session_file = temp.path().join("session.json");
    let backend = FakeAlwaysOnTopBackend::new();
    let mut app = cx.new_app();
    let ext = setup_shell(&mut app, backend);
    app.update(|cx| track_session(cx, session_file.clone()));

    let window = open_shell_at(&mut app, rect(110., 70., 800., 600.));
    let tracked = window_file.clone();
    window
        .update(&mut app, move |_, window, cx| {
            track_window_bounds(window, cx, tracked);
            window.activate_window();
            assert_eq!(
                ext.set_always_on_top(window, true, cx),
                AlwaysOnTopResult::On
            );
        })
        .unwrap();

    app.run_until_parked();
    app.simulate_window_resize(window.into(), size(px(810.), px(610.)));
    app.run_until_parked();
    app.executor().advance_clock(Duration::from_millis(200));
    app.run_until_parked();

    let window_text = fs::read_to_string(&window_file).unwrap();
    let session_text = fs::read_to_string(&session_file).unwrap();
    for (name, text) in [
        ("window.json", &window_text),
        ("session.json", &session_text),
    ] {
        let lowered = text.to_ascii_lowercase();
        for forbidden in ["always_on_top", "topmost", "above"] {
            assert!(
                !lowered.contains(forbidden),
                "{name} must not persist always-on-top ({forbidden:?}): {text}"
            );
        }
    }
}

#[test]
fn appkit_level_mapping_chooses_floating_and_normal_levels() {
    const NS_NORMAL_WINDOW_LEVEL: isize = 0;
    const NS_FLOATING_WINDOW_LEVEL: isize = 3;

    assert_eq!(always_on_top_appkit_level(false), NS_NORMAL_WINDOW_LEVEL);
    assert_eq!(always_on_top_appkit_level(true), NS_FLOATING_WINDOW_LEVEL);

    assert!(!always_on_top_from_appkit_level(NS_NORMAL_WINDOW_LEVEL));
    assert!(!always_on_top_from_appkit_level(-1));
    assert!(!always_on_top_from_appkit_level(
        NS_FLOATING_WINDOW_LEVEL - 1
    ));
    assert!(always_on_top_from_appkit_level(NS_FLOATING_WINDOW_LEVEL));
    assert!(always_on_top_from_appkit_level(
        NS_FLOATING_WINDOW_LEVEL + 5
    ));
}

#[test]
fn win32_mapping_selects_topmost_handles_flags_and_ex_style() {
    const HWND_TOPMOST: isize = -1;
    const HWND_NOTOPMOST: isize = -2;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const WS_EX_TOPMOST: u32 = 0x0000_0008;
    const WS_EX_APPWINDOW: u32 = 0x0004_0000;

    let (insert_on, flags_on) = always_on_top_win32_pos(true);
    let (insert_off, flags_off) = always_on_top_win32_pos(false);

    assert_eq!(insert_on, HWND_TOPMOST);
    assert_eq!(insert_off, HWND_NOTOPMOST);

    let expected_flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    assert_eq!(flags_on, expected_flags);
    assert_eq!(flags_off, expected_flags);
    assert_eq!(
        flags_on & SWP_NOZORDER,
        0,
        "SWP_NOZORDER would block Z-order changes"
    );
    assert_eq!(
        flags_off & SWP_NOZORDER,
        0,
        "SWP_NOZORDER would block Z-order changes"
    );

    assert!(!always_on_top_from_win32_ex_style(0));
    assert!(!always_on_top_from_win32_ex_style(WS_EX_APPWINDOW));
    assert!(always_on_top_from_win32_ex_style(WS_EX_TOPMOST));
    assert!(always_on_top_from_win32_ex_style(
        WS_EX_APPWINDOW | WS_EX_TOPMOST
    ));
}

#[test]
fn ewmh_mapping_builds_add_and_remove_messages_and_checks_advertised_atoms() {
    const NET_WM_STATE_REMOVE: u32 = 0;
    const NET_WM_STATE_ADD: u32 = 1;
    const NET_WM_STATE_TOGGLE: u32 = 2;
    const SOURCE_NORMAL_APP: u32 = 1;

    const ATOM_NET_WM_STATE: u32 = 301;
    const ATOM_NET_WM_STATE_ABOVE: u32 = 302;
    const ATOM_NET_WM_STATE_FULLSCREEN: u32 = 303;
    const ATOM_NET_WM_ACTION_MOVE: u32 = 401;
    const ATOM_NET_WM_ACTION_ABOVE: u32 = 402;

    let add = always_on_top_ewmh_message(ATOM_NET_WM_STATE_ABOVE, true);
    assert_eq!(
        add,
        [
            NET_WM_STATE_ADD,
            ATOM_NET_WM_STATE_ABOVE,
            0,
            SOURCE_NORMAL_APP,
            0
        ]
    );
    assert_ne!(add[0], NET_WM_STATE_TOGGLE);

    let remove = always_on_top_ewmh_message(ATOM_NET_WM_STATE_ABOVE, false);
    assert_eq!(
        remove,
        [
            NET_WM_STATE_REMOVE,
            ATOM_NET_WM_STATE_ABOVE,
            0,
            SOURCE_NORMAL_APP,
            0
        ]
    );
    assert_ne!(remove[0], NET_WM_STATE_TOGGLE);

    // Advertised-atom checks on _NET_SUPPORTED and optional per-window _NET_WM_ALLOWED_ACTIONS.
    assert!(
        !always_on_top_ewmh_supported(
            &[],
            ATOM_NET_WM_STATE,
            ATOM_NET_WM_STATE_ABOVE,
            None,
            ATOM_NET_WM_ACTION_ABOVE,
        ),
        "empty _NET_SUPPORTED must report unsupported"
    );
    assert!(
        !always_on_top_ewmh_supported(
            &[ATOM_NET_WM_STATE, ATOM_NET_WM_STATE_FULLSCREEN],
            ATOM_NET_WM_STATE,
            ATOM_NET_WM_STATE_ABOVE,
            None,
            ATOM_NET_WM_ACTION_ABOVE,
        ),
        "_NET_SUPPORTED without _NET_WM_STATE_ABOVE must report unsupported"
    );
    assert!(
        !always_on_top_ewmh_supported(
            &[ATOM_NET_WM_STATE_ABOVE],
            ATOM_NET_WM_STATE,
            ATOM_NET_WM_STATE_ABOVE,
            None,
            ATOM_NET_WM_ACTION_ABOVE,
        ),
        "_NET_SUPPORTED without _NET_WM_STATE must report unsupported"
    );
    assert!(
        always_on_top_ewmh_supported(
            &[ATOM_NET_WM_STATE, ATOM_NET_WM_STATE_ABOVE],
            ATOM_NET_WM_STATE,
            ATOM_NET_WM_STATE_ABOVE,
            None,
            ATOM_NET_WM_ACTION_ABOVE,
        ),
        "advertising _NET_WM_STATE and _NET_WM_STATE_ABOVE with no per-window allowed-actions restriction must be supported"
    );
    assert!(
        always_on_top_ewmh_supported(
            &[
                ATOM_NET_WM_STATE,
                ATOM_NET_WM_STATE_ABOVE,
                ATOM_NET_WM_ACTION_ABOVE,
            ],
            ATOM_NET_WM_STATE,
            ATOM_NET_WM_STATE_ABOVE,
            Some(&[ATOM_NET_WM_ACTION_MOVE, ATOM_NET_WM_ACTION_ABOVE]),
            ATOM_NET_WM_ACTION_ABOVE,
        ),
        "allowed actions containing _NET_WM_ACTION_ABOVE must be supported"
    );
    assert!(
        !always_on_top_ewmh_supported(
            &[
                ATOM_NET_WM_STATE,
                ATOM_NET_WM_STATE_ABOVE,
                ATOM_NET_WM_ACTION_ABOVE,
            ],
            ATOM_NET_WM_STATE,
            ATOM_NET_WM_STATE_ABOVE,
            Some(&[ATOM_NET_WM_ACTION_MOVE]),
            ATOM_NET_WM_ACTION_ABOVE,
        ),
        "per-window _NET_WM_ALLOWED_ACTIONS omitting _NET_WM_ACTION_ABOVE must report unsupported"
    );
    assert!(
        !always_on_top_ewmh_supported(
            &[
                ATOM_NET_WM_STATE,
                ATOM_NET_WM_STATE_ABOVE,
                ATOM_NET_WM_ACTION_ABOVE,
            ],
            ATOM_NET_WM_STATE,
            ATOM_NET_WM_STATE_ABOVE,
            Some(&[]),
            ATOM_NET_WM_ACTION_ABOVE,
        ),
        "empty per-window _NET_WM_ALLOWED_ACTIONS must report unsupported"
    );

    assert!(
        always_on_top_ewmh_supported(
            &[ATOM_NET_WM_STATE, ATOM_NET_WM_STATE_ABOVE],
            ATOM_NET_WM_STATE,
            ATOM_NET_WM_STATE_ABOVE,
            Some(&[ATOM_NET_WM_ACTION_MOVE]),
            ATOM_NET_WM_ACTION_ABOVE,
        ),
        "ignore per-window allowed actions when _NET_WM_ACTION_ABOVE is not advertised"
    );

    // State query from _NET_WM_STATE atoms.
    assert!(!always_on_top_from_ewmh_state(&[], ATOM_NET_WM_STATE_ABOVE));
    assert!(!always_on_top_from_ewmh_state(
        &[ATOM_NET_WM_STATE_FULLSCREEN],
        ATOM_NET_WM_STATE_ABOVE
    ));
    assert!(always_on_top_from_ewmh_state(
        &[ATOM_NET_WM_STATE_FULLSCREEN, ATOM_NET_WM_STATE_ABOVE],
        ATOM_NET_WM_STATE_ABOVE
    ));
}
