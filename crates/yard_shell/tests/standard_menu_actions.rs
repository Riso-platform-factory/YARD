//! Acceptance tests for `app-lifecycle` (#30), part B:
//! new standard menu actions in `yard_shell` (`Minimize`, `Zoom`, `CloseWindow`,
//! and macOS `HideApp`, `HideOthers`, `ShowAll`), their default key bindings,
//! and `CloseWindow` closing through the close guard.

use gpui::{
    Action, AnyWindowHandle, App, TestAppContext, VisualTestContext, WindowHandle, WindowOptions,
    px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{Arc, Mutex, Once},
};
use yard_shell::{
    CloseDecision, CloseIntent, CloseWindow, Extension, Minimize, Shell, Zoom, bind_default_keys,
    handle_quit, new_shell,
};
#[cfg(target_os = "macos")]
use yard_shell::{HideApp, HideOthers, ShowAll};

static TEST_LOCK: Mutex<()> = Mutex::new(());
static DIAGNOSTIC_INIT: Once = Once::new();
static DIAGNOSTIC_ERRORS: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() == log::Level::Error
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            DIAGNOSTIC_ERRORS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(format!("{}: {}", record.target(), record.args()));
        }
    }

    fn flush(&self) {}
}

#[derive(Clone, Default)]
struct ErrorTrace(Arc<Mutex<Vec<String>>>);

#[derive(Default)]
struct MessageVisitor(String);

impl tracing::field::Visit for MessageVisitor {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            self.0 = value.to_owned();
        }
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}").trim_matches('"').to_owned();
        }
    }
}

impl tracing::Subscriber for ErrorTrace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        if *event.metadata().level() == tracing::Level::ERROR {
            let mut visitor = MessageVisitor::default();
            event.record(&mut visitor);
            self.0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(format!("{}: {}", event.metadata().target(), visitor.0));
        }
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

fn with_error_capture(f: impl FnOnce()) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    DIAGNOSTIC_INIT.call_once(|| {
        tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::default(), || {});
    });
    DIAGNOSTIC_ERRORS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    let trace = ErrorTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        f();
    });
    let trace_errors = trace.0.lock().unwrap_or_else(|e| e.into_inner()).clone();
    assert!(
        trace_errors.is_empty(),
        "unexpected ERROR trace events: {trace_errors:#?}"
    );
    let diagnostic_errors = DIAGNOSTIC_ERRORS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    assert!(
        diagnostic_errors.is_empty(),
        "unexpected ERROR diagnostic log records: {diagnostic_errors:#?}"
    );
}

#[cfg(target_os = "macos")]
const CLOSE_WINDOW_KEY: &str = "cmd-shift-w";
#[cfg(not(target_os = "macos"))]
const CLOSE_WINDOW_KEY: &str = "ctrl-shift-w";

#[cfg(target_os = "macos")]
const RESERVED_CLOSE_TAB_KEY: &str = "cmd-w";
#[cfg(not(target_os = "macos"))]
const RESERVED_CLOSE_TAB_KEY: &str = "ctrl-w";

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

fn setup_shell(app: &mut TestAppContext) {
    app.update(|cx| {
        yard_ui::init(cx);
        yard_shell::init(cx);
        bind_default_keys(cx);
        handle_quit(cx);
    });
}

fn draw(window: WindowHandle<Shell>, app: &mut TestAppContext) {
    AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    app.run_until_parked();
}

fn open_window(app: &mut TestAppContext) -> WindowHandle<Shell> {
    let window = {
        let __yard_open = app.update(|cx| cx.open_window(WindowOptions::default(), new_shell));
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
    app.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    window
        .update(app, |_, window, _| window.activate_window())
        .unwrap();
    draw(window, app);
    window
}

#[test]
fn new_shell_actions_keep_expected_yard_action_names() {
    assert_eq!(Minimize.name(), "yard::Minimize");
    assert_eq!(Zoom.name(), "yard::Zoom");
    assert_eq!(CloseWindow.name(), "yard::CloseWindow");
    #[cfg(target_os = "macos")]
    {
        assert_eq!(HideApp.name(), "yard::HideApp");
        assert_eq!(HideOthers.name(), "yard::HideOthers");
        assert_eq!(ShowAll.name(), "yard::ShowAll");
    }
}

#[gpui::test]
fn bind_default_keys_binds_standard_menu_shortcuts(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    cx.update(|cx| {
        bind_default_keys(cx);

        assert_eq!(
            bound_keys(cx, &CloseWindow),
            vec![CLOSE_WINDOW_KEY.to_owned()],
            "CloseWindow must be bound to {CLOSE_WINDOW_KEY} (leaving {RESERVED_CLOSE_TAB_KEY} for closing a tab)"
        );
        assert!(
            !bound_keys(cx, &CloseWindow)
                .iter()
                .any(|keys| keys == RESERVED_CLOSE_TAB_KEY),
            "CloseWindow must not claim {RESERVED_CLOSE_TAB_KEY}"
        );
        assert!(
            bound_keys(cx, &Zoom).is_empty(),
            "Zoom has no default key binding"
        );

        #[cfg(target_os = "macos")]
        {
            assert_eq!(bound_keys(cx, &Minimize), vec!["cmd-m".to_owned()]);
            assert_eq!(bound_keys(cx, &HideApp), vec!["cmd-h".to_owned()]);
            assert_eq!(bound_keys(cx, &HideOthers), vec!["alt-cmd-h".to_owned()]);
            assert!(
                bound_keys(cx, &ShowAll).is_empty(),
                "ShowAll has no default key binding"
            );
        }

        #[cfg(not(target_os = "macos"))]
        {
            assert!(
                bound_keys(cx, &Minimize).is_empty(),
                "Minimize has no default key binding outside macOS"
            );
        }
    });
}

#[gpui::test]
fn close_window_action_and_shortcut_close_window_without_guard(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = cx.new_app();
    setup_shell(&mut app);

    // 1. Direct action dispatch closes the window.
    let first = open_window(&mut app);
    first
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(CloseWindow), cx);
        })
        .unwrap();
    app.run_until_parked();
    assert!(
        app.read(|cx| cx.windows().is_empty()),
        "dispatching yard_shell::CloseWindow must close the window"
    );

    // 2. Default shortcut closes the window.
    let second = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(second.into(), &app);
    visual.simulate_keystrokes(CLOSE_WINDOW_KEY);
    visual.run_until_parked();
    assert!(
        app.read(|cx| cx.windows().is_empty()),
        "pressing {CLOSE_WINDOW_KEY} must close the window"
    );
}

#[gpui::test]
fn close_window_closes_through_the_close_guard(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = cx.new_app();
    setup_shell(&mut app);

    let allow = Rc::new(Cell::new(false));
    let seen: Rc<RefCell<Vec<(AnyWindowHandle, CloseIntent)>>> = Rc::new(RefCell::new(Vec::new()));
    app.update({
        let allow = allow.clone();
        let seen = seen.clone();
        move |cx| {
            let ext = Extension::new(cx, "editor").unwrap();
            ext.on_close_request(cx, move |intent, window, _| {
                seen.borrow_mut().push((window.window_handle(), intent));
                if allow.get() {
                    CloseDecision::Allow
                } else {
                    CloseDecision::Cancel
                }
            });
        }
    });

    let window = open_window(&mut app);
    let handle: AnyWindowHandle = window.into();

    // 1. Direct CloseWindow dispatch is vetoed by the close guard.
    window
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(CloseWindow), cx);
        })
        .unwrap();
    app.run_until_parked();
    assert_eq!(
        app.read(|cx| cx.windows().len()),
        1,
        "Cancel guard must keep the window open on CloseWindow dispatch"
    );
    assert_eq!(
        *seen.borrow(),
        vec![(handle, CloseIntent::CloseWindow)],
        "CloseWindow dispatch must invoke the close guard with CloseIntent::CloseWindow"
    );

    // 2. Shortcut dispatch (`cmd-shift-w` / `ctrl-shift-w`) also goes through the close guard.
    let mut visual = VisualTestContext::from_window(handle, &app);
    visual.simulate_keystrokes(CLOSE_WINDOW_KEY);
    visual.run_until_parked();
    assert_eq!(
        app.read(|cx| cx.windows().len()),
        1,
        "Cancel guard must keep the window open on {CLOSE_WINDOW_KEY}"
    );
    assert_eq!(
        seen.borrow().len(),
        2,
        "{CLOSE_WINDOW_KEY} must invoke the close guard"
    );
    assert_eq!(seen.borrow()[1], (handle, CloseIntent::CloseWindow));

    // 3. Once the guard allows closing, CloseWindow closes the window.
    allow.set(true);
    visual.simulate_keystrokes(CLOSE_WINDOW_KEY);
    visual.run_until_parked();
    assert!(
        app.read(|cx| cx.windows().is_empty()),
        "Allow guard must let CloseWindow close the window"
    );
    assert_eq!(seen.borrow().len(), 3);
    assert_eq!(seen.borrow()[2], (handle, CloseIntent::CloseWindow));
}

#[gpui::test]
fn close_window_with_no_window_stays_windowless_without_errors_or_panic(cx: &mut TestAppContext) {
    with_error_capture(|| {
        // 1. Fresh app with no window open and no active window handle.
        let mut app = cx.new_app();
        setup_shell(&mut app);
        assert!(app.read(|cx| cx.windows().is_empty()));
        assert!(app.read(|cx| cx.active_window().is_none()));

        app.update(|cx| yard_shell::dispatch_action(cx, &CloseWindow));
        app.run_until_parked();
        assert!(
            app.read(|cx| cx.windows().is_empty()),
            "dispatching CloseWindow with no window must keep the app windowless"
        );

        // 2. After the last active window closes, while GPUI still holds its stale active handle.
        let window = open_window(&mut app);
        let handle: AnyWindowHandle = window.into();
        assert!(
            window
                .update(&mut app, |_, window, _| window.is_window_active())
                .unwrap(),
            "window must be active before closing so GPUI retains its stale active handle"
        );
        assert_eq!(app.read(|cx| cx.active_window()), Some(handle));

        window
            .update(&mut app, |_, window, cx| {
                window.dispatch_action(Box::new(CloseWindow), cx);
            })
            .unwrap();
        app.run_until_parked();
        assert!(
            app.read(|cx| cx.windows().is_empty()),
            "closing the last window must leave the app windowless"
        );
        assert_eq!(
            app.read(|cx| cx.active_window()),
            Some(handle),
            "GPUI test platform must still hold the closed window's stale active handle"
        );

        app.update(|cx| yard_shell::dispatch_action(cx, &CloseWindow));
        app.run_until_parked();
        assert!(
            app.read(|cx| cx.windows().is_empty()),
            "dispatching CloseWindow through yard_shell::dispatch_action with a stale active handle must keep the app windowless"
        );
    });
}
