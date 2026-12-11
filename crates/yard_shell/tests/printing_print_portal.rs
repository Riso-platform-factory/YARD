#![cfg(feature = "dev")]
//! Regression tests for the Linux portal flow of `ext.print` (#79 part C review,
//! findings 1, 2, 3, 5, 6, 7), over a fake portal transport and a fake parent
//! exporter. They run on every platform.
//!
//! The seams (`PortalTransport`, `ParentExporter`, `set_portal_transport`,
//! `set_parent_exporter`) are named and described in `printing_portal_support`.
//!
//! # Rules under test (`docs/src/development/printing.md`, "Export and print")
//!
//! - A bus without the Print service is `Unavailable` before layout, whatever the
//!   document.
//! - A portal that never answers `PreparePrint` or `Print` ends the job as
//!   `Incomplete` after the deadline, frees the window, and closes the descriptor.
//! - The portal's response 2 is `Incomplete`; a transport error is `Failed`.
//! - The parent is exported without blocking the UI, with a deadline.
//! - The exported parent is dropped only after the portal is done with it.

mod printing_portal_support;
mod printing_print_support;

use gpui::TestAppContext;
use printing_portal_support::*;
use printing_print_support::*;
use std::sync::atomic::Ordering;
use yard_shell::{PortalResponse, PrintFailure};
use yard_ui::{
    RichText,
    print_layout::{PrintDocument, PrintOptions, layout},
};

fn print_once(
    cx: &mut TestAppContext,
    ext: &yard_shell::Extension,
    window: gpui::WindowHandle<yard_shell::Shell>,
) -> Results {
    start_print(
        ext,
        window,
        cx,
        sample_document("portal", 3),
        PrintOptions::default(),
    )
}

fn assert_window_is_free(
    cx: &mut TestAppContext,
    ext: &yard_shell::Extension,
    fakes: &Fakes,
    window: gpui::WindowHandle<yard_shell::Shell>,
) {
    fakes.portal.set(Script::default());
    let next = print_once(cx, ext, window);
    cx.run_until_parked();
    assert_eq!(
        *next.borrow(),
        vec![PrintResult::HandedOff],
        "the window is free for the next print (not Busy)"
    );
}

#[gpui::test]
fn a_bus_without_the_print_service_is_unavailable_before_layout(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let fakes = install_portal(
        cx,
        Script {
            probe: Probe::Absent,
            ..Script::default()
        },
    );
    let emoji = PrintDocument::from_rich_text(&RichText::new().text("party \u{1F389}\u{1F680}"));
    assert!(
        layout(&emoji, PrintOptions::default()).is_err(),
        "precondition: an emoji document is refused by layout"
    );

    for document in [emoji, sample_document("plain", 2)] {
        let results = start_print(&ext, window, cx, document, PrintOptions::default());
        cx.run_until_parked();
        assert_eq!(
            *results.borrow(),
            vec![PrintResult::Unavailable],
            "Unavailable, not a layout refusal"
        );
    }
    assert_eq!(count(&fakes.events, "probe"), 2, "the typed probe decided");
    assert_eq!(count(&fakes.events, "prepare"), 0);
    assert_eq!(count(&fakes.events, "export"), 0, "no parent is exported");
}

#[gpui::test]
fn a_silent_probe_is_incomplete_after_the_deadline_and_frees_the_window(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let fakes = install_portal(
        cx,
        Script {
            probe: Probe::Silent,
            ..Script::default()
        },
    );
    let results = print_once(cx, &ext, window);
    cx.run_until_parked();
    assert!(results.borrow().is_empty(), "still waiting");

    expire_deadlines(cx);
    assert_eq!(*results.borrow(), vec![PrintResult::Incomplete]);
    fakes.portal.set(Script::default());
    assert_window_is_free(cx, &ext, &fakes, window);
}

#[gpui::test]
fn a_silent_portal_on_prepare_print_is_incomplete_and_frees_the_window(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let fakes = install_portal(
        cx,
        Script {
            prepare: Step::Silent,
            ..Script::default()
        },
    );
    let results = print_once(cx, &ext, window);
    cx.run_until_parked();
    assert!(results.borrow().is_empty(), "waiting, not yet decided");
    assert_eq!(fakes.portal.seen.prepare_calls.load(Ordering::SeqCst), 1);

    expire_deadlines(cx);
    assert_eq!(*results.borrow(), vec![PrintResult::Incomplete]);
    assert_eq!(
        fakes.portal.seen.print_calls.load(Ordering::SeqCst),
        0,
        "no Print without a token"
    );
    assert_window_is_free(cx, &ext, &fakes, window);
}

#[gpui::test]
fn a_silent_portal_on_print_is_incomplete_and_closes_the_descriptor(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let fakes = install_portal(
        cx,
        Script {
            print: Step::Silent,
            ..Script::default()
        },
    );
    let results = print_once(cx, &ext, window);
    cx.run_until_parked();
    assert!(results.borrow().is_empty(), "waiting, not yet decided");
    assert_eq!(fakes.portal.seen.print_calls.load(Ordering::SeqCst), 1);
    assert!(
        !fakes.portal.descriptor_closed(0),
        "the descriptor is open while the portal may still read it"
    );

    expire_deadlines(cx);
    assert_eq!(*results.borrow(), vec![PrintResult::Incomplete]);
    assert!(
        fakes.portal.descriptor_closed(0),
        "the PDF descriptor is closed promptly on the deadline"
    );
    assert_window_is_free(cx, &ext, &fakes, window);
}

#[gpui::test]
fn response_code_2_is_incomplete_on_both_requests(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let fakes = install_portal(cx, Script::default());
    let scripts = [
        Script {
            prepare: Step::Reply(PortalResponse::Other),
            ..Script::default()
        },
        Script {
            print: Step::Reply(PortalResponse::Other),
            ..Script::default()
        },
    ];
    for script in scripts {
        fakes.portal.set(script);
        let results = print_once(cx, &ext, window);
        cx.run_until_parked();
        assert_eq!(*results.borrow(), vec![PrintResult::Incomplete]);
    }
}

#[gpui::test]
fn a_transport_error_is_a_native_failure(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let fakes = install_portal(cx, Script::default());
    let scripts = [
        Script {
            prepare: Step::Fail("bus went away".to_string()),
            ..Script::default()
        },
        Script {
            print: Step::Fail("bus went away".to_string()),
            ..Script::default()
        },
    ];
    for script in scripts {
        fakes.portal.set(script);
        let results = print_once(cx, &ext, window);
        cx.run_until_parked();
        assert_eq!(
            *results.borrow(),
            vec![PrintResult::Failed(PrintFailure::Native)]
        );
    }
}

#[gpui::test]
fn the_portal_gets_the_parent_the_token_and_one_readable_pdf(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let fakes = install_portal(cx, Script::default());
    let document = sample_document("flow", 120);
    let options = PrintOptions::default();
    let pages = expected_pages(&document, options);
    assert!(pages > 1);

    let results = start_print(&ext, window, cx, document, options);
    cx.run_until_parked();

    assert_eq!(*results.borrow(), vec![PrintResult::HandedOff]);
    let seen = &fakes.portal.seen;
    assert_eq!(
        *seen.parents.lock().unwrap(),
        vec![Some("fake-parent".to_string()); 2],
        "both requests carry the exported parent"
    );
    assert_eq!(*seen.tokens.lock().unwrap(), vec![7], "the prepared token");
    let pdfs = seen.pdfs.lock().unwrap();
    assert_eq!(pdfs.len(), 1, "one PDF copy reaches the portal");
    assert_pdf_pages(&pdfs[0], pages);
    drop(pdfs);
    assert!(
        fakes.portal.descriptor_closed(0),
        "closed once the job ends"
    );
}

/// The exported parent handle is dropped last: after both portal requests have
/// ended (answered or abandoned), whatever way the job ends.
#[gpui::test]
fn the_parent_handle_is_dropped_only_after_the_portal_is_done(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let fakes = install_portal(cx, Script::default());
    let scripts = [
        ("success", Script::default()),
        (
            "response 2",
            Script {
                print: Step::Reply(PortalResponse::Other),
                ..Script::default()
            },
        ),
        (
            "transport error",
            Script {
                prepare: Step::Fail("x".to_string()),
                ..Script::default()
            },
        ),
        (
            "silent print",
            Script {
                print: Step::Silent,
                ..Script::default()
            },
        ),
    ];
    for (name, script) in scripts {
        fakes.events.lock().unwrap().clear();
        fakes.portal.set(script);
        let results = print_once(cx, &ext, window);
        cx.run_until_parked();
        expire_deadlines(cx);
        assert_eq!(results.borrow().len(), 1, "{name}");
        assert_drop_order(&fakes, name);
    }

    // A window closed while the portal is still waiting.
    fakes.events.lock().unwrap().clear();
    fakes.portal.set(Script {
        print: Step::Silent,
        ..Script::default()
    });
    let closing = open_window(cx);
    let results = print_once(cx, &ext, closing);
    cx.run_until_parked();
    close_window(closing, cx);
    cx.run_until_parked();
    assert_eq!(*results.borrow(), vec![PrintResult::Cancelled]);
    assert_drop_order(&fakes, "window closed");
}

fn assert_drop_order(fakes: &Fakes, name: &str) {
    let events = events_of(&fakes.events);
    let parent = events
        .iter()
        .position(|e| *e == "parent-dropped")
        .unwrap_or_else(|| panic!("{name}: the parent is released: {events:?}"));
    assert_eq!(
        parent,
        events.len() - 1,
        "{name}: parent drops last: {events:?}"
    );
    assert_eq!(count(&fakes.events, "parent-dropped"), 1, "{name}: once");
    let requests = count(&fakes.events, "prepare") + count(&fakes.events, "print");
    assert_eq!(
        count(&fakes.events, "portal-done"),
        requests,
        "{name}: every request ended before the parent: {events:?}"
    );
}

/// A stalled compositor must not freeze the UI: while the export is pending the
/// UI still updates and the window can still close, and the export has a deadline.
#[gpui::test]
fn a_stalled_parent_export_does_not_block_the_ui(cx: &mut TestAppContext) {
    let (ext, window) = setup_app(cx);
    let fakes = install_portal(cx, Script::default());
    fakes.exporter.set(Export::Stalled);

    let results = print_once(cx, &ext, window);
    cx.run_until_parked();
    assert_eq!(count(&fakes.events, "export"), 1);
    assert!(results.borrow().is_empty(), "still exporting");

    let updated = std::rc::Rc::new(std::cell::Cell::new(false));
    let flag = updated.clone();
    gpui::AnyWindowHandle::from(window)
        .update(cx, move |_, window, _| {
            window.refresh();
            flag.set(true);
        })
        .unwrap();
    assert!(updated.get(), "a UI update runs during the stalled export");

    expire_deadlines(cx);
    assert_eq!(
        results.borrow().len(),
        1,
        "the export deadline ended the job"
    );
    fakes.exporter.set(Export::Immediate);
    assert_window_is_free(cx, &ext, &fakes, window);
}

#[gpui::test]
fn a_stalled_parent_export_does_not_block_closing_the_window(cx: &mut TestAppContext) {
    let (ext, _keep) = setup_app(cx);
    let fakes = install_portal(cx, Script::default());
    fakes.exporter.set(Export::Stalled);
    let closing = open_window(cx);

    let results = print_once(cx, &ext, closing);
    cx.run_until_parked();
    close_window(closing, cx);
    cx.run_until_parked();

    assert_eq!(*results.borrow(), vec![PrintResult::Cancelled]);
    assert_eq!(count(&fakes.events, "prepare"), 0);
}
