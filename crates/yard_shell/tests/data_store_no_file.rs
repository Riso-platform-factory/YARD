//! Calling `read_data` or `write_data` when no data file was set returns `DataError::Unavailable`
//! and logs one diagnostic `ERROR`.

use gpui::TestAppContext;
use yard_shell::{self as shell, DataError};

yard_log_capture::install_before_main!();

#[gpui::test]
fn request_without_data_file_returns_unavailable_and_logs_one_error(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let records = yard_log_capture::capture_logs_on_all_threads(|trace| {
        let app = cx.new_app();
        let notes = app.update(|cx| shell::Extension::new(cx, "notes").unwrap());

        let first = futures::executor::block_on(app.read(|cx| notes.read_data(cx, |_| Ok(()))));
        assert!(
            matches!(first, Err(DataError::Unavailable)),
            "expected Unavailable when no data file is set, got {first:?}"
        );

        let second = futures::executor::block_on(app.read(|cx| notes.write_data(cx, |_| Ok(()))));
        assert!(
            matches!(second, Err(DataError::Unavailable)),
            "expected Unavailable on second request, got {second:?}"
        );

        trace
            .records()
            .into_iter()
            .filter(|r| r.target.starts_with("yard_shell") || r.target.starts_with("yard_data"))
            .collect::<Vec<_>>()
    });
    let errors: Vec<_> = records
        .iter()
        .filter(|r| r.level == log::Level::Error)
        .collect();
    assert_eq!(
        errors.len(),
        1,
        "requests with no data file set must log exactly one ERROR: {records:#?}"
    );
}
