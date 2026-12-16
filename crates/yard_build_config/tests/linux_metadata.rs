//! Acceptance tests for `[release.linux]` in `product.toml`
//! (linux-flatpak part A, YARD #39): parsing, strict validation, and backward
//! compatibility when absent.
//!
//! Seams required in `yard_build_config`:
//! - `yard_build_config::LinuxRelease` (`#[derive(Debug, Clone, PartialEq, Eq, Default)]`)
//!   with public fields:
//!   - `pub comment: Option<String>`
//!   - `pub categories: Vec<String>`
//!   - `pub metainfo: Option<PathBuf>`
//! - `yard_build_config::BuildConfig::linux: LinuxRelease` (default `LinuxRelease::default()`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use yard_build_config::LinuxRelease;

const ICON_BYTES: &[u8] = include_bytes!("configs/plain/icon.png");

const VALID_METAINFO_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<component type="desktop-application">
  <id>com.example.sample</id>
  <metadata_license>CC0-1.0</metadata_license>
  <project_license>MIT</project_license>
  <summary>Sample desktop application</summary>
  <description>
    <p>A sample application for testing Linux release metadata.</p>
  </description>
</component>
"#;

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
        "yard_build_config-linux-metadata-{}-{}",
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

/// Encodes `value` as a TOML basic string.
fn toml_basic_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn toml_string_list(items: &[&str]) -> String {
    let inner: Vec<String> = items.iter().map(|item| toml_basic_string(item)).collect();
    format!("[{}]", inner.join(", "))
}

#[test]
fn absent_or_empty_linux_table_gives_default_and_leaves_existing_configs_valid() {
    assert_eq!(
        LinuxRelease::default(),
        LinuxRelease {
            network: false,
            license: None,
            license_file: None,
            description: None,
            maintainer: None,
            comment: None,
            categories: Vec::new(),
            metainfo: None,
        }
    );

    for extra in ["", "[release]\n", "[release.linux]\n"] {
        let (_folder, path) = config_with(extra);
        let config = yard_build_config::read(&path).unwrap();
        assert_eq!(config.linux, LinuxRelease::default(), "{extra:?}");
        assert_eq!(config.name, "sample");
        assert_eq!(config.version, "0.1.0");
        assert_eq!(config.identifier, "com.example.sample");
        assert_eq!(config.url_scheme, "sample");
    }

    for name in ["plain", "spaced", "other", "signed", "file-types"] {
        let parsed = yard_build_config::read(&under_test(name)).unwrap();
        assert_eq!(parsed.linux, LinuxRelease::default(), "{name}");
    }

    let yard_config = yard_build_config::read(&yard().join("product.toml")).unwrap();
    assert_eq!(yard_config.linux, LinuxRelease::default());
}

#[test]
fn valid_linux_release_reads_comment_categories_and_canonical_metainfo() {
    // Comment only (including leading/trailing spaces, backslash, tab, semicolon, UTF-8).
    let raw_comment = " Fast\\clean\tnotes; café ";
    let (_folder, path) = config_with(&format!(
        "[release.linux]\ncomment = {}\n",
        toml_basic_string(raw_comment)
    ));
    let config = yard_build_config::read(&path).unwrap();
    assert_eq!(
        config.linux,
        LinuxRelease {
            network: false,
            license: None,
            license_file: None,
            description: None,
            maintainer: None,
            comment: Some(raw_comment.into()),
            categories: Vec::new(),
            metainfo: None,
        }
    );

    // Categories only (preserves declared order).
    let (_folder, path) = config_with(
        "[release.linux]\n\
         categories = [\"Development\", \"IDE\", \"RevisionControl\"]\n",
    );
    let config = yard_build_config::read(&path).unwrap();
    assert_eq!(
        config.linux,
        LinuxRelease {
            network: false,
            license: None,
            license_file: None,
            description: None,
            maintainer: None,
            comment: None,
            categories: vec!["Development".into(), "IDE".into(), "RevisionControl".into(),],
            metainfo: None,
        }
    );

    // Metainfo only (sibling file, canonicalized).
    let (folder, path) = config_with("[release.linux]\nmetainfo = \"app.metainfo.xml\"\n");
    let metainfo = folder.path().join("app.metainfo.xml");
    std::fs::write(&metainfo, VALID_METAINFO_XML).unwrap();
    let config = yard_build_config::read(&path).unwrap();
    assert_eq!(
        config.linux,
        LinuxRelease {
            network: false,
            license: None,
            license_file: None,
            description: None,
            maintainer: None,
            comment: None,
            categories: Vec::new(),
            metainfo: Some(metainfo.canonicalize().unwrap()),
        }
    );

    // All three fields together, with metainfo in a relative subdirectory and
    // alongside other `[release.*]` tables.
    let (folder, path) = config_with(
        "[release.macos]\n\
         dmg = true\n\
         [release.linux]\n\
         comment = \"Edit and organize notes\"\n\
         categories = [\"Utility\", \"TextEditor\"]\n\
         metainfo = \"linux/com.example.sample.metainfo.xml\"\n",
    );
    let nested = folder.path().join("linux/com.example.sample.metainfo.xml");
    std::fs::create_dir_all(nested.parent().unwrap()).unwrap();
    std::fs::write(&nested, VALID_METAINFO_XML).unwrap();
    let config = yard_build_config::read(&path).unwrap();
    assert!(config.macos.dmg);
    assert_eq!(
        config.linux,
        LinuxRelease {
            network: false,
            license: None,
            license_file: None,
            description: None,
            maintainer: None,
            comment: Some("Edit and organize notes".into()),
            categories: vec!["Utility".into(), "TextEditor".into()],
            metainfo: Some(nested.canonicalize().unwrap()),
        }
    );
}

#[test]
fn registered_main_and_additional_categories_are_accepted() {
    // Every standard freedesktop Main Category without a companion requirement
    // is accepted on its own.
    for main in [
        "AudioVideo",
        "Development",
        "Education",
        "HealthFitness",
        "Game",
        "Graphics",
        "Network",
        "Office",
        "Science",
        "Settings",
        "System",
        "Utility",
    ] {
        let (_folder, path) = config_with(&format!(
            "[release.linux]\ncategories = {}\n",
            toml_string_list(&[main])
        ));
        let config = yard_build_config::read(&path)
            .unwrap_or_else(|err| panic!("main category {main:?} must be accepted: {err}"));
        assert_eq!(config.linux.categories, vec![main.to_owned()]);
    }

    // Main categories combined with registered Additional Categories (in either order).
    for list in [
        &["AudioVideo", "Audio", "Music"][..],
        &["AudioVideo", "Video", "Player"][..],
        &["Development", "IDE", "Building", "Debugger"][..],
        &["TextEditor", "Utility"][..],
        &["Graphics", "2DGraphics", "VectorGraphics", "Viewer"][..],
        &["Network", "WebBrowser", "Email", "FileTransfer"][..],
        &["Office", "WordProcessor", "Spreadsheet", "Calendar"][..],
        &["System", "TerminalEmulator", "Monitor", "Filesystem"][..],
        &["Utility", "Calculator", "Clock", "Archiving"][..],
        &["Education", "Math", "Languages"][..],
        &["Science", "Physics", "Astronomy"][..],
        &["Game", "LogicGame", "BoardGame"][..],
        &["Settings", "DesktopSettings", "Security"][..],
    ] {
        let (_folder, path) = config_with(&format!(
            "[release.linux]\ncategories = {}\n",
            toml_string_list(list)
        ));
        let config = yard_build_config::read(&path)
            .unwrap_or_else(|err| panic!("categories {list:?} must be accepted: {err}"));
        let expected: Vec<String> = list.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(config.linux.categories, expected);
    }
}

#[test]
fn unknown_keys_and_non_table_release_linux_are_refused_naming_the_field() {
    refused(config_with("[release]\nlinux = true\n"), "release.linux");
    refused(config_with("[release]\nlinux = \"deb\"\n"), "release.linux");
    refused(
        config_with("[release]\nlinux = [\"Utility\"]\n"),
        "release.linux",
    );
    refused(
        config_with("[release.linux]\nformat = \"flatpak\"\n"),
        "release.linux.format",
    );
    refused(
        config_with("[release.linux]\nzeta = 1\nalpha = 2\n"),
        "release.linux.alpha",
    );
}

#[test]
fn invalid_linux_comment_is_refused_naming_the_field() {
    for bad in [
        "\"\"",
        "\"   \"",
        "\"\\t\"",
        "\"first\\nsecond\"",
        "\"first\\rsecond\"",
        "\"first\\r\\nsecond\"",
        "123",
        "true",
        "[\"one\"]",
        "{ text = \"one\" }",
    ] {
        refused(
            config_with(&format!("[release.linux]\ncomment = {bad}\n")),
            "release.linux.comment",
        );
    }
}

#[test]
fn invalid_linux_categories_are_refused_naming_the_field() {
    // Wrong types and empty list.
    for bad in [
        "[]",
        "\"Utility\"",
        "123",
        "true",
        "{ main = \"Utility\" }",
        "[123]",
        "[true]",
        "[\"Utility\", 2]",
        "[\"\"]",
        "[\"   \"]",
        "[\"Utility\", \"\"]",
        "[\"Utility;TextEditor\"]",
        "[\" Utility \"]",
        "[\"Utility\\n\"]",
    ] {
        refused(
            config_with(&format!("[release.linux]\ncategories = {bad}\n")),
            "release.linux.categories",
        );
    }

    // Additional categories alone (no Main Category).
    for no_main in [
        &["TextEditor"][..],
        &["IDE"][..],
        &["WebBrowser"][..],
        &["2DGraphics", "Viewer"][..],
        &["WordProcessor", "Spreadsheet"][..],
        &["TerminalEmulator"][..],
    ] {
        refused(
            config_with(&format!(
                "[release.linux]\ncategories = {}\n",
                toml_string_list(no_main)
            )),
            "release.linux.categories",
        );
    }

    // Unregistered or wrong-case categories.
    for bad_list in [
        &["NotACategory"][..],
        &["Utility", "NotACategory"][..],
        &["Productivity"][..],
        &["Tools"][..],
        &["utility"][..],
        &["DEVELOPMENT"][..],
        &["Utility", "texteditor"][..],
    ] {
        refused(
            config_with(&format!(
                "[release.linux]\ncategories = {}\n",
                toml_string_list(bad_list)
            )),
            "release.linux.categories",
        );
    }

    // Duplicates.
    for dupes in [
        &["Utility", "Utility"][..],
        &["Development", "IDE", "IDE"][..],
        &["Office", "Utility", "Office"][..],
    ] {
        refused(
            config_with(&format!(
                "[release.linux]\ncategories = {}\n",
                toml_string_list(dupes)
            )),
            "release.linux.categories",
        );
    }
}

#[test]
fn audio_and_video_without_audiovideo_are_refused_naming_the_field() {
    // The freedesktop Main Categories registry requires `AudioVideo` whenever
    // `Audio` or `Video` is present (even alongside other categories).
    for missing_companion in [
        &["Audio"][..],
        &["Video"][..],
        &["Video", "Player"][..],
        &["Audio", "Music"][..],
        &["Audio", "Video"][..],
        &["Utility", "Audio"][..],
        &["Utility", "Video"][..],
    ] {
        refused(
            config_with(&format!(
                "[release.linux]\ncategories = {}\n",
                toml_string_list(missing_companion)
            )),
            "release.linux.categories",
        );
    }
}

#[test]
fn audio_and_video_with_audiovideo_are_accepted() {
    for valid in [
        &["AudioVideo", "Audio"][..],
        &["Audio", "AudioVideo"][..],
        &["AudioVideo", "Video"][..],
        &["Video", "AudioVideo"][..],
        &["AudioVideo", "Audio", "Video"][..],
    ] {
        let (_folder, path) = config_with(&format!(
            "[release.linux]\ncategories = {}\n",
            toml_string_list(valid)
        ));
        let config = yard_build_config::read(&path)
            .unwrap_or_else(|err| panic!("categories {valid:?} must be accepted: {err}"));
        let expected: Vec<String> = valid.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(config.linux.categories, expected);
    }
}

#[test]
fn invalid_linux_metainfo_path_is_refused_naming_the_field() {
    // Empty, whitespace, multiline, wrong type.
    for bad in [
        "\"\"",
        "\"   \"",
        "\"app.metainfo.xml\\n\"",
        "\"app.metainfo.xml\\r\"",
        "123",
        "false",
        "[\"app.metainfo.xml\"]",
        "{ path = \"app.metainfo.xml\" }",
    ] {
        refused(
            config_with(&format!("[release.linux]\nmetainfo = {bad}\n")),
            "release.linux.metainfo",
        );
    }

    // Missing file.
    refused(
        config_with("[release.linux]\nmetainfo = \"missing.metainfo.xml\"\n"),
        "release.linux.metainfo",
    );

    // Path pointing to a directory rather than a file.
    let (folder, path) = config_with("[release.linux]\nmetainfo = \"meta_dir\"\n");
    std::fs::create_dir_all(folder.path().join("meta_dir")).unwrap();
    refused((folder, path), "release.linux.metainfo");

    // Absolute path (even when the target file exists).
    let (folder, path) = config_with("");
    let existing = folder.path().join("abs.metainfo.xml");
    std::fs::write(&existing, VALID_METAINFO_XML).unwrap();
    let abs = existing.canonicalize().unwrap();
    let abs_toml = toml_basic_string(&abs.display().to_string());
    std::fs::write(
        &path,
        format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"com.example.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"icon.png\"\n\
             [release.linux]\n\
             metainfo = {abs_toml}\n"
        ),
    )
    .unwrap();
    refused((folder, path), "release.linux.metainfo");
}
