//! Keep-awake behavior tests for `yard_shell/system_events` (#71 part B)
//! through the fake keep-awake seam on `SystemEventsBackend::memory` and the
//! real `Extension::prevent_idle_sleep` handle (never touching the host OS
//! power assertion).

use futures::FutureExt as _;
use gpui::{AnyWindowHandle, SharedString, TestAppContext, WindowOptions, px, size};
use std::{cell::Cell, rc::Rc};
use yard_shell::{
    self as shell, CloseDecision, Extension, FakeKeepAwakeMode, KeepAwake, KeepAwakeError, Quit,
    SystemEventsBackend, bind_default_keys, handle_quit, new_shell,
};
use yard_test::{TestApp, capture_trace};

yard_test::install_before_main!();

fn resolve<F: Future + Unpin>(request: F, cx: &mut TestAppContext) -> F::Output {
    cx.run_until_parked();
    request
        .now_or_never()
        .expect("keep-awake request should resolve once parked")
}

fn setup_memory(cx: &mut TestAppContext, ext_name: &str) -> (SystemEventsBackend, Extension) {
    let backend = SystemEventsBackend::memory();
    let ext = cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
        Extension::new(cx, ext_name).unwrap()
    });
    (backend, ext)
}

#[gpui::test]
fn prevent_idle_sleep_grants_async_token_and_releases_on_drop(cx: &mut TestAppContext) {
    let (backend, ext) = setup_memory(cx, "exporter");
    let reason = "Exporting project archive";

    // Extension::prevent_idle_sleep takes `&App` (callable inside `cx.read`).
    let task = cx.read(|cx| ext.prevent_idle_sleep(reason, cx));
    let token: KeepAwake = resolve(task, cx).expect("memory backend should grant keep-awake");

    assert_eq!(backend.keep_awake_request_count(), 1);
    assert_eq!(backend.keep_awake_active_count(), 1);
    assert_eq!(backend.keep_awake_release_count(), 0);
    assert_eq!(backend.keep_awake_reasons(), vec![reason.to_owned()]);
    assert_eq!(backend.keep_awake_active_reasons(), vec![reason.to_owned()]);

    // Debug output on the public token must be redacted and never expose the reason.
    let debug = format!("{token:?}");
    assert!(
        !debug.contains(reason),
        "KeepAwake Debug output must not expose the reason text: {debug}"
    );

    drop(token);
    cx.run_until_parked();

    assert_eq!(backend.keep_awake_active_count(), 0);
    assert_eq!(backend.keep_awake_release_count(), 1);
    assert!(backend.keep_awake_active_reasons().is_empty());
}

#[gpui::test]
fn reason_reaches_fake_system_verbatim_in_the_users_language(cx: &mut TestAppContext) {
    let (backend, ext) = setup_memory(cx, "exporter");
    backend.set_keep_awake_mode(FakeKeepAwakeMode::Manual);

    let english = "Exporting high-resolution timeline";
    let japanese = String::from("プロジェクトを書き出しています。");
    let french = SharedString::from("Exportation de l’archive en cours…");

    let task_en = cx.read(|cx| ext.prevent_idle_sleep(english, cx));
    let task_ja = cx.read(|cx| ext.prevent_idle_sleep(japanese.clone(), cx));
    let task_fr = cx.read(|cx| ext.prevent_idle_sleep(french.clone(), cx));
    cx.run_until_parked();

    let pending_en = backend
        .take_pending_keep_awake()
        .expect("first pending request");
    let pending_ja = backend
        .take_pending_keep_awake()
        .expect("second pending request");
    let pending_fr = backend
        .take_pending_keep_awake()
        .expect("third pending request");

    assert_eq!(pending_en.reason(), english);
    assert_eq!(pending_ja.reason(), japanese.as_str());
    assert_eq!(pending_fr.reason(), french.as_ref());

    let _a_en = pending_en.grant();
    let _a_ja = pending_ja.grant();
    let _a_fr = pending_fr.grant();

    let token_en = resolve(task_en, cx).unwrap();
    let token_ja = resolve(task_ja, cx).unwrap();
    let token_fr = resolve(task_fr, cx).unwrap();

    assert_eq!(
        backend.keep_awake_reasons(),
        vec![english.to_owned(), japanese, french.to_string()]
    );
    assert_eq!(backend.keep_awake_active_count(), 3);

    drop((token_en, token_ja, token_fr));
    cx.run_until_parked();
    assert_eq!(backend.keep_awake_active_count(), 0);
    assert_eq!(backend.keep_awake_release_count(), 3);
}

#[gpui::test]
fn reason_256_byte_multibyte_boundary_is_delivered_and_257_bytes_is_invalid(
    cx: &mut TestAppContext,
) {
    let (backend, ext) = setup_memory(cx, "exporter");
    backend.set_keep_awake_mode(FakeKeepAwakeMode::Manual);

    // 253 ASCII bytes + 3-byte UTF-8 character ("あ") = 256 bytes ending on a multibyte boundary.
    let exact_256 = format!("{}{}", "a".repeat(253), "あ");
    assert_eq!(exact_256.len(), 256);
    assert!(
        !exact_256.is_char_boundary(255),
        "256-byte test reason must end on a multibyte UTF-8 character boundary"
    );

    let task = cx.read(|cx| ext.prevent_idle_sleep(exact_256.clone(), cx));
    cx.run_until_parked();
    let pending = backend
        .take_pending_keep_awake()
        .expect("256-byte multibyte reason must reach the backend");
    assert_eq!(
        pending.reason().as_bytes(),
        exact_256.as_bytes(),
        "256-byte reason must be delivered byte for byte"
    );
    let assertion = pending.grant();
    let token = resolve(task, cx).expect("256-byte reason must be accepted");

    assert_eq!(backend.keep_awake_request_count(), 1);
    assert_eq!(backend.keep_awake_active_count(), 1);
    assert_eq!(backend.keep_awake_reasons(), vec![exact_256.clone()]);
    assert_eq!(backend.keep_awake_active_reasons(), vec![exact_256]);

    drop(token);
    cx.run_until_parked();
    assert_eq!(assertion.release_count(), 1);
    assert_eq!(backend.keep_awake_active_count(), 0);
    assert_eq!(backend.keep_awake_release_count(), 1);

    // Valid 257-byte UTF-8 strings (both multibyte and ASCII) must be rejected as InvalidReason.
    let overlong_257_utf8 = format!("{}{}", "a".repeat(254), "あ");
    let overlong_257_ascii = "a".repeat(257);
    assert_eq!(overlong_257_utf8.len(), 257);
    assert_eq!(overlong_257_ascii.len(), 257);

    for (label, reason) in [
        ("257-byte-utf8", overlong_257_utf8.as_str()),
        ("257-byte-ascii", overlong_257_ascii.as_str()),
    ] {
        let err = resolve(cx.read(|cx| ext.prevent_idle_sleep(reason, cx)), cx)
            .expect_err("257-byte reason must be rejected");
        assert_eq!(
            err,
            KeepAwakeError::InvalidReason,
            "{label} must fail with KeepAwakeError::InvalidReason"
        );
    }

    assert_eq!(
        backend.keep_awake_request_count(),
        1,
        "257-byte reasons must be rejected before reaching the backend"
    );
    assert_eq!(backend.keep_awake_active_count(), 0);
    assert_eq!(backend.keep_awake_release_count(), 1);
}

#[gpui::test]
fn invalid_reasons_return_invalid_reason_without_reaching_backend(cx: &mut TestAppContext) {
    let (backend, ext) = setup_memory(cx, "exporter");

    let overlong_257_ascii = "a".repeat(257);
    let overlong_257_utf8 = format!("{}{}", "a".repeat(254), "あ");
    let overlong_ascii = "a".repeat(1024);
    let overlong_unicode = "あ".repeat(1024);
    let invalid_cases: Vec<(&str, &str)> = vec![
        ("empty", ""),
        ("whitespace-only", "   "),
        ("nul-byte", "Exporting\0video"),
        ("newline", "Exporting\nvideo"),
        ("carriage-return", "Exporting\rvideo"),
        ("tab", "Exporting\tvideo"),
        ("bell-control", "\x07Exporting"),
        ("ansi-escape", "Exporting\x1b[31mred"),
        ("del-control", "Exporting\x7fvideo"),
        ("c1-control", "Exporting\u{0085}video"),
        ("overlong-257-ascii", overlong_257_ascii.as_str()),
        ("overlong-257-utf8", overlong_257_utf8.as_str()),
        ("overlong-ascii", overlong_ascii.as_str()),
        ("overlong-unicode", overlong_unicode.as_str()),
    ];

    for (label, reason) in invalid_cases {
        let task = cx.read(|cx| ext.prevent_idle_sleep(reason, cx));
        let Err(err) = resolve(task, cx) else {
            panic!("invalid reason ({label}) must fail with InvalidReason");
        };
        assert_eq!(
            err,
            KeepAwakeError::InvalidReason,
            "invalid reason ({label}) must return KeepAwakeError::InvalidReason"
        );
        // KeepAwakeError Display and Debug must never echo back the invalid reason.
        if !reason.trim().is_empty() {
            assert!(!format!("{err:?}").contains(reason));
            assert!(!err.to_string().contains(reason));
        }
    }

    assert_eq!(
        backend.keep_awake_request_count(),
        0,
        "invalid reasons must be rejected before reaching the backend"
    );
    assert!(backend.keep_awake_reasons().is_empty());
    assert_eq!(backend.keep_awake_active_count(), 0);
    assert_eq!(backend.keep_awake_release_count(), 0);
}

#[gpui::test]
fn unavailable_system_and_missing_backend_return_unavailable(cx: &mut TestAppContext) {
    let (backend, ext) = setup_memory(cx, "exporter");
    backend.set_keep_awake_mode(FakeKeepAwakeMode::Unavailable);

    let err = resolve(
        cx.read(|cx| ext.prevent_idle_sleep("Exporting archive", cx)),
        cx,
    )
    .expect_err("unavailable system must return KeepAwakeError::Unavailable");
    assert_eq!(err, KeepAwakeError::Unavailable);
    assert_eq!(backend.keep_awake_active_count(), 0);
    assert_eq!(backend.keep_awake_release_count(), 0);

    // Delayed unavailability through the manual pending seam.
    backend.set_keep_awake_mode(FakeKeepAwakeMode::Manual);
    let task = cx.read(|cx| ext.prevent_idle_sleep("Exporting archive", cx));
    cx.run_until_parked();
    assert!(!task.is_ready(), "request must stay pending in Manual mode");
    let pending = backend
        .take_pending_keep_awake()
        .expect("pending keep-awake request");
    pending.unavailable();

    let err = resolve(task, cx).expect_err("async unavailability must return Unavailable");
    assert_eq!(err, KeepAwakeError::Unavailable);
    assert_eq!(backend.keep_awake_active_count(), 0);
    assert_eq!(backend.keep_awake_release_count(), 0);

    // Without any installed backend, keep-awake must fail Unavailable and never touch the host.
    let unconfigured = cx.new_app();
    let bare_ext = unconfigured.update(|cx| Extension::new(cx, "bare").unwrap());
    let task = unconfigured.read(|cx| bare_ext.prevent_idle_sleep("Exporting archive", cx));
    unconfigured.run_until_parked();
    let err = task
        .now_or_never()
        .expect("missing-backend keep-awake should resolve")
        .expect_err("missing backend must return Unavailable");
    assert_eq!(err, KeepAwakeError::Unavailable);
}

#[gpui::test]
fn refused_request_returns_error_and_leaves_no_active_assertion(cx: &mut TestAppContext) {
    let (backend, ext) = setup_memory(cx, "exporter");

    // Immediate refusal mode.
    backend.set_keep_awake_mode(FakeKeepAwakeMode::Refuse);
    let err = resolve(
        cx.read(|cx| ext.prevent_idle_sleep("Exporting video", cx)),
        cx,
    )
    .expect_err("refused request must return an error");
    assert_eq!(err, KeepAwakeError::Unavailable);
    assert_eq!(backend.keep_awake_active_count(), 0);
    assert_eq!(backend.keep_awake_release_count(), 0);

    // Delayed async refusal through the manual pending seam.
    backend.set_keep_awake_mode(FakeKeepAwakeMode::Manual);
    let task = cx.read(|cx| ext.prevent_idle_sleep("Backing up library", cx));
    cx.run_until_parked();
    assert!(!task.is_ready());
    let pending = backend
        .take_pending_keep_awake()
        .expect("pending keep-awake request");
    assert_eq!(pending.reason(), "Backing up library");
    pending.refuse();

    let err = resolve(task, cx).expect_err("async refused request must return an error");
    assert_eq!(err, KeepAwakeError::Unavailable);
    assert_eq!(backend.keep_awake_active_count(), 0);
    assert_eq!(backend.keep_awake_release_count(), 0);

    // A later grant still works cleanly after a refusal.
    backend.set_keep_awake_mode(FakeKeepAwakeMode::Grant);
    let token = resolve(
        cx.read(|cx| ext.prevent_idle_sleep("Retrying export", cx)),
        cx,
    )
    .expect("subsequent request after refusal should succeed");
    assert_eq!(backend.keep_awake_active_count(), 1);
    drop(token);
    cx.run_until_parked();
    assert_eq!(backend.keep_awake_active_count(), 0);
    assert_eq!(backend.keep_awake_release_count(), 1);
}

#[gpui::test]
fn two_tokens_are_independent_and_dropping_one_releases_only_it(cx: &mut TestAppContext) {
    let backend = SystemEventsBackend::memory();
    backend.set_keep_awake_mode(FakeKeepAwakeMode::Manual);
    let (ext_a, ext_b) = cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
        (
            Extension::new(cx, "exporter").unwrap(),
            Extension::new(cx, "sync").unwrap(),
        )
    });

    // Two tokens across two extensions, dropped FIFO (first then second).
    let task_a = cx.read(|cx| ext_a.prevent_idle_sleep("Exporting video", cx));
    let task_b = cx.read(|cx| ext_b.prevent_idle_sleep("Syncing library", cx));
    cx.run_until_parked();

    let assertion_a = backend.take_pending_keep_awake().unwrap().grant();
    let assertion_b = backend.take_pending_keep_awake().unwrap().grant();
    let token_a = resolve(task_a, cx).unwrap();
    let token_b = resolve(task_b, cx).unwrap();

    assert_eq!(backend.keep_awake_active_count(), 2);
    assert_eq!(assertion_a.release_count(), 0);
    assert_eq!(assertion_b.release_count(), 0);

    drop(token_a);
    cx.run_until_parked();

    assert_eq!(
        assertion_a.release_count(),
        1,
        "dropping token A must release assertion A once"
    );
    assert_eq!(
        assertion_b.release_count(),
        0,
        "dropping token A must not release assertion B"
    );
    assert_eq!(backend.keep_awake_active_count(), 1);
    assert_eq!(backend.keep_awake_release_count(), 1);
    assert_eq!(
        backend.keep_awake_active_reasons(),
        vec!["Syncing library".to_owned()]
    );

    drop(token_b);
    cx.run_until_parked();

    assert_eq!(assertion_a.release_count(), 1);
    assert_eq!(assertion_b.release_count(), 1);
    assert_eq!(backend.keep_awake_active_count(), 0);
    assert_eq!(backend.keep_awake_release_count(), 2);
    assert!(backend.keep_awake_active_reasons().is_empty());

    // Two tokens from the same extension, dropped LIFO (second then first).
    let task_1 = cx.read(|cx| ext_a.prevent_idle_sleep("First export", cx));
    let task_2 = cx.read(|cx| ext_a.prevent_idle_sleep("Second export", cx));
    cx.run_until_parked();

    let assertion_1 = backend.take_pending_keep_awake().unwrap().grant();
    let assertion_2 = backend.take_pending_keep_awake().unwrap().grant();
    let token_1 = resolve(task_1, cx).unwrap();
    let token_2 = resolve(task_2, cx).unwrap();

    assert_eq!(backend.keep_awake_active_count(), 2);

    drop(token_2);
    cx.run_until_parked();
    assert_eq!(assertion_1.release_count(), 0);
    assert_eq!(assertion_2.release_count(), 1);
    assert_eq!(backend.keep_awake_active_count(), 1);
    assert_eq!(
        backend.keep_awake_active_reasons(),
        vec!["First export".to_owned()]
    );

    drop(token_1);
    cx.run_until_parked();
    assert_eq!(assertion_1.release_count(), 1);
    assert_eq!(assertion_2.release_count(), 1);
    assert_eq!(backend.keep_awake_active_count(), 0);
}

#[gpui::test]
fn drop_while_pending_releases_late_grant_at_once_exactly_once(cx: &mut TestAppContext) {
    let (backend, ext) = setup_memory(cx, "exporter");
    backend.set_keep_awake_mode(FakeKeepAwakeMode::Manual);

    // 1. Caller drops the pending request; the late grant is released at once, exactly once.
    let task = cx.read(|cx| ext.prevent_idle_sleep("Exporting archive", cx));
    cx.run_until_parked();
    assert!(!task.is_ready(), "request must stay pending before grant");
    let pending = backend
        .take_pending_keep_awake()
        .expect("pending keep-awake request");
    assert_eq!(backend.keep_awake_request_count(), 1);
    assert_eq!(backend.keep_awake_active_count(), 0);

    drop(task);
    cx.run_until_parked();
    assert_eq!(backend.keep_awake_active_count(), 0);
    assert_eq!(backend.keep_awake_release_count(), 0);

    let late_assertion = pending.grant();
    cx.run_until_parked();
    assert_eq!(
        late_assertion.release_count(),
        1,
        "late grant for a dropped pending request must be released at once, exactly once"
    );
    assert_eq!(backend.keep_awake_active_count(), 0);
    assert_eq!(backend.keep_awake_release_count(), 1);

    // 2. Rapid off/on: dropping request 1 while pending and starting request 2 keeps request 2
    //    alive when request 1's stale grant arrives late.
    let stale_task = cx.read(|cx| ext.prevent_idle_sleep("Stale export", cx));
    cx.run_until_parked();
    let stale_pending = backend.take_pending_keep_awake().unwrap();
    drop(stale_task);
    cx.run_until_parked();

    let fresh_task = cx.read(|cx| ext.prevent_idle_sleep("Fresh export", cx));
    cx.run_until_parked();
    let fresh_pending = backend.take_pending_keep_awake().unwrap();

    let fresh_assertion = fresh_pending.grant();
    let fresh_token = resolve(fresh_task, cx).expect("fresh request should succeed");
    assert_eq!(backend.keep_awake_active_count(), 1);
    assert_eq!(fresh_assertion.release_count(), 0);

    let stale_assertion = stale_pending.grant();
    cx.run_until_parked();
    assert_eq!(
        stale_assertion.release_count(),
        1,
        "stale late grant must be released exactly once"
    );
    assert_eq!(
        fresh_assertion.release_count(),
        0,
        "releasing a stale late grant must not affect the newer held token"
    );
    assert_eq!(backend.keep_awake_active_count(), 1);
    assert_eq!(
        backend.keep_awake_active_reasons(),
        vec!["Fresh export".to_owned()]
    );

    drop(fresh_token);
    cx.run_until_parked();
    assert_eq!(fresh_assertion.release_count(), 1);
    assert_eq!(backend.keep_awake_active_count(), 0);

    // 3. Dropping a pending request whose backend later refuses it must not panic or release.
    let refused_task = cx.read(|cx| ext.prevent_idle_sleep("Cancelled then refused", cx));
    cx.run_until_parked();
    let refused_pending = backend.take_pending_keep_awake().unwrap();
    drop(refused_task);
    cx.run_until_parked();
    let releases_before = backend.keep_awake_release_count();
    refused_pending.refuse();
    cx.run_until_parked();
    assert_eq!(backend.keep_awake_active_count(), 0);
    assert_eq!(backend.keep_awake_release_count(), releases_before);
}

#[gpui::test]
fn committed_quit_releases_every_token_and_blocks_requests_after_teardown(cx: &mut TestAppContext) {
    let backend = SystemEventsBackend::memory();
    backend.set_keep_awake_mode(FakeKeepAwakeMode::Manual);
    let (ext_a, ext_b) = cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
        (
            Extension::new(cx, "exporter").unwrap(),
            Extension::new(cx, "sync").unwrap(),
        )
    });

    // Acquire two held tokens across two extensions.
    let task_a = cx.read(|cx| ext_a.prevent_idle_sleep("Exporting archive", cx));
    let task_b = cx.read(|cx| ext_b.prevent_idle_sleep("Syncing files", cx));
    cx.run_until_parked();
    let assertion_a = backend.take_pending_keep_awake().unwrap().grant();
    let assertion_b = backend.take_pending_keep_awake().unwrap().grant();
    let token_a = resolve(task_a, cx).unwrap();
    let token_b = resolve(task_b, cx).unwrap();

    // Start a third request that is still pending when quit commits.
    let pending_task = cx.read(|cx| ext_a.prevent_idle_sleep("Pending across quit", cx));
    cx.run_until_parked();
    let pending_across_quit = backend.take_pending_keep_awake().unwrap();
    assert_eq!(backend.keep_awake_request_count(), 3);
    assert_eq!(backend.keep_awake_active_count(), 2);

    // Committed quit releases every held token even while callers still hold the handles.
    cx.quit();
    cx.run_until_parked();

    assert_eq!(
        assertion_a.release_count(),
        1,
        "committed quit must release token A"
    );
    assert_eq!(
        assertion_b.release_count(),
        1,
        "committed quit must release token B"
    );
    assert_eq!(backend.keep_awake_active_count(), 0);
    assert_eq!(backend.keep_awake_release_count(), 2);

    // A late grant arriving after quit must be released at once, exactly once, and never granted.
    let late_after_quit = pending_across_quit.grant();
    cx.run_until_parked();
    assert_eq!(
        late_after_quit.release_count(),
        1,
        "late grant after committed quit must be released at once, exactly once"
    );
    assert_eq!(backend.keep_awake_active_count(), 0);
    assert_eq!(backend.keep_awake_release_count(), 3);
    assert_eq!(
        resolve(pending_task, cx)
            .expect_err("a request pending across committed quit must resolve to Unavailable"),
        KeepAwakeError::Unavailable
    );

    // Dropping the already-released token handles after quit must not double-release.
    drop((token_a, token_b));
    cx.run_until_parked();
    assert_eq!(assertion_a.release_count(), 1);
    assert_eq!(assertion_b.release_count(), 1);
    assert_eq!(backend.keep_awake_release_count(), 3);

    // A new request after teardown resolves to Unavailable and never touches the backend.
    let requests_at_teardown = backend.keep_awake_request_count();
    backend.set_keep_awake_mode(FakeKeepAwakeMode::Grant);
    let post_quit_task = cx.read(|cx| ext_a.prevent_idle_sleep("After quit export", cx));
    assert_eq!(
        resolve(post_quit_task, cx)
            .expect_err("request after teardown must resolve to Unavailable"),
        KeepAwakeError::Unavailable
    );

    // Shutdown takes precedence over reason validation: invalid reasons after quit are
    // Unavailable rather than InvalidReason.
    let overlong_257 = "a".repeat(257);
    for invalid_after_quit in ["", "   ", "After\nquit", overlong_257.as_str()] {
        let invalid_task = cx.read(|cx| ext_a.prevent_idle_sleep(invalid_after_quit, cx));
        assert_eq!(
            resolve(invalid_task, cx)
                .expect_err("invalid reason after teardown must resolve to Unavailable"),
            KeepAwakeError::Unavailable
        );
    }
    assert_eq!(
        backend.keep_awake_request_count(),
        requests_at_teardown,
        "request after teardown must never reach the backend"
    );
    assert_eq!(backend.keep_awake_active_count(), 0);
}

#[gpui::test]
fn ready_grant_not_awaited_before_committed_quit_returns_unavailable_and_releases_once(
    cx: &mut TestAppContext,
) {
    let (backend, ext) = setup_memory(cx, "exporter");
    backend.set_keep_awake_mode(FakeKeepAwakeMode::Manual);

    // Start a fake grant and drive the executor until the request is ready without awaiting it.
    let saved_request = cx.read(|cx| ext.prevent_idle_sleep("Ready before quit", cx));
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
    assert_eq!(backend.keep_awake_active_count(), 1);
    assert_eq!(assertion.release_count(), 0);

    // Commit quit before the caller awaits the saved request.
    cx.quit();
    cx.run_until_parked();

    assert_eq!(
        assertion.release_count(),
        1,
        "committed quit must release the buffered grant once"
    );
    assert_eq!(backend.keep_awake_active_count(), 0);
    assert_eq!(backend.keep_awake_release_count(), 1);

    // Awaiting the saved request after quit must yield Err(Unavailable), never Ok(KeepAwake),
    // and must not double-release the assertion.
    let err = resolve(saved_request, cx)
        .expect_err("a ready grant awaited after committed quit must never yield Ok(KeepAwake)");
    assert_eq!(err, KeepAwakeError::Unavailable);
    assert_eq!(
        assertion.release_count(),
        1,
        "awaiting a quit-released request must keep assertion release count at 1"
    );
    assert_eq!(backend.keep_awake_active_count(), 0);
    assert_eq!(backend.keep_awake_release_count(), 1);
}

#[gpui::test]
fn cancelled_quit_keeps_token_held_until_quit_commits(cx: &mut TestAppContext) {
    let backend = SystemEventsBackend::memory();
    backend.set_keep_awake_mode(FakeKeepAwakeMode::Manual);
    let allow_quit = Rc::new(Cell::new(false));
    let allow_in_guard = allow_quit.clone();

    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        handle_quit(cx);
        shell::set_system_events_backend(cx, backend.clone());
        let ext = Extension::new(cx, "exporter").unwrap();
        ext.on_close_request(cx, move |_, _, _| {
            if allow_in_guard.get() {
                CloseDecision::Allow
            } else {
                CloseDecision::Cancel
            }
        });
        ext
    });

    let window = {
        let __yard_open = cx.update(|cx| cx.open_window(WindowOptions::default(), new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();

    let task = cx.read(|cx| ext.prevent_idle_sleep("Exporting archive", cx));
    cx.run_until_parked();
    let assertion = backend.take_pending_keep_awake().unwrap().grant();
    let token = resolve(task, cx).unwrap();
    assert_eq!(backend.keep_awake_active_count(), 1);
    assert_eq!(assertion.release_count(), 0);

    let dispatch_and_check_quit = |cx: &mut TestAppContext, guard, outcome| {
        capture_trace(|trace| {
            cx.update(|cx| cx.dispatch_action(&Quit));
            cx.run_until_parked();

            let window = trace
                .group("window-close-request")
                .expect("close guard ran");
            assert_eq!(
                window.fields.get("intent").map(String::as_str),
                Some("Quit")
            );
            assert!(trace.lines_in(&window).iter().any(|line| {
                line.message == guard
                    && line.fields.get("extension").map(String::as_str) == Some("exporter")
            }));
            let quit = trace.group("app-quit").expect("shell handled Quit");
            let lines = trace.lines_in(&quit);
            assert_eq!(
                lines.last().map(|line| line.message.as_str()),
                Some(outcome)
            );
        });
    };

    // First quit attempt is cancelled by the close guard: token must remain held.
    dispatch_and_check_quit(cx, "cancelled", "cancelled");
    assert_eq!(
        assertion.release_count(),
        0,
        "a cancelled quit must not release a held KeepAwake token"
    );
    assert_eq!(backend.keep_awake_active_count(), 1);

    // Second quit attempt commits: token must be released immediately.
    allow_quit.set(true);
    dispatch_and_check_quit(cx, "allowed", "quitting");
    // GPUI's test platform leaves App::quit() as a no-op. Deliver the shutdown callback
    // that the native platform delivers after the shell commits to quitting.
    cx.quit();
    cx.run_until_parked();
    assert_eq!(
        assertion.release_count(),
        1,
        "committed quit must release the held KeepAwake token"
    );
    assert_eq!(backend.keep_awake_active_count(), 0);

    drop(token);
    cx.run_until_parked();
    assert_eq!(assertion.release_count(), 1);
}

#[gpui::test]
fn test_app_routes_keep_awake_through_memory_seam_without_touching_host(cx: &mut TestAppContext) {
    let app = TestApp::builder().boot(cx);
    let ext = cx.update(|cx| Extension::new(cx, "exporter").unwrap());
    let backend = app.system_events_backend();

    let token = resolve(
        cx.read(|cx| ext.prevent_idle_sleep("TestApp keep-awake check", cx)),
        cx,
    )
    .expect("TestApp memory backend must grant keep-awake without touching host");

    assert_eq!(backend.keep_awake_request_count(), 1);
    assert_eq!(backend.keep_awake_active_count(), 1);
    assert_eq!(
        backend.keep_awake_reasons(),
        vec!["TestApp keep-awake check".to_owned()]
    );

    drop(token);
    cx.run_until_parked();
    assert_eq!(backend.keep_awake_active_count(), 0);
    assert_eq!(backend.keep_awake_release_count(), 1);
}
