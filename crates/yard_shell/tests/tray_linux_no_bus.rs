#![cfg(target_os = "linux")]

//! Linux unreachable session bus test for `yard_shell/tray`.
//!
//! Runs in its own binary so `DBUS_SESSION_BUS_ADDRESS` can be pointed at a
//! socket nobody listens on before any thread starts.

use gpui::TestAppContext;
use image::{ImageFormat, Rgba, RgbaImage};
use std::{
    cell::RefCell,
    io::Cursor,
    rc::Rc,
    sync::Mutex,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use yard_shell::{self as shell, Extension, Tray, TrayBackend, TrayIcon, TrayStatus};
use yard_test::capture_logs_on_all_threads;

yard_test::install_before_main!();

static DIR: Mutex<Option<TempDir>> = Mutex::new(None);

extern "C" fn remove_dir() {
    if let Ok(mut slot) = DIR.lock() {
        slot.take();
    }
}

#[ctor::ctor(unsafe)]
fn point_session_bus_nowhere() {
    let dir = tempfile::tempdir().expect("create temporary directory for unreachable bus path");
    let address = format!("unix:path={}", dir.path().join("nobody-listens").display());
    // SAFETY: runs before `main` and before libtest spawns any thread.
    unsafe { std::env::set_var("DBUS_SESSION_BUS_ADDRESS", address) };
    *DIR.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir);
    // SAFETY: `remove_dir` is a valid `extern "C"` function taking no arguments.
    unsafe { libc::atexit(remove_dir) };
}

fn png_bytes(width: u32, height: u32) -> Vec<u8> {
    let image = RgbaImage::from_pixel(width, height, Rgba([0, 0, 0, 255]));
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .expect("encoding test PNG must succeed");
    bytes
}

fn wait_until(
    cx: &mut TestAppContext,
    timeout: Duration,
    description: &str,
    mut condition: impl FnMut(&mut TestAppContext) -> bool,
) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        cx.run_until_parked();
        if condition(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    cx.run_until_parked();
    assert!(
        condition(cx),
        "timed out after {timeout:?} waiting for {description}"
    );
}

#[gpui::test]
fn unreachable_session_bus_reports_failed_with_one_warn(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let statuses: Rc<RefCell<Vec<TrayStatus>>> = Rc::new(RefCell::new(Vec::new()));
    let ext = cx.update(|cx| {
        shell::set_tray_backend(cx, TrayBackend::system("Tray Test"));
        let ext = Extension::new(cx, "notes").unwrap();
        let statuses = statuses.clone();
        ext.on_tray_status(cx, move |status, _| {
            statuses.borrow_mut().push(status);
        });
        ext
    });

    let icon = png_bytes(16, 16);
    capture_logs_on_all_threads(|trace| {
        cx.update(|cx| ext.set_tray(Tray::new(TrayIcon::png(&icon)), cx))
            .unwrap();
        assert_eq!(cx.read(|cx| ext.tray_status(cx)), Some(TrayStatus::Waiting));

        wait_until(cx, Duration::from_secs(10), "Failed status", |cx| {
            cx.read(|cx| ext.tray_status(cx)) == Some(TrayStatus::Failed)
                && *statuses.borrow() == vec![TrayStatus::Failed]
        });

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
        assert_eq!(
            group.fields.get("extension").map(|s| s.trim_matches('"')),
            Some("notes")
        );
        assert!(
            group
                .fields
                .get("status")
                .is_some_and(|value| value.trim_matches('"').eq_ignore_ascii_case("failed")),
            "expected status=Failed on tray-status group: {group:#?}"
        );
        let trace_warns: Vec<_> = trace
            .lines_in(group)
            .into_iter()
            .filter(|line| line.level == tracing::Level::WARN)
            .collect();
        assert_eq!(
            trace_warns.len(),
            1,
            "Failed must emit one tracing WARN inside tray-status: {trace_warns:#?}"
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
