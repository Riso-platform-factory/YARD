//! whose every call returns `SecretError::Unavailable`, with one diagnostic `ERROR`,
//! without touching the real system credential store.

use gpui::TestAppContext;
use yard_shell::{self as shell, Extension, SecretError, SecretStore};

yard_log_capture::install_before_main!();

#[gpui::test]
fn invalid_system_store_names_return_unavailable_with_one_error(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    let key = "user-token-xyz";
    let value = b"s3cr3t-value";

    let overlong_identifier = "a".repeat(1025);
    let invalid_cases = [
        ("", "Product"),
        ("a/b", "Product"),
        ("vn.example\nnotes", "Product"),
        (overlong_identifier.as_str(), "Product"),
        ("vn.example.notes", ""),
        ("vn.example.notes", "Bad\nProduct"),
    ];

    for (identifier, product_name) in invalid_cases {
        yard_log_capture::capture_logs_on_all_threads(|trace| {
            let app = cx.new_app();
            let store = SecretStore::system(identifier, product_name);
            let notes = app.update(|cx| {
                shell::set_secret_store(cx, store);
                Extension::new(cx, "notes").unwrap()
            });

            let task = app.read(|cx| notes.set_secret(key, value, cx));
            app.run_until_parked();
            assert_eq!(
                futures::FutureExt::now_or_never(task).expect("set_secret completed"),
                Err(SecretError::Unavailable),
                "set_secret on invalid system store ({identifier:?}, {product_name:?}) must return Unavailable"
            );
            let task = app.read(|cx| notes.get_secret(key, cx));
            app.run_until_parked();
            assert_eq!(
                futures::FutureExt::now_or_never(task)
                    .expect("get_secret completed")
                    .err(),
                Some(SecretError::Unavailable),
                "get_secret on invalid system store ({identifier:?}, {product_name:?}) must return Unavailable"
            );
            let task = app.read(|cx| notes.delete_secret(key, cx));
            app.run_until_parked();
            assert_eq!(
                futures::FutureExt::now_or_never(task).expect("delete_secret completed"),
                Err(SecretError::Unavailable),
                "delete_secret on invalid system store ({identifier:?}, {product_name:?}) must return Unavailable"
            );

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
                "invalid system store ({identifier:?}, {product_name:?}) must log exactly one ERROR: {records:#?}"
            );
            trace.assert_absent(
                &[key, "s3cr3t-value"],
                "logs must not contain secret key or value",
            );

            app.quit();
            app.run_until_parked();
        });
    }
}
