//! Dedicated logging and privacy integration tests for `examples/pocket_tasks`.
//!
//! Runs in its own test binary using `yard_test::capture_logs_on_all_threads`
//! so every tracing span/event on the UI thread and every diagnostic `log`
//! record from every thread (including the `yard-data` worker thread) is
//! checked without parallel callsite-cache interference.
//!
//! Contract (`docs/src/development/builder-guides.md`, "Logging"):
//! - Lifecycle groups (at `INFO`), each ending with an exact `DEBUG` result line:
//!   - `pocket-tasks-load` (`DEBUG "loaded tasks"` with `count`)
//!   - `pocket-tasks-add` (`DEBUG "saved task changes"` with `affected = 1`, or
//!     `WARN "could not save task changes"` + `DEBUG "task write failed"`)
//!   - `pocket-tasks-toggle{done}` (`DEBUG "saved task changes"` with `affected = 1`)
//!   - `pocket-tasks-delete` (`DEBUG "saved task changes"` with `affected = 1`)
//!   - `pocket-tasks-clear-done{count}` (`DEBUG "saved task changes"` with `affected`)
//! - A failed write logs a `WARN` with fixed reason `"could not save task changes"` in
//!   both the failing operation's lifecycle group and the diagnostic `log` stream
//!   (target starting with `"pocket_tasks_extension"`), and no `ERROR`.
//! - No task title appears in any trace group, trace line, field, or
//!   diagnostic log record.

#[allow(dead_code)]
mod support;

use support::{RunningApp, SEL_ADD, SEL_STATUS};
use tempfile::TempDir;
use yard_test::{Trace, TraceGroup, capture_logs_on_all_threads};

const WARN_SAVE_REASON: &str = "could not save task changes";
const EXTENSION_LOG_TARGET_PREFIX: &str = "pocket_tasks_extension";

fn groups_named(trace: &Trace, name: &str) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == name)
        .collect()
}

fn group_has_debug_message(trace: &Trace, group: &TraceGroup, message: &str) -> bool {
    trace
        .lines_in(group)
        .iter()
        .any(|line| line.level == tracing::Level::DEBUG && line.message == message)
}

fn nth_group_has_debug_message(trace: &Trace, name: &str, index: usize, message: &str) -> bool {
    groups_named(trace, name)
        .get(index)
        .is_some_and(|group| group_has_debug_message(trace, group, message))
}

fn assert_load_result(trace: &Trace, group: &TraceGroup, expected_count: &str) {
    assert_eq!(
        group.level,
        tracing::Level::INFO,
        "lifecycle group {:?} must be at INFO level: {group:#?}",
        group.name
    );
    let lines = trace.lines_in(group);
    assert!(
        lines.iter().any(|line| {
            line.level == tracing::Level::DEBUG
                && line.message == "loaded tasks"
                && line.fields.get("count").map(String::as_str) == Some(expected_count)
        }),
        "pocket-tasks-load must emit DEBUG \"loaded tasks\" with count={expected_count}; lines={lines:#?}"
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.level == tracing::Level::WARN || line.message == "task load failed"),
        "successful pocket-tasks-load must not emit WARN or failure result; lines={lines:#?}"
    );
}

fn assert_write_saved(trace: &Trace, group: &TraceGroup, expected_affected: &str) {
    assert_eq!(
        group.level,
        tracing::Level::INFO,
        "lifecycle group {:?} must be at INFO level: {group:#?}",
        group.name
    );
    let lines = trace.lines_in(group);
    assert!(
        lines.iter().any(|line| {
            line.level == tracing::Level::DEBUG
                && line.message == "saved task changes"
                && line.fields.get("affected").map(String::as_str) == Some(expected_affected)
        }),
        "lifecycle group {:?} must emit DEBUG \"saved task changes\" with affected={expected_affected}; lines={lines:#?}",
        group.name
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.level == tracing::Level::WARN || line.message == "task write failed"),
        "successful write group {:?} must not emit WARN or \"task write failed\"; lines={lines:#?}",
        group.name
    );
}

fn assert_write_failed_in_both_logs(trace: &Trace, group: &TraceGroup, records_before: usize) {
    assert_eq!(
        group.level,
        tracing::Level::INFO,
        "failed lifecycle group {:?} must be at INFO level: {group:#?}",
        group.name
    );
    let lines = trace.lines_in(group);
    assert!(
        lines
            .iter()
            .any(|line| line.level == tracing::Level::WARN && line.message == WARN_SAVE_REASON),
        "failed write group {:?} must emit lifecycle WARN {WARN_SAVE_REASON:?}; lines={lines:#?}",
        group.name
    );
    assert!(
        lines
            .iter()
            .any(|line| line.level == tracing::Level::DEBUG && line.message == "task write failed"),
        "failed write group {:?} must emit DEBUG \"task write failed\"; lines={lines:#?}",
        group.name
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.message == "saved task changes"),
        "failed write group {:?} must not emit \"saved task changes\"; lines={lines:#?}",
        group.name
    );

    let diagnostic_warns: Vec<_> = trace
        .records()
        .into_iter()
        .skip(records_before)
        .filter(|record| record.level == log::Level::Warn)
        .collect();
    assert!(
        diagnostic_warns.iter().any(|record| {
            record.target.starts_with(EXTENSION_LOG_TARGET_PREFIX)
                && record.message == WARN_SAVE_REASON
        }),
        "failed write must independently emit a diagnostic log WARN from {EXTENSION_LOG_TARGET_PREFIX:?} with exact reason {WARN_SAVE_REASON:?}; diagnostic_warns={diagnostic_warns:#?}"
    );
}

fn assert_no_planted_titles_in_logs(trace: &Trace, planted: &[&str]) {
    for group in trace.groups() {
        for &secret in planted {
            assert!(
                !group.name.contains(secret) && !group.target.contains(secret),
                "planted title {secret:?} leaked into trace group metadata: {group:#?}"
            );
            for (key, value) in &group.fields {
                assert!(
                    !key.contains(secret) && !value.contains(secret),
                    "planted title {secret:?} leaked into trace group field {key:?}: {group:#?}"
                );
            }
        }
    }

    for line in trace.lines() {
        for &secret in planted {
            assert!(
                !line.target.contains(secret) && !line.message.contains(secret),
                "planted title {secret:?} leaked into trace line: {line:#?}"
            );
            for (key, value) in &line.fields {
                assert!(
                    !key.contains(secret) && !value.contains(secret),
                    "planted title {secret:?} leaked into trace line field {key:?}: {line:#?}"
                );
            }
        }
    }

    for record in trace.records() {
        for &secret in planted {
            assert!(
                !record.target.contains(secret) && !record.message.contains(secret),
                "planted title {secret:?} leaked into diagnostic log record: {record:#?}"
            );
        }
    }
}

#[test]
fn logging_groups_fields_debug_results_failed_write_warn_and_no_leaked_titles() {
    const TITLE_ONE: &str = "secret-title-7Q";
    const TITLE_TWO: &str = "secret-title-8R";
    const TITLE_FAIL: &str = "secret-title-9S";
    const TITLE_DRAFT: &str = "secret-title-0D";
    const PLANTED: &[&str] = &[TITLE_ONE, TITLE_TWO, TITLE_FAIL, TITLE_DRAFT];

    capture_logs_on_all_threads(|trace| {
        let mut app = RunningApp::boot();

        // 1. Initial load: `pocket-tasks-load` with exact DEBUG "loaded tasks" and count = 0.
        app.wait_until(
            "pocket-tasks-load finishes with loaded tasks result",
            |_| nth_group_has_debug_message(trace, "pocket-tasks-load", 0, "loaded tasks"),
        );
        let load_group = groups_named(trace, "pocket-tasks-load")
            .into_iter()
            .next()
            .expect("pocket-tasks-load group emitted on startup");
        assert_load_result(trace, &load_group, "0");

        // 2. Add via button and enter: `pocket-tasks-add` with exact DEBUG "saved task changes" (affected=1).
        app.add_by_button(TITLE_ONE);
        app.wait_until("first pocket-tasks-add finishes", |_| {
            nth_group_has_debug_message(trace, "pocket-tasks-add", 0, "saved task changes")
        });
        app.add_by_enter(TITLE_TWO);
        app.wait_until("second pocket-tasks-add finishes", |_| {
            nth_group_has_debug_message(trace, "pocket-tasks-add", 1, "saved task changes")
        });
        let add_groups = groups_named(trace, "pocket-tasks-add");
        assert_eq!(
            add_groups.len(),
            2,
            "expected two pocket-tasks-add groups, got {add_groups:#?}"
        );
        assert_write_saved(trace, &add_groups[0], "1");
        assert_write_saved(trace, &add_groups[1], "1");

        // 3. Toggle done and back to open: `pocket-tasks-toggle{done}` with true then false.
        app.toggle_row_and_wait(0, TITLE_ONE, true);
        app.wait_until("first pocket-tasks-toggle finishes", |_| {
            nth_group_has_debug_message(trace, "pocket-tasks-toggle", 0, "saved task changes")
        });
        app.toggle_row_and_wait(0, TITLE_ONE, false);
        app.wait_until("second pocket-tasks-toggle finishes", |_| {
            nth_group_has_debug_message(trace, "pocket-tasks-toggle", 1, "saved task changes")
        });
        let toggle_groups = groups_named(trace, "pocket-tasks-toggle");
        assert_eq!(
            toggle_groups.len(),
            2,
            "expected two pocket-tasks-toggle groups, got {toggle_groups:#?}"
        );
        assert_write_saved(trace, &toggle_groups[0], "1");
        assert_eq!(
            toggle_groups[0].fields.get("done").map(String::as_str),
            Some("true"),
            "marking done must log done=true: {:#?}",
            toggle_groups[0]
        );
        assert_write_saved(trace, &toggle_groups[1], "1");
        assert_eq!(
            toggle_groups[1].fields.get("done").map(String::as_str),
            Some("false"),
            "marking open must log done=false: {:#?}",
            toggle_groups[1]
        );

        // 4. Mark TITLE_ONE done again and clear done: `pocket-tasks-clear-done{count}` with count=1.
        app.toggle_row_and_wait(0, TITLE_ONE, true);
        app.wait_until("third pocket-tasks-toggle finishes", |_| {
            nth_group_has_debug_message(trace, "pocket-tasks-toggle", 2, "saved task changes")
        });
        app.clear_done_and_wait(1);
        app.wait_until("pocket-tasks-clear-done finishes", |_| {
            nth_group_has_debug_message(trace, "pocket-tasks-clear-done", 0, "saved task changes")
        });
        let clear_group = groups_named(trace, "pocket-tasks-clear-done")
            .into_iter()
            .next()
            .expect("pocket-tasks-clear-done group emitted");
        assert_write_saved(trace, &clear_group, "1");
        assert_eq!(
            clear_group.fields.get("count").map(String::as_str),
            Some("1"),
            "clearing one done task must record count=1: {clear_group:#?}"
        );

        // 5. Delete remaining task: `pocket-tasks-delete` with exact DEBUG "saved task changes" (affected=1).
        app.delete_row_and_wait(0, TITLE_TWO);
        app.wait_until("pocket-tasks-delete finishes", |_| {
            nth_group_has_debug_message(trace, "pocket-tasks-delete", 0, "saved task changes")
        });
        let delete_group = groups_named(trace, "pocket-tasks-delete")
            .into_iter()
            .next()
            .expect("pocket-tasks-delete group emitted");
        assert_write_saved(trace, &delete_group, "1");

        // 6. Failed write: logs exact fixed WARN reason in both the originating group and diagnostic log,
        // plus DEBUG "task write failed", and no ERROR.
        let records_before_fail = trace.records().len();
        app.install_fail_insert_trigger();
        app.type_input(TITLE_FAIL);
        app.click(SEL_ADD);
        app.wait_until(
            "failed pocket-tasks-add shows status and logs failure",
            |app| {
                app.try_bounds(SEL_STATUS).is_some()
                    && nth_group_has_debug_message(
                        trace,
                        "pocket-tasks-add",
                        2,
                        "task write failed",
                    )
            },
        );
        let failed_add_group = groups_named(trace, "pocket-tasks-add")
            .into_iter()
            .nth(2)
            .expect("third pocket-tasks-add group emitted for failed write");
        assert_write_failed_in_both_logs(trace, &failed_add_group, records_before_fail);

        // 7. Unsaved draft + close guard must not leak the draft title either.
        app.clear_input();
        app.type_input(TITLE_DRAFT);
        app.request_close();
        assert!(app.cx.has_pending_prompt());
        app.answer_prompt("Keep Draft");
        app.request_close();
        app.answer_prompt("Discard");

        app.quit_cleanly();

        trace.assert_no_errors();
        assert_no_planted_titles_in_logs(trace, PLANTED);
    });
}

#[test]
fn load_logs_persisted_count_and_omits_loaded_titles() {
    const PERSISTED_ONE: &str = "secret-title-6P";
    const PERSISTED_TWO: &str = "secret-title-5N";
    const PLANTED: &[&str] = &[PERSISTED_ONE, PERSISTED_TWO];

    capture_logs_on_all_threads(|trace| {
        let home = TempDir::new().expect("create shared home directory");

        {
            let mut first = RunningApp::boot_on_home(&home);
            first.add_by_button(PERSISTED_ONE);
            first.add_by_enter(PERSISTED_TWO);
            first.quit_cleanly();
        }

        let loads_before = groups_named(trace, "pocket-tasks-load").len();
        {
            let mut second = RunningApp::boot_on_home(&home);
            second.wait_until("second session pocket-tasks-load finishes", |_| {
                nth_group_has_debug_message(
                    trace,
                    "pocket-tasks-load",
                    loads_before,
                    "loaded tasks",
                )
            });

            let load_group = groups_named(trace, "pocket-tasks-load")
                .into_iter()
                .nth(loads_before)
                .expect("second session pocket-tasks-load group");
            assert_load_result(trace, &load_group, "2");

            second.quit_cleanly();
        }

        trace.assert_no_errors();
        assert_no_planted_titles_in_logs(trace, PLANTED);
    });
}

#[test]
fn queued_toggles_and_failed_write_retry_log_exact_results_without_leaking_titles() {
    const QUEUED_TITLE: &str = "secret-title-4M";
    const RETRY_TITLE: &str = "secret-title-3K";
    const PLANTED: &[&str] = &[QUEUED_TITLE, RETRY_TITLE];

    capture_logs_on_all_threads(|trace| {
        let mut app = RunningApp::boot();
        app.add_by_button(QUEUED_TITLE);
        app.wait_until("initial add logged", |_| {
            nth_group_has_debug_message(trace, "pocket-tasks-add", 0, "saved task changes")
        });

        // Two overlapping toggles while locked log done=true then done=false, each saved.
        {
            let lock = app.hold_write_lock();
            app.toggle_row(0);
            app.toggle_row(0);
            lock.release();
        }
        app.wait_until("both queued toggles logged", |_| {
            nth_group_has_debug_message(trace, "pocket-tasks-toggle", 0, "saved task changes")
                && nth_group_has_debug_message(
                    trace,
                    "pocket-tasks-toggle",
                    1,
                    "saved task changes",
                )
        });
        let toggles = groups_named(trace, "pocket-tasks-toggle");
        assert_eq!(toggles.len(), 2);
        assert_eq!(
            toggles[0].fields.get("done").map(String::as_str),
            Some("true")
        );
        assert_write_saved(trace, &toggles[0], "1");
        assert_eq!(
            toggles[1].fields.get("done").map(String::as_str),
            Some("false")
        );
        assert_write_saved(trace, &toggles[1], "1");

        // Failed add logs exact WARN in both streams, then retry logs exact success with no WARN.
        let records_before_fail = trace.records().len();
        app.install_fail_insert_trigger();
        app.type_input(RETRY_TITLE);
        app.click(SEL_ADD);
        app.wait_until("failed add logged", |app| {
            app.try_bounds(SEL_STATUS).is_some()
                && nth_group_has_debug_message(trace, "pocket-tasks-add", 1, "task write failed")
        });
        let failed_add = groups_named(trace, "pocket-tasks-add")
            .into_iter()
            .nth(1)
            .expect("failed pocket-tasks-add group");
        assert_write_failed_in_both_logs(trace, &failed_add, records_before_fail);

        app.remove_fail_insert_trigger();
        app.click(SEL_ADD);
        app.wait_until("retried add logged", |app| {
            app.db_tasks().len() == 2
                && app.try_bounds(SEL_STATUS).is_none()
                && nth_group_has_debug_message(trace, "pocket-tasks-add", 2, "saved task changes")
        });
        let retried_add = groups_named(trace, "pocket-tasks-add")
            .into_iter()
            .nth(2)
            .expect("retried pocket-tasks-add group");
        assert_write_saved(trace, &retried_add, "1");

        app.quit_cleanly();

        trace.assert_no_errors();
        assert_no_planted_titles_in_logs(trace, PLANTED);
    });
}
