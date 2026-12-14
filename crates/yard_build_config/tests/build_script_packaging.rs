//! Acceptance tests for `windows-msix` part C (YARD #38): the `PRODUCT_PACKAGING`
//! build marker in `yard_build_config::build_script`.
//!
//! Seams required in `yard_build_config::build_script`:
//! - `pub fn directives_with_packaging(config: &Path, target_os: &str, out_dir: &Path, packaging: Option<&str>) -> Result<Vec<String>, String>`:
//!   - Emits `cargo:rerun-if-env-changed=PRODUCT_PACKAGING` (right after `PRODUCT_CONFIG`).
//!   - Emits `cargo:rustc-env=PRODUCT_PACKAGING=<value>` (right after `PRODUCT_UPDATE_URL`),
//!     where `<value>` is `"msix"` when `packaging == Some("msix")` and `""` when
//!     `packaging` is `None` or `Some("")`.
//!   - When `packaging == Some("msix")`, emits `cargo:rustc-env=PRODUCT_UPDATE_URL=`
//!     (empty) even when `update_url` is set in `product.toml`, while keeping all
//!     other `PRODUCT_*` variables and target files (`app.ico`, `app.rc`, etc.) intact.
//!   - When `packaging` is any other non-empty string (e.g. `"MSIX"`, `"inno"`,
//!     `"zip"`, `"bogus"`), returns `Err` mentioning `PRODUCT_PACKAGING` and writes
//!     nothing into `out_dir`.
//! - `pub fn directives(config: &Path, target_os: &str, out_dir: &Path) -> Result<Vec<String>, String>`
//!   delegates to `directives_with_packaging(config, target_os, out_dir, None)`.
//! - `pub fn run()` reads `PRODUCT_PACKAGING` from the process environment (without
//!   gating on `target_os`) and passes it to `directives_with_packaging`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use yard_build_config::build_script;

const FEED_URL: &str = "https://releases.example.com/latest.json";

struct TempDir(PathBuf);

impl TempDir {
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn tempdir() -> TempDir {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "yard_build_config-packaging-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    TempDir(path)
}

fn crate_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn repository() -> PathBuf {
    crate_dir()
        .ancestors()
        .nth(2)
        .expect("the repository root exists")
        .to_path_buf()
}

fn under_test(name: &str) -> PathBuf {
    crate_dir()
        .join("tests/configs")
        .join(name)
        .join("product.toml")
}

fn entry_names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn write_config_with_update_url(update_url: Option<&str>) -> (TempDir, PathBuf) {
    let dir = tempdir();
    let plain_dir = under_test("plain").parent().unwrap().to_path_buf();
    fs::copy(plain_dir.join("icon.png"), dir.path().join("icon.png")).unwrap();
    let mut text = fs::read_to_string(plain_dir.join("product.toml")).unwrap();
    if let Some(url) = update_url {
        text.push_str(&format!("update_url = {url:?}\n"));
    }
    let config_path = dir.path().join("product.toml");
    fs::write(&config_path, text).unwrap();
    (dir, config_path)
}

fn rustc_env<'a>(lines: &'a [String], key: &str) -> Option<&'a str> {
    let prefix = format!("cargo:rustc-env={key}=");
    lines.iter().find_map(|line| line.strip_prefix(&prefix))
}

#[test]
fn directives_with_msix_clears_update_url_and_emits_packaging_marker() {
    let (_cfg_dir, config_path) = write_config_with_update_url(Some(FEED_URL));

    for target_os in ["windows", "macos", "linux"] {
        let out_dir = tempdir();
        let lines = build_script::directives_with_packaging(
            &config_path,
            target_os,
            out_dir.path(),
            Some("msix"),
        )
        .unwrap_or_else(|e| panic!("msix directives should succeed on {target_os}: {e}"));

        assert!(
            lines
                .iter()
                .any(|line| line == "cargo:rerun-if-env-changed=PRODUCT_PACKAGING"),
            "{target_os}: must track PRODUCT_PACKAGING env changes: {lines:?}"
        );
        assert_eq!(
            rustc_env(&lines, "PRODUCT_UPDATE_URL"),
            Some(""),
            "{target_os}: MSIX build must emit empty PRODUCT_UPDATE_URL even when update_url is configured: {lines:?}"
        );
        assert_eq!(
            rustc_env(&lines, "PRODUCT_PACKAGING"),
            Some("msix"),
            "{target_os}: MSIX build must emit PRODUCT_PACKAGING=msix: {lines:?}"
        );
        assert_eq!(rustc_env(&lines, "PRODUCT_NAME"), Some("Lab"));
        assert_eq!(rustc_env(&lines, "PRODUCT_VERSION"), Some("0.1.0"));
        assert_eq!(
            rustc_env(&lines, "PRODUCT_IDENTIFIER"),
            Some("test.yard.lab")
        );
        assert_eq!(rustc_env(&lines, "PRODUCT_URL_SCHEME"), Some("yardlab"));
        assert!(
            lines.iter().all(|line| !line.contains(FEED_URL)),
            "{target_os}: configured update_url must not appear in MSIX build directives: {lines:?}"
        );

        if target_os == "windows" {
            assert_eq!(
                entry_names(out_dir.path()),
                ["app.ico", "app.rc"],
                "MSIX build on Windows must still write app.ico and app.rc"
            );
        }
    }
}

#[test]
fn directives_with_msix_and_no_update_url_emits_empty_update_url_and_msix_marker() {
    let (_cfg_dir, config_path) = write_config_with_update_url(None);
    let out_dir = tempdir();
    let lines = build_script::directives_with_packaging(
        &config_path,
        "windows",
        out_dir.path(),
        Some("msix"),
    )
    .unwrap();

    assert!(
        lines
            .iter()
            .any(|line| line == "cargo:rerun-if-env-changed=PRODUCT_PACKAGING"),
        "{lines:?}"
    );
    assert_eq!(rustc_env(&lines, "PRODUCT_UPDATE_URL"), Some(""));
    assert_eq!(rustc_env(&lines, "PRODUCT_PACKAGING"), Some("msix"));
}

#[test]
fn directives_without_packaging_keeps_update_url_and_emits_empty_packaging() {
    let (_cfg_dir, config_path) = write_config_with_update_url(Some(FEED_URL));

    for packaging in [None, Some("")] {
        let out_dir = tempdir();
        let lines = build_script::directives_with_packaging(
            &config_path,
            "windows",
            out_dir.path(),
            packaging,
        )
        .unwrap();

        assert!(
            lines
                .iter()
                .any(|line| line == "cargo:rerun-if-env-changed=PRODUCT_PACKAGING"),
            "{packaging:?}: must track PRODUCT_PACKAGING env changes: {lines:?}"
        );
        assert_eq!(
            rustc_env(&lines, "PRODUCT_UPDATE_URL"),
            Some(FEED_URL),
            "{packaging:?}: unpackaged build must keep configured update_url: {lines:?}"
        );
        assert_eq!(
            rustc_env(&lines, "PRODUCT_PACKAGING"),
            Some(""),
            "{packaging:?}: unpackaged build must emit empty PRODUCT_PACKAGING: {lines:?}"
        );
    }

    // `directives` matches `directives_with_packaging(..., None)`.
    let out_a = tempdir();
    let out_b = tempdir();
    let default_lines = build_script::directives(&config_path, "windows", out_a.path()).unwrap();
    let none_lines =
        build_script::directives_with_packaging(&config_path, "windows", out_b.path(), None)
            .unwrap();
    assert_eq!(default_lines, none_lines);
}

#[test]
fn directives_refuses_unknown_packaging_values_and_writes_nothing() {
    let (_cfg_dir, config_path) = write_config_with_update_url(Some(FEED_URL));

    for bad in ["MSIX", "Msix", " msix ", "inno", "zip", "dmg", "bogus"] {
        let out_dir = tempdir();
        let error = build_script::directives_with_packaging(
            &config_path,
            "windows",
            out_dir.path(),
            Some(bad),
        )
        .unwrap_err();
        assert!(
            error.contains("PRODUCT_PACKAGING"),
            "unknown packaging {bad:?} error must name PRODUCT_PACKAGING: {error}"
        );
        assert!(
            entry_names(out_dir.path()).is_empty(),
            "refused packaging {bad:?} must write nothing into out_dir"
        );
    }
}

fn target_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("CARGO_TARGET_DIR")
        && !dir.is_empty()
    {
        let path = PathBuf::from(dir);
        return if path.is_absolute() {
            path
        } else {
            repository().join(path)
        };
    }
    let exe = std::env::current_exe().unwrap();
    let mut dir = exe.parent().unwrap();
    if dir.file_name().is_some_and(|name| name == "deps") {
        dir = dir.parent().unwrap();
    }
    if let Some(parent) = dir.parent() {
        dir = parent;
    }
    if !dir.join("CACHEDIR.TAG").is_file()
        && !dir.join(".rustc_info.json").is_file()
        && let Some(parent) = dir.parent()
        && (parent.join("CACHEDIR.TAG").is_file() || parent.join(".rustc_info.json").is_file())
    {
        dir = parent;
    }
    dir.to_path_buf()
}

fn toml_path(path: &Path) -> String {
    path.display()
        .to_string()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
}

fn write_cargo_fixture(package_name: &str) -> TempDir {
    let folder = tempdir();
    let crate_path = toml_path(&crate_dir());
    fs::write(
        folder.path().join("Cargo.toml"),
        format!(
            r#"[workspace]

[package]
name = "{package_name}"
version = "0.1.0"
edition = "2024"

[build-dependencies]
yard_build_config = {{ path = "{crate_path}", default-features = false }}
"#
        ),
    )
    .unwrap();
    fs::copy(
        repository().join("Cargo.lock"),
        folder.path().join("Cargo.lock"),
    )
    .unwrap();
    fs::write(
        folder.path().join("build.rs"),
        "fn main() { yard_build_config::build_script::run() }\n",
    )
    .unwrap();

    let plain_dir = under_test("plain").parent().unwrap().to_path_buf();
    let mut product_toml = fs::read_to_string(plain_dir.join("product.toml")).unwrap();
    product_toml.push_str(&format!("update_url = {FEED_URL:?}\n"));
    fs::write(folder.path().join("product.toml"), product_toml).unwrap();
    fs::copy(plain_dir.join("icon.png"), folder.path().join("icon.png")).unwrap();

    fs::create_dir_all(folder.path().join("src")).unwrap();
    fs::write(
        folder.path().join("src/main.rs"),
        r#"fn main() {
    println!("PRODUCT_UPDATE_URL={}", env!("PRODUCT_UPDATE_URL"));
    println!("PRODUCT_PACKAGING={}", env!("PRODUCT_PACKAGING"));
}
"#,
    )
    .unwrap();
    folder
}

fn run_cargo_fixture(
    folder: &Path,
    packaging: Option<&str>,
) -> Result<BTreeMap<String, String>, String> {
    let mut command = Command::new(env!("CARGO"));
    command
        .args(["run", "--offline"])
        .current_dir(folder)
        .env("CARGO_TARGET_DIR", target_dir())
        .env_remove("PRODUCT_CONFIG");
    match packaging {
        Some(value) => {
            command.env("PRODUCT_PACKAGING", value);
        }
        None => {
            command.env_remove("PRODUCT_PACKAGING");
        }
    }
    let output = command.output().expect("cargo run executes");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if !output.status.success() {
        return Err(format!("stdout:\n{stdout}\nstderr:\n{stderr}"));
    }
    Ok(stdout
        .lines()
        .filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            Some((key.to_owned(), value.to_owned()))
        })
        .collect())
}

#[test]
fn cargo_run_rebuilds_when_product_packaging_toggles_between_unset_and_msix() {
    let fixture = write_cargo_fixture("yard_build_script_packaging_fixture");

    // 1. Unpackaged: keeps update_url and emits empty PRODUCT_PACKAGING.
    let unpackaged = run_cargo_fixture(fixture.path(), None).expect("unpackaged build succeeds");
    assert_eq!(
        unpackaged.get("PRODUCT_UPDATE_URL").map(String::as_str),
        Some(FEED_URL),
        "{unpackaged:?}"
    );
    assert_eq!(
        unpackaged.get("PRODUCT_PACKAGING").map(String::as_str),
        Some(""),
        "{unpackaged:?}"
    );

    // 2. MSIX: Cargo re-runs build.rs and clears PRODUCT_UPDATE_URL while setting PRODUCT_PACKAGING=msix.
    let msix = run_cargo_fixture(fixture.path(), Some("msix")).expect("msix build succeeds");
    assert_eq!(
        msix.get("PRODUCT_UPDATE_URL").map(String::as_str),
        Some(""),
        "{msix:?}"
    );
    assert_eq!(
        msix.get("PRODUCT_PACKAGING").map(String::as_str),
        Some("msix"),
        "{msix:?}"
    );

    // 3. Switching back to unset restores update_url and clears PRODUCT_PACKAGING.
    let restored = run_cargo_fixture(fixture.path(), None).expect("restored build succeeds");
    assert_eq!(
        restored.get("PRODUCT_UPDATE_URL").map(String::as_str),
        Some(FEED_URL),
        "{restored:?}"
    );
    assert_eq!(
        restored.get("PRODUCT_PACKAGING").map(String::as_str),
        Some(""),
        "{restored:?}"
    );

    // 4. Unknown PRODUCT_PACKAGING fails the build naming PRODUCT_PACKAGING.
    let error = run_cargo_fixture(fixture.path(), Some("bogus"))
        .expect_err("unknown PRODUCT_PACKAGING must fail the build");
    assert!(
        error.contains("PRODUCT_PACKAGING"),
        "failed build output must name PRODUCT_PACKAGING:\n{error}"
    );
}
