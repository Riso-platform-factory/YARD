#[path = "../src/text_input/failure.rs"]
mod failure;

yard_log_capture::install_before_main!();

#[test]
fn shape_and_paint_share_one_failure_diagnostic_until_the_text_changes() {
    yard_log_capture::capture_logs(|trace| {
        let input = failure::Failure::default();
        input.report("shape", "invalid glyph run");
        input.report("shape", "invalid glyph run");
        input.report("paint", "missing glyph");
        assert_eq!(
            trace
                .records()
                .iter()
                .map(|r| format!("{} {}", r.level, r.message))
                .collect::<Vec<_>>(),
            ["ERROR could not shape text input: invalid glyph run"]
        );
        input.changed();
        input.report("paint", "missing glyph");
        input.report("paint", "missing glyph");
        let another_input = failure::Failure::default();
        another_input.report("shape", "another failure");
        assert_eq!(
            trace
                .records()
                .iter()
                .map(|r| format!("{} {}", r.level, r.message))
                .collect::<Vec<_>>(),
            [
                "ERROR could not shape text input: invalid glyph run",
                "ERROR could not paint text input: missing glyph",
                "ERROR could not shape text input: another failure",
            ]
        );
    });
}
