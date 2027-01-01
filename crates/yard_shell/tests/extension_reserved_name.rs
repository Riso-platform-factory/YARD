//! Contract point 8 of `extension-toggle`: `Extension::new(cx, "extensions")`
//! returns `None` and logs an `ERROR`, as `yard` does.

use gpui::TestAppContext;

yard_log_capture::install_before_main!();

#[gpui::test]
fn extension_named_extensions_is_refused_with_an_error(cx: &mut TestAppContext) {
    let records = yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            assert!(
                yard_shell::Extension::new(cx, "extensions").is_none(),
                "`extensions` is a reserved settings key and must be refused by Extension::new"
            );
        });
        trace
            .records()
            .into_iter()
            .filter(|r| r.target.starts_with("yard_shell"))
            .collect::<Vec<_>>()
    });

    let errors: Vec<&str> = records
        .iter()
        .filter(|r| r.level == log::Level::Error)
        .map(|r| r.message.as_str())
        .collect();
    assert_eq!(
        errors.len(),
        1,
        "expected exactly one diagnostic ERROR when refusing `extensions`: {records:#?}"
    );
    assert!(
        errors[0].contains("extensions"),
        "diagnostic ERROR must mention `extensions`: {}",
        errors[0]
    );
}
