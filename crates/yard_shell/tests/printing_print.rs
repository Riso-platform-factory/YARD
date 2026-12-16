//! `ext.print` (#79 part C): backend selection, results, refusals, one print per
//! window, closing the window, the handed PDF, and no export side effects.
//!
//! The seam is named in `printing_print_support/mod.rs`. Behaviour chosen where the
//! contract (`docs/src/development/printing.md`) leaves room:
//!
//! - A second print on a window that already has one open is **refused**, not
//!   queued: `PrintResult::Failed(PrintFailure::Busy)`. The first print is not
//!   disturbed; another window may print at once; the window is free again once
//!   the first result is out.
//! - A part A layout refusal is `PrintResult::Failed(PrintFailure::Refused(reason))`
//!   with the same reasons as export; no backend is touched.
//! - A window closed before the system answered: `Cancelled`, once; a late
//!   answer is ignored. A window closed before the job is handed over is never
//!   handed over.
//! - Linux without a portal and unsupported systems: `Unavailable`, no
//!   layout needed, no backend touched. No fallback to
//!   CUPS, a file, or a viewer: the export dialog and writer are never reached.

mod printing_print_support;

use gpui::{AnyWindowHandle, TestAppContext};
use printing_print_support::*;
use tempfile::TempDir;
use yard_shell::{PrintFailure, PrintOutcome, PrintResult, PrintSystem};
use yard_ui::{
    RichText,
    print_layout::{PrintDocument, PrintOptions, Refused},
};

#[gpui::test]
fn macos_uses_pdfkit_and_hands_the_pdf_over_in_memory(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let seams = install_seams(cx, PrintSystem::MacOs);
    let watch = watch_export(cx);
    let scratch = TempDir::new().unwrap();
    let document = sample_document("macos-marker", 150);
    let options = PrintOptions::default();
    let pages = expected_pages(&document, options);
    assert!(pages > 1);

    let results = start_print(&ext, window, cx, document, options);
    cx.run_until_parked();

    assert_eq!(*results.borrow(), vec![PrintResult::HandedOff]);
    assert_eq!(seams.pdfkit.calls(), 1);
    assert_eq!(seams.portal.calls(), 0);
    assert_pdf_pages(&seams.pdfkit.bytes(0), pages);
    assert_eq!(seams.pdfkit.window(0), AnyWindowHandle::from(window));
    assert_eq!(watch.touches(), 0, "print never reaches the export side");
    assert!(std::fs::read_dir(scratch.path()).unwrap().next().is_none());
}

#[gpui::test]
fn linux_with_a_portal_uses_the_portal(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let seams = install_seams(cx, PrintSystem::Linux { portal: true });
    let document = sample_document("linux-marker", 10);
    let options = PrintOptions::default();
    let pages = expected_pages(&document, options);

    let results = start_print(&ext, window, cx, document, options);
    cx.run_until_parked();

    assert_eq!(*results.borrow(), vec![PrintResult::HandedOff]);
    assert_eq!(seams.portal.calls(), 1);
    assert_eq!(seams.pdfkit.calls(), 0);
    assert_pdf_pages(&seams.portal.bytes(0), pages);
}

#[gpui::test]
fn systems_without_a_backend_are_unavailable_and_never_fall_back(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let seams = install_seams(cx, PrintSystem::Other);
    let watch = watch_export(cx);
    let systems = [PrintSystem::Linux { portal: false }, PrintSystem::Other];
    for system in systems {
        cx.update(|cx| yard_shell::set_print_system(cx, system));
        let results = start_print(
            &ext,
            window,
            cx,
            sample_document("none", 3),
            PrintOptions::default(),
        );
        cx.run_until_parked();
        assert_eq!(
            *results.borrow(),
            vec![PrintResult::Unavailable],
            "{system:?}"
        );
    }
    assert_eq!(seams.total_calls(), 0, "no backend is tried instead");
    assert_eq!(watch.touches(), 0, "no file, dialog, or viewer fallback");
}

#[cfg(windows)]
#[gpui::test]
fn windows_selects_the_windows_backend(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let seam = RecordingSeam::new();
    cx.update(|cx| {
        yard_shell::set_print_system(cx, PrintSystem::Windows);
        yard_shell::set_print_seam(
            cx,
            yard_shell::PrintBackend::Windows,
            std::sync::Arc::new(seam.clone()),
        );
    });
    let watch = watch_export(cx);
    let results = start_print(
        &ext,
        window,
        cx,
        sample_document("windows", 2),
        PrintOptions::default(),
    );
    cx.run_until_parked();
    assert_eq!(*results.borrow(), vec![PrintResult::HandedOff]);
    assert_eq!(seam.calls(), 1);
    assert_eq!(watch.touches(), 0);
}

#[gpui::test]
fn every_outcome_of_a_backend_is_one_result(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let seams = install_seams(cx, PrintSystem::MacOs);
    let table = [
        (PrintOutcome::HandedOff, PrintResult::HandedOff),
        (PrintOutcome::Cancelled, PrintResult::Cancelled),
        (PrintOutcome::Incomplete, PrintResult::Incomplete),
        (PrintOutcome::Unavailable, PrintResult::Unavailable),
        (PrintOutcome::NoWindow, PrintResult::Unavailable),
        (
            PrintOutcome::Failed,
            PrintResult::Failed(PrintFailure::Native),
        ),
    ];
    for (outcome, expected) in table {
        seams.pdfkit.push(outcome);
        let results = start_print(
            &ext,
            window,
            cx,
            sample_document("outcome", 2),
            PrintOptions::default(),
        );
        cx.run_until_parked();
        assert_eq!(*results.borrow(), vec![expected], "{outcome:?}");
    }
    assert_eq!(
        seams.pdfkit.calls(),
        6,
        "each print reached the backend once"
    );
    assert_eq!(seams.portal.calls(), 0);
}

#[gpui::test]
fn a_backend_that_vanishes_without_answering_is_incomplete_once(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let seams = install_seams(cx, PrintSystem::Linux { portal: true });
    seams.portal.set_manual(true);

    let results = start_print(
        &ext,
        window,
        cx,
        sample_document("x", 1),
        PrintOptions::default(),
    );
    cx.run_until_parked();
    drop(seams.portal.take_pending().expect("job is open"));
    cx.run_until_parked();

    assert_eq!(*results.borrow(), vec![PrintResult::Incomplete]);
}

#[gpui::test]
fn part_a_refusals_are_failed_refused_before_any_backend(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let seams = install_seams(cx, PrintSystem::MacOs);
    let watch = watch_export(cx);
    let cases = [
        ("Secret emoji 🚀 payload", Refused::UnsupportedGlyph),
        ("Secret CJK 漢字 payload", Refused::UnsupportedGlyph),
        ("Secret RTL مرحبا payload", Refused::UnsupportedScript),
    ];
    for (text, reason) in cases {
        let document = PrintDocument::from_rich_text(&RichText::new().text(text));
        let results = start_print(&ext, window, cx, document, PrintOptions::default());
        cx.run_until_parked();
        let expected = PrintResult::Failed(PrintFailure::Refused(reason));
        assert_eq!(*results.borrow(), vec![expected], "{text:?}");
        let shown = PrintFailure::Refused(reason).to_string();
        assert!(!shown.is_empty() && !shown.contains(text), "{shown:?}");
    }
    assert_eq!(seams.total_calls(), 0);
    assert_eq!(watch.touches(), 0);
}

#[gpui::test]
fn a_second_print_on_one_window_is_refused_as_busy(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let other = open_window(cx);
    let seams = install_seams(cx, PrintSystem::MacOs);
    seams.pdfkit.set_manual(true);
    let options = PrintOptions::default();

    let first = start_print(&ext, window, cx, sample_document("first", 2), options);
    // Asked at once, before the first has even been laid out.
    let second = start_print(&ext, window, cx, sample_document("second", 2), options);
    // Another window is its own queue.
    let elsewhere = start_print(&ext, other, cx, sample_document("other", 2), options);
    cx.run_until_parked();

    assert_eq!(
        *second.borrow(),
        vec![PrintResult::Failed(PrintFailure::Busy)]
    );
    assert!(first.borrow().is_empty(), "the first print is undisturbed");
    assert!(elsewhere.borrow().is_empty());
    assert_eq!(
        seams.pdfkit.calls(),
        2,
        "one job per window, none for the refused one"
    );
    assert_ne!(seams.pdfkit.window(0), seams.pdfkit.window(1));

    seams
        .pdfkit
        .take_pending()
        .unwrap()
        .send(PrintOutcome::HandedOff)
        .unwrap();
    seams
        .pdfkit
        .take_pending()
        .unwrap()
        .send(PrintOutcome::Cancelled)
        .unwrap();
    cx.run_until_parked();
    assert_eq!(*first.borrow(), vec![PrintResult::HandedOff]);
    assert_eq!(*elsewhere.borrow(), vec![PrintResult::Cancelled]);

    // The window is free again.
    seams.pdfkit.set_manual(false);
    let third = start_print(&ext, window, cx, sample_document("third", 2), options);
    cx.run_until_parked();
    assert_eq!(*third.borrow(), vec![PrintResult::HandedOff]);
    assert_eq!(seams.pdfkit.calls(), 3);
    assert_eq!(second.borrow().len(), 1, "the refused print answers once");
}

#[gpui::test]
fn closing_the_window_while_the_system_has_the_job_cancels_once(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let closing = open_window(cx);
    let seams = install_seams(cx, PrintSystem::MacOs);
    seams.pdfkit.set_manual(true);

    let results = start_print(
        &ext,
        closing,
        cx,
        sample_document("c", 2),
        PrintOptions::default(),
    );
    cx.run_until_parked();
    let late = seams.pdfkit.take_pending().expect("job is open");

    close_window(closing, cx);
    cx.run_until_parked();
    assert_eq!(*results.borrow(), vec![PrintResult::Cancelled]);

    let _ = late.send(PrintOutcome::HandedOff);
    cx.run_until_parked();
    assert_eq!(
        *results.borrow(),
        vec![PrintResult::Cancelled],
        "late answer ignored"
    );

    // The other window still prints.
    seams.pdfkit.set_manual(false);
    let alive = start_print(
        &ext,
        window,
        cx,
        sample_document("a", 2),
        PrintOptions::default(),
    );
    cx.run_until_parked();
    assert_eq!(*alive.borrow(), vec![PrintResult::HandedOff]);
}

#[gpui::test]
fn closing_the_window_before_the_hand_over_drops_the_job(cx: &mut TestAppContext) {
    let (ext, _window) = setup_app(cx);
    let closing = open_window(cx);
    let seams = install_seams(cx, PrintSystem::Linux { portal: true });

    let results = start_print(
        &ext,
        closing,
        cx,
        sample_document("d", 100),
        PrintOptions::default(),
    );
    close_window(closing, cx);
    cx.run_until_parked();

    assert_eq!(*results.borrow(), vec![PrintResult::Cancelled]);
    assert_eq!(
        seams.total_calls(),
        0,
        "a dropped job never reaches the system"
    );
}

#[gpui::test]
fn closing_an_unrelated_window_leaves_the_job_alone(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let unrelated = open_window(cx);
    let seams = install_seams(cx, PrintSystem::MacOs);
    seams.pdfkit.set_manual(true);

    let results = start_print(
        &ext,
        window,
        cx,
        sample_document("u", 2),
        PrintOptions::default(),
    );
    cx.run_until_parked();
    close_window(unrelated, cx);
    cx.run_until_parked();
    assert!(results.borrow().is_empty());

    seams
        .pdfkit
        .take_pending()
        .unwrap()
        .send(PrintOutcome::HandedOff)
        .unwrap();
    cx.run_until_parked();
    assert_eq!(*results.borrow(), vec![PrintResult::HandedOff]);
}

#[gpui::test]
fn export_never_touches_a_print_backend(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let seams = install_seams(cx, PrintSystem::MacOs);
    let dir = TempDir::new().unwrap();
    let target = dir.path().join("out.pdf");
    let sink = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let done = sink.clone();
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.export_pdf(
                sample_document("e", 2),
                PrintOptions::default(),
                yard_shell::PdfDestination::Path(target.clone()),
                window,
                cx,
                move |result, _| done.borrow_mut().push(result),
            );
        })
        .unwrap();
    cx.run_until_parked();

    assert_eq!(sink.borrow().len(), 1);
    assert!(target.exists());
    assert_eq!(seams.total_calls(), 0);
}

#[gpui::test]
fn print_leaves_no_named_file_behind(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let _seams = install_seams(cx, PrintSystem::Linux { portal: true });
    let watch = watch_export(cx);
    let before = std::env::current_dir()
        .map(|dir| std::fs::read_dir(dir).unwrap().count())
        .unwrap_or(0);

    let results = start_print(
        &ext,
        window,
        cx,
        sample_document("n", 30),
        PrintOptions::default(),
    );
    cx.run_until_parked();

    assert_eq!(*results.borrow(), vec![PrintResult::HandedOff]);
    assert_eq!(watch.touches(), 0, "no chooser, no temporary or named file");
    let after = std::env::current_dir()
        .map(|dir| std::fs::read_dir(dir).unwrap().count())
        .unwrap_or(0);
    assert_eq!(before, after);
}

#[gpui::test]
fn headless_runs_make_no_native_call(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    // No seam and no system installed: the defaults run, as in any headless test.
    let results = start_print(
        &ext,
        window,
        cx,
        sample_document("h", 2),
        PrintOptions::default(),
    );
    cx.run_until_parked();
    assert_eq!(*results.borrow(), vec![PrintResult::Unavailable]);

    // The real macOS, Windows and portal backends, selected but not replaced, are
    // unavailable without a native window or session.
    for system in [
        PrintSystem::MacOs,
        PrintSystem::Windows,
        PrintSystem::Linux { portal: true },
    ] {
        cx.update(|cx| yard_shell::set_print_system(cx, system));
        let results = start_print(
            &ext,
            window,
            cx,
            sample_document("h", 2),
            PrintOptions::default(),
        );
        cx.run_until_parked();
        assert_eq!(
            *results.borrow(),
            vec![PrintResult::Unavailable],
            "{system:?}"
        );
    }
}
