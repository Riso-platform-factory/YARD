//! `Product::new` checks the identifier inside the group `product{name,
//! version, identifier}`: `checked` at `debug`, and an identifier of the wrong
//! form is an `ERROR` there.
//!
//! This test captures `tracing` output and is alone in its file, so no other
//! test in this binary reaches the same log lines.

use yard_product::Product;

#[test]
fn checking_the_identifier_runs_inside_the_product_group() {
    yard_log_capture::capture_trace(|trace| {
        Product::new("sample", "9.9.9", "com.example.sample");
        Product::new("sample", "9.9.9", "sample");

        let groups = trace.groups();
        let group = |identifier: &str| {
            groups
                .iter()
                .find(|group| {
                    if group.name != "product" {
                        return false;
                    }
                    assert_eq!(
                        group.fields.keys().map(String::as_str).collect::<Vec<_>>(),
                        ["identifier", "name", "version"],
                        "the `product` group's fields"
                    );
                    group.fields.get("name").map(String::as_str) == Some("sample")
                        && group.fields.get("version").map(String::as_str) == Some("9.9.9")
                        && group.fields.get("identifier").map(String::as_str) == Some(identifier)
                })
                .unwrap_or_else(|| {
                    panic!("no `product` group for identifier {identifier:?}: {groups:?}")
                })
        };

        let accepted = trace.lines_in(group("com.example.sample"));
        assert!(
            accepted
                .iter()
                .any(|line| line.level == tracing::Level::DEBUG && line.message == "checked"),
            "the `product` group logs `checked` at debug: {accepted:?}"
        );
        assert!(
            !accepted
                .iter()
                .any(|line| line.level == tracing::Level::ERROR),
            "an identifier of the right form logs no error: {accepted:?}"
        );
        let refused = trace.lines_in(group("sample"));
        assert!(
            refused
                .iter()
                .any(|line| line.level == tracing::Level::ERROR),
            "an identifier of the wrong form is an ERROR in the `product` group: {refused:?}"
        );
    });
}
