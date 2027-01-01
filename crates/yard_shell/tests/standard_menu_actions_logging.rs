//! Logging and dispatch acceptance tests for standard menu actions:
//! `yard_shell::{Minimize, Zoom}` and macOS `yard_shell::{HideApp, HideOthers, ShowAll}`.
//!
//! GPUI's `TestWindow::{minimize, zoom}` and `TestPlatform::{hide, hide_other_apps,
//! unhide_other_apps}` are `unimplemented!()`. Just like `yard_shell::set_menus`
//! guards its AppKit call with `if !cx.is_test()`, the handlers for these actions
//! enter their lifecycle trace group, log their `DEBUG` event, and guard the native
//! GPUI call with `if !cx.is_test()` so headless tests can verify dispatch and tracing.
//!
//! Expected trace groups:
//! - `window-minimize{window}` (`INFO`, with a `DEBUG` event inside)
//! - `window-zoom{window}` (`INFO`, with a `DEBUG` event inside)
//! - macOS: `app-hide`, `app-hide-others`, `app-show-all` (`INFO`, each with a
//!   `DEBUG` event inside)
//! - `keys-bind` (`INFO`, logging `DEBUG` `bound` lines for the new shortcuts)

#[cfg(target_os = "macos")]
use gpui::VisualTestContext;
use gpui::{AnyWindowHandle, TestAppContext, WindowHandle, WindowOptions, px, size};
use yard_log_capture::{Trace, TraceGroup, TraceLine};
#[cfg(target_os = "macos")]
use yard_shell::{HideApp, HideOthers, ShowAll};
use yard_shell::{Minimize, Shell, Zoom, bind_default_keys, handle_quit, new_shell};

yard_log_capture::install_before_main!();

fn entered_spans_named(trace: &Trace, name: &str) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|span| span.name == name && span.entered)
        .collect()
}

fn events_in(trace: &Trace, span: &TraceGroup) -> Vec<TraceLine> {
    trace
        .lines_in(span)
        .into_iter()
        .filter(|event| event.target.starts_with("yard") || event.level == tracing::Level::ERROR)
        .collect()
}

fn field<'a>(
    fields: &'a std::collections::BTreeMap<String, String>,
    name: &str,
) -> Option<&'a str> {
    fields.get(name).map(|v| v.trim_matches('"'))
}

fn assert_clean(trace: &Trace) {
    let bad_events: Vec<TraceLine> = trace
        .lines()
        .into_iter()
        .filter(|event| {
            (event.target.starts_with("yard") || event.level == tracing::Level::ERROR)
                && matches!(event.level, tracing::Level::ERROR | tracing::Level::WARN)
        })
        .collect();
    assert!(
        bad_events.is_empty(),
        "unexpected ERROR/WARN trace events: {bad_events:#?}"
    );
    let bad_diagnostics: Vec<_> = trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard")
                && matches!(record.level, log::Level::Error | log::Level::Warn)
        })
        .collect();
    assert!(
        bad_diagnostics.is_empty(),
        "unexpected ERROR/WARN diagnostic records: {bad_diagnostics:#?}"
    );
}

fn with_capture(f: impl FnOnce(&Trace)) {
    yard_log_capture::capture_logs(|trace| {
        f(trace);
        assert_clean(trace);
    });
}

fn open_window(app: &mut TestAppContext) -> WindowHandle<Shell> {
    app.update(|cx| {
        yard_ui::init(cx);
        yard_shell::init(cx);
        bind_default_keys(cx);
        handle_quit(cx);
    });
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
    AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.activate_window();
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    app.run_until_parked();
    window
}

#[gpui::test]
fn minimize_and_zoom_dispatch_and_open_their_trace_groups(cx: &mut TestAppContext) {
    with_capture(|trace| {
        let mut app = cx.new_app();
        let window = open_window(&mut app);
        let window_id = window.window_id().as_u64().to_string();

        // Dispatch Minimize directly (and via `cmd-m` on macOS).
        window
            .update(&mut app, |_, window, cx| {
                window.dispatch_action(Box::new(Minimize), cx);
            })
            .unwrap();
        app.run_until_parked();

        #[cfg(target_os = "macos")]
        {
            let mut visual = VisualTestContext::from_window(window.into(), &app);
            visual.simulate_keystrokes("cmd-m");
            visual.run_until_parked();
        }

        // Dispatch Zoom directly.
        window
            .update(&mut app, |_, window, cx| {
                window.dispatch_action(Box::new(Zoom), cx);
            })
            .unwrap();
        app.run_until_parked();

        let minimize_spans = entered_spans_named(trace, "window-minimize");
        #[cfg(target_os = "macos")]
        let expected_minimize_count = 2;
        #[cfg(not(target_os = "macos"))]
        let expected_minimize_count = 1;
        assert_eq!(
            minimize_spans.len(),
            expected_minimize_count,
            "expected {expected_minimize_count} `window-minimize` span(s), got {minimize_spans:#?}"
        );
        for span in &minimize_spans {
            assert_eq!(span.level, tracing::Level::INFO);
            assert_eq!(
                field(&span.fields, "window"),
                Some(window_id.as_str()),
                "`window-minimize` must record the window id: {span:#?}"
            );
            let events = events_in(trace, span);
            assert!(
                events
                    .iter()
                    .any(|event| event.level == tracing::Level::DEBUG),
                "`window-minimize` must log a DEBUG event inside the group: {events:#?}"
            );
        }

        let zoom_spans = entered_spans_named(trace, "window-zoom");
        assert_eq!(
            zoom_spans.len(),
            1,
            "expected one `window-zoom` span, got {zoom_spans:#?}"
        );
        assert_eq!(zoom_spans[0].level, tracing::Level::INFO);
        assert_eq!(
            field(&zoom_spans[0].fields, "window"),
            Some(window_id.as_str()),
            "`window-zoom` must record the window id: {:#?}",
            zoom_spans[0]
        );
        let zoom_events = events_in(trace, &zoom_spans[0]);
        assert!(
            zoom_events
                .iter()
                .any(|event| event.level == tracing::Level::DEBUG),
            "`window-zoom` must log a DEBUG event inside the group: {zoom_events:#?}"
        );
    });
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn hide_actions_dispatch_with_and_without_windows_and_open_trace_groups(cx: &mut TestAppContext) {
    with_capture(|trace| {
        let mut app = cx.new_app();
        let window = open_window(&mut app);

        // 1. With a window open: `cmd-h`, `alt-cmd-h`, and direct `ShowAll` dispatch.
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        visual.simulate_keystrokes("cmd-h");
        visual.simulate_keystrokes("alt-cmd-h");
        visual.run_until_parked();
        window
            .update(&mut app, |_, window, cx| {
                window.dispatch_action(Box::new(ShowAll), cx);
            })
            .unwrap();
        app.run_until_parked();

        // 2. With no window open: menu-bar dispatch through `yard_shell::dispatch_action`
        //    still reaches the app-level handlers.
        window
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        app.run_until_parked();
        assert!(app.read(|cx| cx.windows().is_empty()));

        app.update(|cx| {
            yard_shell::dispatch_action(cx, &HideApp);
            yard_shell::dispatch_action(cx, &HideOthers);
            yard_shell::dispatch_action(cx, &ShowAll);
        });
        app.run_until_parked();

        for span_name in ["app-hide", "app-hide-others", "app-show-all"] {
            let spans = entered_spans_named(trace, span_name);
            assert_eq!(
                spans.len(),
                2,
                "expected 2 `{span_name}` spans (with window and windowless), got {spans:#?}"
            );
            for span in &spans {
                assert_eq!(span.level, tracing::Level::INFO);
                let events = events_in(trace, span);
                assert!(
                    events
                        .iter()
                        .any(|event| event.level == tracing::Level::DEBUG),
                    "`{span_name}` must log a DEBUG event inside the group: {events:#?}"
                );
            }
        }
    });
}

#[gpui::test]
fn bind_default_keys_logs_the_standard_menu_bindings(cx: &mut TestAppContext) {
    with_capture(|trace| {
        let app = cx.new_app();
        app.update(|cx| {
            let _init = tracing::info_span!("app-init").entered();
            bind_default_keys(cx);
        });

        let keys_spans = entered_spans_named(trace, "keys-bind");
        assert_eq!(keys_spans.len(), 1, "expected one `keys-bind` span");
        assert_eq!(keys_spans[0].level, tracing::Level::INFO);
        let events = events_in(trace, &keys_spans[0]);

        #[cfg(target_os = "macos")]
        let expected: &[(&str, &str)] = &[
            ("cmd-shift-w", "yard::CloseWindow"),
            ("cmd-m", "yard::Minimize"),
            ("cmd-h", "yard::HideApp"),
            ("alt-cmd-h", "yard::HideOthers"),
        ];
        #[cfg(not(target_os = "macos"))]
        let expected: &[(&str, &str)] = &[("ctrl-shift-w", "yard::CloseWindow")];

        for &(keys, action) in expected {
            assert_eq!(
                events
                    .iter()
                    .filter(|event| {
                        event.level == tracing::Level::DEBUG
                            && event.message == "bound"
                            && field(&event.fields, "keys") == Some(keys)
                            && field(&event.fields, "action") == Some(action)
                    })
                    .count(),
                1,
                "`keys-bind` must log `bound` for `{keys}` -> `{action}` once: {events:#?}"
            );
        }
    });
}
