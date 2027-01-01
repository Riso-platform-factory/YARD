//! Before `set_tray_backend` is called, `set_tray` returns `TrayError::Unavailable`
//! and logs one diagnostic `ERROR` per application.

use gpui::TestAppContext;
use image::{ImageFormat, Rgba, RgbaImage};
use std::io::Cursor;
use yard_shell::{Extension, Tray, TrayError, TrayIcon};

yard_log_capture::install_before_main!();

fn count_errors(trace: &yard_log_capture::Trace) -> usize {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard_shell") && record.level == log::Level::Error
        })
        .count()
}

fn png_bytes(width: u32, height: u32) -> Vec<u8> {
    let image = RgbaImage::from_pixel(width, height, Rgba([0, 0, 0, 255]));
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .expect("encoding test PNG must succeed");
    bytes
}

#[gpui::test]
fn set_tray_without_backend_returns_unavailable_with_one_error_per_app(cx: &mut TestAppContext) {
    let icon = png_bytes(16, 16);

    let first_app = cx.new_app();
    let second_app = cx.new_app();
    let first_notes = first_app.update(|cx| Extension::new(cx, "notes").unwrap());
    let second_notes = second_app.update(|cx| Extension::new(cx, "notes").unwrap());

    // First application: first call logs one ERROR; follow-up calls log none.
    let (result, first_initial) = yard_log_capture::capture_logs(|trace| {
        let result =
            first_app.update(|cx| first_notes.set_tray(Tray::new(TrayIcon::png(&icon)), cx));
        (result, count_errors(trace))
    });
    assert_eq!(
        result,
        Err(TrayError::Unavailable),
        "first app set_tray without backend must return Unavailable"
    );
    assert_eq!(
        first_initial, 1,
        "first set_tray without backend in first app must log one ERROR: {first_initial}"
    );

    let (result, first_followup) = yard_log_capture::capture_logs(|trace| {
        let result =
            first_app.update(|cx| first_notes.set_tray(Tray::new(TrayIcon::png(&icon)), cx));
        (result, count_errors(trace))
    });
    assert_eq!(
        result,
        Err(TrayError::Unavailable),
        "second set_tray without backend in first app must return Unavailable"
    );
    assert_eq!(
        first_followup, 0,
        "follow-up set_tray without backend in first app must log no ERROR: {first_followup}"
    );

    // Second application: first call logs one ERROR of its own; follow-up calls log none.
    let (result, second_initial) = yard_log_capture::capture_logs(|trace| {
        let result =
            second_app.update(|cx| second_notes.set_tray(Tray::new(TrayIcon::png(&icon)), cx));
        (result, count_errors(trace))
    });
    assert_eq!(
        result,
        Err(TrayError::Unavailable),
        "second app set_tray without backend must return Unavailable"
    );
    assert_eq!(
        second_initial, 1,
        "first set_tray without backend in second app must log one ERROR: {second_initial}"
    );

    let (result, second_followup) = yard_log_capture::capture_logs(|trace| {
        let result =
            second_app.update(|cx| second_notes.set_tray(Tray::new(TrayIcon::png(&icon)), cx));
        (result, count_errors(trace))
    });
    assert_eq!(
        result,
        Err(TrayError::Unavailable),
        "follow-up set_tray without backend in second app must return Unavailable"
    );
    assert_eq!(
        second_followup, 0,
        "follow-up set_tray without backend in second app must log no ERROR: {second_followup}"
    );

    first_app.quit();
    first_app.run_until_parked();
    second_app.quit();
    second_app.run_until_parked();
}
