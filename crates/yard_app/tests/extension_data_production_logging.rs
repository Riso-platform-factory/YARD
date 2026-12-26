//! Production-logger tests for `documents` (#70) part D: a data folder per extension.
//!
//! Exercises `yard_shell`'s `Extension::data_dir` through `yard_log::start` and
//! `yard_log::open_files` so both the persistent diagnostic log (`sample.log`)
//! and the lifecycle trace (`lifecycle.jsonl`) — including the real
//! `log` -> `tracing` forwarding path — are verified end-to-end:
//! - first creation logs a `DEBUG` `created` line in `extension-data-dir{extension}`
//!   and a repeat request logs `DEBUG` `existing`, with no paths and zero warnings;
//! - every failure (`NotADirectory`, `Symlink`, `Io`, `NotSet`) emits exactly one
//!   diagnostic `WARN` in `sample.log` and exactly one forwarded trace `WARN` in
//!   the worker's `extension-data-dir` group with the fixed reason;
//! - both the test-scheduler path and the real production executor path
//!   (`cx.is_test() == false`) forward warnings and debug lines into the worker's
//!   `extension-data-dir` group;
//! - no planted data home name, path, `ext-<name>` folder name, symlink target,
//!   or system error text appears in `sample.log`, `lifecycle.jsonl`, or formatted
//!   `DataDirError` values, and zero `ERROR` records occur.
//!
//! Alone in this binary because `yard_log::start` installs the process-wide
//! logger and tracing subscriber once.

#[allow(dead_code)]
#[path = "../../yard_shell/tests/support/extension_data_platform.rs"]
mod platform;

use gpui::{App, TestAppContext};
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_shell::{self as shell, DataDirError, Extension};

const CANARY_DATA_HOME: &str = "canary-prod-data-home-7c4e";
const CANARY_PROD_DATA_HOME: &str = "canary-real-exec-home-4d1a";
const CANARY_SYMLINK_TARGET: &str = "canary-prod-symlink-escape-9a2f";
const CANARY_HOOK_IO_TEXT: &str = "CANARY_OS_ERR_EACCES_DATA_DIR_5B8D";

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "{prefix}-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn init_shell_base(cx: &mut App) {
    yard_settings::init(cx);
    yard_i18n::init(cx);
    yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    yard_ui::init(cx);
    shell::init(cx);
}

#[cfg(unix)]
fn create_dir_link(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
fn create_dir_link(target: &Path, link: &Path) {
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .expect("run cmd /C mklink /J");
    assert!(
        output.status.success(),
        "failed to create Windows directory junction: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

fn wait_for_file_text(path: &Path, text: &str) -> String {
    for _ in 0..300 {
        if let Ok(content) = fs::read_to_string(path)
            && content.contains(text)
        {
            return content;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("{} never contained {text:?}", path.display());
}

fn slice_between_markers<'a>(text: &'a str, start_marker: &str, end_marker: &str) -> &'a str {
    let after_start = text
        .find(start_marker)
        .map(|idx| &text[idx + start_marker.len()..])
        .unwrap_or_else(|| panic!("missing start marker {start_marker:?} in:\n{text}"));
    let end_idx = after_start
        .find(end_marker)
        .unwrap_or_else(|| panic!("missing end marker {end_marker:?} after {start_marker:?}"));
    &after_start[..end_idx]
}

fn records_between_markers(records: &[Value], start_marker: &str, end_marker: &str) -> Vec<Value> {
    let start_idx = records
        .iter()
        .position(|r| r["kind"] == "line" && r["message"] == start_marker)
        .unwrap_or_else(|| panic!("missing lifecycle start marker {start_marker:?}"));
    let end_idx = records[start_idx + 1..]
        .iter()
        .position(|r| r["kind"] == "line" && r["message"] == end_marker)
        .map(|offset| start_idx + 1 + offset)
        .unwrap_or_else(|| panic!("missing lifecycle end marker {end_marker:?}"));
    records[start_idx + 1..end_idx].to_vec()
}

fn single_data_dir_group(phase_records: &[Value], expected_ext: &str) -> u64 {
    let groups: Vec<u64> = phase_records
        .iter()
        .filter(|r| {
            r["kind"] == "group-start"
                && r["name"] == "extension-data-dir"
                && r["fields"]["extension"] == expected_ext
        })
        .map(|r| r["id"].as_u64().unwrap())
        .collect();
    assert_eq!(
        groups.len(),
        1,
        "expected exactly 1 extension-data-dir group for {expected_ext:?}: {phase_records:#?}"
    );
    let group_id = groups[0];
    assert!(
        phase_records.iter().any(|r| {
            r["kind"] == "group-end"
                && r["id"].as_u64() == Some(group_id)
                && r["outcome"] == "success"
        }),
        "expected group-end with outcome=\"success\" for extension-data-dir ({group_id}): {phase_records:#?}"
    );
    group_id
}

fn assert_success_phase(
    diagnostic_log: &str,
    records: &[Value],
    phase: &str,
    expected_ext: &str,
    expected_result: &str,
) {
    let start = format!("marker-{phase}-start");
    let end = format!("marker-{phase}-end");
    let other_result = if expected_result == "created" {
        "existing"
    } else {
        "created"
    };

    let diag = slice_between_markers(diagnostic_log, &start, &end);
    let diag_warns: Vec<&str> = diag.lines().filter(|line| line.contains("WARN")).collect();
    assert!(
        diag_warns.is_empty(),
        "unexpected diagnostic WARN in success phase {phase}:\n{diag}"
    );

    let phase_records = records_between_markers(records, &start, &end);
    let group_id = single_data_dir_group(&phase_records, expected_ext);

    let trace_warns: Vec<&Value> = phase_records
        .iter()
        .filter(|r| r["kind"] == "line" && r["level"] == "WARN")
        .collect();
    assert!(
        trace_warns.is_empty(),
        "unexpected lifecycle trace WARN in success phase {phase}: {trace_warns:#?}"
    );

    let ready_debug: Vec<&Value> = phase_records
        .iter()
        .filter(|r| {
            r["kind"] == "line"
                && r["group"].as_u64() == Some(group_id)
                && r["level"] == "DEBUG"
                && (r["fields"]["result"] == expected_result
                    || r["message"]
                        .as_str()
                        .is_some_and(|msg| msg.contains(expected_result)))
        })
        .collect();
    assert_eq!(
        ready_debug.len(),
        1,
        "expected exactly 1 DEBUG {expected_result:?} line inside {expected_ext:?} group ({group_id}) \
         in phase {phase}: {phase_records:#?}"
    );
    assert!(
        !phase_records.iter().any(|r| {
            r["kind"] == "line"
                && r["group"].as_u64() == Some(group_id)
                && r["level"] == "DEBUG"
                && (r["fields"]["result"] == other_result
                    || r["message"]
                        .as_str()
                        .is_some_and(|msg| msg.contains(other_result)))
        }),
        "unexpected DEBUG {other_result:?} line in {expected_result:?} phase {phase}: {phase_records:#?}"
    );
}

fn assert_failure_phase(
    diagnostic_log: &str,
    records: &[Value],
    phase: &str,
    expected_ext: &str,
    expected_reason: &str,
) {
    let start = format!("marker-{phase}-start");
    let end = format!("marker-{phase}-end");

    let diag = slice_between_markers(diagnostic_log, &start, &end);
    let diag_warns: Vec<&str> = diag.lines().filter(|line| line.contains("WARN")).collect();
    assert_eq!(
        diag_warns.len(),
        1,
        "expected exactly 1 diagnostic WARN in phase {phase}:\n{diag}"
    );
    assert!(
        diag_warns[0].contains(expected_reason),
        "diagnostic WARN in phase {phase} must carry fixed reason {expected_reason:?}: {}",
        diag_warns[0]
    );

    let phase_records = records_between_markers(records, &start, &end);
    let group_id = single_data_dir_group(&phase_records, expected_ext);

    let trace_warns: Vec<&Value> = phase_records
        .iter()
        .filter(|r| r["kind"] == "line" && r["level"] == "WARN")
        .collect();
    assert_eq!(
        trace_warns.len(),
        1,
        "expected exactly 1 forwarded lifecycle trace WARN in phase {phase}: {phase_records:#?}"
    );
    assert_eq!(
        trace_warns[0]["group"].as_u64(),
        Some(group_id),
        "forwarded trace WARN in phase {phase} must land in worker's extension-data-dir group \
         ({group_id}), got {:?}",
        trace_warns[0]
    );
    assert!(
        trace_warns[0]["message"]
            .as_str()
            .is_some_and(|msg| msg.contains(expected_reason)),
        "forwarded trace WARN in phase {phase} must carry fixed reason {expected_reason:?}: {:?}",
        trace_warns[0]
    );
    assert!(
        !phase_records.iter().any(|r| {
            r["kind"] == "line"
                && r["group"].as_u64() == Some(group_id)
                && r["level"] == "DEBUG"
                && matches!(r["fields"]["result"].as_str(), Some("created" | "existing"))
        }),
        "failed phase {phase} must not emit created/existing DEBUG line: {phase_records:#?}"
    );
}

#[ctor::ctor(unsafe)]
fn init_production_logger() {
    // SAFETY: runs before main and before any test or background worker starts.
    unsafe {
        std::env::set_var("SAMPLE_LIFECYCLE", "trace");
        std::env::set_var("SAMPLE_LOG", "trace");
    }
    yard_log::start(yard_product::Product {
        name: "sample",
        version: "9.9.9",
        identifier: "com.example.sample",
    });
}

#[gpui::test]
async fn extension_data_dir_production_forwarding_debug_results_and_privacy(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    // Keep the log directory outside the canary data-home tree so `yard_log::open_files`
    // does not include the canary data-home name in its own path log.
    let logs_root = TempDir::new("yard-ext-data-prod-logs");
    let logs = logs_root.path().join("logs");

    yard_log::open_files(&logs);
    yard_log::startup_finished();

    let canary_root = TempDir::new("yard-ext-data-prod-data");
    let home = canary_root.path().join(CANARY_DATA_HOME);
    let data_root = yard_paths::Paths::under(&home).data_dir().to_path_buf();
    let extensions_root = data_root.join("extensions");
    let symlink_target = canary_root.path().join(CANARY_SYMLINK_TARGET);
    fs::create_dir(&symlink_target).unwrap();

    let denied_attempts = Arc::new(AtomicUsize::new(0));
    let mut debug_outputs = Vec::new();

    let app = cx.new_app();
    let (notes, blocked, linked, denied) = app.update(|cx| {
        init_shell_base(cx);
        shell::set_data_dir(cx, data_root.clone());
        let denied_attempts = denied_attempts.clone();
        shell::set_data_dir_hook_for_tests(cx, move |target| {
            if target.file_name().and_then(|n| n.to_str()) == Some("ext-denied")
                && denied_attempts.fetch_add(1, Ordering::SeqCst) == 0
            {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    CANARY_HOOK_IO_TEXT,
                ));
            }
            Ok(())
        });
        (
            Extension::new(cx, "notes").unwrap(),
            Extension::new(cx, "blocked").unwrap(),
            Extension::new(cx, "linked").unwrap(),
            Extension::new(cx, "denied").unwrap(),
        )
    });
    assert!(
        !data_root.exists(),
        "set_data_dir must leave <data> absent right after setup"
    );

    // Phase 1: first request logs DEBUG `created`.
    log::info!("marker-phase-1-created-start");
    let notes_dir = app.update(|cx| notes.data_dir(cx)).await.unwrap();
    assert_eq!(notes_dir, extensions_root.join("ext-notes"));
    log::info!("marker-phase-1-created-end");

    // Phase 2: repeat request logs DEBUG `existing`.
    log::info!("marker-phase-2-existing-start");
    let notes_again = app.update(|cx| notes.data_dir(cx)).await.unwrap();
    assert_eq!(notes_again, notes_dir);
    log::info!("marker-phase-2-existing-end");

    // Phase 3: NotADirectory -> 1 diagnostic WARN + 1 forwarded trace WARN in group.
    fs::write(extensions_root.join("ext-blocked"), b"regular-file-blocker").unwrap();
    log::info!("marker-phase-3-not-a-dir-start");
    let blocked_err = app.update(|cx| blocked.data_dir(cx)).await.unwrap_err();
    assert_eq!(blocked_err, DataDirError::NotADirectory);
    debug_outputs.push(format!("{blocked_err:?} / {blocked_err}"));
    log::info!("marker-phase-3-not-a-dir-end");

    // Phase 4: Symlink -> 1 diagnostic WARN + 1 forwarded trace WARN in group.
    create_dir_link(&symlink_target, &extensions_root.join("ext-linked"));
    log::info!("marker-phase-4-symlink-start");
    let linked_err = app.update(|cx| linked.data_dir(cx)).await.unwrap_err();
    assert_eq!(linked_err, DataDirError::Symlink);
    debug_outputs.push(format!("{linked_err:?} / {linked_err}"));
    log::info!("marker-phase-4-symlink-end");

    // Phase 5: Io(PermissionDenied) with planted OS error text -> 1 diagnostic WARN + 1 trace WARN,
    // then Phase 5b retry succeeds with DEBUG `created`.
    log::info!("marker-phase-5-io-start");
    let denied_err = app.update(|cx| denied.data_dir(cx)).await.unwrap_err();
    assert_eq!(
        denied_err,
        DataDirError::Io(io::ErrorKind::PermissionDenied)
    );
    debug_outputs.push(format!("{denied_err:?} / {denied_err}"));
    log::info!("marker-phase-5-io-end");

    log::info!("marker-phase-5b-retry-start");
    let denied_dir = app.update(|cx| denied.data_dir(cx)).await.unwrap();
    assert_eq!(denied_dir, extensions_root.join("ext-denied"));
    log::info!("marker-phase-5b-retry-end");

    app.quit();
    app.run_until_parked();

    // Phase 6: NotSet -> 1 diagnostic WARN + 1 forwarded trace WARN in group.
    let unset_app = cx.new_app();
    let unset = unset_app.update(|cx| {
        init_shell_base(cx);
        Extension::new(cx, "unset").unwrap()
    });
    log::info!("marker-phase-6-not-set-start");
    let unset_err = unset_app.update(|cx| unset.data_dir(cx)).await.unwrap_err();
    assert_eq!(unset_err, DataDirError::NotSet);
    debug_outputs.push(format!("{unset_err:?} / {unset_err}"));
    log::info!("marker-phase-6-not-set-end");
    unset_app.quit();
    unset_app.run_until_parked();

    // Phase 7: real production executor (`cx.is_test() == false`) running on a real worker thread.
    let prod_home = canary_root.path().join(CANARY_PROD_DATA_HOME);
    let prod_data_root = yard_paths::Paths::under(&prod_home)
        .data_dir()
        .to_path_buf();
    let prod_extensions = prod_data_root.join("extensions");
    let prod_notes_expected = prod_extensions.join("ext-prod-notes");
    let prod_data_root_in_app = prod_data_root.clone();
    let prod_extensions_in_app = prod_extensions.clone();
    let prod_notes_in_app = prod_notes_expected.clone();

    let worker_runs = platform::run_with_real_worker(
        Some(prod_notes_expected.clone()),
        false,
        move |cx, control| {
            init_shell_base(cx);
            shell::set_data_dir(cx, prod_data_root_in_app.clone());
            let prod_notes = Extension::new(cx, "prod-notes").unwrap();
            let prod_blocked = Extension::new(cx, "prod-blocked").unwrap();
            assert!(
                !prod_data_root_in_app.exists(),
                "set_data_dir must leave <data> absent on the production executor"
            );

            cx.spawn(async move |cx| {
                log::info!("marker-phase-7a-prod-created-start");
                let first = cx.update(|cx| prod_notes.data_dir(cx)).await.unwrap();
                assert_eq!(first, prod_notes_in_app);
                log::info!("marker-phase-7a-prod-created-end");

                log::info!("marker-phase-7b-prod-existing-start");
                let second = cx.update(|cx| prod_notes.data_dir(cx)).await.unwrap();
                assert_eq!(second, prod_notes_in_app);
                log::info!("marker-phase-7b-prod-existing-end");

                fs::write(
                    prod_extensions_in_app.join("ext-prod-blocked"),
                    b"prod-file-blocker",
                )
                .unwrap();
                log::info!("marker-phase-7c-prod-not-a-dir-start");
                let err = cx.update(|cx| prod_blocked.data_dir(cx)).await.unwrap_err();
                assert_eq!(err, DataDirError::NotADirectory);
                log::info!("marker-phase-7c-prod-not-a-dir-end");

                control.finish();
            })
            .detach();
        },
    );

    let ui_thread = thread::current().id();
    assert!(
        worker_runs.len() >= 3
            && worker_runs
                .iter()
                .all(|run| run.thread_id != ui_thread && !run.is_main_thread),
        "production executor work must run on a real worker thread distinct from UI ({ui_thread:?}): {worker_runs:#?}"
    );

    log::info!("marker-all-done");
    log::logger().flush();

    let diagnostic_log = wait_for_file_text(&logs.join("sample.log"), "marker-all-done");
    let lifecycle_text = wait_for_file_text(&logs.join("lifecycle.jsonl"), "marker-all-done");
    let records: Vec<Value> = lifecycle_text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();

    assert_success_phase(
        &diagnostic_log,
        &records,
        "phase-1-created",
        "notes",
        "created",
    );
    assert_success_phase(
        &diagnostic_log,
        &records,
        "phase-2-existing",
        "notes",
        "existing",
    );
    assert_failure_phase(
        &diagnostic_log,
        &records,
        "phase-3-not-a-dir",
        "blocked",
        "not-a-directory",
    );
    assert_failure_phase(
        &diagnostic_log,
        &records,
        "phase-4-symlink",
        "linked",
        "symlink",
    );
    assert_failure_phase(
        &diagnostic_log,
        &records,
        "phase-5-io",
        "denied",
        "io-error",
    );
    assert_success_phase(
        &diagnostic_log,
        &records,
        "phase-5b-retry",
        "denied",
        "created",
    );
    assert_failure_phase(
        &diagnostic_log,
        &records,
        "phase-6-not-set",
        "unset",
        "not-set",
    );
    assert_success_phase(
        &diagnostic_log,
        &records,
        "phase-7a-prod-created",
        "prod-notes",
        "created",
    );
    assert_success_phase(
        &diagnostic_log,
        &records,
        "phase-7b-prod-existing",
        "prod-notes",
        "existing",
    );
    assert_failure_phase(
        &diagnostic_log,
        &records,
        "phase-7c-prod-not-a-dir",
        "prod-blocked",
        "not-a-directory",
    );

    // Zero ERROR records anywhere in either sink.
    assert!(
        !diagnostic_log.lines().any(|line| line.contains("ERROR")),
        "unexpected ERROR line in diagnostic log:\n{diagnostic_log}"
    );
    assert!(
        !records
            .iter()
            .any(|r| r["kind"] == "line" && r["level"] == "ERROR"),
        "unexpected ERROR line in lifecycle trace:\n{lifecycle_text}"
    );

    // Privacy: no planted data home, path, folder name, symlink target, or system error text
    // in either log sink or formatted errors.
    let home_str = home.display().to_string();
    let prod_home_str = prod_home.display().to_string();
    let data_root_str = data_root.display().to_string();
    let prod_data_root_str = prod_data_root.display().to_string();
    let extensions_root_str = extensions_root.display().to_string();
    let notes_dir_str = notes_dir.display().to_string();
    let symlink_target_str = symlink_target.display().to_string();
    let formatted_errors = debug_outputs.join("\n");

    for secret in [
        CANARY_DATA_HOME,
        CANARY_PROD_DATA_HOME,
        CANARY_SYMLINK_TARGET,
        CANARY_HOOK_IO_TEXT,
        "ext-notes",
        "ext-blocked",
        "ext-linked",
        "ext-denied",
        "ext-unset",
        "ext-prod-notes",
        "ext-prod-blocked",
        home_str.as_str(),
        prod_home_str.as_str(),
        data_root_str.as_str(),
        prod_data_root_str.as_str(),
        extensions_root_str.as_str(),
        notes_dir_str.as_str(),
        symlink_target_str.as_str(),
    ] {
        assert!(
            !diagnostic_log.contains(secret),
            "secret {secret:?} leaked into diagnostic log:\n{diagnostic_log}"
        );
        assert!(
            !lifecycle_text.contains(secret),
            "secret {secret:?} leaked into lifecycle trace:\n{lifecycle_text}"
        );
        assert!(
            !formatted_errors.contains(secret),
            "secret {secret:?} leaked into DataDirError Debug/Display:\n{formatted_errors}"
        );
    }
}
