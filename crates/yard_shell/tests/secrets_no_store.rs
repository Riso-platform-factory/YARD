//! returns `SecretError::Unavailable` and logs one diagnostic `ERROR` per application.

use gpui::TestAppContext;
use yard_log_capture::DiagnosticRecord;
use yard_shell::{Extension, SecretError};

yard_log_capture::install_before_main!();

fn count_errors(records: &[DiagnosticRecord]) -> usize {
    records
        .iter()
        .filter(|record| record.level == log::Level::Error)
        .count()
}

fn records_since(trace: &yard_log_capture::Trace, from: usize) -> Vec<DiagnosticRecord> {
    trace.records()[from..]
        .iter()
        .filter(|record| record.target.starts_with("yard_shell"))
        .cloned()
        .collect()
}

#[gpui::test]
fn calls_without_secret_store_return_unavailable_with_one_error_per_app(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let key = "user-token-xyz";
        let value = b"s3cr3t-value";

        let first_app = cx.new_app();
        let second_app = cx.new_app();
        let first_notes = first_app.update(|cx| Extension::new(cx, "notes").unwrap());
        let second_notes = second_app.update(|cx| Extension::new(cx, "notes").unwrap());

        // First application: first call logs one ERROR; follow-up calls log none.
        let mark = trace.records().len();
        let task = first_app.read(|cx| first_notes.set_secret(key, value, cx));
        first_app.run_until_parked();
        assert_eq!(
            futures::FutureExt::now_or_never(task).expect("set_secret completed"),
            Err(SecretError::Unavailable),
            "first app set_secret without store must return Unavailable"
        );
        let first_initial = records_since(trace, mark);
        assert_eq!(
            count_errors(&first_initial),
            1,
            "first call without secret store in first app must log one ERROR: {first_initial:#?}"
        );

        let mark = trace.records().len();
        let task = first_app.read(|cx| first_notes.get_secret(key, cx));
        first_app.run_until_parked();
        assert_eq!(
            futures::FutureExt::now_or_never(task)
                .expect("get_secret completed")
                .err(),
            Some(SecretError::Unavailable),
            "first app get_secret without store must return Unavailable"
        );
        let task = first_app.read(|cx| first_notes.delete_secret(key, cx));
        first_app.run_until_parked();
        assert_eq!(
            futures::FutureExt::now_or_never(task).expect("delete_secret completed"),
            Err(SecretError::Unavailable),
            "first app delete_secret without store must return Unavailable"
        );
        let first_followup = records_since(trace, mark);
        assert_eq!(
            count_errors(&first_followup),
            0,
            "subsequent calls without secret store in the same app must log no ERROR: {first_followup:#?}"
        );

        // Second application: first call logs one ERROR of its own; follow-up calls log none.
        let mark = trace.records().len();
        let task = second_app.read(|cx| second_notes.get_secret(key, cx));
        second_app.run_until_parked();
        assert_eq!(
            futures::FutureExt::now_or_never(task)
                .expect("get_secret completed")
                .err(),
            Some(SecretError::Unavailable),
            "second app get_secret without store must return Unavailable"
        );
        let second_initial = records_since(trace, mark);
        assert_eq!(
            count_errors(&second_initial),
            1,
            "first call without secret store in second app must log one ERROR: {second_initial:#?}"
        );

        let mark = trace.records().len();
        let task = second_app.read(|cx| second_notes.set_secret(key, value, cx));
        second_app.run_until_parked();
        assert_eq!(
            futures::FutureExt::now_or_never(task).expect("set_secret completed"),
            Err(SecretError::Unavailable),
            "second app set_secret without store must return Unavailable"
        );
        let task = second_app.read(|cx| second_notes.delete_secret(key, cx));
        second_app.run_until_parked();
        assert_eq!(
            futures::FutureExt::now_or_never(task).expect("delete_secret completed"),
            Err(SecretError::Unavailable),
            "second app delete_secret without store must return Unavailable"
        );
        let second_followup = records_since(trace, mark);
        assert_eq!(
            count_errors(&second_followup),
            0,
            "subsequent calls without secret store in second app must log no ERROR: {second_followup:#?}"
        );

        trace.assert_absent(
            &[key, "s3cr3t-value"],
            "logs must not contain secret key or value",
        );

        first_app.quit();
        first_app.run_until_parked();
        second_app.quit();
        second_app.run_until_parked();
    });
}
