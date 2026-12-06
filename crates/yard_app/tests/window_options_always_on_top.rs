#![cfg(feature = "dev")]

//! Application startup, `WindowOptions.always_on_top`, and non-persistence tests for
//! `window-options` (#68), part D.
//!
//! Assumed `yard_shell` and `yard_app` seams:
//! - `yard_shell::ToggleAlwaysOnTop`, `AlwaysOnTopState`, `AlwaysOnTopResult`,
//!   `AlwaysOnTopBackend`, `set_always_on_top_backend`, and `Extension::always_on_top`;
//! - `yard_app::dev::install_options_opener` applying `WindowOptions.always_on_top` at open
//!   through the always-on-top seam (without failing window creation when the seam reports
//!   `Unavailable` or `Failed`);
//! - always-on-top never persisted in `window.json`, `session.json`, or `kept_session_window`.

#[allow(dead_code)]
#[path = "support/window_sizes.rs"]
mod support;

use futures::FutureExt as _;
use gpui::{AnyWindowHandle, App, TestAppContext, VisualTestContext, Window, WindowId};
use std::{cell::RefCell, collections::BTreeMap, fs, rc::Rc};
use support::{Fixture, application, dimensions};
use yard_app::WindowDefaults;
use yard_shell::{
    AlwaysOnTopBackend, AlwaysOnTopResult, AlwaysOnTopState, Extension, LastWindowPolicy,
    ToggleAlwaysOnTop, WindowOptions, set_always_on_top_backend,
};

#[derive(Default)]
struct FakeNativeState {
    unavailable: bool,
    fail_next: bool,
    topmost: BTreeMap<WindowId, bool>,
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

    fn set_unavailable(&self, unavailable: bool) {
        self.inner.borrow_mut().unavailable = unavailable;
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
        inner.calls.push((id, on));
        if inner.unavailable {
            return AlwaysOnTopResult::Unavailable;
        }
        if std::mem::take(&mut inner.fail_next) {
            return AlwaysOnTopResult::Failed;
        }
        inner.topmost.insert(id, on);
        if on {
            AlwaysOnTopResult::On
        } else {
            AlwaysOnTopResult::Off
        }
    }
}

fn always_on_top_state(
    cx: &mut TestAppContext,
    ext: &Extension,
    window: AnyWindowHandle,
) -> AlwaysOnTopState {
    window
        .update(cx, |_, window, cx| ext.always_on_top(window, cx))
        .unwrap()
}

#[gpui::test]
fn window_options_always_on_top_is_applied_at_open_including_unavailable_and_failed_seams(
    root: &mut TestAppContext,
) {
    let fixture = Fixture::new();
    let backend = FakeAlwaysOnTopBackend::new();
    let mut cx = root.new_app();
    let app = application().window_defaults(WindowDefaults {
        initial_size: Some(dimensions(800., 600.)),
        min_size: None,
    });

    let extension = cx.update(|cx| {
        let extension = fixture.init(cx, app);
        set_always_on_top_backend(cx, Box::new(backend.clone()));
        yard_app::dev::install_options_opener(cx, app, &fixture.paths);
        extension
    });

    // 1. `always_on_top: Some(true)` applies topmost at open alongside size and title.
    let pending_on = cx.update(|cx| {
        extension
            .open_window(
                cx,
                WindowOptions {
                    initial_size: Some(dimensions(720., 500.)),
                    min_size: Some(dimensions(360., 240.)),
                    title: Some("Pinned".into()),
                    always_on_top: Some(true),
                },
            )
            .unwrap()
    });
    cx.run_until_parked();
    let on_window = pending_on
        .now_or_never()
        .expect("always_on_top=Some(true) window opened")
        .unwrap();
    assert_eq!(
        always_on_top_state(&mut cx, &extension, on_window),
        AlwaysOnTopState::On,
        "WindowOptions.always_on_top = Some(true) must enable always-on-top at open"
    );
    assert_eq!(backend.calls(), vec![(on_window.window_id(), true)]);
    let mut visual = VisualTestContext::from_window(on_window, &cx);
    assert_eq!(visual.window_title().as_deref(), Some("Pinned"));

    // 2. `always_on_top: None` leaves the new window off without calling the native seam.
    backend.clear_calls();
    let pending_default =
        cx.update(|cx| extension.open_window(cx, WindowOptions::default()).unwrap());
    cx.run_until_parked();
    let default_window = pending_default
        .now_or_never()
        .expect("default window opened")
        .unwrap();
    assert_eq!(
        always_on_top_state(&mut cx, &extension, default_window),
        AlwaysOnTopState::Off
    );
    assert!(
        backend.calls().is_empty(),
        "WindowOptions.always_on_top = None must not invoke the native seam"
    );

    // 3. `always_on_top: Some(false)` opens off and never requests true.
    backend.clear_calls();
    let pending_off = cx.update(|cx| {
        extension
            .open_window(
                cx,
                WindowOptions {
                    always_on_top: Some(false),
                    ..WindowOptions::default()
                },
            )
            .unwrap()
    });
    cx.run_until_parked();
    let off_window = pending_off
        .now_or_never()
        .expect("always_on_top=Some(false) window opened")
        .unwrap();
    assert_eq!(
        always_on_top_state(&mut cx, &extension, off_window),
        AlwaysOnTopState::Off
    );
    assert!(
        !backend.calls().iter().any(|&(_, on)| on),
        "WindowOptions.always_on_top = Some(false) must not request always-on-top true"
    );

    // 4. Seam failure at open does not refuse opening the window, and leaves it Off.
    backend.clear_calls();
    backend.fail_next();
    let pending_failed = cx.update(|cx| {
        extension
            .open_window(
                cx,
                WindowOptions {
                    always_on_top: Some(true),
                    ..WindowOptions::default()
                },
            )
            .unwrap()
    });
    cx.run_until_parked();
    let failed_window = pending_failed
        .now_or_never()
        .expect("window must still open when always-on-top fails")
        .unwrap();
    assert_eq!(
        always_on_top_state(&mut cx, &extension, failed_window),
        AlwaysOnTopState::Off
    );
    assert_eq!(backend.calls(), vec![(failed_window.window_id(), true)]);

    // 5. Seam unavailability (e.g. Wayland) at open does not refuse opening the window, and
    //    reports Unavailable.
    backend.clear_calls();
    backend.set_unavailable(true);
    let pending_unavailable = cx.update(|cx| {
        extension
            .open_window(
                cx,
                WindowOptions {
                    always_on_top: Some(true),
                    ..WindowOptions::default()
                },
            )
            .unwrap()
    });
    cx.run_until_parked();
    let unavailable_window = pending_unavailable
        .now_or_never()
        .expect("window must still open when always-on-top is unavailable")
        .unwrap();
    assert_eq!(
        always_on_top_state(&mut cx, &extension, unavailable_window),
        AlwaysOnTopState::Unavailable
    );
}

#[gpui::test]
fn always_on_top_is_not_saved_across_restart_or_keep_alive_reopen(root: &mut TestAppContext) {
    const PRIVATE_TITLE: &str = "/private/yard-app/topmost-window-N6C3";

    let fixture = Fixture::new();
    let first_backend = FakeAlwaysOnTopBackend::new();
    let mut first_run = root.new_app();
    let app = application().window_defaults(WindowDefaults {
        initial_size: Some(dimensions(800., 600.)),
        min_size: None,
    });

    let (extension, first_window, saved_display_uuid) = first_run.update(|cx| {
        let extension = fixture.init(cx, app);
        set_always_on_top_backend(cx, Box::new(first_backend.clone()));
        let display_uuid = cx.primary_display().unwrap().uuid().unwrap().to_string();
        yard_app::dev::install_options_opener(cx, app, &fixture.paths);
        yard_app::open_initial_windows(cx, app, &fixture.paths);
        (extension, cx.windows()[0], display_uuid)
    });
    first_run.run_until_parked();

    // Put both windows always-on-top: the first via ToggleAlwaysOnTop, the second at open.
    first_window
        .update(&mut first_run, |_, window, cx| {
            window.activate_window();
            window.dispatch_action(Box::new(ToggleAlwaysOnTop), cx);
        })
        .unwrap();
    let pending = first_run.update(|cx| {
        extension
            .open_window(
                cx,
                WindowOptions {
                    initial_size: Some(dimensions(700., 500.)),
                    min_size: None,
                    title: Some(PRIVATE_TITLE.into()),
                    always_on_top: Some(true),
                },
            )
            .unwrap()
    });
    first_run.run_until_parked();
    let second_window = pending
        .now_or_never()
        .expect("second window opened")
        .unwrap();

    assert_eq!(
        always_on_top_state(&mut first_run, &extension, first_window),
        AlwaysOnTopState::On
    );
    assert_eq!(
        always_on_top_state(&mut first_run, &extension, second_window),
        AlwaysOnTopState::On
    );

    first_run.quit();
    first_run.run_until_parked();

    let window_text = fs::read_to_string(fixture.paths.window_file()).unwrap();
    let session_text = fs::read_to_string(fixture.paths.session_file()).unwrap();
    for (name, text) in [
        ("window.json", &window_text),
        ("session.json", &session_text),
    ] {
        assert!(!text.contains(PRIVATE_TITLE), "{name} leaked title");
        let lowered = text.to_ascii_lowercase();
        for forbidden in ["always_on_top", "topmost", "above"] {
            assert!(
                !lowered.contains(forbidden),
                "{name} must not save always-on-top ({forbidden:?}): {text}"
            );
        }
    }

    // Restart #1: restore through `session.json` — both windows must start Off.
    let session_backend = FakeAlwaysOnTopBackend::new();
    let mut from_session = root.new_app();
    let session_ext = from_session.update(|cx| {
        let ext = fixture.init(cx, app);
        set_always_on_top_backend(cx, Box::new(session_backend.clone()));
        let restart_display_uuid = cx.primary_display().unwrap().uuid().unwrap().to_string();
        fs::write(
            fixture.paths.window_file(),
            window_text.replace(&saved_display_uuid, &restart_display_uuid),
        )
        .unwrap();
        fs::write(
            fixture.paths.session_file(),
            session_text.replace(&saved_display_uuid, &restart_display_uuid),
        )
        .unwrap();
        yard_app::open_initial_windows(cx, app, &fixture.paths);
        ext
    });
    from_session.run_until_parked();
    let restored = from_session.windows();
    assert_eq!(restored.len(), 2);
    for window in restored {
        assert_eq!(
            always_on_top_state(&mut from_session, &session_ext, window),
            AlwaysOnTopState::Off,
            "session restore must not restore always-on-top"
        );
    }
    assert!(
        !session_backend.calls().iter().any(|&(_, on)| on),
        "session restore must not call set_always_on_top(_, true)"
    );

    // Restart #2: restore through `window.json` alone — window must start Off.
    fs::remove_file(fixture.paths.session_file()).unwrap();
    let window_backend = FakeAlwaysOnTopBackend::new();
    let mut from_window_file = root.new_app();
    let window_ext = from_window_file.update(|cx| {
        let ext = fixture.init(cx, app);
        set_always_on_top_backend(cx, Box::new(window_backend.clone()));
        let restart_display_uuid = cx.primary_display().unwrap().uuid().unwrap().to_string();
        fs::write(
            fixture.paths.window_file(),
            window_text.replace(&saved_display_uuid, &restart_display_uuid),
        )
        .unwrap();
        yard_app::open_initial_windows(cx, app, &fixture.paths);
        ext
    });
    from_window_file.run_until_parked();
    let [restored_single] = from_window_file
        .windows()
        .try_into()
        .expect("one window restored from window.json");
    assert_eq!(
        always_on_top_state(&mut from_window_file, &window_ext, restored_single),
        AlwaysOnTopState::Off,
        "window.json restore must not restore always-on-top"
    );
    assert!(!window_backend.calls().iter().any(|&(_, on)| on));

    // KeepAlive close + reopen must also start Off.
    let keep_alive_fixture = Fixture::new();
    let keep_alive_backend = FakeAlwaysOnTopBackend::new();
    let mut keep_alive = root.new_app();
    let (keep_alive_ext, window) = keep_alive.update(|cx| {
        let ext = keep_alive_fixture.init(cx, app);
        set_always_on_top_backend(cx, Box::new(keep_alive_backend.clone()));
        yard_shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive);
        yard_app::open_initial_windows(cx, app, &keep_alive_fixture.paths);
        (ext, cx.windows()[0])
    });
    keep_alive.run_until_parked();

    window
        .update(&mut keep_alive, |_, window, cx| {
            window.activate_window();
            window.dispatch_action(Box::new(ToggleAlwaysOnTop), cx);
        })
        .unwrap();
    keep_alive.run_until_parked();
    assert_eq!(
        always_on_top_state(&mut keep_alive, &keep_alive_ext, window),
        AlwaysOnTopState::On
    );

    let mut visual = VisualTestContext::from_window(window, &keep_alive);
    assert!(!visual.simulate_close());
    visual.run_until_parked();
    assert!(keep_alive.windows().is_empty());

    keep_alive_backend.clear_calls();
    keep_alive.update(yard_shell::reopen);
    keep_alive.run_until_parked();
    let [reopened] = keep_alive
        .windows()
        .try_into()
        .expect("kept window reopened");
    assert_eq!(
        always_on_top_state(&mut keep_alive, &keep_alive_ext, reopened),
        AlwaysOnTopState::Off,
        "reopening a kept window must not restore always-on-top"
    );
    assert!(!keep_alive_backend.calls().iter().any(|&(_, on)| on));
}
