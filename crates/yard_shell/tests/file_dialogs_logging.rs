use gpui::{PathPromptOptions, TestAppContext};
use std::path::{Path, PathBuf};
use yard_log_capture::{Trace, TraceGroup, TraceLine};

yard_log_capture::install_before_main!();

const CALLBACK_TARGET: &str = "file_dialogs_test_callback";

fn file_dialog_groups(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.target.starts_with("yard_shell") && group.name == "file-dialog")
        .collect()
}

fn lines_in_group(trace: &Trace, group: &TraceGroup) -> Vec<TraceLine> {
    let ids = yard_log_capture::group_and_descendants(&trace.groups(), group.id);
    trace
        .lines()
        .into_iter()
        .filter(|line| {
            (line.target.starts_with("yard_shell") || line.target == CALLBACK_TARGET)
                && line.level != tracing::Level::TRACE
                && line.group.is_some_and(|id| ids.contains(&id))
        })
        .collect()
}

fn is_yard_line(line: &TraceLine, level: tracing::Level, substring: &str) -> bool {
    line.target.starts_with("yard_shell") && line.level == level && line.message.contains(substring)
}

fn is_callback_line(line: &TraceLine, case: &str) -> bool {
    line.target == CALLBACK_TARGET
        && line.fields.get("case").map(|value| value.trim_matches('"')) == Some(case)
}

fn has_count(line: &TraceLine, expected: usize) -> bool {
    let expected = expected.to_string();
    line.fields
        .iter()
        .any(|(_, value)| value.trim_matches('"') == expected)
        || line
            .message
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .any(|token| token == expected)
}

fn assert_group_field(group: &TraceGroup, name: &str, expected: &str) {
    assert_eq!(
        group.fields.get(name).map(|value| value.trim_matches('"')),
        Some(expected),
        "expected `{name}={expected}` on group {group:#?}"
    );
}

#[gpui::test]
fn file_dialogs_log_groups_and_outcomes_at_the_expected_levels(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let ext = cx.update(|cx| yard_shell::Extension::new(cx, "tour").unwrap());

        // 1. Open dialog choosing two files.
        cx.update(|cx| {
            ext.choose_paths(
                PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: true,
                    prompt: Some("Import".into()),
                },
                cx,
                |_, _| {
                    tracing::debug!(
                        target: CALLBACK_TARGET,
                        case = "open-chosen",
                        "the test callback ran"
                    );
                },
            );
        });
        assert!(cx.did_prompt_for_paths());
        cx.run_until_parked();
        let open_chosen_group = file_dialog_groups(trace)
            .last()
            .cloned()
            .expect("open-chosen opened a file-dialog group");
        let before_answer = lines_in_group(trace, &open_chosen_group);
        assert!(
            before_answer
                .iter()
                .any(|line| is_yard_line(line, tracing::Level::DEBUG, "shown")),
            "`shown` is logged while the open dialog is pending: {before_answer:#?}"
        );
        assert!(
            !before_answer
                .iter()
                .any(|line| is_yard_line(line, tracing::Level::DEBUG, "chosen")),
            "`chosen` is not logged before the answer: {before_answer:#?}"
        );
        cx.simulate_path_prompt_response(|_| {
            Some(vec![
                PathBuf::from("/tmp/alpha.txt"),
                PathBuf::from("/tmp/beta.txt"),
            ])
        });
        cx.run_until_parked();

        // 2. Open dialog cancelled.
        cx.update(|cx| {
            ext.choose_paths(
                PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: None,
                },
                cx,
                |_, _| {
                    tracing::debug!(
                        target: CALLBACK_TARGET,
                        case = "open-cancelled",
                        "the test callback ran"
                    );
                },
            );
        });
        assert!(cx.did_prompt_for_paths());
        cx.run_until_parked();
        let open_cancelled_group = file_dialog_groups(trace)
            .last()
            .cloned()
            .expect("open-cancelled opened a file-dialog group");
        assert!(
            lines_in_group(trace, &open_cancelled_group)
                .iter()
                .any(|line| is_yard_line(line, tracing::Level::DEBUG, "shown")),
            "`shown` is logged before cancelling the open dialog"
        );
        cx.simulate_path_prompt_response(|_| None);
        cx.run_until_parked();

        // 3. Open dialog refused because files and directories are both false.
        cx.update(|cx| {
            ext.choose_paths(
                PathPromptOptions {
                    files: false,
                    directories: false,
                    multiple: false,
                    prompt: None,
                },
                cx,
                |_, _| {
                    tracing::debug!(
                        target: CALLBACK_TARGET,
                        case = "open-refused",
                        "the test callback ran"
                    );
                },
            );
        });
        assert!(!cx.did_prompt_for_paths());
        cx.run_until_parked();

        // 4. Save dialog choosing one path.
        cx.update(|cx| {
            ext.choose_new_path(Path::new("/tmp/exports"), Some("report.txt"), cx, |_, _| {
                tracing::debug!(
                    target: CALLBACK_TARGET,
                    case = "save-chosen",
                    "the test callback ran"
                );
            });
        });
        assert!(cx.did_prompt_for_new_path());
        cx.run_until_parked();
        let save_chosen_group = file_dialog_groups(trace)
            .last()
            .cloned()
            .expect("save-chosen opened a file-dialog group");
        let before_answer = lines_in_group(trace, &save_chosen_group);
        assert!(
            before_answer
                .iter()
                .any(|line| is_yard_line(line, tracing::Level::DEBUG, "shown")),
            "`shown` is logged while the save dialog is pending: {before_answer:#?}"
        );
        assert!(
            !before_answer
                .iter()
                .any(|line| is_yard_line(line, tracing::Level::DEBUG, "chosen")),
            "`chosen` is not logged before the save answer: {before_answer:#?}"
        );
        cx.simulate_new_path_selection(|_| Some(PathBuf::from("/tmp/exports/output.txt")));
        cx.run_until_parked();

        // 5. Save dialog cancelled.
        cx.update(|cx| {
            ext.choose_new_path(Path::new("/tmp/exports"), None, cx, |_, _| {
                tracing::debug!(
                    target: CALLBACK_TARGET,
                    case = "save-cancelled",
                    "the test callback ran"
                );
            });
        });
        assert!(cx.did_prompt_for_new_path());
        cx.run_until_parked();
        let save_cancelled_group = file_dialog_groups(trace)
            .last()
            .cloned()
            .expect("save-cancelled opened a file-dialog group");
        assert!(
            lines_in_group(trace, &save_cancelled_group)
                .iter()
                .any(|line| is_yard_line(line, tracing::Level::DEBUG, "shown")),
            "`shown` is logged before cancelling the save dialog"
        );
        cx.simulate_new_path_selection(|_| None);
        cx.run_until_parked();

        let groups = file_dialog_groups(trace);
        assert_eq!(groups.len(), 5, "five file-dialog groups in {groups:#?}");
        for group in &groups {
            assert!(group.entered, "file-dialog must be entered: {group:#?}");
            assert!(group.closed, "file-dialog must close cleanly: {group:#?}");
            assert_eq!(
                group.level,
                tracing::Level::INFO,
                "file-dialog is an info_span: {group:#?}"
            );
            assert_group_field(group, "extension", "tour");
        }

        // 1. Open chosen (2 paths).
        let open_chosen = &groups[0];
        assert_group_field(open_chosen, "kind", "open");
        assert_group_field(open_chosen, "files", "true");
        assert_group_field(open_chosen, "directories", "false");
        assert_group_field(open_chosen, "multiple", "true");
        let lines = lines_in_group(trace, open_chosen);
        let shown = lines
            .iter()
            .position(|line| is_yard_line(line, tracing::Level::DEBUG, "shown"))
            .unwrap_or_else(|| panic!("expected DEBUG `shown` in open-chosen: {lines:#?}"));
        let chosen = lines
            .iter()
            .position(|line| {
                is_yard_line(line, tracing::Level::DEBUG, "chosen") && has_count(line, 2)
            })
            .unwrap_or_else(|| {
                panic!("expected DEBUG `chosen` with count 2 in open-chosen: {lines:#?}")
            });
        let callback = lines
            .iter()
            .position(|line| is_callback_line(line, "open-chosen"))
            .unwrap_or_else(|| panic!("expected callback inside open-chosen group: {lines:#?}"));
        assert!(
            shown < chosen && chosen < callback,
            "expected shown < chosen < callback in open-chosen: {lines:#?}"
        );

        // 2. Open cancelled.
        let open_cancelled = &groups[1];
        assert_group_field(open_cancelled, "kind", "open");
        assert_group_field(open_cancelled, "files", "false");
        assert_group_field(open_cancelled, "directories", "true");
        assert_group_field(open_cancelled, "multiple", "false");
        let lines = lines_in_group(trace, open_cancelled);
        let shown = lines
            .iter()
            .position(|line| is_yard_line(line, tracing::Level::DEBUG, "shown"))
            .unwrap_or_else(|| panic!("expected DEBUG `shown` in open-cancelled: {lines:#?}"));
        let cancelled = lines
            .iter()
            .position(|line| is_yard_line(line, tracing::Level::INFO, "cancelled"))
            .unwrap_or_else(|| panic!("expected INFO `cancelled` in open-cancelled: {lines:#?}"));
        let callback = lines
            .iter()
            .position(|line| is_callback_line(line, "open-cancelled"))
            .unwrap_or_else(|| panic!("expected callback inside open-cancelled group: {lines:#?}"));
        assert!(
            !lines
                .iter()
                .any(|line| is_yard_line(line, tracing::Level::DEBUG, "chosen")),
            "cancelled open dialog must not log `chosen`: {lines:#?}"
        );
        assert!(
            shown < cancelled && cancelled < callback,
            "expected shown < cancelled < callback in open-cancelled: {lines:#?}"
        );

        // 3. Open refused (files=false, directories=false).
        let open_refused = &groups[2];
        assert_group_field(open_refused, "kind", "open");
        assert_group_field(open_refused, "files", "false");
        assert_group_field(open_refused, "directories", "false");
        assert_group_field(open_refused, "multiple", "false");
        let lines = lines_in_group(trace, open_refused);
        assert!(
            !lines
                .iter()
                .any(|line| is_yard_line(line, tracing::Level::DEBUG, "shown")),
            "refused open dialog must not log DEBUG `shown`: {lines:#?}"
        );
        assert!(
            !lines
                .iter()
                .any(|line| is_yard_line(line, tracing::Level::DEBUG, "chosen")),
            "refused open dialog must not log DEBUG `chosen`: {lines:#?}"
        );
        let refused = lines
            .iter()
            .position(|line| {
                line.target.starts_with("yard_shell")
                    && line.level == tracing::Level::INFO
                    && !line.message.is_empty()
            })
            .unwrap_or_else(|| panic!("expected INFO refusal line in open-refused: {lines:#?}"));
        let callback = lines
            .iter()
            .position(|line| is_callback_line(line, "open-refused"))
            .unwrap_or_else(|| panic!("expected callback inside open-refused group: {lines:#?}"));
        assert!(
            refused < callback,
            "expected refusal INFO before callback in open-refused: {lines:#?}"
        );

        // 4. Save chosen (1 path).
        let save_chosen = &groups[3];
        assert_group_field(save_chosen, "kind", "save");
        let lines = lines_in_group(trace, save_chosen);
        let shown = lines
            .iter()
            .position(|line| is_yard_line(line, tracing::Level::DEBUG, "shown"))
            .unwrap_or_else(|| panic!("expected DEBUG `shown` in save-chosen: {lines:#?}"));
        let chosen = lines
            .iter()
            .position(|line| {
                is_yard_line(line, tracing::Level::DEBUG, "chosen") && has_count(line, 1)
            })
            .unwrap_or_else(|| {
                panic!("expected DEBUG `chosen` with count 1 in save-chosen: {lines:#?}")
            });
        let callback = lines
            .iter()
            .position(|line| is_callback_line(line, "save-chosen"))
            .unwrap_or_else(|| panic!("expected callback inside save-chosen group: {lines:#?}"));
        assert!(
            shown < chosen && chosen < callback,
            "expected shown < chosen < callback in save-chosen: {lines:#?}"
        );

        // 5. Save cancelled.
        let save_cancelled = &groups[4];
        assert_group_field(save_cancelled, "kind", "save");
        let lines = lines_in_group(trace, save_cancelled);
        let shown = lines
            .iter()
            .position(|line| is_yard_line(line, tracing::Level::DEBUG, "shown"))
            .unwrap_or_else(|| panic!("expected DEBUG `shown` in save-cancelled: {lines:#?}"));
        let cancelled = lines
            .iter()
            .position(|line| is_yard_line(line, tracing::Level::INFO, "cancelled"))
            .unwrap_or_else(|| panic!("expected INFO `cancelled` in save-cancelled: {lines:#?}"));
        let callback = lines
            .iter()
            .position(|line| is_callback_line(line, "save-cancelled"))
            .unwrap_or_else(|| panic!("expected callback inside save-cancelled group: {lines:#?}"));
        assert!(
            !lines
                .iter()
                .any(|line| is_yard_line(line, tracing::Level::DEBUG, "chosen")),
            "cancelled save dialog must not log `chosen`: {lines:#?}"
        );
        assert!(
            shown < cancelled && cancelled < callback,
            "expected shown < cancelled < callback in save-cancelled: {lines:#?}"
        );

        // No WARN or ERROR anywhere in the tracing events or diagnostic log.
        let warnings_or_errors: Vec<TraceLine> = trace
            .lines()
            .into_iter()
            .filter(|line| {
                line.target.starts_with("yard_shell")
                    && matches!(line.level, tracing::Level::WARN | tracing::Level::ERROR)
            })
            .collect();
        assert!(
            warnings_or_errors.is_empty(),
            "expected no WARN or ERROR tracing lines, got: {warnings_or_errors:#?}"
        );

        let diag_bad: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| {
                record.target.starts_with("yard")
                    && matches!(record.level, log::Level::Warn | log::Level::Error)
            })
            .collect();
        assert!(
            diag_bad.is_empty(),
            "expected no WARN or ERROR diagnostic records, got: {diag_bad:#?}"
        );

        trace.assert_absent(
            &[
                "/tmp/alpha.txt",
                "alpha.txt",
                "/tmp/beta.txt",
                "beta.txt",
                "/tmp/exports/output.txt",
                "output.txt",
            ],
            "file-dialog logs must never hold a chosen path",
        );
    });
}
