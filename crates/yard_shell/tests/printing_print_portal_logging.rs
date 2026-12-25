//! Logging regressions for `ext.print` (#79 part C review, findings 5, 7).
//!
//! Alone in this binary (`capture_logs_on_all_threads`); run 20 times.
//!
//! - Closing the last window, or quitting, with a print open logs the `cancelled`
//!   result line in the `print` group in the same step, before any executor turn.
//! - Response 2 is `incomplete` and logs no WARN or ERROR.
//! - A transport error is `failed` with exactly one WARN in the group, before its
//!   result line: the tracing line has the single field `reason = "native"` and the
//!   fixed text, the diagnostic record has the same fixed text, and the system's
//!   own text appears nowhere.

#[path = "support/all_threads_lock.rs"]
mod all_threads_lock;
mod printing_portal_support;
mod printing_print_support;

use gpui::TestAppContext;
use printing_portal_support::*;
use printing_print_support::*;
use tracing::Level;
use yard_shell::{PortalResponse, PrintFailure, PrintSystem};
use yard_test::{Trace, TraceGroup, capture_logs_on_all_threads};
use yard_ui::print_layout::PrintOptions;

yard_test::install_before_main!();

const SYSTEM_TEXT: &str = "secretbuserror55e5";

fn print_group(trace: &Trace) -> TraceGroup {
    let mut groups: Vec<_> = trace
        .groups()
        .into_iter()
        .filter(|g| g.target.starts_with("yard_shell") && g.name == "print")
        .collect();
    assert_eq!(groups.len(), 1, "one print group: {groups:#?}");
    groups.remove(0)
}

fn result_of(trace: &Trace, group: &TraceGroup) -> String {
    let lines: Vec<_> = trace
        .lines_in(group)
        .into_iter()
        .filter(|l| l.level == Level::DEBUG && l.fields.contains_key("result"))
        .collect();
    assert_eq!(lines.len(), 1, "one result line: {lines:#?}");
    lines[0].fields["result"].clone()
}

fn assert_no_leak(trace: &Trace) {
    for line in trace.lines() {
        assert!(!format!("{line:?}").contains(SYSTEM_TEXT), "{line:?}");
    }
    for record in trace.records() {
        assert!(!record.message.contains(SYSTEM_TEXT), "{record:?}");
    }
}

#[gpui::test]
fn closing_the_last_window_logs_cancelled_in_the_same_step(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let (ext, window) = setup_app(cx);
        let seams = install_seams(cx, PrintSystem::MacOs);
        seams.pdfkit.set_manual(true);
        capture_logs_on_all_threads(|trace| {
            let results = start_print(
                &ext,
                window,
                cx,
                sample_document("log", 2),
                PrintOptions::default(),
            );
            cx.run_until_parked();

            close_window(window, cx);
            assert_eq!(*results.borrow(), vec![PrintResult::Cancelled]);
            // No executor turn yet: the line is already out.
            let group = print_group(trace);
            assert_eq!(result_of(trace, &group), "cancelled");
            cx.run_until_parked();
            let group = print_group(trace);
            assert_eq!(result_of(trace, &group), "cancelled");
        });
    });
}

#[gpui::test]
fn quitting_logs_cancelled_before_the_app_stops(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let (ext, window) = setup_app(cx);
        let seams = install_seams(cx, PrintSystem::MacOs);
        seams.pdfkit.set_manual(true);
        capture_logs_on_all_threads(|trace| {
            let results = start_print(
                &ext,
                window,
                cx,
                sample_document("log", 2),
                PrintOptions::default(),
            );
            cx.run_until_parked();
            let _pending = seams.pdfkit.take_pending();

            cx.update(|cx| cx.shutdown());
            assert_eq!(*results.borrow(), vec![PrintResult::Cancelled]);
            let group = print_group(trace);
            assert_eq!(
                result_of(trace, &group),
                "cancelled",
                "logged in the quit step, with no executor turn"
            );
        });
    });
}

#[gpui::test]
fn response_code_2_is_incomplete_without_a_warning(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let (ext, window) = setup_app(cx);
        let _fakes = install_portal(
            cx,
            Script {
                prepare: Step::Reply(PortalResponse::Other),
                ..Script::default()
            },
        );
        capture_logs_on_all_threads(|trace| {
            let results = start_print(
                &ext,
                window,
                cx,
                sample_document("two", 2),
                PrintOptions::default(),
            );
            cx.run_until_parked();
            assert_eq!(*results.borrow(), vec![PrintResult::Incomplete]);
            let group = print_group(trace);
            assert_eq!(result_of(trace, &group), "incomplete");
            assert!(trace.warnings().is_empty(), "{:#?}", trace.warnings());
            assert!(trace.errors().is_empty(), "{:#?}", trace.errors());
            let records: Vec<_> = trace
                .records()
                .into_iter()
                .filter(|r| r.target.starts_with("yard_") && r.level <= log::Level::Warn)
                .collect();
            assert!(records.is_empty(), "{records:#?}");
        });
    });
}

#[gpui::test]
fn a_transport_error_logs_one_fixed_warning_in_the_group(cx: &mut TestAppContext) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let (ext, window) = setup_app(cx);
        let _fakes = install_portal(
            cx,
            Script {
                print: Step::Fail(SYSTEM_TEXT.to_string()),
                ..Script::default()
            },
        );
        capture_logs_on_all_threads(|trace| {
            let results = start_print(
                &ext,
                window,
                cx,
                sample_document("err", 2),
                PrintOptions::default(),
            );
            cx.run_until_parked();
            assert_eq!(
                *results.borrow(),
                vec![PrintResult::Failed(PrintFailure::Native)]
            );
            let group = print_group(trace);
            assert_eq!(result_of(trace, &group), "failed");

            let fixed = PrintFailure::Native.to_string();
            let lines = trace.lines_in(&group);
            let warns: Vec<_> = lines
                .iter()
                .filter(|l| l.target.starts_with("yard_shell") && l.level == Level::WARN)
                .collect();
            assert_eq!(warns.len(), 1, "one WARN, inside the group: {lines:#?}");
            assert_eq!(warns[0].message, fixed);
            let keys: Vec<_> = warns[0].fields.keys().map(String::as_str).collect();
            assert_eq!(keys, ["reason"], "{:#?}", warns[0]);
            assert_eq!(warns[0].fields["reason"], "native");
            let warn_at = lines
                .iter()
                .position(|l| std::ptr::eq(l, warns[0]))
                .unwrap();
            let result_at = lines
                .iter()
                .position(|l| l.fields.contains_key("result"))
                .unwrap();
            assert!(warn_at < result_at, "the WARN comes before the result line");
            assert!(trace.errors().is_empty(), "{:#?}", trace.errors());

            let records: Vec<_> = trace
                .records()
                .into_iter()
                .filter(|r| r.target.starts_with("yard_") && r.level <= log::Level::Warn)
                .collect();
            assert_eq!(records.len(), 1, "{records:#?}");
            assert_eq!(records[0].level, log::Level::Warn);
            assert_eq!(records[0].message, fixed);
            assert_no_leak(trace);
        });
    });
}
