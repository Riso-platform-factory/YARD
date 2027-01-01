//! Lifecycle trace and diagnostic log tests for `yard_shell/autostart`.

use futures::FutureExt;
use gpui::{Task, TestAppContext};
use yard_log_capture::{DiagnosticRecord, Trace, TraceGroup, TraceLine};
use yard_shell::{self as shell, AutostartBackend, AutostartError, AutostartStatus, Extension};

yard_log_capture::install_before_main!();

struct StepMarks {
    groups: usize,
    lines: usize,
    records: usize,
}

impl StepMarks {
    fn now(trace: &Trace) -> Self {
        Self {
            groups: trace.groups().len(),
            lines: trace.lines().len(),
            records: trace.records().len(),
        }
    }

    fn take(&mut self, trace: &Trace) -> (Vec<TraceGroup>, Vec<TraceLine>, Vec<DiagnosticRecord>) {
        let all_groups = trace.groups();
        let all_lines = trace.lines();
        let all_records = trace.records();
        let groups = all_groups[self.groups..]
            .iter()
            .filter(|group| {
                group.target.starts_with("yard_shell") && group.name.starts_with("autostart-")
            })
            .cloned()
            .collect();
        let lines = all_lines[self.lines..]
            .iter()
            .filter(|line| line.target.starts_with("yard_shell"))
            .cloned()
            .collect();
        let records = all_records[self.records..]
            .iter()
            .filter(|record| record.target.starts_with("yard_shell"))
            .cloned()
            .collect();
        self.groups = all_groups.len();
        self.lines = all_lines.len();
        self.records = all_records.len();
        (groups, lines, records)
    }
}

fn lines_in_group(trace: &Trace, lines: &[TraceLine], group: &TraceGroup) -> Vec<TraceLine> {
    let ids = yard_log_capture::group_and_descendants(&trace.groups(), group.id);
    lines
        .iter()
        .filter(|line| line.group.is_some_and(|id| ids.contains(&id)))
        .cloned()
        .collect()
}

fn field_value<'a>(group: &'a TraceGroup, key: &str) -> Option<&'a str> {
    group.fields.get(key).map(|value| value.trim_matches('"'))
}

fn line_field<'a>(line: &'a TraceLine, key: &str) -> Option<&'a str> {
    line.fields.get(key).map(|value| value.trim_matches('"'))
}

fn run_task(
    cx: &TestAppContext,
    task: Task<Result<AutostartStatus, AutostartError>>,
) -> Result<AutostartStatus, AutostartError> {
    cx.run_until_parked();
    task.now_or_never()
        .expect("autostart task must complete once the executor parks")
}

fn assert_no_warn_or_error(lines: &[TraceLine], records: &[DiagnosticRecord]) {
    let bad_lines: Vec<_> = lines
        .iter()
        .filter(|line| matches!(line.level, tracing::Level::WARN | tracing::Level::ERROR))
        .collect();
    assert!(
        bad_lines.is_empty(),
        "expected no WARN or ERROR tracing events, got {bad_lines:#?}"
    );
    assert!(
        records.is_empty(),
        "expected no diagnostic log records, got {records:#?}"
    );
}

fn assert_autostart_group(
    groups: &[TraceGroup],
    expected_name: &str,
    expected_extension: &str,
) -> TraceGroup {
    assert_eq!(
        groups.len(),
        1,
        "expected exactly one `{expected_name}` span, got {groups:#?}"
    );
    let group = &groups[0];
    assert_eq!(
        group.name, expected_name,
        "expected `{expected_name}` span, got {group:#?}"
    );
    assert!(
        group.entered,
        "`{expected_name}` must be entered: {group:#?}"
    );
    assert_eq!(
        group.level,
        tracing::Level::INFO,
        "`{expected_name}` must be an info_span: {group:#?}"
    );
    assert_eq!(
        field_value(group, "extension"),
        Some(expected_extension),
        "expected extension={expected_extension:?} on `{expected_name}` span: {group:#?}"
    );
    group.clone()
}

#[gpui::test]
fn autostart_operations_log_groups_fields_and_levels(cx: &mut TestAppContext) {
    let backend = AutostartBackend::memory();
    let notes = cx.update(|cx| {
        shell::set_autostart_backend(cx, backend.clone());
        Extension::new(cx, "notes").unwrap()
    });

    yard_log_capture::capture_logs(|trace| {
        let mut marks = StepMarks::now(trace);

        // 1. Read initial status: autostart-status{extension="notes"} with debug "checked" and status.
        assert_eq!(
            run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
            Ok(AutostartStatus::Disabled)
        );
        let (groups, lines, records) = marks.take(trace);
        let group = assert_autostart_group(&groups, "autostart-status", "notes");
        let in_group = lines_in_group(trace, &lines, &group);
        assert!(
            in_group.iter().any(|line| {
                line.level == tracing::Level::DEBUG
                    && line.message == "checked"
                    && line_field(line, "status")
                        .is_some_and(|s| s.eq_ignore_ascii_case("disabled"))
            }),
            "expected DEBUG `checked` with status=`disabled`/`Disabled` inside autostart-status, got {in_group:#?}"
        );
        assert_no_warn_or_error(&lines, &records);

        // 2. Enable: autostart-set{extension="notes", enabled=true} with debug "updated" and status.
        assert_eq!(
            run_task(cx, cx.read(|cx| notes.set_launch_at_login(true, cx))),
            Ok(AutostartStatus::Enabled)
        );
        let (groups, lines, records) = marks.take(trace);
        let group = assert_autostart_group(&groups, "autostart-set", "notes");
        assert_eq!(
            field_value(&group, "enabled"),
            Some("true"),
            "expected enabled=true on autostart-set span: {group:#?}"
        );
        let in_group = lines_in_group(trace, &lines, &group);
        assert!(
            in_group.iter().any(|line| {
                line.level == tracing::Level::DEBUG
                    && line.message == "updated"
                    && line_field(line, "status").is_some_and(|s| s.eq_ignore_ascii_case("enabled"))
            }),
            "expected DEBUG `updated` with status=`enabled`/`Enabled` inside autostart-set, got {in_group:#?}"
        );
        assert_no_warn_or_error(&lines, &records);

        // 3. Read enabled status: autostart-status{extension="notes"} with debug "checked" and status.
        assert_eq!(
            run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
            Ok(AutostartStatus::Enabled)
        );
        let (groups, lines, records) = marks.take(trace);
        let group = assert_autostart_group(&groups, "autostart-status", "notes");
        let in_group = lines_in_group(trace, &lines, &group);
        assert!(
            in_group.iter().any(|line| {
                line.level == tracing::Level::DEBUG
                    && line.message == "checked"
                    && line_field(line, "status").is_some_and(|s| s.eq_ignore_ascii_case("enabled"))
            }),
            "expected DEBUG `checked` with status=`enabled`/`Enabled` inside autostart-status, got {in_group:#?}"
        );
        assert_no_warn_or_error(&lines, &records);

        // 4. Disable: autostart-set{extension="notes", enabled=false} with debug "updated".
        assert_eq!(
            run_task(cx, cx.read(|cx| notes.set_launch_at_login(false, cx))),
            Ok(AutostartStatus::Disabled)
        );
        let (groups, lines, records) = marks.take(trace);
        let group = assert_autostart_group(&groups, "autostart-set", "notes");
        assert_eq!(
            field_value(&group, "enabled"),
            Some("false"),
            "expected enabled=false on autostart-set span: {group:#?}"
        );
        let in_group = lines_in_group(trace, &lines, &group);
        assert!(
            in_group.iter().any(|line| {
                line.level == tracing::Level::DEBUG
                    && line.message == "updated"
                    && line_field(line, "status")
                        .is_some_and(|s| s.eq_ignore_ascii_case("disabled"))
            }),
            "expected DEBUG `updated` with status=`disabled`/`Disabled` inside autostart-set, got {in_group:#?}"
        );
        assert_no_warn_or_error(&lines, &records);

        // 5. Refusal NotSupported: INFO "refused" with reason, no WARN/ERROR or diagnostic log.
        backend.set_status(AutostartStatus::NotSupported);
        assert_eq!(
            run_task(cx, cx.read(|cx| notes.set_launch_at_login(true, cx))),
            Err(AutostartError::NotSupported)
        );
        let (groups, lines, records) = marks.take(trace);
        let group = assert_autostart_group(&groups, "autostart-set", "notes");
        assert_eq!(
            field_value(&group, "enabled"),
            Some("true"),
            "expected enabled=true on autostart-set span: {group:#?}"
        );
        let in_group = lines_in_group(trace, &lines, &group);
        assert!(
            in_group.iter().any(|line| {
                line.level == tracing::Level::INFO
                    && line.message == "refused"
                    && line_field(line, "reason").is_some_and(|r| !r.is_empty())
            }),
            "expected INFO `refused` with reason on NotSupported, got {in_group:#?}"
        );
        assert!(
            !in_group
                .iter()
                .any(|line| line.level == tracing::Level::DEBUG && line.message == "updated"),
            "refused NotSupported must not log DEBUG `updated`, got {in_group:#?}"
        );
        assert_no_warn_or_error(&lines, &records);

        // 6. Refusal NeedsApproval: INFO "refused" with reason, no WARN/ERROR or diagnostic log.
        backend.set_status(AutostartStatus::Disabled);
        backend.fail_next(AutostartError::NeedsApproval);
        assert_eq!(
            run_task(cx, cx.read(|cx| notes.set_launch_at_login(true, cx))),
            Err(AutostartError::NeedsApproval)
        );
        let (groups, lines, records) = marks.take(trace);
        let group = assert_autostart_group(&groups, "autostart-set", "notes");
        assert_eq!(
            field_value(&group, "enabled"),
            Some("true"),
            "expected enabled=true on autostart-set span: {group:#?}"
        );
        let in_group = lines_in_group(trace, &lines, &group);
        assert!(
            in_group.iter().any(|line| {
                line.level == tracing::Level::INFO
                    && line.message == "refused"
                    && line_field(line, "reason").is_some_and(|r| !r.is_empty())
            }),
            "expected INFO `refused` with reason on NeedsApproval, got {in_group:#?}"
        );
        assert!(
            !in_group
                .iter()
                .any(|line| line.level == tracing::Level::DEBUG && line.message == "updated"),
            "refused NeedsApproval must not log DEBUG `updated`, got {in_group:#?}"
        );
        assert_no_warn_or_error(&lines, &records);

        // 7. Failed on set_launch_at_login: WARN inside autostart-set + one log::warn!, no ERROR.
        backend.fail_next(AutostartError::Failed);
        assert_eq!(
            run_task(cx, cx.read(|cx| notes.set_launch_at_login(true, cx))),
            Err(AutostartError::Failed)
        );
        let (groups, lines, records) = marks.take(trace);
        let group = assert_autostart_group(&groups, "autostart-set", "notes");
        let in_group = lines_in_group(trace, &lines, &group);
        assert!(
            in_group
                .iter()
                .any(|line| line.level == tracing::Level::WARN),
            "expected WARN inside autostart-set on Failed, got {in_group:#?}"
        );
        assert!(
            !lines.iter().any(|line| line.level == tracing::Level::ERROR),
            "Failed must not emit tracing ERROR, got {lines:#?}"
        );
        let diag_warns: Vec<_> = records
            .iter()
            .filter(|record| record.level == log::Level::Warn)
            .collect();
        let diag_errors: Vec<_> = records
            .iter()
            .filter(|record| record.level == log::Level::Error)
            .collect();
        assert_eq!(
            diag_warns.len(),
            1,
            "Failed on set_launch_at_login must emit one log::warn!, got {records:#?}"
        );
        assert!(
            diag_errors.is_empty(),
            "Failed on set_launch_at_login must not emit log::error!, got {records:#?}"
        );

        // 8. Failed on launch_at_login: WARN inside autostart-status + one log::warn!, no ERROR.
        backend.fail_next(AutostartError::Failed);
        assert_eq!(
            run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
            Err(AutostartError::Failed)
        );
        let (groups, lines, records) = marks.take(trace);
        let group = assert_autostart_group(&groups, "autostart-status", "notes");
        let in_group = lines_in_group(trace, &lines, &group);
        assert!(
            in_group
                .iter()
                .any(|line| line.level == tracing::Level::WARN),
            "expected WARN inside autostart-status on Failed, got {in_group:#?}"
        );
        assert!(
            !lines.iter().any(|line| line.level == tracing::Level::ERROR),
            "Failed must not emit tracing ERROR, got {lines:#?}"
        );
        let diag_warns: Vec<_> = records
            .iter()
            .filter(|record| record.level == log::Level::Warn)
            .collect();
        let diag_errors: Vec<_> = records
            .iter()
            .filter(|record| record.level == log::Level::Error)
            .collect();
        assert_eq!(
            diag_warns.len(),
            1,
            "Failed on launch_at_login must emit one log::warn!, got {records:#?}"
        );
        assert!(
            diag_errors.is_empty(),
            "Failed on launch_at_login must not emit log::error!, got {records:#?}"
        );

        // 9. PathMismatch on read: usual DEBUG "checked" with status, not a warning.
        backend.set_status(AutostartStatus::PathMismatch);
        assert_eq!(
            run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
            Ok(AutostartStatus::PathMismatch)
        );
        let (groups, lines, records) = marks.take(trace);
        let group = assert_autostart_group(&groups, "autostart-status", "notes");
        let in_group = lines_in_group(trace, &lines, &group);
        assert!(
            in_group.iter().any(|line| {
                line.level == tracing::Level::DEBUG
                    && line.message == "checked"
                    && line_field(line, "status")
                        .is_some_and(|s| s.eq_ignore_ascii_case("pathmismatch"))
            }),
            "expected DEBUG `checked` with status=`PathMismatch` inside autostart-status, got {in_group:#?}"
        );
        assert_no_warn_or_error(&lines, &records);

        // 10. Enable on PathMismatch: usual DEBUG "updated" with status=Enabled, not a warning.
        assert_eq!(
            run_task(cx, cx.read(|cx| notes.set_launch_at_login(true, cx))),
            Ok(AutostartStatus::Enabled)
        );
        let (groups, lines, records) = marks.take(trace);
        let group = assert_autostart_group(&groups, "autostart-set", "notes");
        assert_eq!(
            field_value(&group, "enabled"),
            Some("true"),
            "expected enabled=true on autostart-set span: {group:#?}"
        );
        let in_group = lines_in_group(trace, &lines, &group);
        assert!(
            in_group.iter().any(|line| {
                line.level == tracing::Level::DEBUG
                    && line.message == "updated"
                    && line_field(line, "status").is_some_and(|s| s.eq_ignore_ascii_case("enabled"))
            }),
            "expected DEBUG `updated` with status=`Enabled` inside autostart-set, got {in_group:#?}"
        );
        assert_no_warn_or_error(&lines, &records);

        trace.assert_absent(&["/", "\\"], "autostart logs must never hold a path");
        assert!(
            trace
                .groups()
                .iter()
                .filter(|group| group.name.starts_with("autostart-"))
                .all(|group| group.closed),
            "every autostart group must close cleanly"
        );
    });
}
