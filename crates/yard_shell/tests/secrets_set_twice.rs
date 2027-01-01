//! first store stays active.

use gpui::TestAppContext;
use yard_shell::{self as shell, Extension, SecretError, SecretStore};

yard_log_capture::install_before_main!();

#[gpui::test]
fn set_secret_store_twice_is_refused_with_one_error_and_keeps_first_store(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let first = SecretStore::memory();
        let second = SecretStore::memory();
        let app = cx.new_app();
        let notes = app.update(|cx| {
            shell::set_secret_store(cx, first.clone());
            shell::set_secret_store(cx, second.clone());
            Extension::new(cx, "notes").unwrap()
        });

        let records: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.target.starts_with("yard_shell"))
            .collect();
        let errors: Vec<_> = records
            .iter()
            .filter(|record| record.level == log::Level::Error)
            .collect();
        assert_eq!(
            errors.len(),
            1,
            "calling set_secret_store twice must log exactly one ERROR: {records:#?}"
        );

        // The second store was refused, so arming it must not affect calls; arming the first must.
        second.fail_next(SecretError::Failed);
        let task = app.read(|cx| notes.set_secret("api-token", b"kept-in-first", cx));
        app.run_until_parked();
        futures::FutureExt::now_or_never(task)
            .expect("set_secret completed")
            .expect("second store must not be installed");

        first.fail_next(SecretError::Denied);
        let task = app.read(|cx| notes.get_secret("api-token", cx));
        app.run_until_parked();
        assert_eq!(
            futures::FutureExt::now_or_never(task)
                .expect("get_secret completed")
                .err(),
            Some(SecretError::Denied),
            "first store must stay active after a second set_secret_store call"
        );

        let task = app.read(|cx| notes.get_secret("api-token", cx));
        app.run_until_parked();
        let loaded = futures::FutureExt::now_or_never(task)
            .expect("get_secret completed")
            .unwrap()
            .expect("entry written through first store must be readable");
        assert_eq!(loaded.expose(), b"kept-in-first");

        app.quit();
        app.run_until_parked();
    });
}
