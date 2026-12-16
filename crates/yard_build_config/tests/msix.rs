//! Acceptance tests for `[release.windows.msix]` in `product.toml`
//! (windows-msix part A, YARD #38): parsing, strict validation, and backward
//! compatibility when absent.
//!
//! Seams required in `yard_build_config`:
//! - `yard_build_config::MsixConfig` (`#[derive(Debug, Clone, PartialEq, Eq)]`)
//!   with public fields:
//!   - `pub identity_name: String`
//!   - `pub publisher: String`
//!   - `pub publisher_display_name: String`
//!   - `pub version: Option<String>`
//! - `yard_build_config::WindowsRelease::msix: Option<MsixConfig>` (default `None`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use yard_build_config::{MsixConfig, WindowsRelease, WindowsSigning};

const ICON_BYTES: &[u8] = include_bytes!("configs/plain/icon.png");

/// A folder of its own under the system's temporary folder, removed when it
/// drops.
struct TempDir(PathBuf);
impl TempDir {
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tempdir() -> TempDir {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "yard_build_config-msix-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    TempDir(path)
}

/// Writes a valid minimal `product.toml` followed by `extra` and a valid
/// `icon.png` in a temporary folder.
fn config_with(extra: &str) -> (TempDir, PathBuf) {
    let folder = tempdir();
    let path = folder.path().join("product.toml");
    std::fs::write(
        &path,
        format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"com.example.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"icon.png\"\n\
             {extra}"
        ),
    )
    .unwrap();
    std::fs::write(folder.path().join("icon.png"), ICON_BYTES).unwrap();
    (folder, path)
}

/// A config under test in `tests/configs/`.
fn under_test(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/configs")
        .join(name)
        .join("product.toml")
}

/// The yard application's folder.
fn yard() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/yard")
}

/// Asserts that reading fails naming the file and the exact field `key` in
/// backticks.
fn refused((_folder, path): (TempDir, PathBuf), key: &str) -> String {
    let error = yard_build_config::read(&path).unwrap_err().to_string();
    assert!(
        error.contains(&path.display().to_string()),
        "error should name the config file {path:?}: {error}"
    );
    assert!(
        error.contains(&format!("`{key}`")),
        "error should name `{key}` in backticks: {error}"
    );
    error
}

/// Encodes `value` as a TOML basic string, escaping control characters and
/// XML-invalid non-characters (`U+FFFE`, `U+FFFF`) with valid `\uXXXX` escapes
/// so the TOML parser accepts them and hands the raw scalar values to config
/// validation.
fn toml_basic_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if (c as u32) < 0x20 || matches!(c, '\u{FFFE}' | '\u{FFFF}') => {
                out.push_str(&format!("\\u{:04X}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn valid_msix_toml(
    identity_name: &str,
    publisher: &str,
    publisher_display_name: &str,
    version: Option<&str>,
) -> String {
    let mut section = format!(
        "[release.windows.msix]\n\
         identity_name = {}\n\
         publisher = {}\n\
         publisher_display_name = {}\n",
        toml_basic_string(identity_name),
        toml_basic_string(publisher),
        toml_basic_string(publisher_display_name),
    );
    if let Some(version) = version {
        section.push_str(&format!("version = {}\n", toml_basic_string(version)));
    }
    section
}

#[test]
fn absent_msix_table_gives_none_and_leaves_everything_else_unchanged() {
    assert_eq!(WindowsRelease::default().msix, None);

    for extra in [
        "",
        "[release]\n",
        "[release.windows]\n",
        "[release.windows.signing]\n",
    ] {
        let (_folder, path) = config_with(extra);
        let config = yard_build_config::read(&path).unwrap();
        assert_eq!(config.windows.msix, None, "{extra:?}");
        assert_eq!(config.name, "sample");
        assert_eq!(config.version, "0.1.0");
        assert_eq!(config.identifier, "com.example.sample");
        assert_eq!(config.url_scheme, "sample");
    }

    for name in ["plain", "spaced", "other", "signed", "file-types"] {
        let parsed = yard_build_config::read(&under_test(name)).unwrap();
        assert_eq!(parsed.windows.msix, None, "{name}");
    }

    let yard_config = yard_build_config::read(&yard().join("product.toml")).unwrap();
    assert_eq!(yard_config.windows.msix, None);
}

#[test]
fn valid_msix_config_reads_all_fields_with_and_without_version_and_signing() {
    let (_folder, path) = config_with(&valid_msix_toml(
        "Contoso.Sample-App",
        "CN=Contoso Test, O=Contoso, C=US",
        "Contoso Ltd",
        None,
    ));
    let config = yard_build_config::read(&path).unwrap();
    assert_eq!(
        config.windows.msix,
        Some(MsixConfig {
            identity_name: "Contoso.Sample-App".into(),
            publisher: "CN=Contoso Test, O=Contoso, C=US".into(),
            publisher_display_name: "Contoso Ltd".into(),
            version: None,
        })
    );
    assert_eq!(config.windows.signing, None);

    let (_folder, path) = config_with(&format!(
        "[release.windows.signing]\n\
         timestamp_url = \"https://ts.example.com/tsa\"\n\
         {}",
        valid_msix_toml(
            "12345Contoso.Sample",
            "CN=12345678-1234-1234-1234-1234567890AB",
            "Contoso & <Partners> \"Ltd\" 'Co'",
            Some("1.2.3.4"),
        )
    ));
    let config = yard_build_config::read(&path).unwrap();
    assert_eq!(
        config.windows.signing,
        Some(WindowsSigning {
            timestamp_url: "https://ts.example.com/tsa".into(),
        })
    );
    assert_eq!(
        config.windows.msix,
        Some(MsixConfig {
            identity_name: "12345Contoso.Sample".into(),
            publisher: "CN=12345678-1234-1234-1234-1234567890AB".into(),
            publisher_display_name: "Contoso & <Partners> \"Ltd\" 'Co'".into(),
            version: Some("1.2.3.4".into()),
        })
    );
}

#[test]
fn valid_identity_names_publishers_and_versions_at_boundaries_are_accepted() {
    let fifty = "a".repeat(50);
    for identity_name in ["abc", "vn.risotech.yard", "12345Contoso.Yard-App", &fifty] {
        let (_folder, path) = config_with(&valid_msix_toml(
            identity_name,
            "CN=Contoso",
            "Contoso",
            None,
        ));
        let config = yard_build_config::read(&path).unwrap();
        assert_eq!(
            config.windows.msix.as_ref().unwrap().identity_name,
            identity_name
        );
    }

    for publisher in [
        "CN=Contoso",
        "CN=Contoso, O=Contoso Ltd, C=US",
        "CN=12345678-1234-1234-1234-1234567890AB",
        "CN=\"Contoso, Inc.\", O=Contoso, C=US",
        "CN=Contoso & Sons, O=R&D, C=US",
        "OID.2.5.4.3=Contoso, C=US",
    ] {
        let (_folder, path) = config_with(&valid_msix_toml(
            "Contoso.Sample",
            publisher,
            "Contoso",
            None,
        ));
        let config = yard_build_config::read(&path).unwrap();
        assert_eq!(config.windows.msix.as_ref().unwrap().publisher, publisher);
    }

    for version in ["0.0.0.0", "0.1.0.0", "1.2.3.4", "65535.65535.65535.65535"] {
        let (_folder, path) = config_with(&valid_msix_toml(
            "Contoso.Sample",
            "CN=Contoso",
            "Contoso",
            Some(version),
        ));
        let config = yard_build_config::read(&path).unwrap();
        assert_eq!(
            config.windows.msix.as_ref().unwrap().version.as_deref(),
            Some(version)
        );
    }
}

#[test]
fn unknown_keys_and_non_table_msix_are_refused_naming_the_field() {
    refused(
        config_with("[release.windows]\nmsix = true\n"),
        "release.windows.msix",
    );
    refused(
        config_with("[release.windows]\nmsix = \"yes\"\n"),
        "release.windows.msix",
    );
    refused(
        config_with(&format!(
            "{}profile = \"store\"\n",
            valid_msix_toml("Contoso.Sample", "CN=Contoso", "Contoso", None)
        )),
        "release.windows.msix.profile",
    );
    refused(
        config_with(&format!(
            "{}zeta = 1\nalpha = 2\n",
            valid_msix_toml("Contoso.Sample", "CN=Contoso", "Contoso", None)
        )),
        "release.windows.msix.alpha",
    );
}

#[test]
fn missing_empty_wrong_type_and_multiline_msix_fields_are_refused() {
    // Missing required keys.
    refused(
        config_with(
            "[release.windows.msix]\n\
             publisher = \"CN=Contoso\"\n\
             publisher_display_name = \"Contoso\"\n",
        ),
        "release.windows.msix.identity_name",
    );
    refused(
        config_with(
            "[release.windows.msix]\n\
             identity_name = \"Contoso.Sample\"\n\
             publisher_display_name = \"Contoso\"\n",
        ),
        "release.windows.msix.publisher",
    );
    refused(
        config_with(
            "[release.windows.msix]\n\
             identity_name = \"Contoso.Sample\"\n\
             publisher = \"CN=Contoso\"\n",
        ),
        "release.windows.msix.publisher_display_name",
    );

    // Empty, whitespace-only, wrong types, and line breaks.
    for (field, bad_value) in [
        ("identity_name", "\"\""),
        ("identity_name", "\"   \""),
        ("identity_name", "123"),
        ("identity_name", "true"),
        ("identity_name", "[\"Contoso.Sample\"]"),
        ("identity_name", "\"Contoso\\nSample\""),
        ("publisher", "\"\""),
        ("publisher", "\"   \""),
        ("publisher", "42"),
        ("publisher", "false"),
        ("publisher", "\"CN=Contoso\\nO=Org\""),
        ("publisher_display_name", "\"\""),
        ("publisher_display_name", "\"   \""),
        ("publisher_display_name", "7"),
        ("publisher_display_name", "true"),
        ("publisher_display_name", "\"Contoso\\nLtd\""),
        ("publisher_display_name", "\"Contoso\\rLtd\""),
        ("version", "\"\""),
        ("version", "\"   \""),
        ("version", "1234"),
        ("version", "true"),
        ("version", "\"1.0.0.0\\n\""),
    ] {
        let mut lines = vec!["[release.windows.msix]".to_owned()];
        for (k, default_val) in [
            ("identity_name", "\"Contoso.Sample\""),
            ("publisher", "\"CN=Contoso\""),
            ("publisher_display_name", "\"Contoso\""),
        ] {
            if k == field {
                lines.push(format!("{k} = {bad_value}"));
            } else {
                lines.push(format!("{k} = {default_val}"));
            }
        }
        if field == "version" {
            lines.push(format!("version = {bad_value}"));
        }
        let extra = format!("{}\n", lines.join("\n"));
        refused(
            config_with(&extra),
            &format!("release.windows.msix.{field}"),
        );
    }
}

#[test]
fn invalid_msix_identity_names_are_refused() {
    let too_long = "a".repeat(51);
    for bad in [
        "a",
        "ab",
        too_long.as_str(),
        "Contoso_Sample",
        "Contoso Sample",
        "Contoso/Sample",
        "Contoso\\Sample",
        "Contoso:Sample",
        "Contoso!Sample",
        "Contoso.Việt",
        "Contoso.App.",
        "...",
        "CON",
        "con",
        "PRN",
        "AUX",
        "NUL",
        "COM1",
        "com9",
        "LPT1",
        "lpt9",
        "CON.App",
        "nul.yard",
        "COM1.App",
        "xn--yard",
    ] {
        refused(
            config_with(&valid_msix_toml(bad, "CN=Contoso", "Contoso", None)),
            "release.windows.msix.identity_name",
        );
    }
}

#[test]
fn invalid_msix_publishers_are_refused() {
    for bad in [
        "Contoso",
        "Contoso Ltd",
        "=Contoso",
        "CN=",
        "CN=   ",
        "FOO=Contoso",
        "CN=Contoso, ",
        "CN=Contoso, =Org",
        "CN=Contoso, BAD=Org",
        "CN=Contoso, O=",
        "CN=Contoso<Bad>",
        "CN=Contoso;Bad",
        "CN=Contoso#Bad",
    ] {
        refused(
            config_with(&valid_msix_toml("Contoso.Sample", bad, "Contoso", None)),
            "release.windows.msix.publisher",
        );
    }
}

#[test]
fn invalid_msix_versions_are_refused() {
    for bad in [
        "1",
        "1.2",
        "1.2.3",
        "1.2.3.4.5",
        "1.2.3.",
        ".1.2.3",
        "65536.0.0.0",
        "0.65536.0.0",
        "0.0.65536.0",
        "0.0.0.65536",
        "999999.0.0.0",
        "1.2.3.0-beta",
        "1.2.-1.0",
        "+1.2.3.0",
        "1.2.3.a",
        "1.2.3. 0",
        "01.2.3.0",
        "1.02.3.0",
        "1.2.03.0",
        "1.2.3.00",
    ] {
        refused(
            config_with(&valid_msix_toml(
                "Contoso.Sample",
                "CN=Contoso",
                "Contoso",
                Some(bad),
            )),
            "release.windows.msix.version",
        );
    }
}

#[test]
fn xml_invalid_characters_in_msix_fields_are_refused() {
    // XML 1.0 forbids C0 controls other than tab, LF, CR, as well as U+FFFE
    // and U+FFFF.
    for bad_char in [
        '\u{FFFE}', '\u{FFFF}', '\u{0000}', '\u{0007}', '\u{000B}', '\u{000C}', '\u{001F}',
    ] {
        let bad_id = format!("Contoso{bad_char}Sample");
        refused(
            config_with(&valid_msix_toml(&bad_id, "CN=Contoso", "Contoso", None)),
            "release.windows.msix.identity_name",
        );

        let bad_pub = format!("CN=Contoso{bad_char}Test");
        refused(
            config_with(&valid_msix_toml(
                "Contoso.Sample",
                &bad_pub,
                "Contoso",
                None,
            )),
            "release.windows.msix.publisher",
        );

        let bad_display = format!("Contoso{bad_char}Ltd");
        refused(
            config_with(&valid_msix_toml(
                "Contoso.Sample",
                "CN=Contoso",
                &bad_display,
                None,
            )),
            "release.windows.msix.publisher_display_name",
        );

        // Also verified when MsixConfig is validated directly.
        let direct_id = MsixConfig {
            identity_name: bad_id,
            publisher: "CN=Contoso".into(),
            publisher_display_name: "Contoso".into(),
            version: None,
        };
        let err = direct_id
            .validate()
            .expect_err("XML-invalid char in identity_name must fail validate()");
        assert!(
            err.contains("`release.windows.msix.identity_name`"),
            "{err}"
        );

        let direct_pub = MsixConfig {
            identity_name: "Contoso.Sample".into(),
            publisher: bad_pub,
            publisher_display_name: "Contoso".into(),
            version: None,
        };
        let err = direct_pub
            .validate()
            .expect_err("XML-invalid char in publisher must fail validate()");
        assert!(err.contains("`release.windows.msix.publisher`"), "{err}");

        let direct_display = MsixConfig {
            identity_name: "Contoso.Sample".into(),
            publisher: "CN=Contoso".into(),
            publisher_display_name: bad_display,
            version: None,
        };
        let err = direct_display
            .validate()
            .expect_err("XML-invalid char in publisher_display_name must fail validate()");
        assert!(
            err.contains("`release.windows.msix.publisher_display_name`"),
            "{err}"
        );
    }
}

#[test]
fn publisher_length_limit_counts_characters_not_utf8_bytes() {
    // 'ệ' is 3 UTF-8 bytes and 1 Unicode scalar value.
    // 3 ("CN=") + 4000 = 4003 chars, 12003 UTF-8 bytes (> 8192 bytes, < 8192 chars).
    let vietnamese_mid = format!("CN={}", "ệ".repeat(4000));
    assert!(vietnamese_mid.len() > 8192);
    assert!(vietnamese_mid.chars().count() < 8192);

    // 3 ("CN=") + 8189 = 8192 chars (exact character limit), 24570 UTF-8 bytes.
    let vietnamese_exact = format!("CN={}", "ệ".repeat(8189));
    assert_eq!(vietnamese_exact.chars().count(), 8192);
    assert!(vietnamese_exact.len() > 8192);

    // 3 ("CN=") + 8189 = 8192 ASCII chars (exact limit).
    let ascii_exact = format!("CN={}", "a".repeat(8189));
    assert_eq!(ascii_exact.chars().count(), 8192);

    for accepted in [&vietnamese_mid, &vietnamese_exact, &ascii_exact] {
        let (_folder, path) = config_with(&valid_msix_toml(
            "Contoso.Sample",
            accepted,
            "Contoso",
            None,
        ));
        let config = yard_build_config::read(&path).unwrap_or_else(|err| {
            panic!(
                "publisher with {} chars ({} bytes) must be accepted: {err}",
                accepted.chars().count(),
                accepted.len()
            )
        });
        assert_eq!(
            config.windows.msix.as_ref().unwrap().publisher,
            accepted.as_str()
        );
    }

    // 8193 characters must be refused (both ASCII and multi-byte Vietnamese).
    let ascii_too_long = format!("CN={}", "a".repeat(8190));
    assert_eq!(ascii_too_long.chars().count(), 8193);
    refused(
        config_with(&valid_msix_toml(
            "Contoso.Sample",
            &ascii_too_long,
            "Contoso",
            None,
        )),
        "release.windows.msix.publisher",
    );

    let vietnamese_too_long = format!("CN={}", "ệ".repeat(8190));
    assert_eq!(vietnamese_too_long.chars().count(), 8193);
    refused(
        config_with(&valid_msix_toml(
            "Contoso.Sample",
            &vietnamese_too_long,
            "Contoso",
            None,
        )),
        "release.windows.msix.publisher",
    );
}
