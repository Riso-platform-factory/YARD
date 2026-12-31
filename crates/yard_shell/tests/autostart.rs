use futures::FutureExt;
use gpui::{Task, TestAppContext};
use yard_shell::{self as shell, AutostartBackend, AutostartError, AutostartStatus, Extension};

fn run_task(
    cx: &TestAppContext,
    task: Task<Result<AutostartStatus, AutostartError>>,
) -> Result<AutostartStatus, AutostartError> {
    cx.run_until_parked();
    task.now_or_never()
        .expect("autostart task must complete once the executor parks")
}

#[gpui::test]
fn memory_backend_reads_updates_and_repeats_idempotently(cx: &mut TestAppContext) {
    let backend = AutostartBackend::memory();
    let notes = cx.update(|cx| {
        shell::set_autostart_backend(cx, backend.clone());
        Extension::new(cx, "notes").unwrap()
    });

    assert_eq!(
        run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
        Ok(AutostartStatus::Disabled),
        "memory backend must start Disabled"
    );

    assert_eq!(
        run_task(cx, cx.read(|cx| notes.set_launch_at_login(true, cx))),
        Ok(AutostartStatus::Enabled),
        "enabling must return Enabled"
    );
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
        Ok(AutostartStatus::Enabled),
        "reading after enable must return Enabled"
    );

    // Repeating enable succeeds with the same status.
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.set_launch_at_login(true, cx))),
        Ok(AutostartStatus::Enabled),
        "repeating enable must stay Ok(Enabled)"
    );
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
        Ok(AutostartStatus::Enabled)
    );

    assert_eq!(
        run_task(cx, cx.read(|cx| notes.set_launch_at_login(false, cx))),
        Ok(AutostartStatus::Disabled),
        "disabling must return Disabled"
    );
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
        Ok(AutostartStatus::Disabled),
        "reading after disable must return Disabled"
    );

    // Repeating disable succeeds with the same status.
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.set_launch_at_login(false, cx))),
        Ok(AutostartStatus::Disabled),
        "repeating disable must stay Ok(Disabled)"
    );
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
        Ok(AutostartStatus::Disabled)
    );
}

#[gpui::test]
fn two_extensions_share_one_application_setting(cx: &mut TestAppContext) {
    let backend = AutostartBackend::memory();
    let (settings, tray) = cx.update(|cx| {
        shell::set_autostart_backend(cx, backend.clone());
        let settings = Extension::new(cx, "settings").unwrap();
        let tray = Extension::new(cx, "tray").unwrap();
        (settings, tray)
    });

    assert_eq!(
        run_task(cx, cx.read(|cx| settings.launch_at_login(cx))),
        Ok(AutostartStatus::Disabled)
    );
    assert_eq!(
        run_task(cx, cx.read(|cx| tray.launch_at_login(cx))),
        Ok(AutostartStatus::Disabled)
    );

    assert_eq!(
        run_task(cx, cx.read(|cx| settings.set_launch_at_login(true, cx))),
        Ok(AutostartStatus::Enabled)
    );
    assert_eq!(
        run_task(cx, cx.read(|cx| tray.launch_at_login(cx))),
        Ok(AutostartStatus::Enabled),
        "second extension must see Enabled set by the first"
    );

    assert_eq!(
        run_task(cx, cx.read(|cx| tray.set_launch_at_login(false, cx))),
        Ok(AutostartStatus::Disabled)
    );
    assert_eq!(
        run_task(cx, cx.read(|cx| settings.launch_at_login(cx))),
        Ok(AutostartStatus::Disabled),
        "first extension must see Disabled set by the second"
    );
}

#[gpui::test]
fn call_returns_before_work_runs(cx: &mut TestAppContext) {
    let backend = AutostartBackend::memory();
    let notes = cx.update(|cx| {
        shell::set_autostart_backend(cx, backend.clone());
        Extension::new(cx, "notes").unwrap()
    });

    let read = cx.read(|cx| notes.launch_at_login(cx));
    backend.set_status(AutostartStatus::Enabled);
    cx.run_until_parked();
    assert_eq!(
        read.now_or_never(),
        Some(Ok(AutostartStatus::Enabled)),
        "launch_at_login must return before reading the backend"
    );

    let write = cx.read(|cx| notes.set_launch_at_login(false, cx));
    backend.fail_next(AutostartError::Failed);
    cx.run_until_parked();
    assert_eq!(
        write.now_or_never(),
        Some(Err(AutostartError::Failed)),
        "set_launch_at_login must return before running the backend operation"
    );
}

#[gpui::test]
fn enable_read_disable_from_two_extensions_answer_in_order(cx: &mut TestAppContext) {
    let backend = AutostartBackend::memory();
    let (settings, tray) = cx.update(|cx| {
        shell::set_autostart_backend(cx, backend.clone());
        let settings = Extension::new(cx, "settings").unwrap();
        let tray = Extension::new(cx, "tray").unwrap();
        (settings, tray)
    });

    let enable = cx.read(|cx| settings.set_launch_at_login(true, cx));
    let read = cx.read(|cx| tray.launch_at_login(cx));
    let disable = cx.read(|cx| settings.set_launch_at_login(false, cx));
    cx.run_until_parked();

    // Check in reverse order to ensure the queue ordered the operations, not polling order.
    assert_eq!(
        disable.now_or_never(),
        Some(Ok(AutostartStatus::Disabled)),
        "disable must run third and return Disabled"
    );
    assert_eq!(
        read.now_or_never(),
        Some(Ok(AutostartStatus::Enabled)),
        "read between enable and disable must see Enabled"
    );
    assert_eq!(
        enable.now_or_never(),
        Some(Ok(AutostartStatus::Enabled)),
        "enable must run first and return Enabled"
    );
}

#[gpui::test]
fn dropped_change_is_still_carried_out(cx: &mut TestAppContext) {
    let backend = AutostartBackend::memory();
    let notes = cx.update(|cx| {
        shell::set_autostart_backend(cx, backend.clone());
        Extension::new(cx, "notes").unwrap()
    });

    cx.read(|cx| drop(notes.set_launch_at_login(true, cx)));
    cx.run_until_parked();
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
        Ok(AutostartStatus::Enabled),
        "a dropped enable task must still be carried out"
    );

    cx.read(|cx| drop(notes.set_launch_at_login(false, cx)));
    cx.run_until_parked();
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
        Ok(AutostartStatus::Disabled),
        "a dropped disable task must still be carried out"
    );
}

fn assert_quit_waits_for_enable(
    cx: &mut TestAppContext,
    before_quit: impl FnOnce(&TestAppContext, &Extension),
    message: &str,
) {
    let backend = AutostartBackend::memory();
    let app = cx.new_app();
    let observer = cx.new_app();
    let notes = app.update(|cx| {
        shell::set_autostart_backend(cx, backend.clone());
        Extension::new(cx, "notes").unwrap()
    });
    let probe = observer.update(|cx| {
        shell::set_autostart_backend(cx, backend.clone());
        Extension::new(cx, "probe").unwrap()
    });

    before_quit(&app, &notes);
    app.quit();
    // Before anything drives the executor again, overwrite the backend status so a
    // late write that quit() did not wait for would clobber Disabled back to Enabled.
    backend.set_status(AutostartStatus::Disabled);
    app.run_until_parked();

    assert_eq!(
        run_task(&observer, observer.read(|cx| probe.launch_at_login(cx))),
        Ok(AutostartStatus::Disabled),
        "{message}"
    );

    observer.quit();
    observer.run_until_parked();
}

#[gpui::test]
fn change_requested_just_before_quit_finishes(cx: &mut TestAppContext) {
    assert_quit_waits_for_enable(
        cx,
        |app, notes| app.read(|cx| drop(notes.set_launch_at_login(true, cx))),
        "a change requested just before quit must finish before quit() returns",
    );
}

#[gpui::test]
fn change_requested_by_a_later_quit_handler_finishes(cx: &mut TestAppContext) {
    assert_quit_waits_for_enable(
        cx,
        |app, notes| {
            let notes = notes.clone();
            app.update(|cx| {
                cx.on_app_quit(move |cx| {
                    drop(notes.set_launch_at_login(true, cx));
                    async {}
                })
                .detach();
            });
        },
        "a change requested by a later quit handler must finish before quit() returns",
    );
}

#[gpui::test]
fn path_mismatch_enable_and_disable(cx: &mut TestAppContext) {
    let backend = AutostartBackend::memory();
    let notes = cx.update(|cx| {
        shell::set_autostart_backend(cx, backend.clone());
        Extension::new(cx, "notes").unwrap()
    });

    backend.set_status(AutostartStatus::PathMismatch);
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
        Ok(AutostartStatus::PathMismatch),
        "reading after set_status(PathMismatch) must return PathMismatch"
    );
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.set_launch_at_login(true, cx))),
        Ok(AutostartStatus::Enabled),
        "enabling on PathMismatch must return Enabled"
    );
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
        Ok(AutostartStatus::Enabled)
    );

    backend.set_status(AutostartStatus::PathMismatch);
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
        Ok(AutostartStatus::PathMismatch)
    );
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.set_launch_at_login(false, cx))),
        Ok(AutostartStatus::Disabled),
        "disabling on PathMismatch must return Disabled"
    );
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
        Ok(AutostartStatus::Disabled)
    );
}

#[gpui::test]
fn set_status_drives_needs_approval_and_not_supported(cx: &mut TestAppContext) {
    let backend = AutostartBackend::memory();
    let notes = cx.update(|cx| {
        shell::set_autostart_backend(cx, backend.clone());
        Extension::new(cx, "notes").unwrap()
    });

    backend.set_status(AutostartStatus::NeedsApproval);
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
        Ok(AutostartStatus::NeedsApproval),
        "reading after set_status(NeedsApproval) must return NeedsApproval"
    );

    backend.set_status(AutostartStatus::NotSupported);
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
        Ok(AutostartStatus::NotSupported),
        "reading after set_status(NotSupported) must return NotSupported"
    );
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.set_launch_at_login(true, cx))),
        Err(AutostartError::NotSupported),
        "enabling when NotSupported must return Err(NotSupported)"
    );
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
        Ok(AutostartStatus::NotSupported)
    );
}

#[gpui::test]
fn fail_next_fails_once_and_recovers_on_next_call(cx: &mut TestAppContext) {
    let backend = AutostartBackend::memory();
    let notes = cx.update(|cx| {
        shell::set_autostart_backend(cx, backend.clone());
        Extension::new(cx, "notes").unwrap()
    });

    backend.fail_next(AutostartError::Failed);
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
        Err(AutostartError::Failed),
        "fail_next(Failed) must make the next read return Err(Failed)"
    );
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
        Ok(AutostartStatus::Disabled),
        "the read after fail_next must succeed"
    );

    backend.fail_next(AutostartError::Failed);
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.set_launch_at_login(true, cx))),
        Err(AutostartError::Failed),
        "fail_next(Failed) must make the next write return Err(Failed)"
    );
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.launch_at_login(cx))),
        Ok(AutostartStatus::Disabled),
        "a failed enable must leave the setting unchanged"
    );
    assert_eq!(
        run_task(cx, cx.read(|cx| notes.set_launch_at_login(true, cx))),
        Ok(AutostartStatus::Enabled),
        "the write after fail_next must succeed"
    );
}

#[test]
fn error_display_texts_match_contract_and_hold_no_path() {
    let cases = [
        (
            AutostartError::NotSupported,
            "launch at login is not supported here",
        ),
        (
            AutostartError::NeedsApproval,
            "launch at login needs the user's approval in the system settings",
        ),
        (AutostartError::Failed, "launch at login failed"),
    ];

    for (error, expected) in cases {
        let _: &dyn std::error::Error = &error;
        let text = error.to_string();
        assert_eq!(text, expected);
        assert!(
            !text.contains('/') && !text.contains('\\'),
            "AutostartError Display text must never hold a path: {text:?}"
        );
    }
}
