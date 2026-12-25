#![cfg(windows)]
//! Isolated binary: captures the UI and dedicated print worker threads.
mod printing_print_support;
mod printing_windows_support;
use gpui::TestAppContext;
use printing_print_support::{sample_document, setup_app, start_print};
use printing_windows_support::{install, wait};
use yard_shell::{PrintFailure, PrintResult};
use yard_ui::print_layout::PrintOptions;

yard_test::install_before_main!();

#[gpui::test]
fn windows_native_failure_warns_once_and_keeps_document_out_of_logs(cx: &mut TestAppContext) {
    yard_test::capture_logs_on_all_threads(|trace| {
        let (ext, window) = setup_app(cx);
        let hooks = install(cx);
        hooks.state.lock().unwrap().fail_page = true;
        let results = start_print(
            &ext,
            window,
            cx,
            sample_document("windows-document-canary", 1),
            PrintOptions::default(),
        );
        wait(cx, || !results.borrow().is_empty());
        wait(cx, || hooks.state.lock().unwrap().done);
        assert_eq!(
            *results.borrow(),
            vec![PrintResult::Failed(PrintFailure::Native)]
        );
        hooks.assert_fonts_removed();
        let groups = trace.groups();
        let print = groups.iter().find(|g| g.name == "print").unwrap();
        assert_eq!(
            print.fields.get("backend").map(String::as_str),
            Some("windows")
        );
        let lines = trace.lines_in(print);
        let results: Vec<_> = lines
            .iter()
            .filter(|line| line.fields.contains_key("result"))
            .collect();
        assert_eq!(results.len(), 1);
        assert_eq!(
            results[0].fields.get("result").map(String::as_str),
            Some("failed")
        );
        assert_eq!(
            trace
                .records()
                .iter()
                .filter(|r| r.target.starts_with("yard_shell") && r.level == log::Level::Warn)
                .count(),
            1
        );
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.level == tracing::Level::WARN)
                .count(),
            1
        );
        assert!(trace.errors().is_empty());
        let rendered = format!(
            "{:?}\n{:?}\n{:?}",
            trace.groups(),
            trace.lines(),
            trace.records()
        );
        for secret in [
            "windows-document-canary",
            "Line-0001",
            ".pdf",
            "Microsoft Print to PDF",
            "https://",
        ] {
            assert!(!rendered.contains(secret), "log leaked {secret}");
        }
    });
}
