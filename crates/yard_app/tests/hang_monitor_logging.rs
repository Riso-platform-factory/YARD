//! `yard_log::start_hang_monitor` starts the hang monitor inside a `hang-monitor` group
//! with a `DEBUG` line carrying `threshold_ms` and `frame_budget_ms`.

use gpui::TestAppContext;

yard_log_capture::install_before_main!();

fn has_absolute_path(text: &str) -> bool {
    text.starts_with('/')
        || text.contains(":\\")
        || text.contains("/Users/")
        || text.contains("/home/")
}

#[gpui::test]
fn start_hang_monitor_opens_hang_monitor_group_with_debug_thresholds(cx: &mut TestAppContext) {
    // GPUI waits for the real HangDetection thread to acknowledge its final flush at shutdown.
    cx.executor().allow_parking();
    yard_log_capture::capture_logs(|trace| {
        cx.update(yard_log::start_hang_monitor);

        let groups = trace.groups();
        let group = groups
            .iter()
            .find(|group| group.name == "hang-monitor")
            .unwrap_or_else(|| panic!("expected a hang-monitor group, got: {groups:#?}"));
        assert_eq!(
            group.level,
            tracing::Level::INFO,
            "hang-monitor group must be at INFO"
        );

        let lines = trace.lines();
        let debug_line = lines
            .iter()
            .find(|line| {
                line.group == Some(group.id)
                    && line.level == tracing::Level::DEBUG
                    && line.fields.contains_key("threshold_ms")
                    && line.fields.contains_key("frame_budget_ms")
            })
            .unwrap_or_else(|| {
                panic!(
                    "expected a DEBUG line inside hang-monitor with threshold_ms and frame_budget_ms, got: {lines:#?}"
                )
            });

        let expected_threshold = if cfg!(debug_assertions) {
            "5000"
        } else {
            "100"
        };
        let expected_budget = if cfg!(debug_assertions) { "100" } else { "16" };
        let threshold = debug_line.fields["threshold_ms"].as_str();
        let budget = debug_line.fields["frame_budget_ms"].as_str();
        assert!(
            threshold.contains(expected_threshold),
            "unexpected threshold_ms={threshold:?} in {debug_line:?}"
        );
        assert!(
            budget.contains(expected_budget),
            "unexpected frame_budget_ms={budget:?} in {debug_line:?}"
        );

        for group in &groups {
            assert!(
                !has_absolute_path(&group.name),
                "absolute path in group {:?}",
                group.name
            );
            for (k, v) in &group.fields {
                assert!(
                    !has_absolute_path(v),
                    "absolute path in group field {k}={v:?}"
                );
            }
        }
        for line in &lines {
            assert!(
                !matches!(line.level, tracing::Level::ERROR | tracing::Level::WARN),
                "hang-monitor start must not log WARN or ERROR: {line:?}"
            );
            assert!(
                !has_absolute_path(&line.message),
                "absolute path in line message {:?}",
                line.message
            );
            for (k, v) in &line.fields {
                assert!(
                    !has_absolute_path(v),
                    "absolute path in line field {k}={v:?}"
                );
            }
        }

        let issues: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| {
                record.target.starts_with("yard")
                    && matches!(record.level, log::Level::Error | log::Level::Warn)
            })
            .collect();
        assert!(
            issues.is_empty(),
            "hang-monitor start emitted diagnostic WARN/ERROR: {issues:#?}"
        );
    });
}
