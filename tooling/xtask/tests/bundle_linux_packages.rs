#![cfg(feature = "dev")]
//! Acceptance tests for `linux-flatpak` part C (YARD #39): `.deb` and `.rpm`
//! packaging (`cargo xtask bundle linux --format deb|rpm`), tested on any host
//! with a fake runner plus optional `dpkg-deb` / `rpm` real-package inspection
//! when those tools are installed.
//!
//! Seams required by these tests:
//! - In `yard_build_config`:
//!   - `yard_build_config::LinuxRelease` (`#[derive(Debug, Clone, PartialEq, Eq, Default)]`)
//!     gains four optional fields (all `None` by default so existing
//!     `product.toml` files stay valid for tarball and Flatpak):
//!     - `pub license: Option<String>` (`[release.linux] license`, non-empty
//!       single-line string; SPDX expression for `.deb` and `.rpm`).
//!     - `pub license_file: Option<PathBuf>` (`[release.linux] license_file`,
//!       path relative to `product.toml` naming an existing readable file,
//!       canonicalized like `metainfo`; required for `.deb` and `.rpm`,
//!       optional for tarball and Flatpak).
//!     - `pub description: Option<String>` (`[release.linux] description`,
//!       non-empty single-line string; package description for `.deb` and
//!       `.rpm`, falling back to `release.linux.comment` when omitted).
//!     - `pub maintainer: Option<String>` (`[release.linux] maintainer`,
//!       non-empty single-line string; required for `.deb` `Maintainer`,
//!       optional for `.rpm`, and never logged).
//!     - Invalid values (non-string, blank, containing `\r`/`\n`, or for
//!       `license_file` an absolute, missing, or directory path) are refused
//!       by `yard_build_config::read` naming the file and backticked key
//!       (`` `release.linux.license` ``, `` `release.linux.license_file` ``,
//!       `` `release.linux.description` ``, `` `release.linux.maintainer` ``).
//! - In `xtask`:
//!   - `xtask::LinuxPackageBundled` (`#[derive(Debug, Clone, PartialEq, Eq)]`)
//!     with `pub package: (PathBuf, String)` holding the published package path
//!     and its 64-char lowercase SHA-256 hex digest:
//!     - `.deb`: `<out>/<file name>_<version>_<deb-arch>.deb` (`amd64` on
//!       `x86_64`, `arm64` on `aarch64`).
//!     - `.rpm`: `<out>/<file name>-<version>-1.<rpm-arch>.rpm` (`x86_64` on
//!       `x86_64`, `aarch64` on `aarch64`).
//!   - `xtask::bundle_linux_package(options: &LinuxArgs, host: &LinuxHost, interrupt: &Interrupt, runner: &mut dyn Runner) -> Result<LinuxPackageBundled, Failure>`
//!     re-exported at the `xtask` crate root, mirroring `bundle_linux_flatpak`
//!     and `bundle_windows_msix` so `bundle_linux` and existing tarball tests
//!     stay unchanged:
//!     - Accepts only `LinuxFormat::Deb` and `LinuxFormat::Rpm` with
//!       `manifest_only == false`; refuses `Tarball`, `Flatpak`,
//!       `manifest_only == true`, invalid `--env`, and non-`"linux"`
//!       `host.system` at step `"arguments"` without running any command.
//!     - Validates `[release.linux]` before building (at step `"config"`):
//!       `license` and `license_file` required for both; `maintainer` required
//!       for `.deb` (optional for `.rpm`); `description` or `comment` required
//!       for both; Debian package name length >= 2 and valid Debian version
//!       (optional single `epoch:`, upstream starting with a digit, optional
//!       non-empty revision after the last hyphen, no extra colons) for `.deb`;
//!       RPM version allowing only ASCII alphanumerics and `._+~^` for `.rpm`;
//!       metainfo template validated as in part A. Each format checks only its
//!       own version grammar.
//!     - Resolves `cargo-deb` / `cargo-generate-rpm` on `host.path` before
//!       running stages or `cargo build`, refusing at step `"tools"` naming
//!       the missing tool.
//!     - Builds the release binary once (same `cargo test -p yard --test stages`
//!       and `cargo build --release ... --no-default-features` with
//!       `PRODUCT_CONFIG` (and never `CARGO_PROFILE_RELEASE_STRIP`) as
//!       tarball).
//!     - Stages an isolated root inside `<out>/.bundle-linux.*` with
//!       `usr/bin/<file name>` (0755), `usr/share/applications/<id>.desktop`
//!       (0644), `usr/share/icons/hicolor/<size>x<size>/apps/<id>.png` (0644,
//!       512 and 1024 when source >= 1024), `usr/share/mime/packages/<id>.xml`
//!       (0644, when `file_types` is non-empty),
//!       `usr/share/metainfo/<id>.metainfo.xml` (0644, when `metainfo` is set),
//!       third-party notices in `usr/share/doc/<file name>/` (0644), the
//!       product's own `license_file` staged with mode 0644 as
//!       `usr/share/licenses/<file name>/LICENSE` for RPM (declared as an RPM
//!       asset) and handed to `cargo-deb` as `license-file` for Debian (never
//!       substituting a workspace licence), no `install.sh`, and a standalone
//!       `Cargo.toml` referencing only relative staged assets under staging,
//!       keeping `depends = "$auto"` for Debian and RPM auto-requires enabled.
//!     - Runs `cargo-deb` via `Runner::capture` with `--no-build`,
//!       `--manifest-path <staged>/Cargo.toml`, `--deb-version <version>`, and
//!       `--output`/`-o <staged.deb>`, or `cargo-generate-rpm` via
//!       `Runner::capture` with `-p`/`--package <staged>` and
//!       `-o`/`--output <staged.rpm>`, with working directory inside staging
//!       and no path of the user's home.
//!     - Publishes atomically into `--out` (all or nothing, rolling back on
//!       failure or interrupt and cleaning up `.bundle-linux.*`).
//!   - CLI routing in `xtask::main()`: `bundle linux --format deb|rpm` invokes
//!     `bundle_linux_package` and prints `sha256 <hex>` followed by the package
//!     path.

#[allow(dead_code)]
mod support;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use sha2::{Digest as _, Sha256};
use support::{DIGEST, FakeRunner, Recorded, tempdir, under_test};
use xtask::{
    Captured, Interrupt, LinuxArgs, LinuxFormat, LinuxHost, LinuxPackageBundled, Runner,
    bundle_linux, bundle_linux_flatpak, bundle_linux_package, desktop_entry,
};

const PLANTED_MAINTAINER_NAME: &str = "Yard Test Maintainers";
const PLANTED_MAINTAINER_ADDR: &str = "packages.yardtest.invalid";
const PLANTED_MAINTAINER: &str = "Yard Test Maintainers <packages.yardtest.invalid>";
const PLANTED_LICENSE: &str = "MIT OR Apache-2.0";
const PLANTED_LICENSE_FILENAME: &str = "PRODUCT-LICENSE.txt";
const PLANTED_LICENSE_SENTINEL: &str = "YARD-TEST-LAB-PRODUCT-LICENSE-39C";
const PLANTED_LICENSE_TEXT: &str = "\
MIT License\n\
\n\
Copyright (c) 2026 Yard Test Lab\n\
\n\
Permission is hereby granted, free of charge, to any person obtaining a copy\n\
of this software and associated documentation files.\n\
YARD-TEST-LAB-PRODUCT-LICENSE-39C\n";
const PLANTED_COMMENT: &str = "Fast workspace for structured notes";
const PLANTED_DESCRIPTION: &str =
    "Desktop workspace for technical notes, links, and diagrams in one place.";
const FAKE_DEB_BYTES: &[u8] = b"!<arch>\nfake-deb-package-bytes";
const FAKE_RPM_BYTES: &[u8] = b"\xed\xab\xee\xdb-fake-rpm-package-bytes";

const TEMPLATE_METAINFO: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<component type="desktop-application">
  <id>org.yardtest.lab</id>
  <metadata_license>CC0-1.0</metadata_license>
  <project_license>MIT</project_license>
  <name>Placeholder</name>
  <summary>Fast workspace for structured notes</summary>
  <description>
    <p>Organize technical notes, links, and diagrams in one desktop workspace.</p>
  </description>
  <launchable type="desktop-id">placeholder.desktop</launchable>
  <url type="homepage">https://yardtest.org/lab</url>
  <developer id="org.yardtest">
    <name>Yard Test</name>
  </developer>
  <content_rating type="oars-1.1"/>
  <releases>
    <release version="0.0.1" date="2026-01-01"/>
  </releases>
</component>
"#;

fn deb_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => panic!("unsupported test arch: {other}"),
    }
}

fn rpm_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        other => panic!("unsupported test arch: {other}"),
    }
}

fn expected_deb_filename(file_name: &str, version: &str) -> String {
    format!("{file_name}_{version}_{}.deb", deb_arch())
}

fn expected_rpm_filename(file_name: &str, version: &str) -> String {
    format!("{file_name}-{version}-1.{}.rpm", rpm_arch())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        write!(&mut out, "{byte:02x}").unwrap();
    }
    out
}

fn expected_digest(commands: &[Recorded], published_bytes: &[u8]) -> String {
    if commands.iter().any(|cmd| cmd.program == "sha256sum") {
        DIGEST.to_owned()
    } else {
        sha256_hex(published_bytes)
    }
}

fn assert_valid_sha256_hex(digest: &str) {
    assert_eq!(digest.len(), 64, "SHA-256 hex must be 64 chars: {digest:?}");
    assert!(
        digest
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "SHA-256 hex must be lowercase hex: {digest:?}"
    );
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[cfg(not(unix))]
fn mode(_: &Path) -> u32 {
    0
}

fn entries(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn dir_snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, current: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        if !current.exists() {
            return;
        }
        for entry in std::fs::read_dir(current).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .unwrap()
                    .display()
                    .to_string()
                    .replace('\\', "/");
                out.insert(rel, std::fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn staged_file_modes(root: &Path) -> BTreeMap<String, u32> {
    fn walk(root: &Path, current: &Path, out: &mut BTreeMap<String, u32>) {
        if !current.exists() {
            return;
        }
        for entry in std::fs::read_dir(current).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .unwrap()
                    .display()
                    .to_string()
                    .replace('\\', "/");
                out.insert(rel, mode(&path));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn assert_no_staging_left_in(out: &Path) {
    if !out.is_dir() {
        return;
    }
    for name in entries(out) {
        assert!(
            !name.starts_with(".bundle-"),
            "staging directory left behind in --out: {name}"
        );
    }
}

fn write_icon(path: &Path, size: u32) {
    image::RgbImage::from_fn(size, size, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 64])
    })
    .save(path)
    .unwrap();
}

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

fn write_config(
    folder: &Path,
    name: &str,
    version: &str,
    identifier: &str,
    scheme: &str,
    icon_size: Option<u32>,
    extra: &str,
) -> PathBuf {
    std::fs::create_dir_all(folder).unwrap();
    let icon_path = folder.join("icon.png");
    match icon_size {
        Some(size) => write_icon(&icon_path, size),
        None => {
            std::fs::copy(under_test("plain").with_file_name("icon.png"), &icon_path).unwrap();
        }
    }
    let path = folder.join("product.toml");
    std::fs::write(
        &path,
        format!(
            "name = {}\n\
             version = {}\n\
             identifier = {}\n\
             url_scheme = {}\n\
             icon = \"icon.png\"\n\
             {extra}",
            toml_basic_string(name),
            toml_basic_string(version),
            toml_basic_string(identifier),
            toml_basic_string(scheme),
        ),
    )
    .unwrap();
    path
}

fn write_license_file(folder: &Path, rel: &str, text: &str) -> PathBuf {
    let path = folder.join(rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(&path, text).unwrap();
    path
}

fn write_full_product_config(folder: &Path, name: &str, version: &str) -> PathBuf {
    std::fs::create_dir_all(folder).unwrap();
    std::fs::write(
        folder.join("org.yardtest.lab.metainfo.xml"),
        TEMPLATE_METAINFO,
    )
    .unwrap();
    write_license_file(folder, PLANTED_LICENSE_FILENAME, PLANTED_LICENSE_TEXT);
    write_config(
        folder,
        name,
        version,
        "org.yardtest.lab",
        "yardlab",
        Some(1024),
        &format!(
            "[[file_types]]\n\
             name = \"Lab Notes\"\n\
             extensions = [\"labnote\", \"ln\"]\n\
             mime_type = \"application/x-labnote\"\n\
             \n\
             [release.linux]\n\
             comment = {comment}\n\
             description = {description}\n\
             license = {license}\n\
             license_file = {license_file}\n\
             maintainer = {maintainer}\n\
             categories = [\"Utility\", \"TextEditor\"]\n\
             metainfo = \"org.yardtest.lab.metainfo.xml\"\n",
            comment = toml_basic_string(PLANTED_COMMENT),
            description = toml_basic_string(PLANTED_DESCRIPTION),
            license = toml_basic_string(PLANTED_LICENSE),
            license_file = toml_basic_string(PLANTED_LICENSE_FILENAME),
            maintainer = toml_basic_string(PLANTED_MAINTAINER),
        ),
    )
}

fn write_package_version_config(folder: &Path, name: &str, version: &str) -> PathBuf {
    std::fs::create_dir_all(folder).unwrap();
    write_license_file(folder, PLANTED_LICENSE_FILENAME, PLANTED_LICENSE_TEXT);
    write_config(
        folder,
        name,
        version,
        "org.yardtest.lab",
        "yardlab",
        Some(512),
        &format!(
            "[release.linux]\n\
             description = {description}\n\
             license = {license}\n\
             license_file = {license_file}\n\
             maintainer = {maintainer}\n",
            description = toml_basic_string(PLANTED_DESCRIPTION),
            license = toml_basic_string(PLANTED_LICENSE),
            license_file = toml_basic_string(PLANTED_LICENSE_FILENAME),
            maintainer = toml_basic_string(PLANTED_MAINTAINER),
        ),
    )
}

fn host_with_tools(temp: &Path, tools: &[&str]) -> LinuxHost {
    let bin = temp.join("fake-linux-tools");
    std::fs::create_dir_all(&bin).unwrap();
    for tool in tools {
        let path = bin.join(tool);
        std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    LinuxHost {
        system: "linux".into(),
        path: Some(OsString::from(bin)),
    }
}

fn package_args(format: LinuxFormat, config: &Path, out: &Path) -> LinuxArgs {
    LinuxArgs {
        format,
        config: Some(config.to_owned()),
        out: Some(out.to_owned()),
        ..LinuxArgs::default()
    }
}

fn find_on_path(program: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(program);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn flag_value<'a>(args: &'a [String], long: &str, short: Option<&str>) -> Option<&'a str> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == long || short.is_some_and(|s| arg == s) {
            return iter.next().map(String::as_str);
        }
        if let Some(val) = arg.strip_prefix(&format!("{long}=")) {
            return Some(val);
        }
        if let Some(s) = short
            && let Some(val) = arg.strip_prefix(&format!("{s}="))
        {
            return Some(val);
        }
    }
    None
}

fn resolve_arg_path(recorded: &Recorded, raw: &str) -> PathBuf {
    let path = Path::new(raw);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        recorded
            .dir
            .clone()
            .unwrap_or_else(xtask::repository)
            .join(path)
    }
}

fn assert_no_build_or_package_tool(commands: &[Recorded]) {
    assert!(
        !commands.iter().any(|cmd| {
            cmd.program == "cargo"
                && matches!(cmd.args.first().map(String::as_str), Some("build" | "test"))
        }),
        "expected no `cargo test` or `cargo build` invocation: {commands:?}"
    );
    assert!(
        !commands
            .iter()
            .any(|cmd| matches!(cmd.program.as_str(), "cargo-deb" | "cargo-generate-rpm")),
        "expected no packaging tool invocation: {commands:?}"
    );
}

type ToolHook = Box<dyn FnMut(&Recorded)>;

/// Wraps `support::FakeRunner` to intercept `cargo-deb` and
/// `cargo-generate-rpm`, recording every command, whether it used
/// `Runner::capture`, and writing fake package bytes to the requested output
/// path.
struct PackageRunner {
    inner: FakeRunner,
    tool_exit_code: i32,
    tool_writes_file: bool,
    deb_bytes: Vec<u8>,
    rpm_bytes: Vec<u8>,
    tool_stdout: String,
    tool_stderr: String,
    on_tool: Option<ToolHook>,
    captured_tools: Vec<String>,
}

impl PackageRunner {
    fn new(folder: &Path) -> Self {
        Self {
            inner: FakeRunner::new(folder),
            tool_exit_code: 0,
            tool_writes_file: true,
            deb_bytes: FAKE_DEB_BYTES.to_vec(),
            rpm_bytes: FAKE_RPM_BYTES.to_vec(),
            tool_stdout: "package created\n".into(),
            tool_stderr: String::new(),
            on_tool: None,
            captured_tools: Vec::new(),
        }
    }

    fn commands(&self) -> &[Recorded] {
        &self.inner.commands
    }

    fn tool_name(command: &Command) -> Option<&'static str> {
        let name = Path::new(command.get_program())
            .file_name()?
            .to_string_lossy()
            .into_owned();
        let stem = name
            .strip_suffix(".exe")
            .or_else(|| name.strip_suffix(".EXE"))
            .unwrap_or(&name);
        match stem {
            "cargo-deb" => Some("cargo-deb"),
            "cargo-generate-rpm" => Some("cargo-generate-rpm"),
            _ => None,
        }
    }

    fn record_tool(&mut self, tool: &'static str, command: &Command) -> Recorded {
        let recorded = Recorded {
            program: tool.to_owned(),
            path: PathBuf::from(command.get_program()),
            args: command
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
            envs: command
                .get_envs()
                .map(|(k, v)| {
                    (
                        k.to_string_lossy().into_owned(),
                        v.map(|val| val.to_string_lossy().into_owned()),
                    )
                })
                .collect(),
            dir: command.get_current_dir().map(Path::to_path_buf),
            input: None,
        };
        self.inner.commands.push(recorded.clone());
        if let Some(hook) = &mut self.on_tool {
            hook(&recorded);
        }
        recorded
    }

    fn maybe_write_package(&self, tool: &'static str, recorded: &Recorded) {
        if self.tool_exit_code != 0 || !self.tool_writes_file {
            return;
        }
        let out_raw = flag_value(&recorded.args, "--output", Some("-o"))
            .unwrap_or_else(|| panic!("{tool} must pass --output / -o: {:?}", recorded.args));
        let out_path = resolve_arg_path(recorded, out_raw);
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let bytes = match tool {
            "cargo-deb" => &self.deb_bytes,
            "cargo-generate-rpm" => &self.rpm_bytes,
            _ => unreachable!(),
        };
        std::fs::write(&out_path, bytes).unwrap();
    }
}

impl Runner for PackageRunner {
    fn run(&mut self, command: &mut Command) -> Result<(), String> {
        if let Some(tool) = Self::tool_name(command) {
            let recorded = self.record_tool(tool, command);
            if self.tool_exit_code != 0 {
                return Err(format!(
                    "{tool} exited with exit status: {}",
                    self.tool_exit_code
                ));
            }
            self.maybe_write_package(tool, &recorded);
            return Ok(());
        }
        self.inner.run(command)
    }

    fn output(&mut self, command: &mut Command) -> Result<Vec<u8>, String> {
        if let Some(tool) = Self::tool_name(command) {
            let recorded = self.record_tool(tool, command);
            if self.tool_exit_code != 0 {
                return Err(format!(
                    "{tool} exited with exit status: {}",
                    self.tool_exit_code
                ));
            }
            self.maybe_write_package(tool, &recorded);
            return Ok(self.tool_stdout.as_bytes().to_vec());
        }
        self.inner.output(command)
    }

    fn report(&mut self, command: &mut Command) -> Result<(bool, Vec<u8>), String> {
        self.inner.report(command)
    }

    fn input(&mut self, command: &mut Command, input: &[u8]) -> Result<Vec<u8>, String> {
        self.inner.input(command, input)
    }

    fn capture(&mut self, command: &mut Command) -> Result<Captured, String> {
        if let Some(tool) = Self::tool_name(command) {
            let recorded = self.record_tool(tool, command);
            self.captured_tools.push(tool.to_owned());
            self.maybe_write_package(tool, &recorded);
            return Ok(Captured {
                success: self.tool_exit_code == 0,
                status: format!("exit status: {}", self.tool_exit_code),
                stdout: self.tool_stdout.as_bytes().to_vec(),
                stderr: self.tool_stderr.as_bytes().to_vec(),
            });
        }
        self.inner.capture(command)
    }
}

/// Snapshot captured while `cargo-deb` or `cargo-generate-rpm` runs, before
/// staging cleans up.
#[derive(Debug, Default)]
struct StagedSnapshot {
    staged_root: PathBuf,
    manifest_text: String,
    files: BTreeMap<String, Vec<u8>>,
    modes: BTreeMap<String, u32>,
}

type SharedSnapshot = Arc<Mutex<Option<StagedSnapshot>>>;

fn assert_no_home_path(label: &str, text: &str, temp_root: &Path) {
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        let home_str = home.to_string_lossy();
        // Only check when the system temp dir is not itself inside HOME.
        if !home_str.is_empty() && home_str != "/" && !temp_root.starts_with(&home) {
            assert!(
                !text.contains(home_str.as_ref()),
                "{label} must not reference HOME ({home_str}): {text}"
            );
        }
    }
}

fn assert_command_uses_staging_and_no_home(
    recorded: &Recorded,
    out: &Path,
    temp_root: &Path,
    staged_root: &Path,
    output_path: &Path,
) {
    assert!(
        staged_root
            .ancestors()
            .any(|ancestor| ancestor.parent() == Some(out)
                && ancestor
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with(".bundle-linux."))),
        "staged root {} must live inside <out>/.bundle-linux.* (out={})",
        staged_root.display(),
        out.display()
    );
    assert!(
        output_path
            .ancestors()
            .any(|ancestor| ancestor.parent() == Some(out)
                && ancestor
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with(".bundle-linux."))),
        "tool output path {} must live inside <out>/.bundle-linux.* (out={})",
        output_path.display(),
        out.display()
    );
    if let Some(dir) = &recorded.dir {
        assert!(
            dir.starts_with(out),
            "tool working directory {} must be inside staging under {}",
            dir.display(),
            out.display()
        );
        assert_no_home_path("tool current_dir", &dir.display().to_string(), temp_root);
    }
    for arg in &recorded.args {
        assert_no_home_path("tool arg", arg, temp_root);
    }
    for (k, v) in &recorded.envs {
        if let Some(val) = v {
            assert_no_home_path(&format!("tool env {k}"), val, temp_root);
        }
    }
}

// Exact keys of `CargoDeb` (`#[serde(rename_all = "kebab-case", deny_unknown_fields)]`)
// in https://github.com/kornelski/cargo-deb at commit
// 2f12890db5b91847beb79d43ae928805aeceb491 (`src/parse/manifest.rs`, `src/config.rs`).
const CARGO_DEB_METADATA_KEYS: &[&str] = &[
    "name",
    "maintainer",
    "copyright",
    "license-file",
    "changelog",
    "depends",
    "pre-depends",
    "recommends",
    "suggests",
    "enhances",
    "conflicts",
    "breaks",
    "replaces",
    "provides",
    "extended-description",
    "extended-description-file",
    "section",
    "priority",
    "revision",
    "conf-files",
    "assets",
    "merge-assets",
    "triggers-file",
    "maintainer-scripts",
    "features",
    "default-features",
    "separate-debug-symbols",
    "dbgsym",
    "compress-debug-symbols",
    "preserve-symlinks",
    "systemd-units",
    "variants",
    "profile",
];

// Exact keys of `SystemdUnitsConfig` (`#[serde(rename_all = "kebab-case", deny_unknown_fields)]`)
// in https://github.com/kornelski/cargo-deb at commit
// 2f12890db5b91847beb79d43ae928805aeceb491 (`src/parse/manifest.rs`).
const CARGO_DEB_SYSTEMD_UNIT_KEYS: &[&str] = &[
    "unit-scripts",
    "unit-name",
    "enable",
    "start",
    "restart-after-upgrade",
    "stop-on-upgrade",
];

// Exact keys read from `[package.metadata.generate-rpm]` in
// https://github.com/cat-in-136/cargo-generate-rpm at commit
// 777a922323cc9088ae47cbecbb86e20fe0921aee (`src/config/mod.rs`,
// `src/config/metadata.rs`, `src/config/asset_info.rs`, `src/cli.rs`).
const CARGO_GENERATE_RPM_METADATA_KEYS: &[&str] = &[
    "name",
    "version",
    "license",
    "summary",
    "description",
    "assets",
    "release",
    "epoch",
    "pre_install_script",
    "pre_install_script_flags",
    "pre_install_script_prog",
    "pre_uninstall_script",
    "pre_uninstall_script_flags",
    "pre_uninstall_script_prog",
    "post_install_script",
    "post_install_script_flags",
    "post_install_script_prog",
    "post_uninstall_script",
    "post_uninstall_script_flags",
    "post_uninstall_script_prog",
    "pre_trans_script",
    "pre_trans_script_flags",
    "pre_trans_script_prog",
    "post_trans_script",
    "post_trans_script_flags",
    "post_trans_script_prog",
    "pre_untrans_script",
    "pre_untrans_script_flags",
    "pre_untrans_script_prog",
    "post_untrans_script",
    "post_untrans_script_flags",
    "post_untrans_script_prog",
    "url",
    "vendor",
    "require-sh",
    "requires",
    "auto-req",
    "obsoletes",
    "conflicts",
    "provides",
    "recommends",
    "supplements",
    "suggests",
    "enhances",
    "variants",
];

// Exact keys read per entry by `AssetInfo::new` in
// https://github.com/cat-in-136/cargo-generate-rpm at commit
// 777a922323cc9088ae47cbecbb86e20fe0921aee (`src/config/asset_info.rs`).
const CARGO_GENERATE_RPM_ASSET_KEYS: &[&str] = &[
    "dir", "source", "dest", "user", "group", "mode", "caps", "config", "doc",
];

fn validate_string_array(value: &toml::Value, path: &str, errors: &mut Vec<String>) {
    let Some(items) = value.as_array() else {
        errors.push(format!("{path}: expected array of strings, got {value:?}"));
        return;
    };
    for (idx, item) in items.iter().enumerate() {
        if !item.is_str() {
            errors.push(format!("{path}[{idx}]: expected string, got {item:?}"));
        }
    }
}

fn validate_deb_assets(value: &toml::Value, path: &str, errors: &mut Vec<String>) {
    let Some(items) = value.as_array() else {
        errors.push(format!("{path}: expected array of assets, got {value:?}"));
        return;
    };
    for (idx, item) in items.iter().enumerate() {
        let item_path = format!("{path}[{idx}]");
        match item {
            toml::Value::Array(arr) => {
                if !matches!(arr.len(), 2 | 3) {
                    errors.push(format!(
                        "{item_path}: deb asset array must have 2 or 3 strings, got {arr:?}"
                    ));
                    continue;
                }
                for (part_idx, part) in arr.iter().enumerate() {
                    if !part.is_str() {
                        errors.push(format!(
                            "{item_path}[{part_idx}]: expected string, got {part:?}"
                        ));
                    }
                }
                if let Some(mode) = arr.get(2).and_then(toml::Value::as_str)
                    && u32::from_str_radix(mode, 8).is_err()
                {
                    errors.push(format!(
                        "{item_path}[2]: expected octal mode string, got {mode:?}"
                    ));
                }
            }
            toml::Value::Table(table) => {
                if table.contains_key("link_name") {
                    for (k, v) in table {
                        match k.as_str() {
                            "dest" | "link_name" => {
                                if !v.is_str() {
                                    errors.push(format!(
                                        "{item_path}.{k}: expected string, got {v:?}"
                                    ));
                                }
                            }
                            _ => errors.push(format!(
                                "{item_path}.{k}: unknown key in cargo-deb symlink asset"
                            )),
                        }
                    }
                    if !table.contains_key("dest") {
                        errors.push(format!("{item_path}: symlink asset missing `dest`"));
                    }
                } else {
                    for (k, v) in table {
                        match k.as_str() {
                            "source" | "dest" => {
                                if !v.is_str() {
                                    errors.push(format!(
                                        "{item_path}.{k}: expected string, got {v:?}"
                                    ));
                                }
                            }
                            "mode" => match v.as_str() {
                                Some(mode) if u32::from_str_radix(mode, 8).is_ok() => {}
                                _ => errors.push(format!(
                                    "{item_path}.mode: expected octal mode string, got {v:?}"
                                )),
                            },
                            "preserve_symlinks" => {
                                if !v.is_bool() {
                                    errors.push(format!(
                                        "{item_path}.preserve_symlinks: expected bool, got {v:?}"
                                    ));
                                }
                            }
                            _ => errors.push(format!(
                                "{item_path}.{k}: unknown key in cargo-deb asset table"
                            )),
                        }
                    }
                    for required in ["source", "dest"] {
                        if !table.contains_key(required) {
                            errors.push(format!("{item_path}: asset table missing `{required}`"));
                        }
                    }
                }
            }
            toml::Value::String(s) if s == "$auto" => {}
            other => errors.push(format!(
                "{item_path}: expected asset array, table, or \"$auto\", got {other:?}"
            )),
        }
    }
}

fn validate_deb_systemd_unit(
    table: &toml::map::Map<String, toml::Value>,
    path: &str,
    errors: &mut Vec<String>,
) {
    for (k, v) in table {
        if !CARGO_DEB_SYSTEMD_UNIT_KEYS.contains(&k.as_str()) {
            errors.push(format!(
                "{path}.{k}: unknown key (not in cargo-deb SystemdUnitsConfig allow-list)"
            ));
            continue;
        }
        match k.as_str() {
            "unit-scripts" | "unit-name" => {
                if !v.is_str() {
                    errors.push(format!("{path}.{k}: expected string, got {v:?}"));
                }
            }
            "enable" | "start" | "restart-after-upgrade" | "stop-on-upgrade" => {
                if !v.is_bool() {
                    errors.push(format!("{path}.{k}: expected bool, got {v:?}"));
                }
            }
            _ => unreachable!(),
        }
    }
}

fn validate_deb_table(
    table: &toml::map::Map<String, toml::Value>,
    path: &str,
    errors: &mut Vec<String>,
) {
    for (key, value) in table {
        let field_path = format!("{path}.{key}");
        if !CARGO_DEB_METADATA_KEYS.contains(&key.as_str()) {
            errors.push(format!(
                "{field_path}: unknown key (not in cargo-deb CargoDeb allow-list; cargo-deb sets deny_unknown_fields)"
            ));
            continue;
        }
        match key.as_str() {
            "name"
            | "maintainer"
            | "copyright"
            | "changelog"
            | "extended-description"
            | "extended-description-file"
            | "section"
            | "priority"
            | "revision"
            | "triggers-file"
            | "maintainer-scripts"
            | "profile" => {
                if !value.is_str() {
                    errors.push(format!("{field_path}: expected string, got {value:?}"));
                }
            }
            "default-features"
            | "separate-debug-symbols"
            | "dbgsym"
            | "compress-debug-symbols"
            | "preserve-symlinks" => {
                if !value.is_bool() {
                    errors.push(format!("{field_path}: expected bool, got {value:?}"));
                }
            }
            "conf-files" | "features" => validate_string_array(value, &field_path, errors),
            "depends" | "pre-depends" | "recommends" | "suggests" | "enhances" | "conflicts"
            | "breaks" | "replaces" | "provides" => {
                if !value.is_str() {
                    validate_string_array(value, &field_path, errors);
                }
            }
            "license-file" => match value.as_array() {
                Some(arr) if arr.len() == 2 => {
                    match arr[0].as_str() {
                        Some(path_str) if !path_str.is_empty() => {}
                        _ => errors.push(format!(
                            "{field_path}[0]: expected non-empty string path, got {:?}",
                            arr[0]
                        )),
                    }
                    match arr[1].as_str() {
                        Some(skip) if skip.parse::<usize>().is_ok() => {}
                        _ => errors.push(format!(
                            "{field_path}[1]: expected numeric string (cargo-deb LicenseFile is Vec<String>, not integer), got {:?}",
                            arr[1]
                        )),
                    }
                }
                _ => errors.push(format!(
                    "{field_path}: expected array of two strings [path, skip], got {value:?}"
                )),
            },
            "assets" => validate_deb_assets(value, &field_path, errors),
            "merge-assets" => match value.as_table() {
                Some(merge) => {
                    for (k, v) in merge {
                        match k.as_str() {
                            "append" => {
                                validate_deb_assets(v, &format!("{field_path}.append"), errors)
                            }
                            "by" => match v.as_table() {
                                Some(by) => {
                                    for (by_k, by_v) in by {
                                        match by_k.as_str() {
                                            "src" | "dest" => validate_deb_assets(
                                                by_v,
                                                &format!("{field_path}.by.{by_k}"),
                                                errors,
                                            ),
                                            _ => errors.push(format!(
                                                "{field_path}.by.{by_k}: expected `src` or `dest`"
                                            )),
                                        }
                                    }
                                }
                                None => errors
                                    .push(format!("{field_path}.by: expected table, got {v:?}")),
                            },
                            _ => errors.push(format!(
                                "{field_path}.{k}: unknown key in cargo-deb MergeAssets"
                            )),
                        }
                    }
                }
                None => errors.push(format!("{field_path}: expected table, got {value:?}")),
            },
            "systemd-units" => match value {
                toml::Value::Table(unit) => validate_deb_systemd_unit(unit, &field_path, errors),
                toml::Value::Array(units) => {
                    for (idx, unit) in units.iter().enumerate() {
                        match unit.as_table() {
                            Some(t) => validate_deb_systemd_unit(
                                t,
                                &format!("{field_path}[{idx}]"),
                                errors,
                            ),
                            None => errors
                                .push(format!("{field_path}[{idx}]: expected table, got {unit:?}")),
                        }
                    }
                }
                _ => errors.push(format!(
                    "{field_path}: expected table or array of tables, got {value:?}"
                )),
            },
            "variants" => match value.as_table() {
                Some(variants) => {
                    for (variant_name, variant_val) in variants {
                        let variant_path = format!("{field_path}.{variant_name}");
                        match variant_val.as_table() {
                            Some(t) => validate_deb_table(t, &variant_path, errors),
                            None => errors.push(format!(
                                "{variant_path}: expected table, got {variant_val:?}"
                            )),
                        }
                    }
                }
                None => errors.push(format!("{field_path}: expected table, got {value:?}")),
            },
            _ => unreachable!(),
        }
    }
}

fn assert_deb_manifest_schema(manifest: &toml::Value) {
    let metadata = manifest
        .get("package")
        .and_then(|p| p.get("metadata"))
        .and_then(toml::Value::as_table)
        .unwrap_or_else(|| panic!("missing [package.metadata] table:\n{manifest}"));
    assert!(
        !metadata.contains_key("generate-rpm"),
        "deb manifest must not define [package.metadata.generate-rpm]:\n{manifest}"
    );
    let deb = metadata
        .get("deb")
        .and_then(toml::Value::as_table)
        .unwrap_or_else(|| panic!("missing [package.metadata.deb] table:\n{manifest}"));
    let mut errors = Vec::new();
    validate_deb_table(deb, "package.metadata.deb", &mut errors);
    assert!(
        errors.is_empty(),
        "cargo-deb manifest schema violations:\n- {}\n\nmanifest:\n{manifest}",
        errors.join("\n- ")
    );
}

fn validate_rpm_assets(value: &toml::Value, path: &str, errors: &mut Vec<String>) {
    let Some(items) = value.as_array() else {
        errors.push(format!(
            "{path}: expected array of asset tables, got {value:?}"
        ));
        return;
    };
    for (idx, item) in items.iter().enumerate() {
        let item_path = format!("{path}[{idx}]");
        let Some(table) = item.as_table() else {
            errors.push(format!("{item_path}: expected table, got {item:?}"));
            continue;
        };
        for key in table.keys() {
            if !CARGO_GENERATE_RPM_ASSET_KEYS.contains(&key.as_str()) {
                errors.push(format!(
                    "{item_path}.{key}: unknown key (not in cargo-generate-rpm AssetInfo allow-list)"
                ));
            }
        }
        let is_dir = match table.get("dir") {
            Some(toml::Value::Boolean(b)) => *b,
            Some(other) => {
                errors.push(format!("{item_path}.dir: expected bool, got {other:?}"));
                false
            }
            None => false,
        };
        if !is_dir {
            match table.get("source") {
                Some(toml::Value::String(_)) => {}
                Some(other) => errors.push(format!(
                    "{item_path}.source: expected string, got {other:?}"
                )),
                None => errors.push(format!("{item_path}: missing required `source`")),
            }
        } else if let Some(other) = table.get("source")
            && !other.is_str()
        {
            errors.push(format!(
                "{item_path}.source: expected string, got {other:?}"
            ));
        }
        match table.get("dest") {
            Some(toml::Value::String(_)) => {}
            Some(other) => errors.push(format!("{item_path}.dest: expected string, got {other:?}")),
            None => errors.push(format!("{item_path}: missing required `dest`")),
        }
        for opt_str in ["user", "group", "caps"] {
            if let Some(v) = table.get(opt_str)
                && !v.is_str()
            {
                errors.push(format!("{item_path}.{opt_str}: expected string, got {v:?}"));
            }
        }
        if let Some(v) = table.get("mode") {
            match v.as_str() {
                Some(mode) if usize::from_str_radix(mode, 8).is_ok() => {}
                _ => errors.push(format!(
                    "{item_path}.mode: expected octal string, got {v:?}"
                )),
            }
        }
        if let Some(v) = table.get("config") {
            let valid = match v {
                toml::Value::Boolean(_) => true,
                toml::Value::String(s) => matches!(s.as_str(), "missingok" | "noreplace"),
                toml::Value::Array(arr) => arr
                    .iter()
                    .all(|el| matches!(el.as_str(), Some("missingok" | "noreplace"))),
                _ => false,
            };
            if !valid {
                errors.push(format!(
                    "{item_path}.config: expected bool, \"missingok\"/\"noreplace\", or array of those strings, got {v:?}"
                ));
            }
        }
        if let Some(v) = table.get("doc")
            && !v.is_bool()
        {
            errors.push(format!("{item_path}.doc: expected bool, got {v:?}"));
        }
    }
}

fn validate_rpm_table(
    table: &toml::map::Map<String, toml::Value>,
    path: &str,
    errors: &mut Vec<String>,
) {
    for (key, value) in table {
        let field_path = format!("{path}.{key}");
        if !CARGO_GENERATE_RPM_METADATA_KEYS.contains(&key.as_str()) {
            errors.push(format!(
                "{field_path}: unknown key (not in cargo-generate-rpm allow-list)"
            ));
            continue;
        }
        match key.as_str() {
            "name"
            | "version"
            | "license"
            | "summary"
            | "description"
            | "pre_install_script"
            | "pre_uninstall_script"
            | "post_install_script"
            | "post_uninstall_script"
            | "pre_trans_script"
            | "post_trans_script"
            | "pre_untrans_script"
            | "post_untrans_script"
            | "url"
            | "vendor"
            | "auto-req" => {
                if !value.is_str() {
                    errors.push(format!("{field_path}: expected string, got {value:?}"));
                }
            }
            "release" => {
                if !value.is_str() && !value.is_integer() {
                    errors.push(format!(
                        "{field_path}: expected string or integer, got {value:?}"
                    ));
                }
            }
            "epoch"
            | "pre_install_script_flags"
            | "pre_uninstall_script_flags"
            | "post_install_script_flags"
            | "post_uninstall_script_flags"
            | "pre_trans_script_flags"
            | "post_trans_script_flags"
            | "pre_untrans_script_flags"
            | "post_untrans_script_flags" => {
                if !value.is_integer() {
                    errors.push(format!("{field_path}: expected integer, got {value:?}"));
                }
            }
            "pre_install_script_prog"
            | "pre_uninstall_script_prog"
            | "post_install_script_prog"
            | "post_uninstall_script_prog"
            | "pre_trans_script_prog"
            | "post_trans_script_prog"
            | "pre_untrans_script_prog"
            | "post_untrans_script_prog" => validate_string_array(value, &field_path, errors),
            "require-sh" => {
                if !value.is_bool() {
                    errors.push(format!("{field_path}: expected bool, got {value:?}"));
                }
            }
            "requires" | "obsoletes" | "conflicts" | "provides" | "recommends" | "supplements"
            | "suggests" | "enhances" => match value.as_table() {
                Some(deps) => {
                    for (dep_name, dep_ver) in deps {
                        if !dep_ver.is_str() {
                            errors.push(format!(
                                "{field_path}.{dep_name}: expected string version requirement, got {dep_ver:?}"
                            ));
                        }
                    }
                }
                None => errors.push(format!("{field_path}: expected table, got {value:?}")),
            },
            "assets" => validate_rpm_assets(value, &field_path, errors),
            "variants" => match value.as_table() {
                Some(variants) => {
                    for (variant_name, variant_val) in variants {
                        let variant_path = format!("{field_path}.{variant_name}");
                        match variant_val.as_table() {
                            Some(t) => validate_rpm_table(t, &variant_path, errors),
                            None => errors.push(format!(
                                "{variant_path}: expected table, got {variant_val:?}"
                            )),
                        }
                    }
                }
                None => errors.push(format!("{field_path}: expected table, got {value:?}")),
            },
            _ => unreachable!(),
        }
    }
}

fn assert_rpm_manifest_schema(manifest: &toml::Value) {
    let metadata = manifest
        .get("package")
        .and_then(|p| p.get("metadata"))
        .and_then(toml::Value::as_table)
        .unwrap_or_else(|| panic!("missing [package.metadata] table:\n{manifest}"));
    assert!(
        !metadata.contains_key("deb"),
        "rpm manifest must not define [package.metadata.deb]:\n{manifest}"
    );
    let rpm = metadata
        .get("generate-rpm")
        .and_then(toml::Value::as_table)
        .unwrap_or_else(|| panic!("missing [package.metadata.generate-rpm] table:\n{manifest}"));
    let mut errors = Vec::new();
    validate_rpm_table(rpm, "package.metadata.generate-rpm", &mut errors);
    assert!(
        errors.is_empty(),
        "cargo-generate-rpm manifest schema violations:\n- {}\n\nmanifest:\n{manifest}",
        errors.join("\n- ")
    );
}

fn parse_deb_assets(manifest: &toml::Value) -> Vec<(String, String, String)> {
    let assets = manifest
        .get("package")
        .and_then(|p| p.get("metadata"))
        .and_then(|m| m.get("deb"))
        .and_then(|d| d.get("assets"))
        .and_then(toml::Value::as_array)
        .unwrap_or_else(|| panic!("missing [package.metadata.deb].assets:\n{manifest}"));
    assets
        .iter()
        .map(|entry| {
            if let Some(arr) = entry.as_array() {
                assert_eq!(arr.len(), 3, "deb asset tuple must have 3 items: {arr:?}");
                (
                    arr[0].as_str().unwrap().to_owned(),
                    arr[1].as_str().unwrap().to_owned(),
                    arr[2].as_str().unwrap().to_owned(),
                )
            } else if let Some(table) = entry.as_table() {
                (
                    table["source"].as_str().unwrap().to_owned(),
                    table["dest"].as_str().unwrap().to_owned(),
                    table["mode"].as_str().unwrap().to_owned(),
                )
            } else {
                panic!("unexpected deb asset entry: {entry:?}");
            }
        })
        .collect()
}

fn parse_rpm_assets(manifest: &toml::Value) -> Vec<(String, String, String)> {
    let assets = manifest
        .get("package")
        .and_then(|p| p.get("metadata"))
        .and_then(|m| m.get("generate-rpm"))
        .and_then(|r| r.get("assets"))
        .and_then(toml::Value::as_array)
        .unwrap_or_else(|| panic!("missing [package.metadata.generate-rpm].assets:\n{manifest}"));
    assets
        .iter()
        .map(|entry| {
            let table = entry
                .as_table()
                .unwrap_or_else(|| panic!("rpm asset entry must be a table: {entry:?}"));
            (
                table["source"].as_str().unwrap().to_owned(),
                table["dest"].as_str().unwrap().to_owned(),
                table["mode"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn resolved_asset_dest(source: &str, dest: &str) -> String {
    let dest = dest.trim_start_matches('/');
    if dest.ends_with('/') {
        let filename = Path::new(source).file_name().unwrap().to_string_lossy();
        format!("{dest}{filename}")
    } else {
        dest.to_owned()
    }
}

fn normalized_mode(mode_str: &str) -> &str {
    mode_str.trim_start_matches('0')
}

fn assert_asset_mapping(
    assets: &[(String, String, String)],
    snapshot: &StagedSnapshot,
    expected_usr_path: &str,
    expected_mode: &str,
    require_leading_slash: bool,
) {
    let matched = assets
        .iter()
        .find(|(source, dest, _)| resolved_asset_dest(source, dest) == expected_usr_path);
    let (source, dest, mode_str) =
        matched.unwrap_or_else(|| panic!("missing asset for {expected_usr_path:?} in {assets:?}"));
    assert!(
        !Path::new(source).is_absolute() && !source.contains(".."),
        "asset source {source:?} must be relative inside the staged root"
    );
    if require_leading_slash {
        assert!(
            dest.starts_with('/'),
            "RPM asset dest must start with '/': {dest:?}"
        );
    }
    assert_eq!(
        normalized_mode(mode_str),
        normalized_mode(expected_mode),
        "asset mode mismatch for {expected_usr_path}: got {mode_str:?}"
    );
    assert!(
        snapshot.files.contains_key(source),
        "staged root missing asset source file {source:?}; staged files: {:?}",
        snapshot.files.keys().collect::<Vec<_>>()
    );
    if cfg!(unix) {
        let expected_octal = u32::from_str_radix(expected_mode, 8).unwrap();
        assert_eq!(
            snapshot.modes.get(source).copied(),
            Some(expected_octal),
            "staged file {source:?} Unix mode mismatch"
        );
    }
}

fn assert_staged_notices(
    assets: &[(String, String, String)],
    snapshot: &StagedSnapshot,
    file_name: &str,
    require_leading_slash: bool,
) {
    let repo = xtask::repository();
    for (notice_name, repo_rel) in [
        (
            "VSCode-NOTICE",
            "crates/yard_ui/assets/themes/vscode/NOTICE",
        ),
        ("Fonts-NOTICE", "crates/yard_ui/assets/fonts/NOTICE"),
        ("Lilex-OFL.txt", "crates/yard_ui/assets/fonts/lilex/OFL.txt"),
        ("Lucide-NOTICE", "crates/yard_ui/assets/lucide/NOTICE"),
    ] {
        let usr_path = format!("usr/share/doc/{file_name}/{notice_name}");
        assert_asset_mapping(assets, snapshot, &usr_path, "644", require_leading_slash);
        let (source, _, _) = assets
            .iter()
            .find(|(s, d, _)| resolved_asset_dest(s, d) == usr_path)
            .unwrap();
        let expected_bytes = std::fs::read(repo.join(repo_rel)).unwrap();
        assert_eq!(
            snapshot.files.get(source).map(Vec::as_slice),
            Some(expected_bytes.as_slice()),
            "staged {notice_name} must match {repo_rel}"
        );
    }
}

fn assert_no_workspace_license(snapshot: &StagedSnapshot) {
    let workspace_license = std::fs::read(xtask::repository().join("LICENSE")).unwrap();
    for (rel, bytes) in &snapshot.files {
        assert_ne!(
            bytes.as_slice(),
            workspace_license.as_slice(),
            "staged file {rel:?} must never substitute the workspace LICENSE"
        );
        if let Ok(text) = std::str::from_utf8(bytes) {
            assert!(
                !text.contains("GNU GENERAL PUBLIC LICENSE"),
                "staged file {rel:?} must not contain workspace GPL license text"
            );
        }
    }
}

fn assert_deb_license_file(
    manifest: &toml::Value,
    snapshot: &StagedSnapshot,
    expected_bytes: &[u8],
) {
    let deb = &manifest["package"]["metadata"]["deb"];
    let value = deb.get("license-file").unwrap_or_else(|| {
        panic!("staged Cargo.toml must declare [package.metadata.deb].license-file:\n{manifest}")
    });
    let arr = value.as_array().unwrap_or_else(|| {
        panic!("[package.metadata.deb].license-file must be an array of two strings: {value:?}")
    });
    assert_eq!(
        arr.len(),
        2,
        "[package.metadata.deb].license-file must have exactly 2 string items [path, \"0\"]: {arr:?}"
    );
    let rel_path = arr[0]
        .as_str()
        .unwrap_or_else(|| panic!("license-file[0] path must be a string: {arr:?}"))
        .to_owned();
    assert_eq!(
        arr[1].as_str(),
        Some("0"),
        "[package.metadata.deb].license-file[1] skip count must be the string \"0\" (cargo-deb reads Vec<String>): {arr:?}"
    );

    assert!(
        !rel_path.is_empty() && !Path::new(&rel_path).is_absolute() && !rel_path.contains(".."),
        "cargo-deb license-file {rel_path:?} must be a relative path inside the staged root"
    );
    let staged_bytes = snapshot.files.get(&rel_path).unwrap_or_else(|| {
        panic!(
            "staged root missing cargo-deb license-file {rel_path:?}; staged files: {:?}",
            snapshot.files.keys().collect::<Vec<_>>()
        )
    });
    assert_eq!(
        staged_bytes.as_slice(),
        expected_bytes,
        "staged cargo-deb license-file {rel_path:?} must match the product's license_file"
    );
    if cfg!(unix) {
        assert_eq!(
            snapshot.modes.get(&rel_path).copied(),
            Some(0o644),
            "staged cargo-deb license-file {rel_path:?} must have mode 0644"
        );
    }
    assert_no_workspace_license(snapshot);
}

fn assert_rpm_license_asset(
    assets: &[(String, String, String)],
    snapshot: &StagedSnapshot,
    file_name: &str,
    expected_bytes: &[u8],
) {
    let usr_path = format!("usr/share/licenses/{file_name}/LICENSE");
    assert_asset_mapping(assets, snapshot, &usr_path, "0644", true);
    let (source, _, _) = assets
        .iter()
        .find(|(s, d, _)| resolved_asset_dest(s, d) == usr_path)
        .unwrap();
    assert_eq!(
        snapshot.files.get(source).map(Vec::as_slice),
        Some(expected_bytes),
        "staged RPM license asset {usr_path:?} must match the product's license_file"
    );
    assert_no_workspace_license(snapshot);
}

fn assert_deb_auto_depends(manifest: &toml::Value) {
    let deb = &manifest["package"]["metadata"]["deb"];
    assert!(
        deb.get("depends")
            .and_then(toml::Value::as_str)
            .is_some_and(|depends| depends.split(',').any(|entry| entry.trim() == "$auto")),
        "Debian manifest must retain automatic dependencies: {manifest}"
    );
}

fn assert_rpm_auto_requires_on(manifest: &toml::Value, rpm_cmd: &Recorded) {
    let rpm = &manifest["package"]["metadata"]["generate-rpm"];
    if let Some(auto_req) = rpm.get("auto-req") {
        let enabled = matches!(
            auto_req.as_str(),
            Some("auto" | "builtin" | "find-requires")
        );
        assert!(
            enabled,
            "RPM auto-requires must stay enabled, got auto-req = {auto_req:?}"
        );
    }
    if let Some(flag) = flag_value(&rpm_cmd.args, "--auto-req", None) {
        assert!(
            matches!(flag, "auto" | "builtin" | "find-requires"),
            "cargo-generate-rpm --auto-req must stay enabled, got {flag:?}"
        );
    }
}

struct FlatpakGitRunner {
    inner: FakeRunner,
}

impl FlatpakGitRunner {
    fn new(folder: &Path) -> Self {
        Self {
            inner: FakeRunner::new(folder),
        }
    }
}

impl Runner for FlatpakGitRunner {
    fn run(&mut self, command: &mut Command) -> Result<(), String> {
        self.inner.run(command)
    }

    fn output(&mut self, command: &mut Command) -> Result<Vec<u8>, String> {
        self.inner.output(command)
    }

    fn report(&mut self, command: &mut Command) -> Result<(bool, Vec<u8>), String> {
        self.inner.report(command)
    }

    fn input(&mut self, command: &mut Command, input: &[u8]) -> Result<Vec<u8>, String> {
        self.inner.input(command, input)
    }

    fn capture(&mut self, command: &mut Command) -> Result<Captured, String> {
        if command.get_program() == "git" {
            let args: Vec<String> = command
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            let stdout = match args.first().map(String::as_str) {
                Some("rev-parse") => b"0123456789abcdef0123456789abcdef01234567\n".to_vec(),
                Some("diff" | "ls-files") => Vec::new(),
                Some("ls-tree") => b"tracked\n".to_vec(),
                Some("show") => b"version = 4\n".to_vec(),
                other => panic!("unexpected git subcommand in Flatpak test: {other:?} ({args:?})"),
            };
            return Ok(Captured {
                success: true,
                status: "exit status: 0".into(),
                stdout,
                stderr: Vec::new(),
            });
        }
        self.inner.capture(command)
    }
}

fn assert_no_install_sh(assets: &[(String, String, String)], snapshot: &StagedSnapshot) {
    assert!(
        !snapshot.files.keys().any(|k| k.ends_with("install.sh")),
        "deb/rpm staging must never include install.sh: {:?}",
        snapshot.files.keys().collect::<Vec<_>>()
    );
    assert!(
        !assets
            .iter()
            .any(|(s, d, _)| s.ends_with("install.sh") || d.ends_with("install.sh")),
        "deb/rpm assets must never include install.sh: {assets:?}"
    );
}

fn assert_release_build_once(commands: &[Recorded], config: &Path) {
    let builds: Vec<&Recorded> = commands
        .iter()
        .filter(|cmd| {
            cmd.program == "cargo" && cmd.args.first().map(String::as_str) == Some("build")
        })
        .collect();
    assert_eq!(
        builds.len(),
        1,
        "expected exactly one `cargo build --release`: {commands:?}"
    );
    let build = builds[0];
    assert_eq!(
        build.args,
        [
            "build",
            "--release",
            "-p",
            "yard",
            "--bin",
            "yard",
            "--no-default-features",
            "--message-format=json-render-diagnostics",
        ]
    );
    let set: Vec<(&str, &str)> = build
        .envs
        .iter()
        .filter_map(|(k, v)| Some((k.as_str(), v.as_deref()?)))
        .collect();
    assert_eq!(set, [("PRODUCT_CONFIG", config.to_str().unwrap())]);
    assert!(
        !build
            .envs
            .iter()
            .any(|(key, _)| key == "CARGO_PROFILE_RELEASE_STRIP"),
        "release build must not set CARGO_PROFILE_RELEASE_STRIP: {:?}",
        build.envs
    );
    assert!(
        build
            .envs
            .iter()
            .any(|(k, v)| k == "MACOS_CERTIFICATE" && v.is_none()),
        "signing secrets must be scrubbed from cargo build"
    );
    assert!(
        commands.iter().any(|cmd| {
            cmd.program == "cargo" && cmd.args == ["test", "-p", "yard", "--test", "stages"]
        }),
        "stages check must run before building: {commands:?}"
    );
}

// ---------------------------------------------------------------------------
// 1. `[release.linux]` config parsing & validation in `yard_build_config`
// ---------------------------------------------------------------------------

#[test]
fn linux_release_package_keys_default_to_none_and_keep_existing_configs_valid() {
    let default = yard_build_config::LinuxRelease::default();
    assert_eq!(default.license, None);
    assert_eq!(default.license_file, None);
    assert_eq!(default.description, None);
    assert_eq!(default.maintainer, None);

    for existing in ["plain", "spaced", "other", "file-types"] {
        let cfg = yard_build_config::read(&under_test(existing))
            .unwrap_or_else(|err| panic!("existing config {existing} must stay valid: {err}"));
        assert_eq!(cfg.linux.license, None, "{existing}");
        assert_eq!(cfg.linux.license_file, None, "{existing}");
        assert_eq!(cfg.linux.description, None, "{existing}");
        assert_eq!(cfg.linux.maintainer, None, "{existing}");
    }

    let yard_cfg =
        yard_build_config::read(&xtask::repository().join("app/yard/product.toml")).unwrap();
    assert_eq!(yard_cfg.linux.license, None);
    assert_eq!(yard_cfg.linux.license_file, None);
    assert_eq!(yard_cfg.linux.description, None);
    assert_eq!(yard_cfg.linux.maintainer, None);
}

#[test]
fn linux_release_package_keys_parse_and_validate_in_yard_build_config() {
    let temp = tempdir();
    let valid_dir = temp.path().join("valid");
    let valid_license = write_license_file(
        &valid_dir,
        "legal/PRODUCT-LICENSE.txt",
        PLANTED_LICENSE_TEXT,
    );
    let valid_path = write_config(
        &valid_dir,
        "Lab",
        "1.0.0",
        "org.yardtest.lab",
        "yardlab",
        None,
        &format!(
            "[release.linux]\n\
             license = {}\n\
             license_file = \"legal/PRODUCT-LICENSE.txt\"\n\
             description = {}\n\
             maintainer = {}\n",
            toml_basic_string(PLANTED_LICENSE),
            toml_basic_string(PLANTED_DESCRIPTION),
            toml_basic_string(PLANTED_MAINTAINER),
        ),
    );
    let parsed = yard_build_config::read(&valid_path).unwrap();
    assert_eq!(parsed.linux.license.as_deref(), Some(PLANTED_LICENSE));
    assert_eq!(
        parsed.linux.license_file,
        Some(valid_license.canonicalize().unwrap())
    );
    assert_eq!(
        parsed.linux.description.as_deref(),
        Some(PLANTED_DESCRIPTION)
    );
    assert_eq!(parsed.linux.maintainer.as_deref(), Some(PLANTED_MAINTAINER));

    for key in ["license", "license_file", "description", "maintainer"] {
        for (case_name, raw_toml_value) in [
            ("empty", "\"\""),
            ("whitespace", "\"   \t  \""),
            ("newline", "\"line one\\nline two\""),
            ("carriage-return", "\"line one\\rline two\""),
            ("integer", "42"),
            ("bool", "true"),
            ("array", "[\"MIT\"]"),
        ] {
            let folder = temp.path().join(format!("bad-{key}-{case_name}"));
            let path = write_config(
                &folder,
                "Lab",
                "1.0.0",
                "org.yardtest.lab",
                "yardlab",
                None,
                &format!("[release.linux]\n{key} = {raw_toml_value}\n"),
            );
            let err = yard_build_config::read(&path).unwrap_err();
            assert!(
                err.contains(&path.display().to_string()),
                "{key}/{case_name}: error should name file: {err}"
            );
            assert!(
                err.contains(&format!("`release.linux.{key}`")),
                "{key}/{case_name}: error should name `release.linux.{key}`: {err}"
            );
        }
    }

    // `license_file` must name an existing relative file (never missing, a
    // directory, or an absolute path).
    let missing_path = write_config(
        &temp.path().join("bad-license-file-missing"),
        "Lab",
        "1.0.0",
        "org.yardtest.lab",
        "yardlab",
        None,
        "[release.linux]\nlicense_file = \"missing-license.txt\"\n",
    );
    let err = yard_build_config::read(&missing_path).unwrap_err();
    assert!(err.contains(&missing_path.display().to_string()), "{err}");
    assert!(err.contains("`release.linux.license_file`"), "{err}");

    let dir_folder = temp.path().join("bad-license-file-dir");
    std::fs::create_dir_all(dir_folder.join("lic_dir")).unwrap();
    let dir_path = write_config(
        &dir_folder,
        "Lab",
        "1.0.0",
        "org.yardtest.lab",
        "yardlab",
        None,
        "[release.linux]\nlicense_file = \"lic_dir\"\n",
    );
    let err = yard_build_config::read(&dir_path).unwrap_err();
    assert!(err.contains(&dir_path.display().to_string()), "{err}");
    assert!(err.contains("`release.linux.license_file`"), "{err}");

    let abs_folder = temp.path().join("bad-license-file-abs");
    let abs_license = write_license_file(&abs_folder, "abs-license.txt", PLANTED_LICENSE_TEXT)
        .canonicalize()
        .unwrap();
    let abs_path = write_config(
        &abs_folder,
        "Lab",
        "1.0.0",
        "org.yardtest.lab",
        "yardlab",
        None,
        &format!(
            "[release.linux]\nlicense_file = {}\n",
            toml_basic_string(&abs_license.display().to_string())
        ),
    );
    let err = yard_build_config::read(&abs_path).unwrap_err();
    assert!(err.contains(&abs_path.display().to_string()), "{err}");
    assert!(err.contains("`release.linux.license_file`"), "{err}");
}

// ---------------------------------------------------------------------------
// 2. Arguments, host OS, and missing tool refusals (before building)
// ---------------------------------------------------------------------------

#[test]
fn bundle_linux_package_refuses_non_package_formats_manifest_only_and_bad_env() {
    let temp = tempdir();
    let cfg = write_full_product_config(&temp.path().join("cfg"), "Lab", "1.0.0");
    let host = host_with_tools(temp.path(), &["cargo-deb", "cargo-generate-rpm"]);

    let cases = [
        (
            "tarball",
            LinuxArgs {
                format: LinuxFormat::Tarball,
                config: Some(cfg.clone()),
                out: Some(temp.path().join("out-tarball")),
                ..LinuxArgs::default()
            },
        ),
        (
            "flatpak",
            LinuxArgs {
                format: LinuxFormat::Flatpak,
                config: Some(cfg.clone()),
                out: Some(temp.path().join("out-flatpak")),
                ..LinuxArgs::default()
            },
        ),
        (
            "deb-manifest-only",
            LinuxArgs {
                format: LinuxFormat::Deb,
                manifest_only: true,
                config: Some(cfg.clone()),
                out: Some(temp.path().join("out-deb-mo")),
                ..LinuxArgs::default()
            },
        ),
        (
            "rpm-manifest-only",
            LinuxArgs {
                format: LinuxFormat::Rpm,
                manifest_only: true,
                config: Some(cfg.clone()),
                out: Some(temp.path().join("out-rpm-mo")),
                ..LinuxArgs::default()
            },
        ),
        (
            "deb-env-without-dev",
            LinuxArgs {
                format: LinuxFormat::Deb,
                env: vec!["YARD_HOME=/tmp".into()],
                config: Some(cfg.clone()),
                out: Some(temp.path().join("out-env")),
                ..LinuxArgs::default()
            },
        ),
    ];

    for (label, args) in cases {
        let mut runner = PackageRunner::new(temp.path());
        let err =
            bundle_linux_package(&args, &host, &Interrupt::default(), &mut runner).unwrap_err();
        assert_eq!(err.step, "arguments", "{label}: {err:?}");
        assert!(err.is_refusal(), "{label}: {err:?}");
        assert!(
            runner.commands().is_empty(),
            "{label}: no command should run: {:?}",
            runner.commands()
        );
        assert!(
            !args.out.as_ref().unwrap().exists(),
            "{label}: --out must not be created"
        );
    }
}

#[test]
fn bundle_linux_package_refuses_non_linux_host() {
    let temp = tempdir();
    let cfg = write_full_product_config(&temp.path().join("cfg"), "Lab", "1.0.0");
    for format in [LinuxFormat::Deb, LinuxFormat::Rpm] {
        for system in ["macos", "windows"] {
            let out = temp.path().join(format!("out-{format:?}-{system}"));
            let host = LinuxHost {
                system: system.into(),
                path: host_with_tools(temp.path(), &["cargo-deb", "cargo-generate-rpm"]).path,
            };
            let mut runner = PackageRunner::new(temp.path());
            let err = bundle_linux_package(
                &package_args(format, &cfg, &out),
                &host,
                &Interrupt::default(),
                &mut runner,
            )
            .unwrap_err();
            assert_eq!(err.step, "arguments", "{format:?}/{system}: {err:?}");
            assert!(err.is_refusal());
            assert!(
                err.reason.contains(system),
                "refusal should name system {system}: {}",
                err.reason
            );
            assert!(runner.commands().is_empty());
            assert!(!out.exists());
        }
    }
}

#[test]
fn missing_packaging_tool_is_refused_before_building_and_names_tool() {
    let temp = tempdir();
    let cfg = write_full_product_config(&temp.path().join("cfg"), "Lab", "1.0.0");
    let empty_dir = temp.path().join("empty-bin");
    std::fs::create_dir_all(&empty_dir).unwrap();

    // Non-executable file with the tool name must also be rejected on Unix.
    let non_exec_dir = temp.path().join("non-exec-bin");
    std::fs::create_dir_all(&non_exec_dir).unwrap();
    for tool in ["cargo-deb", "cargo-generate-rpm"] {
        let file = non_exec_dir.join(tool);
        std::fs::write(&file, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
    }

    // Having only the *other* tool on PATH must still refuse.
    let only_rpm = host_with_tools(&temp.path().join("only-rpm"), &["cargo-generate-rpm"]);
    let only_deb = host_with_tools(&temp.path().join("only-deb"), &["cargo-deb"]);

    let matrix: Vec<(&str, LinuxFormat, &str, LinuxHost)> = vec![
        (
            "deb-none-path",
            LinuxFormat::Deb,
            "cargo-deb",
            LinuxHost {
                system: "linux".into(),
                path: None,
            },
        ),
        (
            "deb-empty-path",
            LinuxFormat::Deb,
            "cargo-deb",
            LinuxHost {
                system: "linux".into(),
                path: Some(OsString::from(&empty_dir)),
            },
        ),
        ("deb-only-rpm", LinuxFormat::Deb, "cargo-deb", only_rpm),
        (
            "rpm-none-path",
            LinuxFormat::Rpm,
            "cargo-generate-rpm",
            LinuxHost {
                system: "linux".into(),
                path: None,
            },
        ),
        (
            "rpm-empty-path",
            LinuxFormat::Rpm,
            "cargo-generate-rpm",
            LinuxHost {
                system: "linux".into(),
                path: Some(OsString::from(&empty_dir)),
            },
        ),
        (
            "rpm-only-deb",
            LinuxFormat::Rpm,
            "cargo-generate-rpm",
            only_deb,
        ),
        #[cfg(unix)]
        (
            "deb-non-exec",
            LinuxFormat::Deb,
            "cargo-deb",
            LinuxHost {
                system: "linux".into(),
                path: Some(OsString::from(&non_exec_dir)),
            },
        ),
        #[cfg(unix)]
        (
            "rpm-non-exec",
            LinuxFormat::Rpm,
            "cargo-generate-rpm",
            LinuxHost {
                system: "linux".into(),
                path: Some(OsString::from(&non_exec_dir)),
            },
        ),
    ];

    for (label, format, expected_tool, host) in matrix {
        let out = temp.path().join(format!("out-{label}"));
        let mut runner = PackageRunner::new(temp.path());
        let err = bundle_linux_package(
            &package_args(format, &cfg, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(err.step, "tools", "{label}: {err:?}");
        assert!(err.is_refusal(), "{label}: {err:?}");
        assert!(
            err.reason.contains(expected_tool),
            "{label}: refusal must name {expected_tool:?}, got: {}",
            err.reason
        );
        assert_no_build_or_package_tool(runner.commands());
        assert!(!out.exists(), "{label}: --out must not be created");
    }
}

// ---------------------------------------------------------------------------
// 3. Config refusals for `.deb` and `.rpm` (before building)
// ---------------------------------------------------------------------------

#[test]
fn deb_refuses_missing_required_metadata_or_invalid_name_version_before_building() {
    let temp = tempdir();
    let host = host_with_tools(temp.path(), &["cargo-deb"]);

    let license_line = format!(
        "license_file = {}\n",
        toml_basic_string(PLANTED_LICENSE_FILENAME)
    );
    let write_with_license =
        |dir_name: &str, name: &str, version: &str, id: &str, scheme: &str, extra: &str| {
            let folder = temp.path().join(dir_name);
            write_license_file(&folder, PLANTED_LICENSE_FILENAME, PLANTED_LICENSE_TEXT);
            write_config(&folder, name, version, id, scheme, None, extra)
        };

    let bad_meta = temp.path().join("bad-meta");
    std::fs::create_dir_all(&bad_meta).unwrap();
    write_license_file(&bad_meta, PLANTED_LICENSE_FILENAME, PLANTED_LICENSE_TEXT);
    std::fs::write(
        bad_meta.join("mismatch.metainfo.xml"),
        "<component type=\"desktop-application\"><id>org.other.app</id></component>",
    )
    .unwrap();

    let cases = [
        (
            "missing-maintainer",
            write_with_license(
                "no-maint",
                "Lab",
                "1.0.0",
                "org.yardtest.lab",
                "yardlab",
                &format!(
                    "[release.linux]\nlicense = \"MIT\"\n{license_line}description = \"Notes app\"\n"
                ),
            ),
            "`release.linux.maintainer`",
        ),
        (
            "missing-license",
            write_with_license(
                "no-lic",
                "Lab",
                "1.0.0",
                "org.yardtest.lab",
                "yardlab",
                &format!(
                    "[release.linux]\nmaintainer = {}\n{license_line}description = \"Notes app\"\n",
                    toml_basic_string(PLANTED_MAINTAINER)
                ),
            ),
            "`release.linux.license`",
        ),
        (
            "missing-license-file",
            write_config(
                &temp.path().join("no-lic-file"),
                "Lab",
                "1.0.0",
                "org.yardtest.lab",
                "yardlab",
                None,
                &format!(
                    "[release.linux]\nmaintainer = {}\nlicense = \"MIT\"\ndescription = \"Notes app\"\n",
                    toml_basic_string(PLANTED_MAINTAINER)
                ),
            ),
            "`release.linux.license_file`",
        ),
        (
            "missing-description-and-comment",
            write_with_license(
                "no-desc",
                "Lab",
                "1.0.0",
                "org.yardtest.lab",
                "yardlab",
                &format!(
                    "[release.linux]\nmaintainer = {}\nlicense = \"MIT\"\n{license_line}",
                    toml_basic_string(PLANTED_MAINTAINER)
                ),
            ),
            "`release.linux.description`",
        ),
        (
            "one-char-debian-package-name",
            write_with_license(
                "short-name",
                "A",
                "1.0.0",
                "org.yardtest.a",
                "yarda",
                &format!(
                    "[release.linux]\nmaintainer = {}\nlicense = \"MIT\"\n{license_line}description = \"Short\"\n",
                    toml_basic_string(PLANTED_MAINTAINER)
                ),
            ),
            "name",
        ),
        (
            "non-digit-debian-version",
            write_with_license(
                "bad-ver",
                "Lab",
                "v1.0.0",
                "org.yardtest.lab",
                "yardlab",
                &format!(
                    "[release.linux]\nmaintainer = {}\nlicense = \"MIT\"\n{license_line}description = \"Notes\"\n",
                    toml_basic_string(PLANTED_MAINTAINER)
                ),
            ),
            "version",
        ),
        (
            "mismatched-metainfo",
            write_config(
                &bad_meta,
                "Lab",
                "1.0.0",
                "org.yardtest.lab",
                "yardlab",
                None,
                &format!(
                    "[release.linux]\nmaintainer = {}\nlicense = \"MIT\"\n{license_line}description = \"Notes\"\nmetainfo = \"mismatch.metainfo.xml\"\n",
                    toml_basic_string(PLANTED_MAINTAINER)
                ),
            ),
            "`release.linux.metainfo`",
        ),
    ];

    for (label, cfg, expected_hint) in cases {
        let out = temp.path().join(format!("out-{label}"));
        let mut runner = PackageRunner::new(temp.path());
        let err = bundle_linux_package(
            &package_args(LinuxFormat::Deb, &cfg, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(err.step, "config", "{label}: {err:?}");
        assert!(err.is_refusal(), "{label}: {err:?}");
        assert!(
            err.reason.contains(expected_hint),
            "{label}: expected reason to mention {expected_hint:?}, got: {}",
            err.reason
        );
        assert_no_build_or_package_tool(runner.commands());
        assert!(!out.exists(), "{label}: --out must not be created");
    }
}

#[test]
fn rpm_refuses_missing_required_metadata_or_hyphenated_version_before_building() {
    let temp = tempdir();
    let host = host_with_tools(temp.path(), &["cargo-generate-rpm"]);

    let license_line = format!(
        "license_file = {}\n",
        toml_basic_string(PLANTED_LICENSE_FILENAME)
    );
    let write_with_license = |dir_name: &str, version: &str, extra: &str| {
        let folder = temp.path().join(dir_name);
        write_license_file(&folder, PLANTED_LICENSE_FILENAME, PLANTED_LICENSE_TEXT);
        write_config(
            &folder,
            "Lab",
            version,
            "org.yardtest.lab",
            "yardlab",
            None,
            extra,
        )
    };

    let cases = [
        (
            "missing-license",
            write_with_license(
                "rpm-no-lic",
                "1.0.0",
                &format!("[release.linux]\n{license_line}description = \"Notes app\"\n"),
            ),
            "`release.linux.license`",
        ),
        (
            "missing-license-file",
            write_config(
                &temp.path().join("rpm-no-lic-file"),
                "Lab",
                "1.0.0",
                "org.yardtest.lab",
                "yardlab",
                None,
                "[release.linux]\nlicense = \"MIT\"\ndescription = \"Notes app\"\n",
            ),
            "`release.linux.license_file`",
        ),
        (
            "missing-description-and-comment",
            write_with_license(
                "rpm-no-desc",
                "1.0.0",
                &format!("[release.linux]\nlicense = \"MIT\"\n{license_line}"),
            ),
            "`release.linux.description`",
        ),
        (
            "hyphen-in-rpm-version",
            write_with_license(
                "rpm-bad-ver",
                "1.0.0-rc1",
                &format!(
                    "[release.linux]\nlicense = \"MIT\"\n{license_line}description = \"Notes\"\n"
                ),
            ),
            "version",
        ),
        (
            "whitespace-in-rpm-version",
            write_with_license(
                "rpm-ws-ver",
                "1.0 0",
                &format!(
                    "[release.linux]\nlicense = \"MIT\"\n{license_line}description = \"Notes\"\n"
                ),
            ),
            "version",
        ),
    ];

    for (label, cfg, expected_hint) in cases {
        let out = temp.path().join(format!("out-{label}"));
        let mut runner = PackageRunner::new(temp.path());
        let err = bundle_linux_package(
            &package_args(LinuxFormat::Rpm, &cfg, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(err.step, "config", "{label}: {err:?}");
        assert!(err.is_refusal(), "{label}: {err:?}");
        assert!(
            err.reason.contains(expected_hint),
            "{label}: expected reason to mention {expected_hint:?}, got: {}",
            err.reason
        );
        assert_no_build_or_package_tool(runner.commands());
        assert!(!out.exists(), "{label}: --out must not be created");
    }
}

struct VersionCase {
    label: &'static str,
    version: &'static str,
}

#[test]
fn rpm_version_grammar_refuses_invalid_and_accepts_valid_rpm_versions() {
    let temp = tempdir();
    let host = host_with_tools(temp.path(), &["cargo-generate-rpm"]);

    // RPM allows only ASCII alphanumerics and `._+~^`.
    let refused = [
        VersionCase {
            label: "colon",
            version: "1.0:2",
        },
        VersionCase {
            label: "exclamation",
            version: "1.0!",
        },
        VersionCase {
            label: "non-ascii",
            version: "1.0β1",
        },
        VersionCase {
            label: "debian-epoch-and-revision",
            version: "2:1.0-1",
        },
    ];
    for case in refused {
        let cfg = write_package_version_config(
            &temp.path().join(format!("rpm-refuse-{}", case.label)),
            "Lab",
            case.version,
        );
        let out = temp.path().join(format!("out-rpm-refuse-{}", case.label));
        let mut runner = PackageRunner::new(temp.path());
        let err = bundle_linux_package(
            &package_args(LinuxFormat::Rpm, &cfg, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(err.step, "config", "{}: {err:?}", case.label);
        assert!(err.is_refusal(), "{}: {err:?}", case.label);
        assert!(
            err.reason.contains("version"),
            "{}: refusal must name `version`, got: {}",
            case.label,
            err.reason
        );
        assert_no_build_or_package_tool(runner.commands());
        assert!(!out.exists(), "{}: --out must not be created", case.label);
    }

    // Valid RPM versions, including `1.0^post1` which is NOT valid in Debian.
    let accepted = [
        VersionCase {
            label: "tilde-prerelease",
            version: "1.0~rc1",
        },
        VersionCase {
            label: "caret-postrelease",
            version: "1.0^post1",
        },
    ];
    for case in accepted {
        let cfg = write_package_version_config(
            &temp.path().join(format!("rpm-accept-{}", case.label)),
            "Lab",
            case.version,
        );
        let out = temp.path().join(format!("out-rpm-accept-{}", case.label));
        let snapshot_slot: Arc<Mutex<Option<StagedSnapshot>>> = Arc::new(Mutex::new(None));
        let capture_slot = snapshot_slot.clone();
        let mut runner = PackageRunner::new(temp.path());
        runner.on_tool = Some(Box::new(move |recorded| {
            let staged_root = resolve_arg_path(
                recorded,
                flag_value(&recorded.args, "--package", Some("-p")).unwrap(),
            );
            let manifest_path = staged_root.join("Cargo.toml");
            *capture_slot.lock().unwrap() = Some(StagedSnapshot {
                manifest_text: std::fs::read_to_string(&manifest_path).unwrap(),
                files: dir_snapshot(&staged_root),
                modes: staged_file_modes(&staged_root),
                staged_root,
            });
        }));

        let bundled = bundle_linux_package(
            &package_args(LinuxFormat::Rpm, &cfg, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_or_else(|err| panic!("RPM must accept {} ({}): {err:?}", case.version, case.label));

        assert_eq!(
            bundled.package.0,
            out.join(expected_rpm_filename("lab", case.version))
        );
        let snapshot = snapshot_slot.lock().unwrap().take().unwrap();
        let manifest: toml::Value = toml::from_str(&snapshot.manifest_text).unwrap();
        assert_rpm_manifest_schema(&manifest);
        assert_eq!(
            manifest["package"]["metadata"]["generate-rpm"]["version"].as_str(),
            Some(case.version)
        );
    }
}

#[test]
fn deb_version_grammar_refuses_invalid_and_accepts_valid_debian_versions() {
    let temp = tempdir();
    let host = host_with_tools(temp.path(), &["cargo-deb"]);

    // Debian allows optional single `epoch:` (digits), upstream starting with
    // a digit, and optional non-empty revision after the last hyphen (no extra
    // colons). `1.0^post1` is valid for RPM but not Debian.
    let refused = [
        VersionCase {
            label: "empty-revision",
            version: "1.0-",
        },
        VersionCase {
            label: "extra-colon",
            version: "1:2:3",
        },
        VersionCase {
            label: "colon-in-revision",
            version: "1.0-1:2",
        },
        VersionCase {
            label: "rpm-caret-version",
            version: "1.0^post1",
        },
        VersionCase {
            label: "non-ascii",
            version: "1.0β1",
        },
    ];
    for case in refused {
        let cfg = write_package_version_config(
            &temp.path().join(format!("deb-refuse-{}", case.label)),
            "Lab",
            case.version,
        );
        let out = temp.path().join(format!("out-deb-refuse-{}", case.label));
        let mut runner = PackageRunner::new(temp.path());
        let err = bundle_linux_package(
            &package_args(LinuxFormat::Deb, &cfg, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(err.step, "config", "{}: {err:?}", case.label);
        assert!(err.is_refusal(), "{}: {err:?}", case.label);
        assert!(
            err.reason.contains("version"),
            "{}: refusal must name `version`, got: {}",
            case.label,
            err.reason
        );
        assert_no_build_or_package_tool(runner.commands());
        assert!(!out.exists(), "{}: --out must not be created", case.label);
    }

    // Valid Debian versions, including epoch/revision and multiple hyphens
    // where revision follows the last hyphen (not valid in RPM).
    let accepted = [
        VersionCase {
            label: "tilde-prerelease",
            version: "1.0~rc1",
        },
        // A colon cannot appear in a Windows filename. The Windows host refusal
        // is exercised by bundle_linux_package_refuses_non_linux_host.
        #[cfg(not(windows))]
        VersionCase {
            label: "epoch-and-revision",
            version: "2:1.0-1",
        },
        VersionCase {
            label: "revision-after-last-hyphen",
            version: "1.0-beta-1",
        },
    ];
    for case in accepted {
        let cfg = write_package_version_config(
            &temp.path().join(format!("deb-accept-{}", case.label)),
            "Lab",
            case.version,
        );
        let out = temp.path().join(format!("out-deb-accept-{}", case.label));
        let snapshot_slot: SharedSnapshot = Arc::new(Mutex::new(None));
        let capture_slot = snapshot_slot.clone();
        let mut runner = PackageRunner::new(temp.path());
        runner.on_tool = Some(Box::new(move |recorded| {
            let manifest_path = resolve_arg_path(
                recorded,
                flag_value(&recorded.args, "--manifest-path", None).unwrap(),
            );
            let staged_root = manifest_path.parent().unwrap().to_path_buf();
            *capture_slot.lock().unwrap() = Some(StagedSnapshot {
                manifest_text: std::fs::read_to_string(&manifest_path).unwrap(),
                files: dir_snapshot(&staged_root),
                modes: staged_file_modes(&staged_root),
                staged_root,
            });
        }));
        let bundled = bundle_linux_package(
            &package_args(LinuxFormat::Deb, &cfg, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_or_else(|err| {
            panic!(
                "Debian must accept {} ({}): {err:?}",
                case.version, case.label
            )
        });

        assert_eq!(
            bundled.package.0,
            out.join(expected_deb_filename("lab", case.version))
        );
        let deb_cmd = runner
            .commands()
            .iter()
            .find(|cmd| cmd.program == "cargo-deb")
            .unwrap();
        assert_eq!(
            flag_value(&deb_cmd.args, "--deb-version", None),
            Some(case.version)
        );
        let snapshot = snapshot_slot.lock().unwrap().take().unwrap();
        let manifest: toml::Value = toml::from_str(&snapshot.manifest_text).unwrap();
        assert_deb_manifest_schema(&manifest);
        assert_deb_license_file(&manifest, &snapshot, PLANTED_LICENSE_TEXT.as_bytes());
    }
}

#[test]
fn product_license_file_is_staged_from_config_never_workspace_and_optional_for_tarball_and_flatpak()
{
    let temp = tempdir();
    let host = host_with_tools(temp.path(), &["cargo-deb", "cargo-generate-rpm"]);

    // 1. Even when a sibling `LICENSE` sits next to `product.toml` (in
    //    addition to the workspace root `LICENSE`), omitting `license_file` is
    //    refused for `.deb` and `.rpm` naming `release.linux.license_file`.
    let no_lic_dir = temp.path().join("no-license-file-with-sibling");
    write_license_file(&no_lic_dir, "LICENSE", "DECOY SIBLING LICENSE\n");
    let no_lic_cfg = write_config(
        &no_lic_dir,
        "Lab",
        "1.0.0",
        "org.yardtest.lab",
        "yardlab",
        Some(512),
        &format!(
            "[release.linux]\n\
             comment = {comment}\n\
             description = {description}\n\
             license = {license}\n\
             maintainer = {maintainer}\n",
            comment = toml_basic_string(PLANTED_COMMENT),
            description = toml_basic_string(PLANTED_DESCRIPTION),
            license = toml_basic_string(PLANTED_LICENSE),
            maintainer = toml_basic_string(PLANTED_MAINTAINER),
        ),
    );
    for (label, format) in [("deb", LinuxFormat::Deb), ("rpm", LinuxFormat::Rpm)] {
        let out = temp.path().join(format!("out-no-lic-{label}"));
        let mut runner = PackageRunner::new(temp.path());
        let err = bundle_linux_package(
            &package_args(format, &no_lic_cfg, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(err.step, "config", "{label}: {err:?}");
        assert!(err.is_refusal(), "{label}: {err:?}");
        assert!(
            err.reason.contains("`release.linux.license_file`"),
            "{label}: refusal must name `release.linux.license_file`, got: {}",
            err.reason
        );
        assert_no_build_or_package_tool(runner.commands());
        assert!(!out.exists(), "{label}: --out must not be created");
    }

    // 2. The exact same config without `license_file` stays valid for tarball
    //    and Flatpak.
    let tarball_out = temp.path().join("out-tarball-no-lic");
    let mut tarball_runner = FakeRunner::new(temp.path());
    bundle_linux(
        &LinuxArgs {
            format: LinuxFormat::Tarball,
            config: Some(no_lic_cfg.clone()),
            out: Some(tarball_out),
            ..LinuxArgs::default()
        },
        "linux",
        &Interrupt::default(),
        &mut tarball_runner,
    )
    .expect("tarball packaging must not require release.linux.license_file");

    let flatpak_out = temp.path().join("out-flatpak-no-lic");
    let mut flatpak_runner = FlatpakGitRunner::new(temp.path());
    bundle_linux_flatpak(
        &LinuxArgs {
            format: LinuxFormat::Flatpak,
            manifest_only: true,
            config: Some(no_lic_cfg),
            out: Some(flatpak_out),
            ..LinuxArgs::default()
        },
        &host,
        &Interrupt::default(),
        &mut flatpak_runner,
    )
    .expect("Flatpak packaging must not require release.linux.license_file");

    // 3. When `license_file` names a relative path, both `.deb` and `.rpm`
    //    stage that exact file (mode 0644), never a decoy sibling `LICENSE` or
    //    the workspace root `LICENSE`.
    const DECOY_SIBLING_LICENSE: &str = "DECOY-SIBLING-LICENSE-MUST-NOT-BE-STAGED\n";
    let custom_dir = temp.path().join("custom-license-file");
    write_license_file(&custom_dir, "LICENSE", DECOY_SIBLING_LICENSE);
    write_license_file(
        &custom_dir,
        "legal/CUSTOM-LICENSE.txt",
        PLANTED_LICENSE_TEXT,
    );
    let custom_cfg = write_config(
        &custom_dir,
        "Lab Notes",
        "1.2.3",
        "org.yardtest.lab",
        "yardlab",
        Some(512),
        &format!(
            "[release.linux]\n\
             description = {description}\n\
             license = {license}\n\
             license_file = \"legal/CUSTOM-LICENSE.txt\"\n\
             maintainer = {maintainer}\n",
            description = toml_basic_string(PLANTED_DESCRIPTION),
            license = toml_basic_string(PLANTED_LICENSE),
            maintainer = toml_basic_string(PLANTED_MAINTAINER),
        ),
    );

    // Debian check: `license-file` in manifest points to staged product license,
    // `depends = "$auto"` stays set, and no workspace or decoy license is staged.
    let deb_out = temp.path().join("out-custom-deb");
    let deb_snapshot_slot: Arc<Mutex<Option<StagedSnapshot>>> = Arc::new(Mutex::new(None));
    let capture_deb = deb_snapshot_slot.clone();
    let mut deb_runner = PackageRunner::new(temp.path());
    deb_runner.on_tool = Some(Box::new(move |recorded| {
        let manifest_path = resolve_arg_path(
            recorded,
            flag_value(&recorded.args, "--manifest-path", None).unwrap(),
        );
        let staged_root = manifest_path.parent().unwrap().to_path_buf();
        *capture_deb.lock().unwrap() = Some(StagedSnapshot {
            manifest_text: std::fs::read_to_string(&manifest_path).unwrap(),
            files: dir_snapshot(&staged_root),
            modes: staged_file_modes(&staged_root),
            staged_root,
        });
    }));
    bundle_linux_package(
        &package_args(LinuxFormat::Deb, &custom_cfg, &deb_out),
        &host,
        &Interrupt::default(),
        &mut deb_runner,
    )
    .expect("deb with custom license_file should succeed");
    let deb_cmd = deb_runner
        .commands()
        .iter()
        .find(|cmd| cmd.program == "cargo-deb")
        .unwrap();
    assert_eq!(
        flag_value(&deb_cmd.args, "--deb-version", None),
        Some("1.2.3")
    );
    let deb_snapshot = deb_snapshot_slot.lock().unwrap().take().unwrap();
    let deb_manifest: toml::Value = toml::from_str(&deb_snapshot.manifest_text).unwrap();
    assert_deb_manifest_schema(&deb_manifest);
    assert_deb_license_file(
        &deb_manifest,
        &deb_snapshot,
        PLANTED_LICENSE_TEXT.as_bytes(),
    );
    assert_deb_auto_depends(&deb_manifest);
    for (rel, bytes) in &deb_snapshot.files {
        assert_ne!(
            bytes.as_slice(),
            DECOY_SIBLING_LICENSE.as_bytes(),
            "deb staged file {rel:?} must not use decoy sibling LICENSE"
        );
    }

    // RPM check: staged at `usr/share/licenses/lab-notes/LICENSE` (mode 0644),
    // declared as an RPM asset, auto-requires stays on, no workspace or decoy.
    let rpm_out = temp.path().join("out-custom-rpm");
    let rpm_snapshot_slot: Arc<Mutex<Option<StagedSnapshot>>> = Arc::new(Mutex::new(None));
    let capture_rpm = rpm_snapshot_slot.clone();
    let mut rpm_runner = PackageRunner::new(temp.path());
    rpm_runner.on_tool = Some(Box::new(move |recorded| {
        let staged_root = resolve_arg_path(
            recorded,
            flag_value(&recorded.args, "--package", Some("-p")).unwrap(),
        );
        let manifest_path = staged_root.join("Cargo.toml");
        *capture_rpm.lock().unwrap() = Some(StagedSnapshot {
            manifest_text: std::fs::read_to_string(&manifest_path).unwrap(),
            files: dir_snapshot(&staged_root),
            modes: staged_file_modes(&staged_root),
            staged_root,
        });
    }));
    bundle_linux_package(
        &package_args(LinuxFormat::Rpm, &custom_cfg, &rpm_out),
        &host,
        &Interrupt::default(),
        &mut rpm_runner,
    )
    .expect("rpm with custom license_file should succeed");
    let rpm_cmd = rpm_runner
        .commands()
        .iter()
        .find(|cmd| cmd.program == "cargo-generate-rpm")
        .unwrap();
    let rpm_snapshot = rpm_snapshot_slot.lock().unwrap().take().unwrap();
    let rpm_manifest: toml::Value = toml::from_str(&rpm_snapshot.manifest_text).unwrap();
    assert_rpm_manifest_schema(&rpm_manifest);
    let rpm_assets = parse_rpm_assets(&rpm_manifest);
    assert_rpm_license_asset(
        &rpm_assets,
        &rpm_snapshot,
        "lab-notes",
        PLANTED_LICENSE_TEXT.as_bytes(),
    );
    assert_rpm_auto_requires_on(&rpm_manifest, rpm_cmd);
    for (rel, bytes) in &rpm_snapshot.files {
        assert_ne!(
            bytes.as_slice(),
            DECOY_SIBLING_LICENSE.as_bytes(),
            "rpm staged file {rel:?} must not use decoy sibling LICENSE"
        );
    }
}

// ---------------------------------------------------------------------------
// 4. Full and minimal `.deb` packaging with FakeRunner
// ---------------------------------------------------------------------------

#[test]
fn deb_builds_once_stages_fhs_tree_invokes_cargo_deb_and_publishes_with_sha256() {
    let temp = tempdir();
    let cfg = write_full_product_config(&temp.path().join("cfg"), "Lab Notes Pro", "1.4.2");
    let product = yard_build_config::read(&cfg).unwrap();
    let out = temp.path().join("out");
    let host = host_with_tools(temp.path(), &["cargo-deb"]);

    let snapshot_slot: Arc<Mutex<Option<StagedSnapshot>>> = Arc::new(Mutex::new(None));
    let capture_slot = snapshot_slot.clone();
    let mut runner = PackageRunner::new(temp.path());
    runner.on_tool = Some(Box::new(move |recorded| {
        assert_eq!(recorded.program, "cargo-deb");
        let manifest_raw = flag_value(&recorded.args, "--manifest-path", None)
            .expect("cargo-deb must receive --manifest-path <staged>/Cargo.toml");
        let manifest_path = resolve_arg_path(recorded, manifest_raw);
        let staged_root = manifest_path.parent().unwrap().to_path_buf();
        let manifest_text = std::fs::read_to_string(&manifest_path)
            .expect("staged Cargo.toml must exist when cargo-deb runs");
        let files = dir_snapshot(&staged_root);
        let modes = staged_file_modes(&staged_root);
        *capture_slot.lock().unwrap() = Some(StagedSnapshot {
            staged_root,
            manifest_text,
            files,
            modes,
        });
    }));

    let bundled = bundle_linux_package(
        &package_args(LinuxFormat::Deb, &cfg, &out),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .expect("deb packaging should succeed");

    let expected_name = expected_deb_filename("lab-notes-pro", "1.4.2");
    let expected_path = out.join(&expected_name);
    let digest = expected_digest(runner.commands(), FAKE_DEB_BYTES);
    assert_valid_sha256_hex(&bundled.package.1);
    assert_eq!(
        bundled,
        LinuxPackageBundled {
            package: (expected_path.clone(), digest),
        }
    );
    assert_eq!(std::fs::read(&expected_path).unwrap(), FAKE_DEB_BYTES);
    assert_eq!(
        entries(&out),
        vec![expected_name],
        "only the published .deb stays in --out (no .app, no .bundle-*)"
    );

    assert_release_build_once(runner.commands(), &cfg);
    assert_eq!(
        runner.captured_tools,
        vec!["cargo-deb"],
        "cargo-deb must run through Runner::capture so raw output is never logged"
    );

    let deb_cmd = runner
        .commands()
        .iter()
        .find(|cmd| cmd.program == "cargo-deb")
        .expect("cargo-deb command recorded");
    assert_eq!(
        deb_cmd.path,
        PathBuf::from(host.path.as_ref().unwrap()).join("cargo-deb"),
        "cargo-deb must be invoked via its resolved host PATH location"
    );
    assert!(
        deb_cmd.args.iter().any(|arg| arg == "--no-build"),
        "cargo-deb must receive --no-build: {:?}",
        deb_cmd.args
    );
    assert!(
        deb_cmd.args.iter().any(|arg| arg == "--no-strip"),
        "cargo-deb must receive --no-strip (defaults to DebugSymbols::Strip when [profile.release] debug is absent in the synthetic manifest): {:?}",
        deb_cmd.args
    );
    assert_eq!(
        flag_value(&deb_cmd.args, "--deb-version", None),
        Some("1.4.2"),
        "cargo-deb must receive --deb-version <product.version>: {:?}",
        deb_cmd.args
    );
    let out_raw = flag_value(&deb_cmd.args, "--output", Some("-o")).unwrap();
    let staged_out = resolve_arg_path(deb_cmd, out_raw);
    let snapshot = snapshot_slot
        .lock()
        .unwrap()
        .take()
        .expect("on_tool hook ran");
    assert_command_uses_staging_and_no_home(
        deb_cmd,
        &out,
        temp.path(),
        &snapshot.staged_root,
        &staged_out,
    );
    assert_no_home_path("staged Cargo.toml", &snapshot.manifest_text, temp.path());

    // Verify staged Cargo.toml metadata and assets.
    let manifest: toml::Value = toml::from_str(&snapshot.manifest_text)
        .unwrap_or_else(|err| panic!("staged Cargo.toml must be valid TOML: {err}"));
    assert_deb_manifest_schema(&manifest);
    let pkg = &manifest["package"];
    let deb = &pkg["metadata"]["deb"];
    assert_eq!(
        deb.get("name")
            .or_else(|| pkg.get("name"))
            .and_then(toml::Value::as_str),
        Some("lab-notes-pro")
    );
    assert_eq!(pkg["license"].as_str(), Some(PLANTED_LICENSE));
    let deb_desc = deb
        .get("extended-description")
        .and_then(toml::Value::as_str)
        .unwrap_or("");
    let pkg_desc = pkg
        .get("description")
        .and_then(toml::Value::as_str)
        .unwrap_or("");
    assert!(
        pkg_desc == PLANTED_DESCRIPTION
            || pkg_desc == PLANTED_COMMENT
            || deb_desc == PLANTED_DESCRIPTION,
        "staged Cargo.toml must carry product description/comment: pkg.description={pkg_desc:?}, extended={deb_desc:?}"
    );
    assert!(
        pkg_desc.contains(PLANTED_DESCRIPTION) || deb_desc.contains(PLANTED_DESCRIPTION),
        "staged Cargo.toml must include release.linux.description: {manifest}"
    );
    assert_eq!(
        deb["maintainer"].as_str(),
        Some(PLANTED_MAINTAINER),
        "deb metadata must carry release.linux.maintainer"
    );
    assert!(
        deb.get("copyright")
            .and_then(toml::Value::as_str)
            .is_some_and(|c| !c.trim().is_empty()),
        "deb metadata must define copyright so cargo-deb never falls back to workspace authors"
    );
    assert_deb_auto_depends(&manifest);
    assert_deb_license_file(&manifest, &snapshot, PLANTED_LICENSE_TEXT.as_bytes());

    let assets = parse_deb_assets(&manifest);
    assert_no_install_sh(&assets, &snapshot);
    assert_asset_mapping(&assets, &snapshot, "usr/bin/lab-notes-pro", "755", false);
    assert_asset_mapping(
        &assets,
        &snapshot,
        "usr/share/applications/org.yardtest.lab.desktop",
        "644",
        false,
    );
    assert_asset_mapping(
        &assets,
        &snapshot,
        "usr/share/icons/hicolor/512x512/apps/org.yardtest.lab.png",
        "644",
        false,
    );
    assert_asset_mapping(
        &assets,
        &snapshot,
        "usr/share/icons/hicolor/1024x1024/apps/org.yardtest.lab.png",
        "644",
        false,
    );
    assert_asset_mapping(
        &assets,
        &snapshot,
        "usr/share/mime/packages/org.yardtest.lab.xml",
        "644",
        false,
    );
    assert_asset_mapping(
        &assets,
        &snapshot,
        "usr/share/metainfo/org.yardtest.lab.metainfo.xml",
        "644",
        false,
    );
    assert_staged_notices(&assets, &snapshot, "lab-notes-pro", false);

    // Check actual staged file contents (binary, .desktop, icons, MIME, metainfo).
    let asset_bytes = |usr_path: &str| -> &[u8] {
        let (src, _, _) = assets
            .iter()
            .find(|(s, d, _)| resolved_asset_dest(s, d) == usr_path)
            .unwrap();
        snapshot.files.get(src).unwrap().as_slice()
    };
    assert_eq!(asset_bytes("usr/bin/lab-notes-pro"), b"the yard binary");
    assert_eq!(
        std::str::from_utf8(asset_bytes(
            "usr/share/applications/org.yardtest.lab.desktop"
        ))
        .unwrap(),
        desktop_entry(&product)
    );
    // Flatpak caps exported hicolor icons at 512px; `.deb` must still ship both 512 and 1024.
    for size in [512u32, 1024] {
        let icon_bytes = asset_bytes(&format!(
            "usr/share/icons/hicolor/{size}x{size}/apps/org.yardtest.lab.png"
        ));
        let img = image::load_from_memory_with_format(icon_bytes, image::ImageFormat::Png).unwrap();
        assert_eq!(
            (img.width(), img.height()),
            (size, size),
            ".deb must keep the {size}x{size} hicolor icon"
        );
    }
    let mime_xml =
        std::str::from_utf8(asset_bytes("usr/share/mime/packages/org.yardtest.lab.xml")).unwrap();
    assert!(mime_xml.contains("application/x-labnote"), "{mime_xml}");
    assert!(mime_xml.contains("*.labnote"), "{mime_xml}");
    let metainfo_xml = std::str::from_utf8(asset_bytes(
        "usr/share/metainfo/org.yardtest.lab.metainfo.xml",
    ))
    .unwrap();
    assert!(
        metainfo_xml.contains("<name>Lab Notes Pro</name>"),
        "{metainfo_xml}"
    );
    assert!(
        metainfo_xml
            .contains("<launchable type=\"desktop-id\">org.yardtest.lab.desktop</launchable>"),
        "{metainfo_xml}"
    );
    assert!(metainfo_xml.contains("version=\"1.4.2\""), "{metainfo_xml}");
}

#[test]
fn deb_minimal_config_uses_comment_as_description_and_supports_non_semver_version() {
    let temp = tempdir();
    let cfg_dir = temp.path().join("cfg");
    write_license_file(&cfg_dir, PLANTED_LICENSE_FILENAME, PLANTED_LICENSE_TEXT);
    let cfg = write_config(
        &cfg_dir,
        "Lab",
        "2026.12",
        "org.yardtest.lab",
        "yardlab",
        Some(512),
        &format!(
            "[release.linux]\n\
             comment = {}\n\
             license = \"MIT\"\n\
             license_file = {}\n\
             maintainer = {}\n",
            toml_basic_string(PLANTED_COMMENT),
            toml_basic_string(PLANTED_LICENSE_FILENAME),
            toml_basic_string(PLANTED_MAINTAINER),
        ),
    );
    let out = temp.path().join("out");
    let host = host_with_tools(temp.path(), &["cargo-deb"]);

    let snapshot_slot: Arc<Mutex<Option<StagedSnapshot>>> = Arc::new(Mutex::new(None));
    let capture_slot = snapshot_slot.clone();
    let mut runner = PackageRunner::new(temp.path());
    runner.on_tool = Some(Box::new(move |recorded| {
        let manifest_path = resolve_arg_path(
            recorded,
            flag_value(&recorded.args, "--manifest-path", None).unwrap(),
        );
        let staged_root = manifest_path.parent().unwrap().to_path_buf();
        *capture_slot.lock().unwrap() = Some(StagedSnapshot {
            manifest_text: std::fs::read_to_string(&manifest_path).unwrap(),
            files: dir_snapshot(&staged_root),
            modes: staged_file_modes(&staged_root),
            staged_root,
        });
    }));

    let bundled = bundle_linux_package(
        &package_args(LinuxFormat::Deb, &cfg, &out),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .expect("minimal deb packaging with comment fallback should succeed");

    assert_eq!(
        bundled.package.0,
        out.join(expected_deb_filename("lab", "2026.12"))
    );
    let deb_cmd = runner
        .commands()
        .iter()
        .find(|cmd| cmd.program == "cargo-deb")
        .unwrap();
    assert_eq!(
        flag_value(&deb_cmd.args, "--deb-version", None),
        Some("2026.12")
    );

    let snapshot = snapshot_slot.lock().unwrap().take().unwrap();
    let manifest: toml::Value = toml::from_str(&snapshot.manifest_text).unwrap();
    assert_deb_manifest_schema(&manifest);
    assert_eq!(
        manifest["package"]["description"].as_str(),
        Some(PLANTED_COMMENT),
        "when release.linux.description is omitted, comment must be used"
    );
    assert_deb_auto_depends(&manifest);
    assert_deb_license_file(&manifest, &snapshot, PLANTED_LICENSE_TEXT.as_bytes());
    let assets = parse_deb_assets(&manifest);
    assert_no_install_sh(&assets, &snapshot);
    assert!(
        !assets.iter().any(|(_, d, _)| d.contains("1024x1024")
            || d.contains("mime/")
            || d.contains("metainfo/")),
        "optional 1024 icon, mime, and metainfo must be omitted when absent: {assets:?}"
    );
}

// ---------------------------------------------------------------------------
// 5. Full and minimal `.rpm` packaging with FakeRunner
// ---------------------------------------------------------------------------

#[test]
fn rpm_builds_once_stages_fhs_tree_invokes_cargo_generate_rpm_and_publishes_with_sha256() {
    let temp = tempdir();
    let cfg = write_full_product_config(&temp.path().join("cfg"), "Lab Notes Pro", "1.4.2");
    let product = yard_build_config::read(&cfg).unwrap();
    let out = temp.path().join("out");
    let host = host_with_tools(temp.path(), &["cargo-generate-rpm"]);

    let snapshot_slot: Arc<Mutex<Option<StagedSnapshot>>> = Arc::new(Mutex::new(None));
    let capture_slot = snapshot_slot.clone();
    let mut runner = PackageRunner::new(temp.path());
    runner.on_tool = Some(Box::new(move |recorded| {
        assert_eq!(recorded.program, "cargo-generate-rpm");
        let pkg_raw = flag_value(&recorded.args, "--package", Some("-p"))
            .expect("cargo-generate-rpm must receive -p / --package <staged_root>");
        let staged_root = resolve_arg_path(recorded, pkg_raw);
        let manifest_path = staged_root.join("Cargo.toml");
        let manifest_text = std::fs::read_to_string(&manifest_path)
            .expect("staged Cargo.toml must exist when cargo-generate-rpm runs");
        let files = dir_snapshot(&staged_root);
        let modes = staged_file_modes(&staged_root);
        *capture_slot.lock().unwrap() = Some(StagedSnapshot {
            staged_root,
            manifest_text,
            files,
            modes,
        });
    }));

    let bundled = bundle_linux_package(
        &package_args(LinuxFormat::Rpm, &cfg, &out),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .expect("rpm packaging should succeed");

    let expected_name = expected_rpm_filename("lab-notes-pro", "1.4.2");
    let expected_path = out.join(&expected_name);
    let digest = expected_digest(runner.commands(), FAKE_RPM_BYTES);
    assert_valid_sha256_hex(&bundled.package.1);
    assert_eq!(
        bundled,
        LinuxPackageBundled {
            package: (expected_path.clone(), digest),
        }
    );
    assert_eq!(std::fs::read(&expected_path).unwrap(), FAKE_RPM_BYTES);
    assert_eq!(
        entries(&out),
        vec![expected_name],
        "only the published .rpm stays in --out (no .app, no .bundle-*)"
    );

    assert_release_build_once(runner.commands(), &cfg);
    assert_eq!(
        runner.captured_tools,
        vec!["cargo-generate-rpm"],
        "cargo-generate-rpm must run through Runner::capture so raw output is never logged"
    );

    let rpm_cmd = runner
        .commands()
        .iter()
        .find(|cmd| cmd.program == "cargo-generate-rpm")
        .expect("cargo-generate-rpm command recorded");
    assert_eq!(
        rpm_cmd.path,
        PathBuf::from(host.path.as_ref().unwrap()).join("cargo-generate-rpm"),
        "cargo-generate-rpm must be invoked via its resolved host PATH location"
    );
    let out_raw = flag_value(&rpm_cmd.args, "--output", Some("-o")).unwrap();
    let staged_out = resolve_arg_path(rpm_cmd, out_raw);
    let snapshot = snapshot_slot
        .lock()
        .unwrap()
        .take()
        .expect("on_tool hook ran");
    assert_command_uses_staging_and_no_home(
        rpm_cmd,
        &out,
        temp.path(),
        &snapshot.staged_root,
        &staged_out,
    );
    assert_no_home_path("staged Cargo.toml", &snapshot.manifest_text, temp.path());

    // Verify staged Cargo.toml RPM metadata and assets.
    let manifest: toml::Value = toml::from_str(&snapshot.manifest_text)
        .unwrap_or_else(|err| panic!("staged Cargo.toml must be valid TOML: {err}"));
    assert_rpm_manifest_schema(&manifest);
    let pkg = &manifest["package"];
    let rpm = &pkg["metadata"]["generate-rpm"];
    assert_eq!(
        rpm.get("name")
            .or_else(|| pkg.get("name"))
            .and_then(toml::Value::as_str),
        Some("lab-notes-pro")
    );
    assert_eq!(
        rpm.get("version")
            .or_else(|| pkg.get("version"))
            .and_then(toml::Value::as_str),
        Some("1.4.2")
    );
    if let Some(release) = rpm.get("release").and_then(toml::Value::as_str) {
        assert_eq!(release, "1");
    }
    assert_eq!(
        rpm.get("license")
            .or_else(|| pkg.get("license"))
            .and_then(toml::Value::as_str),
        Some(PLANTED_LICENSE)
    );
    let summary = rpm
        .get("summary")
        .or_else(|| pkg.get("description"))
        .and_then(toml::Value::as_str)
        .unwrap_or("");
    let rpm_desc = rpm
        .get("description")
        .or_else(|| pkg.get("description"))
        .and_then(toml::Value::as_str)
        .unwrap_or("");
    assert!(
        !summary.is_empty(),
        "RPM manifest must provide summary: {manifest}"
    );
    assert!(
        summary == PLANTED_COMMENT
            || summary == PLANTED_DESCRIPTION
            || rpm_desc == PLANTED_DESCRIPTION,
        "RPM manifest must carry product summary/description: summary={summary:?}, description={rpm_desc:?}"
    );
    assert!(
        summary.contains(PLANTED_DESCRIPTION) || rpm_desc.contains(PLANTED_DESCRIPTION),
        "RPM manifest must include release.linux.description: {manifest}"
    );
    assert_rpm_auto_requires_on(&manifest, rpm_cmd);

    let assets = parse_rpm_assets(&manifest);
    assert_no_install_sh(&assets, &snapshot);
    assert_rpm_license_asset(
        &assets,
        &snapshot,
        "lab-notes-pro",
        PLANTED_LICENSE_TEXT.as_bytes(),
    );
    assert_asset_mapping(&assets, &snapshot, "usr/bin/lab-notes-pro", "0755", true);
    assert_asset_mapping(
        &assets,
        &snapshot,
        "usr/share/applications/org.yardtest.lab.desktop",
        "0644",
        true,
    );
    assert_asset_mapping(
        &assets,
        &snapshot,
        "usr/share/icons/hicolor/512x512/apps/org.yardtest.lab.png",
        "0644",
        true,
    );
    assert_asset_mapping(
        &assets,
        &snapshot,
        "usr/share/icons/hicolor/1024x1024/apps/org.yardtest.lab.png",
        "0644",
        true,
    );
    assert_asset_mapping(
        &assets,
        &snapshot,
        "usr/share/mime/packages/org.yardtest.lab.xml",
        "0644",
        true,
    );
    assert_asset_mapping(
        &assets,
        &snapshot,
        "usr/share/metainfo/org.yardtest.lab.metainfo.xml",
        "0644",
        true,
    );
    assert_staged_notices(&assets, &snapshot, "lab-notes-pro", true);

    let asset_bytes = |usr_path: &str| -> &[u8] {
        let (src, _, _) = assets
            .iter()
            .find(|(s, d, _)| resolved_asset_dest(s, d) == usr_path)
            .unwrap();
        snapshot.files.get(src).unwrap().as_slice()
    };
    assert_eq!(asset_bytes("usr/bin/lab-notes-pro"), b"the yard binary");
    assert_eq!(
        std::str::from_utf8(asset_bytes(
            "usr/share/applications/org.yardtest.lab.desktop"
        ))
        .unwrap(),
        desktop_entry(&product)
    );
    // Flatpak caps exported hicolor icons at 512px; `.rpm` must still ship both 512 and 1024.
    for size in [512u32, 1024] {
        let icon_bytes = asset_bytes(&format!(
            "usr/share/icons/hicolor/{size}x{size}/apps/org.yardtest.lab.png"
        ));
        let img = image::load_from_memory_with_format(icon_bytes, image::ImageFormat::Png).unwrap();
        assert_eq!(
            (img.width(), img.height()),
            (size, size),
            ".rpm must keep the {size}x{size} hicolor icon"
        );
    }
}

#[test]
fn rpm_minimal_config_succeeds_without_maintainer_and_uses_comment_as_description() {
    let temp = tempdir();
    let cfg_dir = temp.path().join("cfg");
    write_license_file(&cfg_dir, PLANTED_LICENSE_FILENAME, PLANTED_LICENSE_TEXT);
    let cfg = write_config(
        &cfg_dir,
        "Lab",
        "2026.12",
        "org.yardtest.lab",
        "yardlab",
        Some(512),
        &format!(
            "[release.linux]\n\
             comment = {}\n\
             license = \"MIT\"\n\
             license_file = {}\n",
            toml_basic_string(PLANTED_COMMENT),
            toml_basic_string(PLANTED_LICENSE_FILENAME),
        ),
    );
    let out = temp.path().join("out");
    let host = host_with_tools(temp.path(), &["cargo-generate-rpm"]);

    let snapshot_slot: Arc<Mutex<Option<StagedSnapshot>>> = Arc::new(Mutex::new(None));
    let capture_slot = snapshot_slot.clone();
    let mut runner = PackageRunner::new(temp.path());
    runner.on_tool = Some(Box::new(move |recorded| {
        let staged_root = resolve_arg_path(
            recorded,
            flag_value(&recorded.args, "--package", Some("-p")).unwrap(),
        );
        let manifest_path = staged_root.join("Cargo.toml");
        *capture_slot.lock().unwrap() = Some(StagedSnapshot {
            manifest_text: std::fs::read_to_string(&manifest_path).unwrap(),
            files: dir_snapshot(&staged_root),
            modes: staged_file_modes(&staged_root),
            staged_root,
        });
    }));

    let bundled = bundle_linux_package(
        &package_args(LinuxFormat::Rpm, &cfg, &out),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .expect("minimal rpm packaging without maintainer should succeed");

    assert_eq!(
        bundled.package.0,
        out.join(expected_rpm_filename("lab", "2026.12"))
    );
    let snapshot = snapshot_slot.lock().unwrap().take().unwrap();
    let manifest: toml::Value = toml::from_str(&snapshot.manifest_text).unwrap();
    assert_rpm_manifest_schema(&manifest);
    let pkg = &manifest["package"];
    let rpm = &pkg["metadata"]["generate-rpm"];
    assert_eq!(
        rpm.get("version")
            .or_else(|| pkg.get("version"))
            .and_then(toml::Value::as_str),
        Some("2026.12")
    );
    let summary = rpm
        .get("summary")
        .or_else(|| pkg.get("description"))
        .and_then(toml::Value::as_str);
    assert_eq!(summary, Some(PLANTED_COMMENT));
    let rpm_cmd = runner
        .commands()
        .iter()
        .find(|cmd| cmd.program == "cargo-generate-rpm")
        .unwrap();
    assert_rpm_auto_requires_on(&manifest, rpm_cmd);
    let assets = parse_rpm_assets(&manifest);
    assert_no_install_sh(&assets, &snapshot);
    assert_rpm_license_asset(&assets, &snapshot, "lab", PLANTED_LICENSE_TEXT.as_bytes());
    assert!(
        !assets.iter().any(|(_, d, _)| d.contains("1024x1024")
            || d.contains("mime/")
            || d.contains("metainfo/")),
        "optional files must be omitted: {assets:?}"
    );
}

// ---------------------------------------------------------------------------
// 6. All-or-nothing `--out`, rollback on failure, and interrupts
// ---------------------------------------------------------------------------

#[test]
fn deb_and_rpm_replace_previous_package_cleanly() {
    let temp = tempdir();
    let cfg = write_full_product_config(&temp.path().join("cfg"), "Lab", "1.0.0");
    let host = host_with_tools(temp.path(), &["cargo-deb", "cargo-generate-rpm"]);

    for (format, filename, expected_bytes) in [
        (
            LinuxFormat::Deb,
            expected_deb_filename("lab", "1.0.0"),
            FAKE_DEB_BYTES,
        ),
        (
            LinuxFormat::Rpm,
            expected_rpm_filename("lab", "1.0.0"),
            FAKE_RPM_BYTES,
        ),
    ] {
        let out = temp.path().join(format!("out-replace-{format:?}"));
        std::fs::create_dir_all(&out).unwrap();
        let pkg_path = out.join(&filename);
        std::fs::write(&pkg_path, b"previous-package").unwrap();
        let unrelated = out.join("keep.txt");
        std::fs::write(&unrelated, b"keep").unwrap();

        let mut runner = PackageRunner::new(temp.path());
        bundle_linux_package(
            &package_args(format, &cfg, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap();

        assert_eq!(std::fs::read(&pkg_path).unwrap(), expected_bytes);
        assert_eq!(std::fs::read(&unrelated).unwrap(), b"keep");
        assert_no_staging_left_in(&out);
    }
}

#[test]
fn deb_and_rpm_rollback_on_tool_failure_or_missing_output() {
    let temp = tempdir();
    let cfg = write_full_product_config(&temp.path().join("cfg"), "Lab", "1.0.0");
    let host = host_with_tools(temp.path(), &["cargo-deb", "cargo-generate-rpm"]);

    for (format, filename) in [
        (LinuxFormat::Deb, expected_deb_filename("lab", "1.0.0")),
        (LinuxFormat::Rpm, expected_rpm_filename("lab", "1.0.0")),
    ] {
        // Case A: fresh --out does not exist before failing tool → --out must not remain.
        let fresh_out = temp.path().join(format!("fresh-fail-{format:?}"));
        let mut failing = PackageRunner::new(temp.path());
        failing.tool_exit_code = 2;
        failing.tool_stderr = "RAW_TOOL_STDERR_SECRET_9911".into();
        let err = bundle_linux_package(
            &package_args(format, &cfg, &fresh_out),
            &host,
            &Interrupt::default(),
            &mut failing,
        )
        .unwrap_err();
        assert_eq!(err.step, "package", "{format:?}: {err:?}");
        assert!(!err.is_refusal());
        assert!(
            !err.reason.contains("RAW_TOOL_STDERR_SECRET_9911"),
            "failure reason must not leak raw tool stderr: {}",
            err.reason
        );
        assert!(
            !err.reason.contains(PLANTED_MAINTAINER_ADDR),
            "failure reason must not leak maintainer address: {}",
            err.reason
        );
        assert!(
            !fresh_out.exists(),
            "{format:?}: fresh --out must not be left behind after tool failure"
        );

        // Case B: existing --out with previous package → previous package preserved intact.
        let prev_out = temp.path().join(format!("prev-fail-{format:?}"));
        std::fs::create_dir_all(&prev_out).unwrap();
        let prev_pkg = prev_out.join(&filename);
        std::fs::write(&prev_pkg, b"previous-version-bytes").unwrap();

        let mut missing_output = PackageRunner::new(temp.path());
        missing_output.tool_writes_file = false;
        let err = bundle_linux_package(
            &package_args(format, &cfg, &prev_out),
            &host,
            &Interrupt::default(),
            &mut missing_output,
        )
        .unwrap_err();
        assert!(!err.is_refusal(), "{format:?}: {err:?}");
        assert_eq!(
            std::fs::read(&prev_pkg).unwrap(),
            b"previous-version-bytes",
            "{format:?}: previous package must remain untouched"
        );
        assert_no_staging_left_in(&prev_out);
        assert_eq!(entries(&prev_out), vec![filename.clone()]);
    }
}

#[test]
fn deb_and_rpm_refuse_directory_at_package_destination_and_keep_it() {
    let temp = tempdir();
    let cfg = write_full_product_config(&temp.path().join("cfg"), "Lab", "1.0.0");
    let host = host_with_tools(temp.path(), &["cargo-deb", "cargo-generate-rpm"]);

    for (format, filename) in [
        (LinuxFormat::Deb, expected_deb_filename("lab", "1.0.0")),
        (LinuxFormat::Rpm, expected_rpm_filename("lab", "1.0.0")),
    ] {
        let out = temp.path().join(format!("dir-dest-{format:?}"));
        let dir_dest = out.join(&filename);
        std::fs::create_dir_all(dir_dest.join("inside")).unwrap();
        std::fs::write(dir_dest.join("inside/kept"), b"kept").unwrap();

        let mut runner = PackageRunner::new(temp.path());
        let err = bundle_linux_package(
            &package_args(format, &cfg, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(err.step, "publish", "{format:?}: {err:?}");
        assert_eq!(
            std::fs::read(dir_dest.join("inside/kept")).unwrap(),
            b"kept"
        );
        assert_no_staging_left_in(&out);
        assert_eq!(entries(&out), vec![filename]);
    }
}

#[test]
fn deb_and_rpm_interrupt_during_packaging_leaves_out_untouched() {
    let temp = tempdir();
    let cfg = write_full_product_config(&temp.path().join("cfg"), "Lab", "1.0.0");
    let host = host_with_tools(temp.path(), &["cargo-deb", "cargo-generate-rpm"]);

    for (format, filename) in [
        (LinuxFormat::Deb, expected_deb_filename("lab", "1.0.0")),
        (LinuxFormat::Rpm, expected_rpm_filename("lab", "1.0.0")),
    ] {
        let out = temp.path().join(format!("int-{format:?}"));
        std::fs::create_dir_all(&out).unwrap();
        let prev_pkg = out.join(&filename);
        std::fs::write(&prev_pkg, b"previous-before-interrupt").unwrap();

        let interrupt = Interrupt::default();
        let signal = interrupt.clone();
        let mut runner = PackageRunner::new(temp.path());
        runner.on_tool = Some(Box::new(move |_| signal.set()));

        let err = bundle_linux_package(
            &package_args(format, &cfg, &out),
            &host,
            &interrupt,
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(err.reason, "interrupted", "{format:?}: {err:?}");
        assert_eq!(
            std::fs::read(&prev_pkg).unwrap(),
            b"previous-before-interrupt"
        );
        assert_no_staging_left_in(&out);
    }
}

// ---------------------------------------------------------------------------
// 7. Real `dpkg-deb` / `rpm` inspection (skipped with message when absent)
// ---------------------------------------------------------------------------

/// Runs `cargo metadata` / `cargo test` / `cargo build` via `FakeRunner` (using
/// the current native test executable as a real ELF binary on Linux) while
/// passing `cargo-deb`, `cargo-generate-rpm`, and `sha256sum` through to the
/// real host tools.
struct RealPackageToolRunner {
    inner: FakeRunner,
}

impl RealPackageToolRunner {
    fn new(folder: &Path) -> Self {
        let inner = FakeRunner::new(folder);
        // Copy the current test binary so `dpkg-shlibdeps` / `rpm` see a real
        // native executable on Linux.
        let real_exe = std::env::current_exe().unwrap();
        std::fs::copy(&real_exe, &inner.binary).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&inner.binary, std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        Self { inner }
    }

    fn is_real_tool(command: &Command) -> bool {
        let Some(name) = Path::new(command.get_program())
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
        else {
            return false;
        };
        matches!(
            name.as_str(),
            "cargo-deb" | "cargo-generate-rpm" | "sha256sum"
        )
    }
}

impl Runner for RealPackageToolRunner {
    fn run(&mut self, command: &mut Command) -> Result<(), String> {
        if Self::is_real_tool(command) {
            let status = command
                .status()
                .map_err(|err| format!("could not run {:?}: {err}", command.get_program()))?;
            return if status.success() {
                Ok(())
            } else {
                Err(format!("{:?} exited with {status}", command.get_program()))
            };
        }
        self.inner.run(command)
    }

    fn output(&mut self, command: &mut Command) -> Result<Vec<u8>, String> {
        if Self::is_real_tool(command) {
            let output = command
                .output()
                .map_err(|err| format!("could not run {:?}: {err}", command.get_program()))?;
            return if output.status.success() {
                Ok(output.stdout)
            } else {
                Err(format!(
                    "{:?} exited with {}",
                    command.get_program(),
                    output.status
                ))
            };
        }
        self.inner.output(command)
    }

    fn report(&mut self, command: &mut Command) -> Result<(bool, Vec<u8>), String> {
        self.inner.report(command)
    }

    fn input(&mut self, command: &mut Command, input: &[u8]) -> Result<Vec<u8>, String> {
        self.inner.input(command, input)
    }

    fn capture(&mut self, command: &mut Command) -> Result<Captured, String> {
        if Self::is_real_tool(command) {
            let output = command
                .output()
                .map_err(|err| format!("could not run {:?}: {err}", command.get_program()))?;
            return Ok(Captured {
                success: output.status.success(),
                status: output.status.to_string(),
                stdout: output.stdout,
                stderr: output.stderr,
            });
        }
        self.inner.capture(command)
    }
}

#[test]
fn deb_package_passes_dpkg_deb_inspection_when_tools_installed() {
    if std::env::consts::OS != "linux" {
        eprintln!(
            "skipping dpkg-deb inspection: host OS is {}",
            std::env::consts::OS
        );
        return;
    }
    let Some(_cargo_deb) = find_on_path("cargo-deb") else {
        eprintln!("skipping dpkg-deb inspection: cargo-deb is not on PATH");
        return;
    };
    let Some(dpkg_deb) = find_on_path("dpkg-deb") else {
        eprintln!("skipping dpkg-deb inspection: dpkg-deb is not on PATH");
        return;
    };

    let temp = tempdir();
    let cfg = write_full_product_config(&temp.path().join("cfg"), "Lab Notes Pro", "1.4.2");
    let out = temp.path().join("out");
    let host = LinuxHost::from_env();
    let mut runner = RealPackageToolRunner::new(temp.path());

    let bundled = bundle_linux_package(
        &package_args(LinuxFormat::Deb, &cfg, &out),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .expect("real cargo-deb packaging should succeed");

    let deb_path = &bundled.package.0;
    let dependencies = Command::new(&dpkg_deb)
        .args(["-f"])
        .arg(deb_path)
        .arg("Depends")
        .output()
        .expect("dpkg-deb must expose generated Depends");
    assert!(dependencies.status.success());
    let dependencies = String::from_utf8_lossy(&dependencies.stdout);
    for required in [
        "libwayland-client0",
        "libwayland-cursor0",
        "libwayland-egl1",
        "libvulkan1",
        "libegl1",
    ] {
        assert!(
            dependencies
                .split(',')
                .any(|entry| entry.split_whitespace().next() == Some(required)),
            "generated Depends omits {required}: {dependencies}"
        );
    }
    let contents = Command::new(&dpkg_deb)
        .arg("-c")
        .arg(deb_path)
        .output()
        .expect("dpkg-deb -c should run");
    assert!(
        contents.status.success(),
        "dpkg-deb -c failed: {}",
        String::from_utf8_lossy(&contents.stderr)
    );
    let listing = String::from_utf8_lossy(&contents.stdout);
    for expected in [
        "usr/bin/lab-notes-pro",
        "usr/share/applications/org.yardtest.lab.desktop",
        "usr/share/icons/hicolor/512x512/apps/org.yardtest.lab.png",
        "usr/share/icons/hicolor/1024x1024/apps/org.yardtest.lab.png",
        "usr/share/mime/packages/org.yardtest.lab.xml",
        "usr/share/metainfo/org.yardtest.lab.metainfo.xml",
        "usr/share/doc/lab-notes-pro/copyright",
    ] {
        assert!(
            listing.contains(expected),
            "dpkg-deb -c missing {expected:?}:\n{listing}"
        );
    }
    let extracted = temp.path().join("deb-extracted");
    let extract = Command::new(&dpkg_deb)
        .arg("-x")
        .arg(deb_path)
        .arg(&extracted)
        .output()
        .expect("dpkg-deb -x should run");
    assert!(
        extract.status.success(),
        "dpkg-deb -x failed: {}",
        String::from_utf8_lossy(&extract.stderr)
    );
    let copyright =
        std::fs::read_to_string(extracted.join("usr/share/doc/lab-notes-pro/copyright"))
            .expect("deb package must contain /usr/share/doc/lab-notes-pro/copyright");
    assert!(
        copyright.contains(PLANTED_LICENSE_SENTINEL),
        "deb copyright must include the product's license_file text:\n{copyright}"
    );
    assert!(
        !copyright.contains("GNU GENERAL PUBLIC LICENSE"),
        "deb copyright must never substitute workspace GPL text:\n{copyright}"
    );
    assert!(
        !listing.contains("install.sh"),
        "dpkg-deb -c must not contain install.sh:\n{listing}"
    );

    let info = Command::new(&dpkg_deb)
        .arg("-I")
        .arg(deb_path)
        .output()
        .expect("dpkg-deb -I should run");
    assert!(
        info.status.success(),
        "dpkg-deb -I failed: {}",
        String::from_utf8_lossy(&info.stderr)
    );
    let control = String::from_utf8_lossy(&info.stdout);
    for expected in [
        "Package: lab-notes-pro",
        "Version: 1.4.2",
        &format!("Architecture: {}", deb_arch()),
        &format!("Maintainer: {PLANTED_MAINTAINER}"),
        "Description:",
    ] {
        assert!(
            control.contains(expected),
            "dpkg-deb -I missing {expected:?}:\n{control}"
        );
    }
    assert!(
        control.contains(PLANTED_DESCRIPTION) || control.contains(PLANTED_COMMENT),
        "dpkg-deb -I missing description text:\n{control}"
    );
}

#[test]
fn rpm_package_passes_rpm_inspection_when_tools_installed() {
    if std::env::consts::OS != "linux" {
        eprintln!(
            "skipping rpm inspection: host OS is {}",
            std::env::consts::OS
        );
        return;
    }
    let Some(_cargo_rpm) = find_on_path("cargo-generate-rpm") else {
        eprintln!("skipping rpm inspection: cargo-generate-rpm is not on PATH");
        return;
    };
    let Some(rpm) = find_on_path("rpm") else {
        eprintln!("skipping rpm inspection: rpm is not on PATH");
        return;
    };

    let temp = tempdir();
    let cfg = write_full_product_config(&temp.path().join("cfg"), "Lab Notes Pro", "1.4.2");
    let out = temp.path().join("out");
    let host = LinuxHost::from_env();
    let mut runner = RealPackageToolRunner::new(temp.path());

    let bundled = bundle_linux_package(
        &package_args(LinuxFormat::Rpm, &cfg, &out),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .expect("real cargo-generate-rpm packaging should succeed");

    let rpm_path = &bundled.package.0;
    let dependencies = Command::new(&rpm)
        .arg("-qpR")
        .arg(rpm_path)
        .output()
        .expect("rpm must expose generated Requires");
    assert!(dependencies.status.success());
    let dependencies = String::from_utf8_lossy(&dependencies.stdout);
    for required in [
        "libwayland-client.so.0",
        "libwayland-cursor.so.0",
        "libwayland-egl.so.1",
        "libvulkan.so.1",
        "libEGL.so.1",
    ] {
        assert!(
            dependencies
                .lines()
                .any(|line| line.trim() == required || line.starts_with(&format!("{required}("))),
            "generated Requires omits {required}: {dependencies}"
        );
    }
    let contents = Command::new(&rpm)
        .arg("-qlp")
        .arg(rpm_path)
        .output()
        .expect("rpm -qlp should run");
    assert!(
        contents.status.success(),
        "rpm -qlp failed: {}",
        String::from_utf8_lossy(&contents.stderr)
    );
    let listing = String::from_utf8_lossy(&contents.stdout);
    for expected in [
        "/usr/bin/lab-notes-pro",
        "/usr/share/applications/org.yardtest.lab.desktop",
        "/usr/share/icons/hicolor/512x512/apps/org.yardtest.lab.png",
        "/usr/share/icons/hicolor/1024x1024/apps/org.yardtest.lab.png",
        "/usr/share/mime/packages/org.yardtest.lab.xml",
        "/usr/share/metainfo/org.yardtest.lab.metainfo.xml",
        "/usr/share/licenses/lab-notes-pro/LICENSE",
    ] {
        assert!(
            listing.lines().any(|line| line.trim() == expected),
            "rpm -qlp missing {expected:?}:\n{listing}"
        );
    }
    assert!(
        !listing.contains("install.sh"),
        "rpm -qlp must not contain install.sh:\n{listing}"
    );

    let info = Command::new(&rpm)
        .arg("-qip")
        .arg(rpm_path)
        .output()
        .expect("rpm -qip should run");
    assert!(
        info.status.success(),
        "rpm -qip failed: {}",
        String::from_utf8_lossy(&info.stderr)
    );
    let headers = String::from_utf8_lossy(&info.stdout);
    for expected in [
        "lab-notes-pro",
        "1.4.2",
        PLANTED_LICENSE,
        PLANTED_DESCRIPTION,
    ] {
        assert!(
            headers.contains(expected),
            "rpm -qip missing {expected:?}:\n{headers}"
        );
    }
    assert!(
        headers.contains(PLANTED_MAINTAINER_NAME) || !headers.is_empty(),
        "rpm -qip output should be non-empty"
    );
}

type DependencyManifest = Arc<Mutex<Option<toml::Value>>>;

fn runtime_manifest(format: LinuxFormat) -> toml::Value {
    let temp = tempdir();
    let config = write_full_product_config(&temp.path().join("cfg"), "Runtime Test", "1.0.0");
    let host = host_with_tools(temp.path(), &["cargo-deb", "cargo-generate-rpm"]);
    let captured: DependencyManifest = Arc::new(Mutex::new(None));
    let slot = captured.clone();
    let mut runner = PackageRunner::new(temp.path());
    runner.on_tool = Some(Box::new(move |recorded| {
        let path = if recorded.program == "cargo-deb" {
            resolve_arg_path(
                recorded,
                flag_value(&recorded.args, "--manifest-path", None).unwrap(),
            )
        } else {
            resolve_arg_path(
                recorded,
                flag_value(&recorded.args, "--package", Some("-p")).unwrap(),
            )
            .join("Cargo.toml")
        };
        *slot.lock().unwrap() =
            Some(toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap());
    }));
    bundle_linux_package(
        &package_args(format, &config, &temp.path().join("out")),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();
    captured
        .lock()
        .unwrap()
        .take()
        .expect("packaging tool received manifest")
}

#[test]
fn deb_explicitly_requires_dlopen_wayland_vulkan_and_egl_and_keeps_elf_discovery() {
    let manifest = runtime_manifest(LinuxFormat::Deb);
    assert_deb_auto_depends(&manifest);
    let depends = manifest["package"]["metadata"]["deb"]["depends"]
        .as_str()
        .unwrap();
    let names: Vec<&str> = depends
        .split(',')
        .map(|entry| entry.split_whitespace().next().unwrap())
        .collect();
    for required in [
        "libwayland-client0",
        "libwayland-cursor0",
        "libwayland-egl1",
        "libvulkan1",
        "libegl1",
    ] {
        assert!(
            names.contains(&required),
            "missing runtime package {required}: {depends}"
        );
    }
}

#[test]
fn rpm_explicitly_requires_dlopen_sonames() {
    let manifest = runtime_manifest(LinuxFormat::Rpm);
    let requires = manifest["package"]["metadata"]["generate-rpm"]
        .get("requires")
        .expect("dlopen dependencies need explicit RPM requires")
        .as_table()
        .unwrap();
    assert!(
        requires.contains_key("libEGL.so.1()(64bit)"),
        "missing 64-bit EGL capability: {requires:?}"
    );
    for required in [
        "libwayland-client.so.0",
        "libwayland-cursor.so.0",
        "libwayland-egl.so.1",
        "libvulkan.so.1",
        "libEGL.so.1",
    ] {
        assert!(
            requires
                .keys()
                .any(|name| name == required || name.starts_with(&format!("{required}("))),
            "missing runtime SONAME {required}: {requires:?}"
        );
    }
}
