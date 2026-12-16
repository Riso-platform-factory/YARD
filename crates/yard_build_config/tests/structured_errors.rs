use std::path::PathBuf;
use yard_build_config::read;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/configs")
        .join(name)
        .join("product.toml")
}

#[test]
fn validation_errors_expose_static_schema_fields() {
    for (name, field) in [
        ("bad-missing-name", "name"),
        ("bad-identifier", "identifier"),
        ("bad-scheme", "url_scheme"),
        ("bad-update-url", "update_url"),
        ("bad-icon-small", "icon"),
        ("bad-unknown-key", "config"),
        ("bad-release-key", "release.macos"),
    ] {
        let error = read(&fixture(name)).unwrap_err();
        let actual: &'static str = error.field();
        assert_eq!(actual, field, "{name}: {error}");
        assert!(
            !error.to_string().is_empty(),
            "CLI retains a readable diagnostic"
        );
    }
}

#[test]
fn io_errors_classify_as_config_without_parsing_the_path() {
    let error = read(&fixture("private-`release.linux.maintainer`")).unwrap_err();
    let field: &'static str = error.field();
    assert_eq!(field, "config");
}
