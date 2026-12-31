//! Lifecycle trace and diagnostic log tests for `yard_shell/tray` status delivery.

use gpui::TestAppContext;
use image::{ImageFormat, Rgba, RgbaImage};
use std::{cell::Cell, io::Cursor, rc::Rc};
use yard_shell::{self as shell, Extension, Tray, TrayBackend, TrayIcon, TrayStatus};
use yard_test::{TraceGroup, capture_logs, capture_trace};

yard_test::install_before_main!();

fn png_bytes(width: u32, height: u32) -> Vec<u8> {
    let image = RgbaImage::from_pixel(width, height, Rgba([0, 0, 0, 255]));
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .expect("encoding test PNG must succeed");
    bytes
}

fn status_field_matches(group: &TraceGroup, expected: &str) -> bool {
    group
        .fields
        .get("status")
        .is_some_and(|value| value.trim_matches('"').eq_ignore_ascii_case(expected))
}

#[gpui::test]
fn tray_status_trace_logs_group_fields_and_handler_outcome(cx: &mut TestAppContext) {
    let backend = TrayBackend::memory();
    let ext = cx.update(|cx| {
        shell::set_tray_backend(cx, backend.clone());
        Extension::new(cx, "notes").unwrap()
    });
    let icon = png_bytes(16, 16);

    // Without a handler: tray-status{extension="notes", status=Shown} with DEBUG "no handler".
    capture_trace(|trace| {
        cx.update(|cx| ext.set_tray(Tray::new(TrayIcon::png(&icon)), cx))
            .unwrap();
        cx.run_until_parked();

        let groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "tray-status")
            .collect();
        assert_eq!(
            groups.len(),
            1,
            "expected one tray-status group: {groups:#?}"
        );
        let group = &groups[0];
        assert_eq!(group.level, tracing::Level::INFO);
        assert_eq!(
            group.fields.get("extension").map(|s| s.trim_matches('"')),
            Some("notes")
        );
        assert!(
            status_field_matches(group, "shown"),
            "expected status=Shown on tray-status group: {group:#?}"
        );
        let lines = trace.lines_in(group);
        assert!(
            lines
                .iter()
                .any(|line| line.level == tracing::Level::DEBUG && line.message == "no handler"),
            "expected DEBUG `no handler` inside tray-status: {lines:#?}"
        );
        trace.assert_no_errors();
        assert!(
            trace.warnings().is_empty(),
            "unexpected warnings: {:?}",
            trace.warnings()
        );
    });

    // With a handler: tray-status surrounds the handler and logs DEBUG "handled".
    let handled = Rc::new(Cell::new(0usize));
    cx.update(|cx| {
        let handled = handled.clone();
        ext.on_tray_status(cx, move |_, _| {
            handled.set(handled.get() + 1);
            tracing::info!(target: "yard_shell::test", "inside-status-handler");
        });
    });

    capture_trace(|trace| {
        backend.simulate_status(TrayStatus::Waiting);
        cx.run_until_parked();
        assert_eq!(handled.get(), 1);

        let groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "tray-status")
            .collect();
        assert_eq!(
            groups.len(),
            1,
            "expected one tray-status group: {groups:#?}"
        );
        let group = &groups[0];
        assert_eq!(group.level, tracing::Level::INFO);
        assert_eq!(
            group.fields.get("extension").map(|s| s.trim_matches('"')),
            Some("notes")
        );
        assert!(
            status_field_matches(group, "waiting"),
            "expected status=Waiting on tray-status group: {group:#?}"
        );
        let lines = trace.lines_in(group);
        assert!(
            lines
                .iter()
                .any(|line| line.message == "inside-status-handler"),
            "handler must run inside tray-status span: {lines:#?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.level == tracing::Level::DEBUG && line.message == "handled"),
            "expected DEBUG `handled` inside tray-status: {lines:#?}"
        );
        trace.assert_no_errors();
    });

    // Unchanged status opens no group.
    capture_trace(|trace| {
        backend.simulate_status(TrayStatus::Waiting);
        cx.run_until_parked();
        assert_eq!(handled.get(), 1);
        assert!(
            !trace
                .groups()
                .iter()
                .any(|group| group.name == "tray-status"),
            "unchanged status must not open tray-status: {:#?}",
            trace.groups()
        );
    });
}

#[gpui::test]
fn tray_status_failed_logs_one_warn(cx: &mut TestAppContext) {
    let backend = TrayBackend::memory();
    let handled = Rc::new(Cell::new(0usize));
    let ext = cx.update(|cx| {
        shell::set_tray_backend(cx, backend.clone());
        let ext = Extension::new(cx, "notes").unwrap();
        let handled = handled.clone();
        ext.on_tray_status(cx, move |_, _| {
            handled.set(handled.get() + 1);
        });
        ext
    });

    let icon = png_bytes(16, 16);
    cx.update(|cx| ext.set_tray(Tray::new(TrayIcon::png(&icon)), cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(handled.get(), 1);

    capture_logs(|trace| {
        backend.simulate_status(TrayStatus::Failed);
        cx.run_until_parked();
        assert_eq!(handled.get(), 2);

        let groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "tray-status")
            .collect();
        assert_eq!(
            groups.len(),
            1,
            "expected one tray-status group: {groups:#?}"
        );
        let group = &groups[0];
        assert_eq!(group.level, tracing::Level::INFO);
        assert_eq!(
            group.fields.get("extension").map(|s| s.trim_matches('"')),
            Some("notes")
        );
        assert!(
            status_field_matches(group, "failed"),
            "expected status=Failed on tray-status group: {group:#?}"
        );
        let lines = trace.lines_in(group);
        assert!(
            lines
                .iter()
                .any(|line| line.level == tracing::Level::DEBUG && line.message == "handled"),
            "expected DEBUG `handled` inside tray-status: {lines:#?}"
        );
        let trace_warns: Vec<_> = lines
            .iter()
            .filter(|line| line.level == tracing::Level::WARN)
            .collect();
        assert_eq!(
            trace_warns.len(),
            1,
            "Failed must emit one tracing WARN inside tray-status: {lines:#?}"
        );
        let diag_warns: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.level == log::Level::Warn)
            .collect();
        assert_eq!(
            diag_warns.len(),
            1,
            "Failed must emit one diagnostic WARN: {diag_warns:#?}"
        );
        trace.assert_no_errors();
    });
}
