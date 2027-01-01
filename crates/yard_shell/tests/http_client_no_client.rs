//! Calling `Extension::http_client` before `set_http_client` returns a client that refuses
//! every request and logs one diagnostic `ERROR`.

use gpui::TestAppContext;
use yard_shell::{
    self as shell,
    yard_http::http_client::{AsyncBody, HttpClient as _},
};

yard_log_capture::install_before_main!();

#[gpui::test]
fn http_client_before_set_refuses_requests_with_one_error(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let records = yard_log_capture::capture_logs_on_all_threads(|trace| {
        let app = cx.new_app();
        let notes = app.update(|cx| shell::Extension::new(cx, "notes").unwrap());

        let notes_a = notes.clone();
        let client_a = app.read(move |cx| notes_a.http_client(cx));
        let first = futures::executor::block_on(client_a.get(
            "http://127.0.0.1:1/never",
            AsyncBody::empty(),
            true,
        ));
        assert!(
            first.is_err(),
            "request before set_http_client must be refused, got {:?}",
            first.ok().map(|r| r.status())
        );
        let second = futures::executor::block_on(client_a.get(
            "http://127.0.0.1:1/never-same-handle",
            AsyncBody::empty(),
            true,
        ));
        assert!(
            second.is_err(),
            "second request on same handle before set_http_client must be refused, got {:?}",
            second.ok().map(|r| r.status())
        );

        let client_b = app.read(move |cx| notes.http_client(cx));
        let third = futures::executor::block_on(client_b.get(
            "http://127.0.0.1:1/never-again",
            AsyncBody::empty(),
            true,
        ));
        assert!(
            third.is_err(),
            "request on second handle before set_http_client must also be refused, got {:?}",
            third.ok().map(|r| r.status())
        );

        app.quit();
        app.run_until_parked();

        trace
            .records()
            .into_iter()
            .filter(|r| r.target.starts_with("yard_shell") || r.target.starts_with("yard_http"))
            .collect::<Vec<_>>()
    });
    let errors: Vec<_> = records
        .iter()
        .filter(|r| r.level == log::Level::Error)
        .collect();
    assert_eq!(
        errors.len(),
        1,
        "requests with no HTTP client set must log exactly one ERROR: {records:#?}"
    );
}
