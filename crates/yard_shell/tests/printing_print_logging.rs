//! Lifecycle trace, diagnostic log, and privacy tests for `ext.print` (#79 part C).
//!
//! Alone in this binary (`capture_logs_on_all_threads`); run 20 times.
//!
//! # Logging contract
//!
//! - Group `print{backend}` (INFO, target `yard_shell…`), one per `ext.print`,
//!   with the single field `backend` in `{"pdfkit", "portal", "windows", "none"}` (`none`:
//!   the system has no print backend). No `pages`, no `result` on the group.
//! - Exactly one DEBUG line in the group carrying `result` in `{"handed-off",
//!   "cancelled", "incomplete", "unavailable", "refused", "failed"}` and a numeric
//!   `pages`, and it ends the group. A part A refusal and a busy window are
//!   `refused` (expected refusals, INFO side, no WARN/ERROR); `Failed(Native)` is
//!   `failed` and the only result that logs a WARN.
//! - No document text, printer name, path, or native error text in any group,
//!   line, or diagnostic record.

#[path = "support/all_threads_lock.rs"]
mod all_threads_lock;
mod printing_print_support;

use gpui::TestAppContext;
use printing_print_support::*;
use tracing::Level;
use yard_shell::{PrintFailure, PrintOutcome, PrintResult, PrintSystem};
use yard_test::{Trace, TraceGroup, TraceLine, capture_logs_on_all_threads};
use yard_ui::{
    RichText,
    print_layout::{PrintDocument, PrintOptions},
};

yard_test::install_before_main!();

const CANARY_BODY: &str = "printcanarybody11a1";
const CANARY_LINK_URL: &str =
    "https://printcanaryhost22b2.invalid/private?token=printcanarytok33c3";
const CANARY_RTL: &str = "printcanaryrtl44d4 مرحبا";
const CANARIES: &[&str] = &[
    CANARY_BODY,
    "printcanaryhost22b2",
    "printcanarytok33c3",
    CANARY_LINK_URL,
    "printcanaryrtl44d4",
    "مرحبا",
    "Line-0001",
    "/tmp",
    "/var/folders",
    ".pdf",
];

fn canary_document(extra_lines: usize) -> PrintDocument {
    let mut rich = RichText::new()
        .text(format!("{CANARY_BODY}\n"))
        .link("link", CANARY_LINK_URL)
        .text("\n");
    for idx in 1..=extra_lines {
        rich = rich.text(format!("Line-{idx:04} {CANARY_BODY}\n"));
    }
    PrintDocument::from_rich_text(&rich)
}

fn print_groups(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.target.starts_with("yard_shell") && group.name == "print")
        .collect()
}

/// Returns the recorded `pages`.
fn assert_print_group(trace: &Trace, group: &TraceGroup, backend: &str, result: &str) -> usize {
    assert_eq!(group.level, Level::INFO, "{group:#?}");
    assert_eq!(
        group.fields.len(),
        1,
        "only `backend` on the group: {group:#?}"
    );
    assert_eq!(
        group.fields.get("backend").map(String::as_str),
        Some(backend),
        "{group:#?}"
    );

    let lines = trace.lines_in(group);
    let results: Vec<&TraceLine> = lines
        .iter()
        .filter(|line| {
            line.target.starts_with("yard_shell")
                && line.level == Level::DEBUG
                && line.fields.contains_key("result")
        })
        .collect();
    assert_eq!(results.len(), 1, "one DEBUG result line: {lines:#?}");
    let line = results[0];
    assert_eq!(
        line.fields.get("result").map(String::as_str),
        Some(result),
        "{line:#?}"
    );
    let pages: usize = line
        .fields
        .get("pages")
        .unwrap_or_else(|| panic!("result line carries `pages`: {line:#?}"))
        .parse()
        .unwrap_or_else(|_| panic!("`pages` is numeric: {line:#?}"));
    let position = lines.iter().position(|l| std::ptr::eq(l, line)).unwrap();
    let trailing: Vec<_> = lines[position + 1..]
        .iter()
        .filter(|l| l.target.starts_with("yard_shell") && l.level != Level::TRACE)
        .collect();
    assert!(
        trailing.is_empty(),
        "the result line ends the group: {trailing:#?}"
    );
    pages
}

fn assert_quiet(trace: &Trace) {
    let bad: Vec<_> = trace
        .lines()
        .into_iter()
        .filter(|l| l.target.starts_with("yard_") && matches!(l.level, Level::WARN | Level::ERROR))
        .collect();
    assert!(bad.is_empty(), "no WARN or ERROR expected: {bad:#?}");
    let records: Vec<_> = trace
        .records()
        .into_iter()
        .filter(|r| {
            r.target.starts_with("yard_") && matches!(r.level, log::Level::Warn | log::Level::Error)
        })
        .collect();
    assert!(
        records.is_empty(),
        "no WARN or ERROR record expected: {records:#?}"
    );
}

fn assert_private(trace: &Trace) {
    for group in trace.groups() {
        let rendered = format!("{group:?}");
        for canary in CANARIES {
            assert!(
                !rendered.contains(canary),
                "group leaked {canary:?}: {rendered}"
            );
        }
    }
    for line in trace.lines() {
        let rendered = format!("{line:?}");
        for canary in CANARIES {
            assert!(
                !rendered.contains(canary),
                "line leaked {canary:?}: {rendered}"
            );
        }
    }
    for record in trace.records() {
        let rendered = format!("{:?} {} {}", record.level, record.target, record.message);
        for canary in CANARIES {
            assert!(
                !rendered.contains(canary),
                "record leaked {canary:?}: {rendered}"
            );
        }
    }
}

#[gpui::test]
fn quiet_results_log_one_group_each_without_warnings(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let (ext, window) = setup_app(cx);
        let other = open_window(cx);
        let seams = install_seams(cx, PrintSystem::MacOs);
        let options = PrintOptions::default();
        let document = canary_document(120);
        let pages = expected_pages(&document, options);
        assert!(pages > 1);

        capture_logs_on_all_threads(|trace| {
            // 1. macOS, handed off.
            let r1 = start_print(&ext, window, cx, document.clone(), options);
            cx.run_until_parked();
            assert_eq!(*r1.borrow(), vec![PrintResult::HandedOff]);

            // 2. macOS, cancelled and incomplete.
            seams.pdfkit.push(PrintOutcome::Cancelled);
            let r2 = start_print(&ext, window, cx, document.clone(), options);
            cx.run_until_parked();
            assert_eq!(*r2.borrow(), vec![PrintResult::Cancelled]);
            seams.pdfkit.push(PrintOutcome::Incomplete);
            let r3 = start_print(&ext, window, cx, document.clone(), options);
            cx.run_until_parked();
            assert_eq!(*r3.borrow(), vec![PrintResult::Incomplete]);

            // 3. Linux portal, backend says unavailable.
            cx.update(|cx| yard_shell::set_print_system(cx, PrintSystem::Linux { portal: true }));
            seams.portal.push(PrintOutcome::Unavailable);
            let r4 = start_print(&ext, window, cx, document.clone(), options);
            cx.run_until_parked();
            assert_eq!(*r4.borrow(), vec![PrintResult::Unavailable]);

            // 4. An unsupported system: no backend.
            cx.update(|cx| yard_shell::set_print_system(cx, PrintSystem::Other));
            let r5 = start_print(&ext, window, cx, document.clone(), options);
            cx.run_until_parked();
            assert_eq!(*r5.borrow(), vec![PrintResult::Unavailable]);

            // 5. Part A refusal.
            cx.update(|cx| yard_shell::set_print_system(cx, PrintSystem::MacOs));
            let rtl = PrintDocument::from_rich_text(&RichText::new().text(CANARY_RTL));
            let r6 = start_print(&ext, window, cx, rtl, options);
            cx.run_until_parked();
            assert!(matches!(
                r6.borrow()[..],
                [PrintResult::Failed(PrintFailure::Refused(_))]
            ));

            // 6. Busy window, then the closed window.
            seams.pdfkit.set_manual(true);
            let r7 = start_print(&ext, window, cx, document.clone(), options);
            let r8 = start_print(&ext, window, cx, document.clone(), options);
            cx.run_until_parked();
            assert_eq!(*r8.borrow(), vec![PrintResult::Failed(PrintFailure::Busy)]);
            let r9 = start_print(&ext, other, cx, document.clone(), options);
            cx.run_until_parked();
            close_window(other, cx);
            cx.run_until_parked();
            assert_eq!(*r9.borrow(), vec![PrintResult::Cancelled]);
            seams
                .pdfkit
                .take_pending()
                .unwrap()
                .send(PrintOutcome::HandedOff)
                .unwrap();
            cx.run_until_parked();
            assert_eq!(*r7.borrow(), vec![PrintResult::HandedOff]);

            let groups = print_groups(trace);
            assert_eq!(groups.len(), 9, "one group per request: {groups:#?}");
            assert_eq!(
                assert_print_group(trace, &groups[0], "pdfkit", "handed-off"),
                pages
            );
            assert_eq!(
                assert_print_group(trace, &groups[1], "pdfkit", "cancelled"),
                pages
            );
            assert_eq!(
                assert_print_group(trace, &groups[2], "pdfkit", "incomplete"),
                pages
            );
            assert_eq!(
                assert_print_group(trace, &groups[3], "portal", "unavailable"),
                pages
            );
            assert_eq!(
                assert_print_group(trace, &groups[4], "none", "unavailable"),
                0
            );
            assert_eq!(
                assert_print_group(trace, &groups[5], "pdfkit", "refused"),
                0
            );
            assert_eq!(
                assert_print_group(trace, &groups[6], "pdfkit", "handed-off"),
                pages
            );
            assert_eq!(
                assert_print_group(trace, &groups[7], "pdfkit", "refused"),
                0
            );
            assert_print_group(trace, &groups[8], "pdfkit", "cancelled");
            assert_quiet(trace);
            assert_private(trace);
        });
    });
}

#[gpui::test]
fn a_native_failure_logs_failed_without_native_text(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let (ext, window) = setup_app(cx);
        let seams = install_seams(cx, PrintSystem::Linux { portal: true });
        let options = PrintOptions::default();
        let document = canary_document(3);
        let pages = expected_pages(&document, options);

        capture_logs_on_all_threads(|trace| {
            seams.portal.push(PrintOutcome::Failed);
            let results = start_print(&ext, window, cx, document, options);
            cx.run_until_parked();
            assert_eq!(
                *results.borrow(),
                vec![PrintResult::Failed(PrintFailure::Native)]
            );

            let groups = print_groups(trace);
            assert_eq!(groups.len(), 1, "{groups:#?}");
            assert_eq!(
                assert_print_group(trace, &groups[0], "portal", "failed"),
                pages
            );
            assert!(
                !trace.warnings().is_empty(),
                "a native failure is the one result that logs a WARN"
            );
            assert!(trace.errors().is_empty(), "{:#?}", trace.errors());
            assert_private(trace);
            let shown = PrintFailure::Native.to_string();
            assert!(!shown.is_empty());
        });
    });
}

#[gpui::test]
fn headless_default_logs_unavailable_in_its_group(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let (ext, window) = setup_app(cx);
        capture_logs_on_all_threads(|trace| {
            let results = start_print(
                &ext,
                window,
                cx,
                canary_document(2),
                PrintOptions::default(),
            );
            cx.run_until_parked();
            assert_eq!(*results.borrow(), vec![PrintResult::Unavailable]);
            let groups = print_groups(trace);
            assert_eq!(groups.len(), 1, "{groups:#?}");
            let backend = groups[0].fields.get("backend").cloned().unwrap_or_default();
            assert!(
                ["pdfkit", "portal", "windows", "none"].contains(&backend.as_str()),
                "{backend}"
            );
            assert_print_group(trace, &groups[0], &backend, "unavailable");
            assert_quiet(trace);
            assert_private(trace);
        });
    });
}
