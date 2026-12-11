#![cfg(feature = "dev")]
//! Regression tests for how `ext.print` settles (#79 part C review, findings 4
//! and 5), over the existing `PrintSeam`, so they run on every platform.
//!
//! # Rules under test
//!
//! - The system accepting the job and the window closing are each recorded where
//!   they happen; the first one decides, once. No executor turn between the two
//!   events changes that: accepted then closed is `HandedOff`; closed then
//!   accepted is `Cancelled`.
//! - Closing the last window, or quitting, settles an open print synchronously
//!   (`Cancelled`), without another executor turn, even if the app stops in the
//!   same step.

mod printing_print_support;

use gpui::TestAppContext;
use printing_print_support::*;
use yard_shell::{PrintOutcome, PrintResult, PrintSystem};
use yard_ui::print_layout::PrintOptions;

fn open_job(
    cx: &mut TestAppContext,
    window: gpui::WindowHandle<yard_shell::Shell>,
    ext: &yard_shell::Extension,
    seams: &Seams,
) -> (Results, futures::channel::oneshot::Sender<PrintOutcome>) {
    seams.pdfkit.set_manual(true);
    let results = start_print(
        ext,
        window,
        cx,
        sample_document("settle", 2),
        PrintOptions::default(),
    );
    cx.run_until_parked();
    let pending = seams
        .pdfkit
        .take_pending()
        .expect("the job reached the system");
    (results, pending)
}

#[gpui::test]
fn success_signalled_before_the_close_is_handed_off(cx: &mut TestAppContext) {
    let (ext, _other) = setup_app(cx);
    let window = open_window(cx);
    let seams = install_seams(cx, PrintSystem::MacOs);
    let (results, pending) = open_job(cx, window, &ext, &seams);

    // Both events happen with no executor turn between them.
    pending.send(PrintOutcome::HandedOff).unwrap();
    close_window(window, cx);
    cx.run_until_parked();

    assert_eq!(*results.borrow(), vec![PrintResult::HandedOff]);
}

#[gpui::test]
fn close_before_success_is_cancelled_once(cx: &mut TestAppContext) {
    let (ext, _other) = setup_app(cx);
    let window = open_window(cx);
    let seams = install_seams(cx, PrintSystem::MacOs);
    let (results, pending) = open_job(cx, window, &ext, &seams);

    close_window(window, cx);
    let _ = pending.send(PrintOutcome::HandedOff);
    cx.run_until_parked();

    assert_eq!(*results.borrow(), vec![PrintResult::Cancelled]);
}

#[gpui::test]
fn success_then_close_is_delivered_once_even_when_the_task_runs_late(cx: &mut TestAppContext) {
    let (ext, _other) = setup_app(cx);
    let window = open_window(cx);
    let seams = install_seams(cx, PrintSystem::Linux { portal: true });
    seams.portal.set_manual(true);
    let results = start_print(
        &ext,
        window,
        cx,
        sample_document("late", 2),
        PrintOptions::default(),
    );
    cx.run_until_parked();
    let pending = seams.portal.take_pending().unwrap();

    pending.send(PrintOutcome::Cancelled).unwrap();
    close_window(window, cx);
    cx.run_until_parked();
    cx.run_until_parked();

    assert_eq!(
        *results.borrow(),
        vec![PrintResult::Cancelled],
        "the system's own cancel, once"
    );
}

#[gpui::test]
fn closing_the_last_window_settles_an_open_print_synchronously(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let seams = install_seams(cx, PrintSystem::MacOs);
    let (results, pending) = open_job(cx, window, &ext, &seams);

    close_window(window, cx);
    assert_eq!(
        *results.borrow(),
        vec![PrintResult::Cancelled],
        "settled in the close step, with no executor turn"
    );

    let _ = pending.send(PrintOutcome::HandedOff);
    cx.run_until_parked();
    assert_eq!(*results.borrow(), vec![PrintResult::Cancelled], "once");
}

#[gpui::test]
fn closing_the_last_window_before_the_job_is_laid_out_settles_synchronously(
    cx: &mut TestAppContext,
) {
    let (ext, window) = setup_app(cx);
    let seams = install_seams(cx, PrintSystem::MacOs);
    let results = start_print(
        &ext,
        window,
        cx,
        sample_document("early", 100),
        PrintOptions::default(),
    );

    close_window(window, cx);
    assert_eq!(*results.borrow(), vec![PrintResult::Cancelled]);
    cx.run_until_parked();
    assert_eq!(*results.borrow(), vec![PrintResult::Cancelled], "once");
    assert_eq!(seams.total_calls(), 0, "nothing is handed over");
}

#[gpui::test]
fn quitting_settles_an_open_print_before_the_app_stops(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let seams = install_seams(cx, PrintSystem::MacOs);
    let (results, pending) = open_job(cx, window, &ext, &seams);

    // `shutdown` runs the quit observers, then drops the windows and stops.
    cx.update(|cx| cx.shutdown());
    assert_eq!(
        *results.borrow(),
        vec![PrintResult::Cancelled],
        "settled before the app stopped"
    );
    drop(pending);
}
