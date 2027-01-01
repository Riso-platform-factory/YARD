//! Lifecycle trace and diagnostic log tests for `yard_shell/tray`.

use gpui::{AnyWindowHandle, MenuItem, SystemMenuType, TestAppContext, VisualTestContext};
use image::{ImageFormat, Rgba, RgbaImage};
use std::{
    cell::{Cell, RefCell},
    io::Cursor,
    rc::Rc,
};
use yard_log_capture::{DiagnosticRecord, Trace, TraceGroup, TraceLine};
use yard_shell::{self as shell, Extension, Tray, TrayBackend, TrayError, TrayIcon};

yard_log_capture::install_before_main!();

gpui::actions!(notes, [NewNote]);

#[derive(Default)]
struct StepCursor {
    groups: usize,
    lines: usize,
    records: usize,
}

impl StepCursor {
    fn take(&mut self, trace: &Trace) -> (Vec<TraceGroup>, Vec<TraceLine>, Vec<DiagnosticRecord>) {
        let all_groups = trace.groups();
        let all_lines = trace.lines();
        let all_records = trace.records();
        let spans = all_groups[self.groups..]
            .iter()
            .filter(|span| span.target.starts_with("yard_shell") && span.name.starts_with("tray-"))
            .cloned()
            .collect();
        let events = all_lines[self.lines..]
            .iter()
            .filter(|event| event.target.starts_with("yard_shell"))
            .cloned()
            .collect();
        let diagnostics = all_records[self.records..]
            .iter()
            .filter(|record| record.target.starts_with("yard_shell"))
            .cloned()
            .collect();
        self.groups = all_groups.len();
        self.lines = all_lines.len();
        self.records = all_records.len();
        (spans, events, diagnostics)
    }
}

fn events_in_span(events: &[TraceLine], span_id: u64) -> Vec<&TraceLine> {
    events
        .iter()
        .filter(|event| event.group == Some(span_id))
        .collect()
}

fn assert_no_warn_or_error(events: &[TraceLine], diagnostics: &[DiagnosticRecord]) {
    let bad_events: Vec<_> = events
        .iter()
        .filter(|e| matches!(e.level, tracing::Level::WARN | tracing::Level::ERROR))
        .collect();
    assert!(
        bad_events.is_empty(),
        "expected no WARN or ERROR tracing events, got {bad_events:#?}"
    );
    assert!(
        diagnostics.is_empty(),
        "expected no diagnostic log records, got {diagnostics:#?}"
    );
}

fn assert_tray_span(
    spans: &[TraceGroup],
    expected_name: &str,
    expected_extension: &str,
) -> TraceGroup {
    assert_eq!(
        spans.len(),
        1,
        "expected exactly one `{expected_name}` span, got {spans:#?}"
    );
    let span = &spans[0];
    assert_eq!(
        span.name, expected_name,
        "expected `{expected_name}` span, got {span:#?}"
    );
    assert_eq!(
        span.level,
        tracing::Level::INFO,
        "`{expected_name}` must be an info_span: {span:#?}"
    );
    assert_eq!(
        span.fields.get("extension").map(String::as_str),
        Some(expected_extension),
        "expected extension={expected_extension:?} on `{expected_name}` span: {span:#?}"
    );
    span.clone()
}

fn event_dispatched_to_target(event: &TraceLine, target: &str) -> bool {
    event.level == tracing::Level::DEBUG
        && event.message == "dispatched"
        && event.fields.get("target").map(String::as_str) == Some(target)
}

fn png_bytes(width: u32, height: u32) -> Vec<u8> {
    let image = RgbaImage::from_pixel(width, height, Rgba([0, 0, 0, 255]));
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .expect("encoding test PNG must succeed");
    bytes
}

fn open_shell_window(cx: &mut TestAppContext) -> gpui::WindowHandle<shell::Shell> {
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), gpui::size(gpui::px(640.), gpui::px(480.)));
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
}

#[gpui::test]
fn tray_operations_log_groups_fields_and_levels(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut cursor = StepCursor::default();
        cx.update(yard_ui::init);
        let backend = TrayBackend::memory();
        let app_quits = Rc::new(Cell::new(0usize));
        let window_hits: Rc<RefCell<Vec<AnyWindowHandle>>> = Rc::new(RefCell::new(Vec::new()));
        let activations = Rc::new(Cell::new(0usize));

        let (notes, other) = cx.update(|cx| {
            shell::set_tray_backend(cx, backend.clone());
            let app_quits = app_quits.clone();
            cx.on_action(move |_: &shell::Quit, _| {
                app_quits.set(app_quits.get() + 1);
            });
            let notes = Extension::new(cx, "notes").unwrap();
            let window_hits = window_hits.clone();
            notes.on_action::<NewNote>(cx, move |_, window, _| {
                window_hits.borrow_mut().push(window.window_handle());
            });
            let other = Extension::new(cx, "other").unwrap();
            (notes, other)
        });
        let icon = png_bytes(16, 16);
        let _ = cursor.take(trace);

        // 1. Initial set: tray-set{extension="notes", items=2} with debug "shown".
        cx.update(|cx| {
            notes.set_tray(
                Tray::new(TrayIcon::png(&icon)).menu(vec![
                    MenuItem::action("Quit", shell::Quit),
                    MenuItem::action("New Note", NewNote),
                ]),
                cx,
            )
        })
        .unwrap();
        let (spans, events, diagnostics) = cursor.take(trace);
        let span = assert_tray_span(&spans, "tray-set", "notes");
        assert_eq!(
            span.fields.get("items").map(String::as_str),
            Some("2"),
            "expected items=2 on tray-set span: {span:#?}"
        );
        let in_span = events_in_span(&events, span.id);
        assert!(
            in_span
                .iter()
                .any(|e| e.level == tracing::Level::DEBUG && e.message == "shown"),
            "expected DEBUG `shown` inside tray-set, got {in_span:#?}"
        );
        assert_no_warn_or_error(&events, &diagnostics);

        // Drain the initial tray-status delivery queued by set_tray so later steps only see their own spans.
        cx.run_until_parked();
        let _ = cursor.take(trace);

        // 2. Update with an unsupported MenuItem::os_submenu: tray-set{extension="notes"} with
        //    an INFO line for the omitted item and DEBUG "updated".
        cx.update(|cx| {
            notes.set_tray(
                Tray::new(TrayIcon::png(&icon))
                    .tooltip("Updated")
                    .menu(vec![
                        MenuItem::action("Quit", shell::Quit),
                        MenuItem::os_submenu("Services", SystemMenuType::Services),
                        MenuItem::action("New Note", NewNote),
                    ]),
                cx,
            )
        })
        .unwrap();
        let (spans, events, diagnostics) = cursor.take(trace);
        let span = assert_tray_span(&spans, "tray-set", "notes");
        assert!(
            span.fields.contains_key("items"),
            "expected items field on updated tray-set span: {span:#?}"
        );
        let in_span = events_in_span(&events, span.id);
        assert!(
            in_span
                .iter()
                .any(|e| e.level == tracing::Level::INFO && !e.message.is_empty()),
            "expected INFO line when omitting MenuItem::os_submenu inside tray-set, got {in_span:#?}"
        );
        assert!(
            in_span
                .iter()
                .any(|e| e.level == tracing::Level::DEBUG && e.message == "updated"),
            "expected DEBUG `updated` inside tray-set, got {in_span:#?}"
        );
        assert_no_warn_or_error(&events, &diagnostics);

        // 3. Refusal AlreadyOwned: info "refused" with reason.
        assert_eq!(
            cx.update(|cx| other.set_tray(Tray::new(TrayIcon::png(&icon)), cx)),
            Err(TrayError::AlreadyOwned)
        );
        let (spans, events, diagnostics) = cursor.take(trace);
        let span = assert_tray_span(&spans, "tray-set", "other");
        assert!(
            span.fields.contains_key("items"),
            "expected items field on tray-set span: {span:#?}"
        );
        let in_span = events_in_span(&events, span.id);
        assert!(
            in_span.iter().any(|e| {
                e.level == tracing::Level::INFO
                    && e.message == "refused"
                    && e.fields.get("reason").is_some_and(|r| !r.is_empty())
            }),
            "expected INFO `refused` with reason on AlreadyOwned, got {in_span:#?}"
        );
        assert_no_warn_or_error(&events, &diagnostics);

        // 4. Refusal InvalidIcon: info "refused" with reason.
        assert_eq!(
            cx.update(|cx| notes.set_tray(Tray::new(TrayIcon::png(b"not a png")), cx)),
            Err(TrayError::InvalidIcon)
        );
        let (spans, events, diagnostics) = cursor.take(trace);
        let span = assert_tray_span(&spans, "tray-set", "notes");
        assert!(
            span.fields.contains_key("items"),
            "expected items field on tray-set span: {span:#?}"
        );
        let in_span = events_in_span(&events, span.id);
        assert!(
            in_span.iter().any(|e| {
                e.level == tracing::Level::INFO
                    && e.message == "refused"
                    && e.fields.get("reason").is_some_and(|r| !r.is_empty())
            }),
            "expected INFO `refused` with reason on InvalidIcon, got {in_span:#?}"
        );
        assert_no_warn_or_error(&events, &diagnostics);

        // 5. Unavailable and Failed: WARN inside tray-set + one log::warn!, no ERROR.
        for error in [TrayError::Unavailable, TrayError::Failed] {
            backend.fail_next(error);
            assert_eq!(
                cx.update(|cx| notes.set_tray(Tray::new(TrayIcon::png(&icon)), cx)),
                Err(error)
            );
            let (spans, events, diagnostics) = cursor.take(trace);
            let span = assert_tray_span(&spans, "tray-set", "notes");
            let in_span = events_in_span(&events, span.id);
            assert!(
                in_span.iter().any(|e| e.level == tracing::Level::WARN),
                "expected WARN inside tray-set on {error:?}, got {in_span:#?}"
            );
            assert!(
                !events.iter().any(|e| e.level == tracing::Level::ERROR),
                "{error:?} must not emit tracing ERROR, got {events:#?}"
            );
            let diag_warns: Vec<_> = diagnostics
                .iter()
                .filter(|record| record.level == log::Level::Warn)
                .collect();
            let diag_errors: Vec<_> = diagnostics
                .iter()
                .filter(|record| record.level == log::Level::Error)
                .collect();
            assert_eq!(
                diag_warns.len(),
                1,
                "{error:?} must emit one log::warn!, got {diagnostics:#?}"
            );
            assert!(
                diag_errors.is_empty(),
                "{error:?} must not emit log::error!, got {diagnostics:#?}"
            );
        }

        // 6. Activate with no handler: tray-activate{extension="notes"} with debug "no handler".
        backend.simulate_activate();
        cx.run_until_parked();
        let (spans, events, diagnostics) = cursor.take(trace);
        let span = assert_tray_span(&spans, "tray-activate", "notes");
        let in_span = events_in_span(&events, span.id);
        assert!(
            in_span
                .iter()
                .any(|e| e.level == tracing::Level::DEBUG && e.message == "no handler"),
            "expected DEBUG `no handler` inside tray-activate, got {in_span:#?}"
        );
        assert_no_warn_or_error(&events, &diagnostics);

        // 7. Activate with handler: tray-activate{extension="notes"} with debug "handled".
        cx.update(|cx| {
            let activations = activations.clone();
            notes.on_tray_activate(cx, move |_| {
                activations.set(activations.get() + 1);
            });
        });
        let (_, first_reg_events, first_reg_diag) = cursor.take(trace);
        assert!(
            !first_reg_events
                .iter()
                .any(|e| e.level == tracing::Level::DEBUG),
            "initial on_tray_activate must not log a replacement debug line, got {first_reg_events:#?}"
        );
        assert_no_warn_or_error(&first_reg_events, &first_reg_diag);

        backend.simulate_activate();
        cx.run_until_parked();
        assert_eq!(activations.get(), 1);
        let (spans, events, diagnostics) = cursor.take(trace);
        let span = assert_tray_span(&spans, "tray-activate", "notes");
        let in_span = events_in_span(&events, span.id);
        assert!(
            in_span
                .iter()
                .any(|e| e.level == tracing::Level::DEBUG && e.message == "handled"),
            "expected DEBUG `handled` inside tray-activate, got {in_span:#?}"
        );
        assert_no_warn_or_error(&events, &diagnostics);

        // 7b. Replacing on_tray_activate logs a debug line.
        let replaced_activations = Rc::new(Cell::new(0usize));
        cx.update(|cx| {
            let replaced_activations = replaced_activations.clone();
            notes.on_tray_activate(cx, move |_| {
                replaced_activations.set(replaced_activations.get() + 1);
            });
        });
        let (_, replace_events, replace_diag) = cursor.take(trace);
        assert!(
            replace_events
                .iter()
                .any(|e| e.level == tracing::Level::DEBUG && !e.message.is_empty()),
            "replacing on_tray_activate must log a DEBUG line, got {replace_events:#?}"
        );
        assert_no_warn_or_error(&replace_events, &replace_diag);

        backend.simulate_activate();
        cx.run_until_parked();
        assert_eq!(activations.get(), 1);
        assert_eq!(replaced_activations.get(), 1);
        let _ = cursor.take(trace);

        // 8. Menu action with no window: tray-menu-action{extension="notes", action="yard::Quit"}
        //    with debug "dispatched" and target="application".
        backend.simulate_menu(&[0]);
        cx.run_until_parked();
        assert_eq!(app_quits.get(), 1);
        let (spans, events, diagnostics) = cursor.take(trace);
        let span = assert_tray_span(&spans, "tray-menu-action", "notes");
        assert_eq!(
            span.fields.get("action").map(String::as_str),
            Some("yard::Quit"),
            "expected action='yard::Quit' on tray-menu-action span: {span:#?}"
        );
        let in_span = events_in_span(&events, span.id);
        assert!(
            in_span
                .iter()
                .any(|e| event_dispatched_to_target(e, "application")),
            "expected DEBUG `dispatched` with target=`application` inside tray-menu-action, got {in_span:#?}"
        );
        assert_no_warn_or_error(&events, &diagnostics);

        // 9a. Menu action with open windows never activated: target="first window".
        let handle_a: AnyWindowHandle = open_shell_window(cx).into();
        let handle_b: AnyWindowHandle = open_shell_window(cx).into();
        assert_ne!(handle_a, handle_b);
        assert_eq!(cx.update(|cx| cx.active_window()), None);
        assert_eq!(cx.update(|cx| cx.windows()), vec![handle_a, handle_b]);
        let _ = cursor.take(trace);

        backend.simulate_menu(&[1]);
        cx.run_until_parked();
        assert_eq!(*window_hits.borrow(), vec![handle_a]);
        let (spans, events, diagnostics) = cursor.take(trace);
        let span = assert_tray_span(&spans, "tray-menu-action", "notes");
        assert_eq!(
            span.fields.get("action").map(String::as_str),
            Some("notes::NewNote"),
            "expected action='notes::NewNote' on tray-menu-action span: {span:#?}"
        );
        let in_span = events_in_span(&events, span.id);
        assert!(
            in_span
                .iter()
                .any(|e| event_dispatched_to_target(e, "first window")),
            "expected DEBUG `dispatched` with target=`first window` inside tray-menu-action, got {in_span:#?}"
        );
        assert_no_warn_or_error(&events, &diagnostics);

        // 9b. Menu action with an active window: target="window".
        handle_a
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| cx.active_window()), Some(handle_a));
        let _ = cursor.take(trace);

        backend.simulate_menu(&[1]);
        cx.run_until_parked();
        assert_eq!(*window_hits.borrow(), vec![handle_a, handle_a]);
        let (spans, events, diagnostics) = cursor.take(trace);
        let span = assert_tray_span(&spans, "tray-menu-action", "notes");
        assert_eq!(
            span.fields.get("action").map(String::as_str),
            Some("notes::NewNote"),
            "expected action='notes::NewNote' on tray-menu-action span: {span:#?}"
        );
        let in_span = events_in_span(&events, span.id);
        assert!(
            in_span
                .iter()
                .any(|e| event_dispatched_to_target(e, "window")),
            "expected DEBUG `dispatched` with target=`window` inside tray-menu-action, got {in_span:#?}"
        );
        assert_no_warn_or_error(&events, &diagnostics);

        // 9c. Activate B after A, then deactivate so no window is active: B receives it with
        //     target="last active window".
        handle_b
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| cx.active_window()), Some(handle_b));
        let mut visual_b = VisualTestContext::from_window(handle_b, cx);
        visual_b.deactivate_window();
        drop(visual_b);
        assert_eq!(cx.update(|cx| cx.active_window()), None);
        assert_eq!(cx.update(|cx| cx.windows()), vec![handle_a, handle_b]);
        let _ = cursor.take(trace);

        backend.simulate_menu(&[1]);
        cx.run_until_parked();
        assert_eq!(
            *window_hits.borrow(),
            vec![handle_a, handle_a, handle_b],
            "with no active window, the most recently active window (B) must receive the action"
        );
        let (spans, events, diagnostics) = cursor.take(trace);
        let span = assert_tray_span(&spans, "tray-menu-action", "notes");
        assert_eq!(
            span.fields.get("action").map(String::as_str),
            Some("notes::NewNote"),
            "expected action='notes::NewNote' on tray-menu-action span: {span:#?}"
        );
        let in_span = events_in_span(&events, span.id);
        assert!(
            in_span
                .iter()
                .any(|e| event_dispatched_to_target(e, "last active window")),
            "expected DEBUG `dispatched` with target=`last active window` inside tray-menu-action, got {in_span:#?}"
        );
        assert_no_warn_or_error(&events, &diagnostics);

        // 9d. Close B; with no window active, A receives the action as the last active window
        //     still open, with target="last active window".
        handle_b
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| cx.active_window()), None);
        assert_eq!(cx.update(|cx| cx.windows()), vec![handle_a]);
        let _ = cursor.take(trace);

        backend.simulate_menu(&[1]);
        cx.run_until_parked();
        assert_eq!(
            *window_hits.borrow(),
            vec![handle_a, handle_a, handle_b, handle_a],
            "after closing B, A must receive the action as the last active window still open"
        );
        let (spans, events, diagnostics) = cursor.take(trace);
        let span = assert_tray_span(&spans, "tray-menu-action", "notes");
        assert_eq!(
            span.fields.get("action").map(String::as_str),
            Some("notes::NewNote"),
            "expected action='notes::NewNote' on tray-menu-action span: {span:#?}"
        );
        let in_span = events_in_span(&events, span.id);
        assert!(
            in_span
                .iter()
                .any(|e| event_dispatched_to_target(e, "last active window")),
            "expected DEBUG `dispatched` with target=`last active window` after closing B, got {in_span:#?}"
        );
        assert_no_warn_or_error(&events, &diagnostics);

        // 10. Remove: tray-remove{extension="notes"} with debug "removed".
        cx.update(|cx| notes.remove_tray(cx));
        let (spans, events, diagnostics) = cursor.take(trace);
        let span = assert_tray_span(&spans, "tray-remove", "notes");
        let in_span = events_in_span(&events, span.id);
        assert!(
            in_span
                .iter()
                .any(|e| e.level == tracing::Level::DEBUG && e.message == "removed"),
            "expected DEBUG `removed` inside tray-remove, got {in_span:#?}"
        );
        assert_no_warn_or_error(&events, &diagnostics);
    });
}
