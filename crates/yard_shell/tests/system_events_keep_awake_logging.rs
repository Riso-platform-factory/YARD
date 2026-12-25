//! Lifecycle trace and diagnostic log tests for `yard_shell/system_events`
//! keep-awake (#71 part B).
//!
//! Alone in this binary: uses `yard_test::capture_logs_on_all_threads` so no
//! other test can race on tracing's callsite interest cache or the process-wide
//! diagnostic logger. Designed to pass reliably across 20 consecutive runs.

#[path = "support/all_threads_lock.rs"]
mod all_threads_lock;

use futures::FutureExt as _;
use gpui::TestAppContext;
use tracing::Level;
use yard_shell::{
    self as shell, Extension, FakeKeepAwakeMode, KeepAwakeError, NativeDetails, SystemEventsBackend,
};
use yard_test::{Trace, TraceGroup, capture_logs_on_all_threads};

yard_test::install_before_main!();

const CANARY_REASON_HELD: &str = "CANARY_REASON_HELD_9f3a Exporting client invoice";
const CANARY_REASON_SECOND: &str = "CANARY_REASON_SECOND_4b1c Syncing private vault";
const CANARY_REASON_UNICODE: &str = "CANARY_REASON_JP_6d0a 秘密のプロジェクトを書き出しています";
const CANARY_REASON_UNAVAILABLE: &str = "CANARY_REASON_UNAVAILABLE_7d2e Rendering secret draft";
const CANARY_REASON_REFUSED: &str = "CANARY_REASON_REFUSED_2e8a Archiving private folder";
const CANARY_REASON_CANCELLED: &str = "CANARY_REASON_CANCELLED_5c9d Uploading personal backup";
const CANARY_REASON_CTRL_TAG: &str = "CANARY_REASON_CTRL_1a4b";
const CANARY_REASON_INVALID_CTRL: &str = "CANARY_REASON_CTRL_1a4b\nsecret line";
const CANARY_REASON_OVERLONG_TAG: &str = "CANARY_REASON_OVERLONG_8e6f";
const CANARY_REASON_POST_QUIT: &str = "CANARY_REASON_POST_QUIT_3f7c Closing private workspace";
const CANARY_NATIVE_ERROR: &str = "IOReturn(0xe00002bc): CANARY_KEEP_AWAKE_ERR_44ab";

const ALL_CANARIES: [&str; 11] = [
    "CANARY_REASON_HELD_9f3a",
    "CANARY_REASON_SECOND_4b1c",
    "CANARY_REASON_JP_6d0a",
    "秘密のプロジェクト",
    "CANARY_REASON_UNAVAILABLE_7d2e",
    "CANARY_REASON_REFUSED_2e8a",
    "CANARY_REASON_CANCELLED_5c9d",
    CANARY_REASON_CTRL_TAG,
    CANARY_REASON_OVERLONG_TAG,
    "CANARY_REASON_POST_QUIT_3f7c",
    "CANARY_KEEP_AWAKE_ERR_44ab",
];

fn resolve<F: Future + Unpin>(request: F, cx: &mut TestAppContext) -> F::Output {
    cx.run_until_parked();
    request
        .now_or_never()
        .expect("keep-awake request should resolve once parked")
}

fn request_groups(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == "system-keep-awake-request")
        .collect()
}

fn release_groups(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == "system-keep-awake-release")
        .collect()
}

fn assert_request_result(
    trace: &Trace,
    group: &TraceGroup,
    expected_extension: &str,
    expected_result: &str,
) {
    assert_eq!(group.name, "system-keep-awake-request");
    assert_eq!(group.level, Level::INFO);
    assert_eq!(
        group.fields.get("extension").map(String::as_str),
        Some(expected_extension),
        "system-keep-awake-request must carry extension={expected_extension:?}: {group:#?}"
    );
    assert_eq!(
        group.fields.len(),
        1,
        "system-keep-awake-request must carry only the extension field: {group:#?}"
    );

    let lines = trace.lines_in(group);
    let last = lines
        .last()
        .expect("system-keep-awake-request must end with a debug result line");
    assert_eq!(
        last.level,
        Level::DEBUG,
        "terminal result line must be at DEBUG level: {lines:#?}"
    );
    assert_eq!(
        last.fields.get("result").map(String::as_str),
        Some(expected_result),
        "terminal result line must carry result={expected_result:?}: {lines:#?}"
    );
    let result_lines: Vec<_> = lines
        .iter()
        .filter(|line| line.fields.contains_key("result"))
        .collect();
    assert_eq!(
        result_lines.len(),
        1,
        "system-keep-awake-request must log exactly one result line: {lines:#?}"
    );
}

fn assert_release_group(group: &TraceGroup, expected_extension: &str) {
    assert_eq!(group.name, "system-keep-awake-release");
    assert_eq!(group.level, Level::INFO);
    assert_eq!(
        group.fields.get("extension").map(String::as_str),
        Some(expected_extension),
        "system-keep-awake-release must carry extension={expected_extension:?}: {group:#?}"
    );
    assert_eq!(
        group.fields.len(),
        1,
        "system-keep-awake-release must carry only the extension field: {group:#?}"
    );
}

fn assert_no_canaries(trace: &Trace, extra_formatted: &str) {
    let dump = format!(
        "{:?} {:?} {:?} {extra_formatted}",
        trace.groups(),
        trace.lines(),
        trace.records(),
    );
    for canary in ALL_CANARIES {
        assert!(
            !dump.contains(canary),
            "planted reason or native error {canary:?} leaked into logs or Debug output:\n{dump}"
        );
    }
}

fn setup_backend(cx: &mut TestAppContext) -> (SystemEventsBackend, Extension, Extension) {
    let backend = SystemEventsBackend::memory();
    backend.set_native_details(NativeDetails {
        native_error: Some(CANARY_NATIVE_ERROR.to_owned()),
        ..NativeDetails::default()
    });
    let (exporter, sync) = cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
        (
            Extension::new(cx, "exporter").unwrap(),
            Extension::new(cx, "sync").unwrap(),
        )
    });
    (backend, exporter, sync)
}

#[gpui::test]
fn held_and_dropped_tokens_log_request_held_and_one_release_per_token_without_reason(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let (backend, exporter, sync) = setup_backend(cx);

        capture_logs_on_all_threads(|trace| {
            let token_a = resolve(
                cx.read(|cx| exporter.prevent_idle_sleep(CANARY_REASON_HELD, cx)),
                cx,
            )
            .expect("first token should be held");
            let token_b = resolve(
                cx.read(|cx| sync.prevent_idle_sleep(CANARY_REASON_SECOND, cx)),
                cx,
            )
            .expect("second token should be held");
            let token_c = resolve(
                cx.read(|cx| exporter.prevent_idle_sleep(CANARY_REASON_UNICODE, cx)),
                cx,
            )
            .expect("unicode token should be held");

            let requests = request_groups(trace);
            assert_eq!(requests.len(), 3, "{requests:#?}");
            assert_request_result(trace, &requests[0], "exporter", "held");
            assert_request_result(trace, &requests[1], "sync", "held");
            assert_request_result(trace, &requests[2], "exporter", "held");
            assert!(
                release_groups(trace).is_empty(),
                "no release group may be emitted while tokens are still held"
            );

            let formatted_tokens = format!("{token_a:?} {token_b:?} {token_c:?}");

            drop(token_a);
            cx.run_until_parked();
            let releases_after_first = release_groups(trace);
            assert_eq!(releases_after_first.len(), 1, "{releases_after_first:#?}");
            assert_release_group(&releases_after_first[0], "exporter");

            drop(token_b);
            drop(token_c);
            cx.run_until_parked();
            let releases = release_groups(trace);
            assert_eq!(releases.len(), 3, "{releases:#?}");
            assert_release_group(&releases[0], "exporter");
            assert_release_group(&releases[1], "sync");
            assert_release_group(&releases[2], "exporter");

            assert_eq!(backend.keep_awake_active_count(), 0);
            assert_eq!(backend.keep_awake_release_count(), 3);
            trace.assert_no_errors();
            assert_no_canaries(trace, &formatted_tokens);
        });
    });
}

#[gpui::test]
fn unavailable_invalid_and_refused_requests_log_matching_results_and_no_canaries(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let (backend, exporter, sync) = setup_backend(cx);

        // Unavailable (immediate).
        backend.set_keep_awake_mode(FakeKeepAwakeMode::Unavailable);
        capture_logs_on_all_threads(|trace| {
            let err = resolve(
                cx.read(|cx| exporter.prevent_idle_sleep(CANARY_REASON_UNAVAILABLE, cx)),
                cx,
            )
            .expect_err("unavailable backend must fail");
            assert_eq!(err, KeepAwakeError::Unavailable);

            let requests = request_groups(trace);
            assert_eq!(requests.len(), 1, "{requests:#?}");
            assert_request_result(trace, &requests[0], "exporter", "unavailable");
            assert!(release_groups(trace).is_empty());
            trace.assert_no_errors();
            assert_no_canaries(trace, &format!("{err:?} {err}"));
        });

        // Invalid reasons (empty, control character with canary, over-long with canary).
        backend.set_keep_awake_mode(FakeKeepAwakeMode::Grant);
        capture_logs_on_all_threads(|trace| {
            let overlong = format!("{CANARY_REASON_OVERLONG_TAG}{}", "x".repeat(1024));
            let err_empty = resolve(cx.read(|cx| exporter.prevent_idle_sleep("", cx)), cx)
                .expect_err("empty reason must fail");
            let err_ctrl = resolve(
                cx.read(|cx| exporter.prevent_idle_sleep(CANARY_REASON_INVALID_CTRL, cx)),
                cx,
            )
            .expect_err("control-character reason must fail");
            let err_long = resolve(
                cx.read(|cx| sync.prevent_idle_sleep(overlong.as_str(), cx)),
                cx,
            )
            .expect_err("over-long reason must fail");

            assert_eq!(err_empty, KeepAwakeError::InvalidReason);
            assert_eq!(err_ctrl, KeepAwakeError::InvalidReason);
            assert_eq!(err_long, KeepAwakeError::InvalidReason);

            let requests = request_groups(trace);
            assert_eq!(requests.len(), 3, "{requests:#?}");
            assert_request_result(trace, &requests[0], "exporter", "invalid");
            assert_request_result(trace, &requests[1], "exporter", "invalid");
            assert_request_result(trace, &requests[2], "sync", "invalid");
            assert!(release_groups(trace).is_empty());
            trace.assert_no_errors();
            assert_no_canaries(
                trace,
                &format!("{err_empty:?} {err_ctrl:?} {err_long:?} {err_ctrl} {err_long}"),
            );
        });

        // Refused (immediate and async manual).
        backend.set_keep_awake_mode(FakeKeepAwakeMode::Refuse);
        capture_logs_on_all_threads(|trace| {
            let err = resolve(
                cx.read(|cx| sync.prevent_idle_sleep(CANARY_REASON_REFUSED, cx)),
                cx,
            )
            .expect_err("refused request must fail");
            assert_eq!(err, KeepAwakeError::Unavailable);

            let requests = request_groups(trace);
            assert_eq!(requests.len(), 1, "{requests:#?}");
            assert_request_result(trace, &requests[0], "sync", "refused");
            assert!(release_groups(trace).is_empty());
            trace.assert_no_errors();
            assert_no_canaries(trace, &format!("{err:?} {err}"));
        });

        backend.set_keep_awake_mode(FakeKeepAwakeMode::Manual);
        capture_logs_on_all_threads(|trace| {
            let task_refuse = cx.read(|cx| sync.prevent_idle_sleep(CANARY_REASON_REFUSED, cx));
            let task_unavail =
                cx.read(|cx| exporter.prevent_idle_sleep(CANARY_REASON_UNAVAILABLE, cx));
            cx.run_until_parked();
            backend.take_pending_keep_awake().unwrap().refuse();
            backend.take_pending_keep_awake().unwrap().unavailable();

            assert_eq!(
                resolve(task_refuse, cx).unwrap_err(),
                KeepAwakeError::Unavailable
            );
            assert_eq!(
                resolve(task_unavail, cx).unwrap_err(),
                KeepAwakeError::Unavailable
            );

            let requests = request_groups(trace);
            assert_eq!(requests.len(), 2, "{requests:#?}");
            assert_request_result(trace, &requests[0], "sync", "refused");
            assert_request_result(trace, &requests[1], "exporter", "unavailable");
            assert!(release_groups(trace).is_empty());
            trace.assert_no_errors();
            assert_no_canaries(trace, "");
        });
    });
}

#[gpui::test]
fn cancelled_pending_request_logs_cancelled_and_late_grant_logs_one_release(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let (backend, exporter, _) = setup_backend(cx);
        backend.set_keep_awake_mode(FakeKeepAwakeMode::Manual);

        capture_logs_on_all_threads(|trace| {
            let task = cx.read(|cx| exporter.prevent_idle_sleep(CANARY_REASON_CANCELLED, cx));
            cx.run_until_parked();
            let pending = backend
                .take_pending_keep_awake()
                .expect("pending keep-awake request");

            drop(task);
            cx.run_until_parked();

            let requests = request_groups(trace);
            assert_eq!(requests.len(), 1, "{requests:#?}");
            assert_request_result(trace, &requests[0], "exporter", "cancelled");
            assert!(
                release_groups(trace).is_empty(),
                "dropping a pending request before grant must not log a release yet"
            );

            let late_assertion = pending.grant();
            cx.run_until_parked();

            assert_eq!(late_assertion.release_count(), 1);
            let releases = release_groups(trace);
            assert_eq!(
                releases.len(),
                1,
                "releasing a late grant must emit one system-keep-awake-release group: {releases:#?}"
            );
            assert_release_group(&releases[0], "exporter");
            trace.assert_no_errors();
            assert_no_canaries(trace, "");
        });
    });
}

#[gpui::test]
fn committed_quit_logs_one_release_per_held_token_and_post_quit_request_never_holds(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let (backend, exporter, sync) = setup_backend(cx);
        let token_a = resolve(
            cx.read(|cx| exporter.prevent_idle_sleep(CANARY_REASON_HELD, cx)),
            cx,
        )
        .expect("first token should be held");
        let token_b = resolve(
            cx.read(|cx| sync.prevent_idle_sleep(CANARY_REASON_SECOND, cx)),
            cx,
        )
        .expect("second token should be held");

        capture_logs_on_all_threads(|trace| {
            cx.quit();
            cx.run_until_parked();

            let releases = release_groups(trace);
            assert_eq!(
                releases.len(),
                2,
                "committed quit must emit one release group per held token: {releases:#?}"
            );
            let mut released_extensions: Vec<&str> = releases
                .iter()
                .map(|group| {
                    assert_eq!(group.level, Level::INFO);
                    assert_eq!(group.fields.len(), 1);
                    group
                        .fields
                        .get("extension")
                        .map(String::as_str)
                        .expect("release group must carry extension")
                })
                .collect();
            released_extensions.sort_unstable();
            assert_eq!(released_extensions, vec!["exporter", "sync"]);

            // Dropping already-released token handles after quit must not emit duplicate releases.
            drop((token_a, token_b));
            cx.run_until_parked();
            assert_eq!(
                release_groups(trace).len(),
                2,
                "dropping tokens after quit must not emit extra release groups"
            );

            // A request after teardown must resolve to Unavailable, log result="unavailable", and
            // never leak its reason. An invalid reason after quit is also Unavailable (shutdown first).
            let post_quit_err = resolve(
                cx.read(|cx| exporter.prevent_idle_sleep(CANARY_REASON_POST_QUIT, cx)),
                cx,
            )
            .expect_err("post-quit request must resolve to Err(Unavailable)");
            assert_eq!(post_quit_err, KeepAwakeError::Unavailable);

            let post_quit_invalid_err = resolve(
                cx.read(|cx| exporter.prevent_idle_sleep(CANARY_REASON_INVALID_CTRL, cx)),
                cx,
            )
            .expect_err("invalid reason after quit must resolve to Err(Unavailable)");
            assert_eq!(post_quit_invalid_err, KeepAwakeError::Unavailable);

            let requests = request_groups(trace);
            assert_eq!(requests.len(), 2, "{requests:#?}");
            assert_request_result(trace, &requests[0], "exporter", "unavailable");
            assert_request_result(trace, &requests[1], "exporter", "unavailable");
            assert_eq!(release_groups(trace).len(), 2);
            assert_eq!(backend.keep_awake_active_count(), 0);
            trace.assert_no_errors();
            assert_no_canaries(trace, "");
        });
    });
}

#[gpui::test]
fn ready_grant_not_awaited_before_committed_quit_logs_unavailable_and_one_release(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let (backend, exporter, _) = setup_backend(cx);
        backend.set_keep_awake_mode(FakeKeepAwakeMode::Manual);

        capture_logs_on_all_threads(|trace| {
            let saved_request = cx.read(|cx| exporter.prevent_idle_sleep(CANARY_REASON_HELD, cx));
            cx.run_until_parked();
            let pending = backend
                .take_pending_keep_awake()
                .expect("pending keep-awake request");
            let assertion = pending.grant();
            cx.run_until_parked();

            assert!(
                saved_request.is_ready(),
                "granted keep-awake request should be ready before quit"
            );
            assert!(
                release_groups(trace).is_empty(),
                "no release group should be emitted before quit"
            );

            cx.quit();
            cx.run_until_parked();

            assert_eq!(assertion.release_count(), 1);
            let releases = release_groups(trace);
            assert_eq!(
                releases.len(),
                1,
                "committed quit must emit one release group for the buffered grant: {releases:#?}"
            );
            assert_release_group(&releases[0], "exporter");

            let err = resolve(saved_request, cx)
                .expect_err("ready grant awaited after quit must resolve to Err(Unavailable)");
            assert_eq!(err, KeepAwakeError::Unavailable);

            let requests = request_groups(trace);
            assert_eq!(requests.len(), 1, "{requests:#?}");
            assert_request_result(trace, &requests[0], "exporter", "unavailable");
            assert_eq!(
                release_groups(trace).len(),
                1,
                "awaiting a quit-released grant must not emit a duplicate release group"
            );
            assert_eq!(assertion.release_count(), 1);
            assert_eq!(backend.keep_awake_active_count(), 0);
            assert_eq!(backend.keep_awake_release_count(), 1);
            trace.assert_no_errors();
            assert_no_canaries(trace, "");
        });
    });
}
