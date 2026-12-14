#![cfg(feature = "dev")]
//! Acceptance tests for `linux-flatpak` part B (YARD #39): the Flatpak manifest
//! (`<identifier>.json`), staged `/app/share` metadata, `cargo-sources.json`
//! generation via `flatpak-cargo-generator`, `--manifest-only`, Flatpak ID
//! validation, `[release.linux] network`, rollback on failure/interrupt,
//! deterministic output, and `flatpak-builder-lint manifest` when installed.
//!
//! Seams required by these tests:
//! - In `yard_build_config`:
//!   - `yard_build_config::LinuxRelease`: add `pub network: bool` (defaults to
//!     `false`; parsed from optional `[release.linux] network = true|false`,
//!     refusing non-booleans naming `` `release.linux.network` ``).
//! - In `xtask`:
//!   - `xtask::LinuxFormat` (`#[derive(clap::ValueEnum, Debug, Clone, Copy, Default, PartialEq, Eq)]`
//!     with `#[default] Tarball`, `Flatpak`, `Deb`, `Rpm`).
//!   - New public fields on `xtask::LinuxArgs` (keeping `Default` as
//!     `format: LinuxFormat::Tarball`, `manifest_only: false`):
//!     - `pub format: LinuxFormat` (`--format`)
//!     - `pub manifest_only: bool` (`--manifest-only`)
//!   - `xtask::LinuxHost` (`#[derive(Debug, Clone, Default)]` with
//!     `pub system: String`, `pub path: Option<OsString>`, and
//!     `pub fn from_env() -> Self`).
//!   - `xtask::FlatpakBundled` (`#[derive(Debug, Clone, PartialEq, Eq)]` with
//!     `pub manifest: PathBuf`, `pub share: PathBuf`,
//!     `pub sources: Option<PathBuf>`).
//!   - `xtask::bundle_linux_flatpak(options: &LinuxArgs, host: &LinuxHost, interrupt: &Interrupt, runner: &mut dyn Runner) -> Result<FlatpakBundled, Failure>`
//!   - `xtask::flatpak_manifest(product: &yard_build_config::BuildConfig, target: &xtask::Target) -> Result<String, String>`
//!   - `xtask::bundle_linux` refuses `format: LinuxFormat::Flatpak` or
//!     `manifest_only: true` at step `"arguments"`; `xtask::bundle_linux_flatpak`
//!     refuses `format != LinuxFormat::Flatpak` at step `"arguments"`.
//!   - `xtask::bundle_linux_flatpak` runs its `git` commands (`rev-parse`,
//!     working-tree cleanliness checks for `Cargo.lock`, root `Cargo.toml`, and
//!     the selected package directory, and reading `Cargo.lock` from the pinned
//!     commit) through `runner` so tests can direct `git` at a temporary
//!     repository, and emits a `DEBUG` `"published"` tracing event once staging
//!     has committed `--out` so late-interrupt tests can fire after commit.

#[allow(dead_code)]
mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use clap::Parser;
use serde_json::Value;
use support::{FakeRunner, Recorded, tempdir, under_test};
use xtask::{
    Captured, FlatpakBundled, Interrupt, LinuxArgs, LinuxFormat, LinuxHost, Runner, Target,
    bundle_linux, bundle_linux_flatpak, desktop_entry, flatpak_manifest,
};

/// Serializes tests in this binary so tests that attach a scoped
/// `tracing::Subscriber` never race with parallel tests caching callsite interest.
static TRACE_LOCK: Mutex<()> = Mutex::new(());

fn trace_lock() -> std::sync::MutexGuard<'static, ()> {
    TRACE_LOCK.lock().unwrap_or_else(|err| err.into_inner())
}

#[derive(Parser)]
struct TestLinuxCli {
    #[command(flatten)]
    args: LinuxArgs,
}

const FAKE_CARGO_SOURCES: &str = r#"[
  {
    "type": "inline",
    "dest": "cargo",
    "dest-filename": "config",
    "contents": "[source.vendored-sources]\ndirectory = \"cargo/vendor\"\n[source.crates-io]\nreplace-with = \"vendored-sources\"\n"
  }
]
"#;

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

type GeneratorHook = Box<dyn FnMut(&Recorded)>;

/// Wraps `support::FakeRunner` and handles `flatpak-cargo-generator` and `git`
/// whether invoked through `Runner::run`, `Runner::output`, `Runner::report`,
/// or `Runner::capture`. When `git_repo` is set, `git` commands are executed
/// against that temporary repository instead of the live workspace.
struct FlatpakRunner {
    inner: FakeRunner,
    git_repo: Option<PathBuf>,
    generator_exit_code: i32,
    generator_writes_file: bool,
    generator_sources: Vec<u8>,
    generator_stdout: String,
    generator_stderr: String,
    on_generator: Option<GeneratorHook>,
}

impl FlatpakRunner {
    fn new(folder: &Path) -> Self {
        Self {
            inner: FakeRunner::new(folder),
            git_repo: None,
            generator_exit_code: 0,
            generator_writes_file: true,
            generator_sources: FAKE_CARGO_SOURCES.as_bytes().to_vec(),
            generator_stdout: String::new(),
            generator_stderr: String::new(),
            on_generator: None,
        }
    }

    fn with_git_repo(folder: &Path, git_repo: &Path) -> Self {
        Self {
            git_repo: Some(git_repo.to_path_buf()),
            ..Self::new(folder)
        }
    }

    fn commands(&self) -> &[Recorded] {
        &self.inner.commands
    }

    fn programs(&self) -> Vec<&str> {
        self.inner.programs()
    }

    fn is_git(command: &Command) -> bool {
        let name = Path::new(command.get_program())
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let stem = name
            .strip_suffix(".exe")
            .or_else(|| name.strip_suffix(".EXE"))
            .unwrap_or(&name);
        stem == "git"
    }

    fn is_generator(command: &Command) -> bool {
        let name = Path::new(command.get_program())
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let stem = name
            .strip_suffix(".py")
            .or_else(|| name.strip_suffix(".exe"))
            .unwrap_or(&name);
        stem == "flatpak-cargo-generator"
    }

    fn record_command(program: &str, command: &Command) -> Recorded {
        Recorded {
            program: program.to_owned(),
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
        }
    }

    fn record_generator(&mut self, command: &Command) -> Recorded {
        let recorded = Self::record_command("flatpak-cargo-generator", command);
        self.inner.commands.push(recorded.clone());
        if let Some(hook) = &mut self.on_generator {
            hook(&recorded);
        }
        recorded
    }

    fn run_git(&mut self, command: &Command) -> Result<std::process::Output, String> {
        let recorded = Self::record_command("git", command);
        self.inner.commands.push(recorded);

        let mut git = Command::new("git");
        for var in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_COMMON_DIR",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        ] {
            git.env_remove(var);
        }
        for (key, value) in command.get_envs() {
            match value {
                Some(val) => {
                    git.env(key, val);
                }
                None => {
                    git.env_remove(key);
                }
            }
        }
        if let Some(fake_repo) = &self.git_repo {
            let real_repo = xtask::repository();
            let real_repo_canon = real_repo.canonicalize().ok();
            let mapped_dir = command
                .get_current_dir()
                .map(|dir| {
                    remap_git_path(
                        &dir.to_string_lossy(),
                        &real_repo,
                        real_repo_canon.as_deref(),
                        fake_repo,
                    )
                })
                .map(PathBuf::from)
                .filter(|dir| dir.starts_with(fake_repo))
                .unwrap_or_else(|| fake_repo.clone());
            git.current_dir(mapped_dir);
            for arg in command.get_args() {
                let text = arg.to_string_lossy();
                git.arg(remap_git_arg(
                    &text,
                    &real_repo,
                    real_repo_canon.as_deref(),
                    fake_repo,
                ));
            }
        } else {
            git.current_dir(
                command
                    .get_current_dir()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(xtask::repository),
            );
            git.args(command.get_args());
        }
        git.output()
            .map_err(|err| format!("could not run git: {err}"))
    }

    fn generator_output_path(recorded: &Recorded) -> Option<PathBuf> {
        let mut iter = recorded.args.iter();
        while let Some(arg) = iter.next() {
            if arg == "-o" || arg == "--output" {
                return iter.next().map(PathBuf::from);
            }
            if let Some(path) = arg
                .strip_prefix("--output=")
                .or_else(|| arg.strip_prefix("-o="))
            {
                return Some(PathBuf::from(path));
            }
        }
        None
    }

    fn generator_lockfile_path(recorded: &Recorded) -> Option<PathBuf> {
        let mut iter = recorded.args.iter();
        while let Some(arg) = iter.next() {
            if arg == "-o" || arg == "--output" {
                let _ = iter.next();
                continue;
            }
            if arg.starts_with('-') {
                continue;
            }
            let candidate = Path::new(arg);
            return Some(if candidate.is_absolute() {
                candidate.to_path_buf()
            } else {
                recorded
                    .dir
                    .clone()
                    .unwrap_or_else(xtask::repository)
                    .join(candidate)
            });
        }
        None
    }

    fn maybe_write_sources(&self, recorded: &Recorded) {
        if self.generator_exit_code == 0 && self.generator_writes_file {
            let output = Self::generator_output_path(recorded).unwrap_or_else(|| {
                recorded
                    .dir
                    .clone()
                    .unwrap_or_else(xtask::repository)
                    .join("generated-sources.json")
            });
            if let Some(parent) = output.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&output, &self.generator_sources).unwrap();
        }
    }
}

fn remap_git_arg(
    arg: &str,
    real_repo: &Path,
    real_repo_canon: Option<&Path>,
    fake_repo: &Path,
) -> String {
    if let Some(rest) = arg.strip_prefix("-C")
        && !rest.is_empty()
    {
        return format!(
            "-C{}",
            remap_git_path(rest, real_repo, real_repo_canon, fake_repo)
        );
    }
    remap_git_path(arg, real_repo, real_repo_canon, fake_repo)
}

fn remap_git_path(
    raw: &str,
    real_repo: &Path,
    real_repo_canon: Option<&Path>,
    fake_repo: &Path,
) -> String {
    let candidate = Path::new(raw);
    for root in [Some(real_repo), real_repo_canon].into_iter().flatten() {
        if let Ok(rel) = candidate.strip_prefix(root) {
            return if rel.as_os_str().is_empty() {
                fake_repo.display().to_string()
            } else {
                fake_repo.join(rel).display().to_string()
            };
        }
    }
    raw.to_owned()
}

impl Runner for FlatpakRunner {
    fn run(&mut self, command: &mut Command) -> Result<(), String> {
        if Self::is_git(command) {
            let output = self.run_git(command)?;
            if output.status.success() {
                return Ok(());
            }
            return Err(format!("git exited with {}", output.status));
        }
        if Self::is_generator(command) {
            let recorded = self.record_generator(command);
            if self.generator_exit_code != 0 {
                return Err(format!(
                    "flatpak-cargo-generator exited with exit status: {}",
                    self.generator_exit_code
                ));
            }
            self.maybe_write_sources(&recorded);
            return Ok(());
        }
        self.inner.run(command)
    }

    fn output(&mut self, command: &mut Command) -> Result<Vec<u8>, String> {
        if Self::is_git(command) {
            let output = self.run_git(command)?;
            if output.status.success() {
                return Ok(output.stdout);
            }
            return Err(format!("git exited with {}", output.status));
        }
        if Self::is_generator(command) {
            let recorded = self.record_generator(command);
            if self.generator_exit_code != 0 {
                return Err(format!(
                    "flatpak-cargo-generator exited with exit status: {}",
                    self.generator_exit_code
                ));
            }
            self.maybe_write_sources(&recorded);
            return Ok(self.generator_stdout.as_bytes().to_vec());
        }
        self.inner.output(command)
    }

    fn report(&mut self, command: &mut Command) -> Result<(bool, Vec<u8>), String> {
        if Self::is_git(command) {
            let output = self.run_git(command)?;
            return Ok((output.status.success(), output.stdout));
        }
        self.inner.report(command)
    }

    fn input(&mut self, command: &mut Command, input: &[u8]) -> Result<Vec<u8>, String> {
        self.inner.input(command, input)
    }

    fn capture(&mut self, command: &mut Command) -> Result<Captured, String> {
        if Self::is_git(command) {
            let output = self.run_git(command)?;
            return Ok(Captured {
                success: output.status.success(),
                status: output.status.to_string(),
                stdout: output.stdout,
                stderr: output.stderr,
            });
        }
        if Self::is_generator(command) {
            let recorded = self.record_generator(command);
            self.maybe_write_sources(&recorded);
            let success = self.generator_exit_code == 0;
            return Ok(Captured {
                success,
                status: format!("exit status: {}", self.generator_exit_code),
                stdout: self.generator_stdout.as_bytes().to_vec(),
                stderr: self.generator_stderr.as_bytes().to_vec(),
            });
        }
        self.inner.capture(command)
    }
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

fn host_with_generator(temp: &Path, system: &str) -> LinuxHost {
    let bin = temp.join(format!("fake-bin-{system}"));
    std::fs::create_dir_all(&bin).unwrap();
    let tool = bin.join("flatpak-cargo-generator");
    std::fs::write(&tool, "#!/bin/sh\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    LinuxHost {
        system: system.to_owned(),
        path: Some(OsString::from(bin)),
    }
}

fn host_without_generator(system: &str, path: Option<OsString>) -> LinuxHost {
    LinuxHost {
        system: system.to_owned(),
        path,
    }
}

fn flatpak_args(config: &Path, out: &Path) -> LinuxArgs {
    LinuxArgs {
        format: LinuxFormat::Flatpak,
        config: Some(config.to_owned()),
        out: Some(out.to_owned()),
        ..LinuxArgs::default()
    }
}

fn write_icon(path: &Path, size: u32) {
    image::RgbImage::from_fn(size, size, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 96])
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

/// Extracts top-level JSON object keys in exact textual order, independent of
/// `serde_json::Map`'s internal ordering.
fn json_object_keys_in_order(json_text: &str) -> Vec<String> {
    let bytes = json_text.as_bytes();
    let mut i = 0;
    let skip_ws = |idx: &mut usize| {
        while *idx < bytes.len() && bytes[*idx].is_ascii_whitespace() {
            *idx += 1;
        }
    };
    let read_string = |idx: &mut usize| -> String {
        assert_eq!(bytes[*idx], b'"');
        *idx += 1;
        let mut s = String::new();
        while *idx < bytes.len() {
            let b = bytes[*idx];
            *idx += 1;
            if b == b'\\' {
                let esc = bytes[*idx];
                *idx += 1;
                s.push(esc as char);
            } else if b == b'"' {
                break;
            } else {
                s.push(b as char);
            }
        }
        s
    };
    fn skip_value(bytes: &[u8], idx: &mut usize) {
        while *idx < bytes.len() && bytes[*idx].is_ascii_whitespace() {
            *idx += 1;
        }
        match bytes[*idx] {
            b'"' => {
                *idx += 1;
                while *idx < bytes.len() {
                    let b = bytes[*idx];
                    *idx += 1;
                    if b == b'\\' {
                        *idx += 1;
                    } else if b == b'"' {
                        break;
                    }
                }
            }
            b'{' | b'[' => {
                let mut depth = 0usize;
                let mut in_str = false;
                while *idx < bytes.len() {
                    let b = bytes[*idx];
                    *idx += 1;
                    if in_str {
                        if b == b'\\' {
                            *idx += 1;
                        } else if b == b'"' {
                            in_str = false;
                        }
                    } else {
                        match b {
                            b'"' => in_str = true,
                            b'{' | b'[' => depth += 1,
                            b'}' | b']' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            _ => {
                while *idx < bytes.len() && !matches!(bytes[*idx], b',' | b'}' | b']') {
                    *idx += 1;
                }
            }
        }
    }

    skip_ws(&mut i);
    assert_eq!(bytes[i], b'{', "expected JSON object:\n{json_text}");
    i += 1;
    let mut keys = Vec::new();
    loop {
        skip_ws(&mut i);
        if bytes[i] == b'}' {
            break;
        }
        let key = read_string(&mut i);
        keys.push(key);
        skip_ws(&mut i);
        assert_eq!(bytes[i], b':', "expected ':' after key:\n{json_text}");
        i += 1;
        skip_value(bytes, &mut i);
        skip_ws(&mut i);
        if bytes[i] == b',' {
            i += 1;
        }
    }
    keys
}

fn assert_finish_args(manifest: &Value, expect_network: bool, raw: &str) {
    let args: Vec<&str> = manifest["finish-args"]
        .as_array()
        .unwrap_or_else(|| panic!("manifest missing finish-args array:\n{raw}"))
        .iter()
        .map(|v| {
            v.as_str()
                .unwrap_or_else(|| panic!("non-string finish-arg {v:?}:\n{raw}"))
        })
        .collect();

    let mut expected: Vec<&str> = vec![
        "--socket=wayland",
        "--socket=fallback-x11",
        "--share=ipc",
        "--device=dri",
    ];
    if expect_network {
        expected.push("--share=network");
    }

    assert_eq!(
        args.len(),
        expected.len(),
        "finish-args must contain the exact minimal permission set (expect_network={expect_network}), got {args:?}:\n{raw}"
    );
    let actual_set: BTreeSet<&str> = args.iter().copied().collect();
    let expected_set: BTreeSet<&str> = expected.iter().copied().collect();
    assert_eq!(
        actual_set, expected_set,
        "finish-args mismatch (expect_network={expect_network}):\n{raw}"
    );

    for forbidden in [
        "--filesystem=home",
        "--filesystem=host",
        "--socket=session-bus",
        "--socket=system-bus",
        "--talk-name=org.freedesktop.Flatpak",
    ] {
        assert!(
            !args.contains(&forbidden),
            "finish-args must never grant {forbidden:?}:\n{raw}"
        );
    }
}

struct ExpectedManifest<'a> {
    id: &'a str,
    command: &'a str,
    package: &'a str,
    binary: &'a str,
    network: bool,
    has_file_types: bool,
    has_metainfo: bool,
}

fn assert_manifest_structure(raw: &str, expected: &ExpectedManifest<'_>) {
    let manifest: Value = serde_json::from_str(raw)
        .unwrap_or_else(|err| panic!("Flatpak manifest must be valid JSON: {err}\n{raw}"));

    assert_eq!(
        manifest["id"].as_str(),
        Some(expected.id),
        "manifest id:\n{raw}"
    );
    assert_eq!(
        manifest["runtime"].as_str(),
        Some("org.freedesktop.Platform"),
        "manifest runtime:\n{raw}"
    );
    assert_eq!(
        manifest["runtime-version"].as_str(),
        Some("26.08"),
        "manifest runtime-version:\n{raw}"
    );
    assert_eq!(
        manifest["sdk"].as_str(),
        Some("org.freedesktop.Sdk"),
        "manifest sdk:\n{raw}"
    );
    let sdk_ext: Vec<&str> = manifest["sdk-extensions"]
        .as_array()
        .unwrap_or_else(|| panic!("manifest missing sdk-extensions:\n{raw}"))
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        sdk_ext,
        vec!["org.freedesktop.Sdk.Extension.rust-stable"],
        "manifest sdk-extensions:\n{raw}"
    );
    assert_eq!(
        manifest["command"].as_str(),
        Some(expected.command),
        "manifest command:\n{raw}"
    );

    assert_finish_args(&manifest, expected.network, raw);

    let modules = manifest["modules"]
        .as_array()
        .unwrap_or_else(|| panic!("manifest missing modules array:\n{raw}"));
    assert!(!modules.is_empty(), "manifest modules must not be empty");
    let app_module = modules
        .iter()
        .find(|m| m["buildsystem"].as_str() == Some("simple"))
        .unwrap_or_else(|| panic!("expected a module with buildsystem \"simple\":\n{raw}"));

    assert!(
        app_module["name"]
            .as_str()
            .is_some_and(|name| !name.is_empty()),
        "module must have a non-empty name:\n{raw}"
    );

    let commands: Vec<&str> = app_module["build-commands"]
        .as_array()
        .unwrap_or_else(|| panic!("module missing build-commands:\n{raw}"))
        .iter()
        .map(|v| v.as_str().expect("build command must be a string"))
        .collect();
    assert!(!commands.is_empty(), "build-commands must not be empty");

    // 1. Offline locked release build without default features, targeting the package/binary.
    let has_cargo_build = commands.iter().any(|cmd| {
        let tokens: Vec<&str> = cmd.split_whitespace().collect();
        let has_pkg = tokens
            .windows(2)
            .any(|w| (w[0] == "-p" || w[0] == "--package") && w[1] == expected.package)
            || tokens
                .iter()
                .any(|t| *t == format!("--package={}", expected.package));
        let has_bin = tokens
            .windows(2)
            .any(|w| w[0] == "--bin" && w[1] == expected.binary)
            || tokens
                .iter()
                .any(|t| *t == format!("--bin={}", expected.binary));
        tokens.contains(&"cargo")
            && tokens.contains(&"--offline")
            && tokens.contains(&"build")
            && tokens.contains(&"--release")
            && tokens.contains(&"--locked")
            && tokens.contains(&"--no-default-features")
            && has_pkg
            && has_bin
    });
    assert!(
        has_cargo_build,
        "build-commands must run `cargo --offline build --release --locked --no-default-features` \
         for package {:?} / binary {:?}:\n{raw}",
        expected.package, expected.binary
    );

    // 2. CARGO_HOME pointing at the vendored cargo directory (in build-options or build-commands).
    let env_cargo_home = [&manifest["build-options"], &app_module["build-options"]]
        .iter()
        .find_map(|opts| opts["env"]["CARGO_HOME"].as_str());
    let cmd_has_cargo_home = commands
        .iter()
        .any(|cmd| cmd.contains("CARGO_HOME=") && cmd.contains("cargo"));
    assert!(
        env_cargo_home.is_some_and(|v| v.contains("cargo") && !v.starts_with("/Users/"))
            || cmd_has_cargo_home,
        "manifest must set CARGO_HOME pointing at vendored cargo sources:\n{raw}"
    );

    // 3. Rust SDK extension bin directory on PATH (in build-options.append-path or build-commands).
    let has_rust_path = [&manifest["build-options"], &app_module["build-options"]]
        .iter()
        .any(|opts| {
            opts["append-path"]
                .as_str()
                .is_some_and(|p| p.contains("/usr/lib/sdk/rust-stable/bin"))
        })
        || commands
            .iter()
            .any(|cmd| cmd.contains("/usr/lib/sdk/rust-stable/bin"));
    assert!(
        has_rust_path,
        "manifest must add /usr/lib/sdk/rust-stable/bin to PATH:\n{raw}"
    );

    // 4. Installs the compiled binary under /app/bin/<command>.
    let app_bin_dest = format!("/app/bin/{}", expected.command);
    assert!(
        commands
            .iter()
            .any(|cmd| cmd.contains(&app_bin_dest) && cmd.contains(expected.binary)),
        "build-commands must install the built binary {:?} to {app_bin_dest:?}:\n{raw}",
        expected.binary
    );

    // 5. Installs the staged share/ metadata under /app/share.
    let copies_share_tree = commands
        .iter()
        .any(|cmd| cmd.contains("/app/share") && cmd.contains("share"));
    let installs_individual_share_files = commands
        .iter()
        .any(|cmd| cmd.contains(&format!("/app/share/applications/{}.desktop", expected.id)))
        && commands
            .iter()
            .any(|cmd| cmd.contains("/app/share/icons/hicolor/"))
        && (!expected.has_file_types
            || commands
                .iter()
                .any(|cmd| cmd.contains(&format!("/app/share/mime/packages/{}.xml", expected.id))))
        && (!expected.has_metainfo
            || commands.iter().any(|cmd| {
                cmd.contains(&format!("/app/share/metainfo/{}.metainfo.xml", expected.id))
            }));
    assert!(
        copies_share_tree || installs_individual_share_files,
        "build-commands must install staged share/ files under /app/share:\n{raw}"
    );

    // 6. Sources include "cargo-sources.json" and at least one source object.
    let sources = app_module["sources"]
        .as_array()
        .unwrap_or_else(|| panic!("module missing sources array:\n{raw}"));
    assert!(
        sources
            .iter()
            .any(|s| s.as_str() == Some("cargo-sources.json")),
        "module sources must include \"cargo-sources.json\":\n{raw}"
    );
    assert!(
        sources
            .iter()
            .any(|s| s.as_object().is_some_and(|obj| obj.contains_key("type"))),
        "module sources must include the application source entry:\n{raw}"
    );
}

fn synthetic_product(identifier: &str, network: bool) -> yard_build_config::BuildConfig {
    yard_build_config::BuildConfig {
        name: "Lab".into(),
        version: "1.0.0".into(),
        identifier: identifier.into(),
        url_scheme: "yardlab".into(),
        file_types: Vec::new(),
        icon: PathBuf::from("icon.png"),
        update_url: None,
        macos: Default::default(),
        windows: Default::default(),
        linux: yard_build_config::LinuxRelease {
            comment: None,
            categories: Vec::new(),
            metainfo: None,
            network,
            license: None,
            license_file: None,
            description: None,
            maintainer: None,
        },
        permissions: Default::default(),
    }
}

fn yard_target() -> Target {
    Target {
        package: "yard".into(),
        binary: "yard".into(),
        folder: xtask::repository().join("app/yard"),
    }
}

#[test]
fn cli_parses_linux_format_and_manifest_only_with_tarball_default() {
    let _guard = trace_lock();
    let default = TestLinuxCli::try_parse_from(["linux"]).unwrap().args;
    assert_eq!(default.format, LinuxFormat::Tarball);
    assert!(!default.manifest_only);

    let flatpak = TestLinuxCli::try_parse_from(["linux", "--format", "flatpak"])
        .unwrap()
        .args;
    assert_eq!(flatpak.format, LinuxFormat::Flatpak);
    assert!(!flatpak.manifest_only);

    let manifest_only =
        TestLinuxCli::try_parse_from(["linux", "--format", "flatpak", "--manifest-only"])
            .unwrap()
            .args;
    assert_eq!(manifest_only.format, LinuxFormat::Flatpak);
    assert!(manifest_only.manifest_only);

    for (flag, expected) in [
        ("tarball", LinuxFormat::Tarball),
        ("flatpak", LinuxFormat::Flatpak),
        ("deb", LinuxFormat::Deb),
        ("rpm", LinuxFormat::Rpm),
    ] {
        let parsed = TestLinuxCli::try_parse_from(["linux", "--format", flag])
            .unwrap()
            .args;
        assert_eq!(parsed.format, expected, "--format {flag}");
    }
}

#[test]
fn linux_release_network_config_parsing_and_validation() {
    let _guard = trace_lock();
    assert!(
        !yard_build_config::LinuxRelease::default().network,
        "network must default to false"
    );

    let temp = tempdir();
    let absent = write_config(
        &temp.path().join("absent"),
        "Lab",
        "1.0.0",
        "org.yardtest.lab",
        "yardlab",
        None,
        "",
    );
    assert!(!yard_build_config::read(&absent).unwrap().linux.network);

    let explicit_false = write_config(
        &temp.path().join("false"),
        "Lab",
        "1.0.0",
        "org.yardtest.lab",
        "yardlab",
        None,
        "[release.linux]\nnetwork = false\n",
    );
    assert!(
        !yard_build_config::read(&explicit_false)
            .unwrap()
            .linux
            .network
    );

    let explicit_true = write_config(
        &temp.path().join("true"),
        "Lab",
        "1.0.0",
        "org.yardtest.lab",
        "yardlab",
        None,
        "[release.linux]\nnetwork = true\n",
    );
    assert!(
        yard_build_config::read(&explicit_true)
            .unwrap()
            .linux
            .network
    );

    for (label, bad_value) in [
        ("string", "\"true\""),
        ("integer", "1"),
        ("array", "[true]"),
        ("table", "{ enabled = true }"),
    ] {
        let cfg = write_config(
            &temp.path().join(format!("bad-{label}")),
            "Lab",
            "1.0.0",
            "org.yardtest.lab",
            "yardlab",
            None,
            &format!("[release.linux]\nnetwork = {bad_value}\n"),
        );
        let err = yard_build_config::read(&cfg).unwrap_err();
        assert!(
            err.contains("`release.linux.network`"),
            "{label}: error must name `release.linux.network`: {err}"
        );
    }
}

#[test]
fn flatpak_generates_manifest_staged_share_and_cargo_sources_on_any_host_without_building() {
    let _guard = trace_lock();
    let head_lock = Command::new("git")
        .args(["show", "HEAD:Cargo.lock"])
        .current_dir(xtask::repository())
        .output()
        .expect("git show HEAD:Cargo.lock should run");
    assert!(
        head_lock.status.success(),
        "git show HEAD:Cargo.lock should succeed"
    );

    for host_os in ["macos", "linux", "windows"] {
        let temp = tempdir();
        let cfg_dir = temp.path().join("product");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("org.yardtest.lab.metainfo.xml"),
            TEMPLATE_METAINFO,
        )
        .unwrap();
        let config = write_config(
            &cfg_dir,
            "Lab Notes Pro",
            "1.4.2",
            "org.yardtest.lab",
            "yardlab",
            Some(1024),
            "update_url = \"https://releases.example.com/latest.json\"\n\
             \n\
             [[file_types]]\n\
             name = \"Lab Notes\"\n\
             extensions = [\"labnote\"]\n\
             mime_type = \"application/x-labnote\"\n\
             \n\
             [release.linux]\n\
             comment = \"Edit and organize structured notes\"\n\
             categories = [\"Utility\", \"TextEditor\"]\n\
             metainfo = \"org.yardtest.lab.metainfo.xml\"\n",
        );

        let out = temp.path().join("out");
        let host = host_with_generator(temp.path(), host_os);
        let seen_lock = Arc::new(Mutex::new(None::<Vec<u8>>));
        let seen_lock_hook = Arc::clone(&seen_lock);
        let mut runner = FlatpakRunner::new(temp.path());
        runner.on_generator = Some(Box::new(move |recorded| {
            let lock_path = FlatpakRunner::generator_lockfile_path(recorded)
                .expect("flatpak-cargo-generator must receive a Cargo.lock path");
            *seen_lock_hook.lock().unwrap() =
                Some(std::fs::read(&lock_path).unwrap_or_else(|err| {
                    panic!(
                        "generator lockfile {} should be readable during generation: {err}",
                        lock_path.display()
                    )
                }));
        }));

        let bundled = bundle_linux_flatpak(
            &flatpak_args(&config, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_or_else(|err| panic!("host {host_os} should succeed: {err}"));

        assert_eq!(
            bundled,
            FlatpakBundled {
                manifest: out.join("org.yardtest.lab.json"),
                share: out.join("share"),
                sources: Some(out.join("cargo-sources.json")),
            },
            "host {host_os}"
        );
        assert_eq!(
            entries(&out),
            ["cargo-sources.json", "org.yardtest.lab.json", "share"],
            "host {host_os}: only manifest, cargo-sources.json, and share stay (no staging dir or install.sh)"
        );

        // No build, no stages check, no tar: only cargo metadata + git + flatpak-cargo-generator.
        assert!(
            !runner.commands().iter().any(|cmd| {
                cmd.program == "cargo"
                    && matches!(cmd.args.first().map(String::as_str), Some("build" | "test"))
            }),
            "host {host_os}: Flatpak generation must not build or run stage tests: {:?}",
            runner.commands()
        );
        assert!(
            !runner.programs().contains(&"tar"),
            "host {host_os}: must not invoke tar: {:?}",
            runner.programs()
        );

        let gen_cmds: Vec<&Recorded> = runner
            .commands()
            .iter()
            .filter(|cmd| cmd.program == "flatpak-cargo-generator")
            .collect();
        assert_eq!(
            gen_cmds.len(),
            1,
            "host {host_os}: flatpak-cargo-generator must run exactly once: {:?}",
            runner.commands()
        );
        let gen_cmd = gen_cmds[0];
        let captured_lock = seen_lock
            .lock()
            .unwrap()
            .clone()
            .expect("generator hook should have read the lockfile");
        assert_eq!(
            captured_lock, head_lock.stdout,
            "host {host_os}: flatpak-cargo-generator must receive the pinned commit's Cargo.lock content"
        );
        let staged_sources_arg = FlatpakRunner::generator_output_path(gen_cmd)
            .expect("flatpak-cargo-generator should receive -o/--output <path>");
        assert_ne!(
            staged_sources_arg,
            out.join("cargo-sources.json"),
            "host {host_os}: generator must write into staging before publish, not directly to --out"
        );

        // Verify manifest JSON (update_url must NOT grant --share=network).
        let manifest_raw = std::fs::read_to_string(&bundled.manifest).unwrap();
        assert_manifest_structure(
            &manifest_raw,
            &ExpectedManifest {
                id: "org.yardtest.lab",
                command: "lab-notes-pro",
                package: "yard",
                binary: "yard",
                network: false,
                has_file_types: true,
                has_metainfo: true,
            },
        );

        // Verify cargo-sources.json matches generator output.
        assert_eq!(
            std::fs::read(out.join("cargo-sources.json")).unwrap(),
            FAKE_CARGO_SOURCES.as_bytes()
        );

        // Verify staged share/ files match part A metadata and permissions.
        let product = yard_build_config::read(&config).unwrap();
        let desktop_path = bundled.share.join("applications/org.yardtest.lab.desktop");
        assert_eq!(
            std::fs::read_to_string(&desktop_path).unwrap(),
            desktop_entry(&product),
            "host {host_os}: staged desktop entry must match Part A renderer"
        );
        let expected_mode = if cfg!(unix) { 0o644 } else { 0 };
        assert_eq!(mode(&desktop_path), expected_mode);

        for size in [512u32, 1024u32] {
            let icon_path = bundled.share.join(format!(
                "icons/hicolor/{size}x{size}/apps/org.yardtest.lab.png"
            ));
            assert!(
                icon_path.is_file(),
                "host {host_os}: missing icon {}",
                icon_path.display()
            );
            assert_eq!(image::image_dimensions(&icon_path).unwrap(), (size, size));
            assert_eq!(mode(&icon_path), expected_mode);
        }

        let mime_path = bundled.share.join("mime/packages/org.yardtest.lab.xml");
        assert!(mime_path.is_file(), "host {host_os}: missing MIME XML");
        assert_eq!(mode(&mime_path), expected_mode);
        let mime_xml = std::fs::read_to_string(&mime_path).unwrap();
        assert!(mime_xml.contains("application/x-labnote"), "{mime_xml}");

        let metainfo_path = bundled.share.join("metainfo/org.yardtest.lab.metainfo.xml");
        assert!(metainfo_path.is_file(), "host {host_os}: missing metainfo");
        assert_eq!(mode(&metainfo_path), expected_mode);
        let metainfo_xml = std::fs::read_to_string(&metainfo_path).unwrap();
        assert!(metainfo_xml.contains("<id>org.yardtest.lab</id>"));
        assert!(metainfo_xml.contains("<name>Lab Notes Pro</name>"));
        assert!(metainfo_xml.contains("version=\"1.4.2\""));
        assert!(metainfo_xml.contains("org.yardtest.lab.desktop"));

        assert!(!out.join("install.sh").exists());
        assert!(!out.join("bin").exists());
    }
}

#[test]
fn flatpak_minimal_config_omits_optional_share_files_and_network_permission() {
    let _guard = trace_lock();
    let temp = tempdir();
    let out = temp.path().join("out");
    let config = under_test("plain");
    let host = host_with_generator(temp.path(), "macos");
    let mut runner = FlatpakRunner::new(temp.path());

    let bundled = bundle_linux_flatpak(
        &flatpak_args(&config, &out),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();

    let manifest_raw = std::fs::read_to_string(&bundled.manifest).unwrap();
    assert_manifest_structure(
        &manifest_raw,
        &ExpectedManifest {
            id: "test.yard.lab",
            command: "lab",
            package: "yard",
            binary: "yard",
            network: false,
            has_file_types: false,
            has_metainfo: false,
        },
    );

    assert!(
        bundled
            .share
            .join("applications/test.yard.lab.desktop")
            .is_file()
    );
    assert!(
        bundled
            .share
            .join("icons/hicolor/512x512/apps/test.yard.lab.png")
            .is_file()
    );
    assert!(
        !bundled.share.join("icons/hicolor/1024x1024").exists(),
        "512px source icon must not be scaled up to 1024px"
    );
    assert!(!bundled.share.join("mime").exists());
    assert!(!bundled.share.join("metainfo").exists());
}

#[test]
fn flatpak_network_permission_granted_only_when_release_linux_network_is_true() {
    let _guard = trace_lock();
    let cases = [
        ("default-no-network", "", false),
        (
            "update-url-does-not-grant-network",
            "update_url = \"https://updates.example.com/latest.json\"\n",
            false,
        ),
        (
            "explicit-false-with-update-url",
            "update_url = \"https://updates.example.com/latest.json\"\n\
             [release.linux]\n\
             network = false\n",
            false,
        ),
        (
            "explicit-true-grants-network",
            "[release.linux]\nnetwork = true\n",
            true,
        ),
    ];

    for (label, extra, expect_network) in cases {
        let temp = tempdir();
        let config = write_config(
            &temp.path().join("product"),
            "Lab",
            "1.0.0",
            "org.yardtest.lab",
            "yardlab",
            None,
            extra,
        );
        let out = temp.path().join("out");
        let host = host_with_generator(temp.path(), "macos");
        let mut runner = FlatpakRunner::new(temp.path());

        let bundled = bundle_linux_flatpak(
            &flatpak_args(&config, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_or_else(|err| panic!("{label} failed: {err}"));

        let raw = std::fs::read_to_string(&bundled.manifest).unwrap();
        let manifest: Value = serde_json::from_str(&raw).unwrap();
        assert_finish_args(&manifest, expect_network, &raw);

        // Also check the pure `flatpak_manifest` seam directly.
        let product = yard_build_config::read(&config).unwrap();
        let direct_raw = flatpak_manifest(&product, &yard_target()).unwrap();
        let direct_json: Value = serde_json::from_str(&direct_raw).unwrap();
        assert_finish_args(&direct_json, expect_network, &direct_raw);
    }
}

#[test]
fn flatpak_manifest_only_writes_manifest_and_share_without_calling_generator() {
    let _guard = trace_lock();
    for host_os in ["macos", "linux", "windows"] {
        let temp = tempdir();
        let out = temp.path().join("out");
        let config = under_test("plain");
        let args = LinuxArgs {
            manifest_only: true,
            ..flatpak_args(&config, &out)
        };
        // No flatpak-cargo-generator on PATH at all.
        let host = host_without_generator(host_os, None);
        let mut runner = FlatpakRunner::new(temp.path());

        let bundled = bundle_linux_flatpak(&args, &host, &Interrupt::default(), &mut runner)
            .unwrap_or_else(|err| panic!("manifest-only on {host_os} should succeed: {err}"));

        assert_eq!(
            bundled,
            FlatpakBundled {
                manifest: out.join("test.yard.lab.json"),
                share: out.join("share"),
                sources: None,
            }
        );
        assert_eq!(entries(&out), ["share", "test.yard.lab.json"]);
        assert!(
            !runner.programs().contains(&"flatpak-cargo-generator"),
            "manifest-only must not invoke flatpak-cargo-generator: {:?}",
            runner.commands()
        );
        assert!(
            !runner.commands().iter().any(|cmd| {
                cmd.program == "cargo"
                    && matches!(cmd.args.first().map(String::as_str), Some("build" | "test"))
            }),
            "manifest-only must not build: {:?}",
            runner.commands()
        );

        let raw = std::fs::read_to_string(&bundled.manifest).unwrap();
        assert_manifest_structure(
            &raw,
            &ExpectedManifest {
                id: "test.yard.lab",
                command: "lab",
                package: "yard",
                binary: "yard",
                network: false,
                has_file_types: false,
                has_metainfo: false,
            },
        );
        assert!(
            bundled
                .share
                .join("applications/test.yard.lab.desktop")
                .is_file()
        );
        assert!(
            bundled
                .share
                .join("icons/hicolor/512x512/apps/test.yard.lab.png")
                .is_file()
        );
    }

    // Cross-routing refusals:
    // 1. `--manifest-only` on Tarball is refused by both `bundle_linux` and `bundle_linux_flatpak`.
    let temp = tempdir();
    let out = temp.path().join("out");
    let tarball_manifest_only = LinuxArgs {
        format: LinuxFormat::Tarball,
        manifest_only: true,
        config: Some(under_test("plain")),
        out: Some(out.clone()),
        ..LinuxArgs::default()
    };
    let mut runner = FlatpakRunner::new(temp.path());
    let err = bundle_linux(
        &tarball_manifest_only,
        "linux",
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap_err();
    assert_eq!(err.step, "arguments");
    assert!(err.is_refusal());
    assert!(runner.commands().is_empty());
    assert!(!out.exists());

    let err = bundle_linux_flatpak(
        &tarball_manifest_only,
        &host_without_generator("macos", None),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap_err();
    assert_eq!(err.step, "arguments");
    assert!(err.is_refusal());
    assert!(runner.commands().is_empty());
    assert!(!out.exists());

    // 2. `bundle_linux` with `--format flatpak` refuses at arguments.
    let flatpak_only = flatpak_args(&under_test("plain"), &out);
    let err = bundle_linux(&flatpak_only, "linux", &Interrupt::default(), &mut runner).unwrap_err();
    assert_eq!(err.step, "arguments");
    assert!(err.is_refusal());
    assert!(runner.commands().is_empty());
    assert!(!out.exists());
}

#[test]
fn flatpak_output_is_byte_identical_across_runs_with_fixed_key_order() {
    let _guard = trace_lock();
    let temp = tempdir();
    let cfg_dir = temp.path().join("product");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    std::fs::write(
        cfg_dir.join("org.yardtest.lab.metainfo.xml"),
        TEMPLATE_METAINFO,
    )
    .unwrap();
    let config = write_config(
        &cfg_dir,
        "Lab",
        "1.2.3",
        "org.yardtest.lab",
        "yardlab",
        Some(1024),
        "[[file_types]]\n\
         name = \"Lab Notes\"\n\
         extensions = [\"labnote\"]\n\
         mime_type = \"application/x-labnote\"\n\
         \n\
         [release.linux]\n\
         comment = \"Edit structured notes\"\n\
         categories = [\"Utility\", \"TextEditor\"]\n\
         metainfo = \"org.yardtest.lab.metainfo.xml\"\n\
         network = true\n",
    );

    let out_a = temp.path().join("planted_out_alpha_1111");
    let out_b = temp.path().join("planted_out_beta_2222");
    let host = host_with_generator(temp.path(), "macos");

    let first = bundle_linux_flatpak(
        &flatpak_args(&config, &out_a),
        &host,
        &Interrupt::default(),
        &mut FlatpakRunner::new(temp.path()),
    )
    .unwrap();
    let second = bundle_linux_flatpak(
        &flatpak_args(&config, &out_b),
        &host,
        &Interrupt::default(),
        &mut FlatpakRunner::new(temp.path()),
    )
    .unwrap();

    assert_eq!(
        dir_snapshot(&out_a),
        dir_snapshot(&out_b),
        "two runs with the same input must produce byte-identical outputs"
    );

    let manifest_a = std::fs::read_to_string(&first.manifest).unwrap();
    let manifest_b = std::fs::read_to_string(&second.manifest).unwrap();
    assert_eq!(manifest_a, manifest_b);
    assert!(
        !manifest_a.contains("planted_out_alpha_1111")
            && !manifest_a.contains("planted_out_beta_2222")
            && !manifest_a.contains(".bundle-"),
        "manifest must not embed --out or staging directory paths:\n{manifest_a}"
    );

    // Repeated direct calls must produce identical bytes and identical fixed key order.
    let target = yard_target();
    let full_product = yard_build_config::read(&config).unwrap();
    let min_product = synthetic_product("org.yardtest.min", false);

    let baseline = flatpak_manifest(&full_product, &target).unwrap();
    let baseline_keys = json_object_keys_in_order(&baseline);
    assert!(
        baseline_keys.len() >= 8,
        "expected standard top-level Flatpak keys: {baseline_keys:?}"
    );

    for _ in 0..10 {
        let rendered = flatpak_manifest(&full_product, &target).unwrap();
        assert_eq!(
            rendered, baseline,
            "manifest must be byte-identical across runs"
        );
        assert_eq!(json_object_keys_in_order(&rendered), baseline_keys);
    }

    // Minimal and full manifests share the same fixed key order for common top-level keys.
    let min_rendered = flatpak_manifest(&min_product, &target).unwrap();
    let min_keys = json_object_keys_in_order(&min_rendered);
    let common_in_full: Vec<&String> = baseline_keys
        .iter()
        .filter(|k| min_keys.contains(k))
        .collect();
    let common_in_min: Vec<&String> = min_keys
        .iter()
        .filter(|k| baseline_keys.contains(k))
        .collect();
    assert_eq!(
        common_in_full, common_in_min,
        "top-level manifest keys must stay in a fixed order across configs"
    );
}

#[test]
fn wrong_flatpak_id_is_refused_naming_identifier_before_writing_anything() {
    let _guard = trace_lock();
    let over_255 = format!("org.yardtest.{}", "a".repeat(243));
    assert_eq!(over_255.len(), 256);

    // 1. Through `bundle_linux_flatpak` (testing both non-existent and pre-existing `--out`).
    for (label, bad_id) in [
        ("two-components", "com.example"),
        ("first-component-digit", "1com.example.app"),
        ("middle-component-digit", "com.123example.app"),
        ("last-component-digit", "com.example.9app"),
        ("over-255-bytes", over_255.as_str()),
        ("disallowed-bang", "org.yardtest.bad!app"),
        ("disallowed-space", "org.yardtest.bad app"),
    ] {
        let temp = tempdir();
        let config = write_config(
            &temp.path().join("product"),
            "Lab",
            "1.0.0",
            bad_id,
            "yardlab",
            None,
            "",
        );
        let host = host_with_generator(temp.path(), "macos");

        // Non-existent --out must not be created.
        let absent_out = temp.path().join("out-absent");
        let mut runner = FlatpakRunner::new(temp.path());
        let failure = bundle_linux_flatpak(
            &flatpak_args(&config, &absent_out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .expect_err(&format!("{label}: {bad_id:?} must be refused"));
        assert!(
            failure.is_refusal(),
            "{label}: must be a refusal, got {failure:?}"
        );
        assert!(
            failure.reason.contains("identifier"),
            "{label}: refusal must name `identifier`: {failure}"
        );
        assert!(
            !runner.programs().contains(&"flatpak-cargo-generator"),
            "{label}: generator must not run on bad id: {:?}",
            runner.commands()
        );
        assert!(
            !absent_out.exists(),
            "{label}: must not create --out on refusal"
        );

        // Pre-existing --out must stay byte-for-byte untouched.
        let existing_out = temp.path().join("out-existing");
        std::fs::create_dir_all(&existing_out).unwrap();
        std::fs::write(existing_out.join("keep.txt"), b"untouched").unwrap();
        let before = dir_snapshot(&existing_out);
        let mut runner = FlatpakRunner::new(temp.path());
        let failure = bundle_linux_flatpak(
            &flatpak_args(&config, &existing_out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert!(failure.is_refusal(), "{label}");
        assert!(failure.reason.contains("identifier"), "{label}: {failure}");
        assert_eq!(dir_snapshot(&existing_out), before, "{label}");
    }

    // 2. Directly through `flatpak_manifest` (exercising rules independently of `yard_build_config`,
    //    including characters outside `[A-Za-z0-9_-]` and exact 255 vs 256 byte boundary).
    let target = yard_target();
    let exact_255 = format!("org.yardtest.{}", "a".repeat(242));
    assert_eq!(exact_255.len(), 255);
    for valid_id in [
        "org.yardtest.lab",
        "org.yardtest.Lab_1",
        "org.yardtest.lab-notes",
        "org.yard_test.Sub.App9",
        exact_255.as_str(),
    ] {
        flatpak_manifest(&synthetic_product(valid_id, false), &target).unwrap_or_else(|err| {
            panic!("valid Flatpak id {valid_id:?} should be accepted: {err}")
        });
    }

    for (label, bad_id) in [
        ("empty", ""),
        ("one-component", "lab"),
        ("two-components", "org.yardtest"),
        ("empty-segment", "org..lab"),
        ("leading-dot", ".org.yardtest.lab"),
        ("trailing-dot", "org.yardtest.lab."),
        ("first-starts-with-digit", "0org.yardtest.lab"),
        ("second-starts-with-digit", "org.1yardtest.lab"),
        ("third-starts-with-digit", "org.yardtest.2lab"),
        ("char-bang", "org.yardtest.lab!"),
        ("char-space", "org.yardtest.lab app"),
        ("char-slash", "org.yardtest.lab/1"),
        ("char-at", "org.yardtest.lab@v1"),
        ("char-non-ascii", "org.yardtest.café"),
        ("over-255-bytes", over_255.as_str()),
    ] {
        let err = flatpak_manifest(&synthetic_product(bad_id, false), &target)
            .expect_err(&format!("{label}: {bad_id:?} must be refused"));
        assert!(
            err.contains("identifier"),
            "{label}: error must name `identifier`: {err}"
        );
    }
}

#[test]
fn missing_flatpak_cargo_generator_is_refused_before_writing_anything() {
    let _guard = trace_lock();
    let temp = tempdir();
    let empty_bin = temp.path().join("empty-bin");
    std::fs::create_dir_all(&empty_bin).unwrap();
    let config = under_test("plain");

    for (label, path) in [
        ("no-path", None),
        ("empty-path", Some(OsString::from(&empty_bin))),
    ] {
        // Non-existent --out must not be created.
        let absent_out = temp.path().join(format!("out-absent-{label}"));
        let mut runner = FlatpakRunner::new(temp.path());
        let failure = bundle_linux_flatpak(
            &flatpak_args(&config, &absent_out),
            &host_without_generator("macos", path.clone()),
            &Interrupt::default(),
            &mut runner,
        )
        .expect_err(&format!("{label}: missing generator must be refused"));

        assert_eq!(failure.step, "tools", "{label}: {failure:?}");
        assert!(failure.is_refusal(), "{label}: {failure:?}");
        assert!(
            failure.reason.contains("flatpak-cargo-generator"),
            "{label}: refusal must name flatpak-cargo-generator: {failure}"
        );
        assert!(
            !runner.programs().contains(&"flatpak-cargo-generator"),
            "{label}: must not invoke missing generator"
        );
        assert!(
            !absent_out.exists(),
            "{label}: must not create --out when generator is missing"
        );

        // Pre-existing --out must stay untouched.
        let existing_out = temp.path().join(format!("out-existing-{label}"));
        std::fs::create_dir_all(&existing_out).unwrap();
        std::fs::write(existing_out.join("keep.txt"), b"keep").unwrap();
        let before = dir_snapshot(&existing_out);
        let mut runner = FlatpakRunner::new(temp.path());
        let failure = bundle_linux_flatpak(
            &flatpak_args(&config, &existing_out),
            &host_without_generator("macos", path),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(failure.step, "tools", "{label}");
        assert!(failure.is_refusal(), "{label}");
        assert_eq!(dir_snapshot(&existing_out), before, "{label}");
    }
}

#[test]
fn mismatched_metainfo_is_refused_before_running_generator_or_writing() {
    let _guard = trace_lock();
    let temp = tempdir();
    let cfg_dir = temp.path().join("product");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    std::fs::write(
        cfg_dir.join("app.metainfo.xml"),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <component type=\"desktop-application\">\n\
           <id>org.other.wrong</id>\n\
           <summary>Wrong id</summary>\n\
         </component>\n",
    )
    .unwrap();
    let config = write_config(
        &cfg_dir,
        "Lab",
        "1.0.0",
        "org.yardtest.lab",
        "yardlab",
        None,
        "[release.linux]\nmetainfo = \"app.metainfo.xml\"\n",
    );
    let out = temp.path().join("out");
    let host = host_with_generator(temp.path(), "macos");
    let mut runner = FlatpakRunner::new(temp.path());

    let failure = bundle_linux_flatpak(
        &flatpak_args(&config, &out),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap_err();
    assert!(failure.is_refusal(), "{failure:?}");
    assert!(
        failure.reason.contains("`release.linux.metainfo`"),
        "{failure}"
    );
    assert!(!runner.programs().contains(&"flatpak-cargo-generator"));
    assert!(!out.exists());
}

fn populate_previous_flatpak_out(out: &Path) {
    std::fs::create_dir_all(out.join("share/applications")).unwrap();
    std::fs::write(out.join("test.yard.lab.json"), b"previous-manifest").unwrap();
    std::fs::write(out.join("cargo-sources.json"), b"previous-sources").unwrap();
    std::fs::write(
        out.join("share/applications/test.yard.lab.desktop"),
        b"previous-desktop",
    )
    .unwrap();
    std::fs::write(out.join("keep.txt"), b"untouched").unwrap();
}

#[test]
fn failures_and_interrupts_leave_out_untouched() {
    let _guard = trace_lock();
    let config = under_test("plain");

    // 1. Generator exits non-zero (existing --out and absent --out).
    {
        let temp = tempdir();
        let host = host_with_generator(temp.path(), "macos");
        let out = temp.path().join("out-existing");
        populate_previous_flatpak_out(&out);
        let before = dir_snapshot(&out);

        let mut runner = FlatpakRunner::new(temp.path());
        runner.generator_exit_code = 2;
        let err = bundle_linux_flatpak(
            &flatpak_args(&config, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert!(
            !err.is_refusal(),
            "generator exit failure must not be a refusal: {err:?}"
        );
        assert_eq!(
            dir_snapshot(&out),
            before,
            "existing --out must be unchanged"
        );
        assert_eq!(
            entries(&out),
            [
                "cargo-sources.json",
                "keep.txt",
                "share",
                "test.yard.lab.json"
            ],
            "no leftover staging dir in --out"
        );

        let absent_out = temp.path().join("out-absent");
        let mut runner = FlatpakRunner::new(temp.path());
        runner.generator_exit_code = 1;
        let err = bundle_linux_flatpak(
            &flatpak_args(&config, &absent_out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert!(!err.is_refusal());
        assert!(
            !absent_out.exists(),
            "failed run must not leave newly created --out behind"
        );
    }

    // 2. Generator exits 0 without writing cargo-sources.json.
    {
        let temp = tempdir();
        let host = host_with_generator(temp.path(), "macos");
        let out = temp.path().join("out");
        populate_previous_flatpak_out(&out);
        let before = dir_snapshot(&out);

        let mut runner = FlatpakRunner::new(temp.path());
        runner.generator_writes_file = false;
        let err = bundle_linux_flatpak(
            &flatpak_args(&config, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert!(!err.is_refusal(), "{err:?}");
        assert_eq!(dir_snapshot(&out), before);
        assert_eq!(
            entries(&out),
            [
                "cargo-sources.json",
                "keep.txt",
                "share",
                "test.yard.lab.json"
            ]
        );
    }

    // 3. Publish failure: a directory sits where `<id>.json` goes -> rolled back & kept.
    {
        let temp = tempdir();
        let host = host_with_generator(temp.path(), "macos");
        let out = temp.path().join("out");
        populate_previous_flatpak_out(&out);
        std::fs::remove_file(out.join("test.yard.lab.json")).unwrap();
        std::fs::create_dir_all(out.join("test.yard.lab.json/inside")).unwrap();
        std::fs::write(out.join("test.yard.lab.json/inside/kept"), b"kept").unwrap();
        let before = dir_snapshot(&out);

        let mut runner = FlatpakRunner::new(temp.path());
        let err = bundle_linux_flatpak(
            &flatpak_args(&config, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert!(!err.is_refusal(), "{err:?}");
        assert_eq!(
            dir_snapshot(&out),
            before,
            "failed publish must roll back every sibling and keep existing directory"
        );
        assert_eq!(
            entries(&out),
            [
                "cargo-sources.json",
                "keep.txt",
                "share",
                "test.yard.lab.json"
            ]
        );
    }

    // 4. Publish failure: a regular file sits where `share/` goes -> rolled back & kept.
    {
        let temp = tempdir();
        let host = host_with_generator(temp.path(), "macos");
        let out = temp.path().join("out");
        populate_previous_flatpak_out(&out);
        std::fs::remove_dir_all(out.join("share")).unwrap();
        std::fs::write(out.join("share"), b"not-a-directory").unwrap();
        let before = dir_snapshot(&out);

        let mut runner = FlatpakRunner::new(temp.path());
        let err = bundle_linux_flatpak(
            &flatpak_args(&config, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert!(!err.is_refusal(), "{err:?}");
        assert_eq!(
            dir_snapshot(&out),
            before,
            "failed share publish must roll back manifest and sources"
        );
        assert_eq!(
            entries(&out),
            [
                "cargo-sources.json",
                "keep.txt",
                "share",
                "test.yard.lab.json"
            ]
        );
    }

    // 5. Write failure: `--out` itself is a regular file.
    {
        let temp = tempdir();
        let host = host_with_generator(temp.path(), "macos");
        let out_file = temp.path().join("out-is-file");
        std::fs::write(&out_file, b"keep-me").unwrap();

        let mut runner = FlatpakRunner::new(temp.path());
        let err = bundle_linux_flatpak(
            &flatpak_args(&config, &out_file),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert!(!err.is_refusal(), "{err:?}");
        assert_eq!(std::fs::read(&out_file).unwrap(), b"keep-me");
    }

    // 6. Interrupt: pre-set before run.
    {
        let temp = tempdir();
        let host = host_with_generator(temp.path(), "macos");
        let out = temp.path().join("out");
        populate_previous_flatpak_out(&out);
        let before = dir_snapshot(&out);

        let interrupt = Interrupt::default();
        interrupt.set();
        let mut runner = FlatpakRunner::new(temp.path());
        let err =
            bundle_linux_flatpak(&flatpak_args(&config, &out), &host, &interrupt, &mut runner)
                .unwrap_err();
        assert_eq!(err.reason, "interrupted");
        assert!(!runner.programs().contains(&"flatpak-cargo-generator"));
        assert_eq!(dir_snapshot(&out), before);
    }

    // 7. Interrupt: arrives while `flatpak-cargo-generator` is running.
    {
        let temp = tempdir();
        let host = host_with_generator(temp.path(), "macos");
        let out = temp.path().join("out");
        populate_previous_flatpak_out(&out);
        let before = dir_snapshot(&out);

        let interrupt = Interrupt::default();
        let signal = interrupt.clone();
        let mut runner = FlatpakRunner::new(temp.path());
        runner.on_generator = Some(Box::new(move |_| {
            signal.set();
        }));

        let err =
            bundle_linux_flatpak(&flatpak_args(&config, &out), &host, &interrupt, &mut runner)
                .unwrap_err();
        assert_eq!(err.reason, "interrupted");
        assert_eq!(dir_snapshot(&out), before);
        assert_eq!(
            entries(&out),
            [
                "cargo-sources.json",
                "keep.txt",
                "share",
                "test.yard.lab.json"
            ],
            "staging dir must be cleaned up on interrupt"
        );
    }
}

#[test]
fn flatpak_manifest_passes_flatpak_builder_lint_when_installed() {
    let _guard = trace_lock();
    let temp = tempdir();
    let host = host_with_generator(temp.path(), "macos");

    // Minimal manifest.
    let min_out = temp.path().join("out-min");
    let min_bundled = bundle_linux_flatpak(
        &flatpak_args(&under_test("plain"), &min_out),
        &host,
        &Interrupt::default(),
        &mut FlatpakRunner::new(temp.path()),
    )
    .unwrap();
    assert_manifest_structure(
        &std::fs::read_to_string(&min_bundled.manifest).unwrap(),
        &ExpectedManifest {
            id: "test.yard.lab",
            command: "lab",
            package: "yard",
            binary: "yard",
            network: false,
            has_file_types: false,
            has_metainfo: false,
        },
    );

    // Full manifest (with metainfo, file types, categories, comment, network = true).
    let full_dir = temp.path().join("full");
    std::fs::create_dir_all(&full_dir).unwrap();
    std::fs::write(
        full_dir.join("org.yardtest.lab.metainfo.xml"),
        TEMPLATE_METAINFO,
    )
    .unwrap();
    let full_config = write_config(
        &full_dir,
        "Lab",
        "1.0.0",
        "org.yardtest.lab",
        "yardlab",
        Some(1024),
        "[[file_types]]\n\
         name = \"Lab Notes\"\n\
         extensions = [\"labnote\"]\n\
         mime_type = \"application/x-labnote\"\n\
         \n\
         [release.linux]\n\
         comment = \"Fast workspace for structured notes\"\n\
         categories = [\"Utility\", \"TextEditor\"]\n\
         metainfo = \"org.yardtest.lab.metainfo.xml\"\n\
         network = true\n",
    );
    let full_out = temp.path().join("out-full");
    let full_bundled = bundle_linux_flatpak(
        &flatpak_args(&full_config, &full_out),
        &host,
        &Interrupt::default(),
        &mut FlatpakRunner::new(temp.path()),
    )
    .unwrap();
    assert_manifest_structure(
        &std::fs::read_to_string(&full_bundled.manifest).unwrap(),
        &ExpectedManifest {
            id: "org.yardtest.lab",
            command: "lab",
            package: "yard",
            binary: "yard",
            network: true,
            has_file_types: true,
            has_metainfo: true,
        },
    );

    let Some(linter) = find_on_path("flatpak-builder-lint") else {
        eprintln!(
            "skipping flatpak-builder-lint check: `flatpak-builder-lint` is not installed on PATH"
        );
        return;
    };

    for path in [&min_bundled.manifest, &full_bundled.manifest] {
        let output = Command::new(&linter)
            .args(["manifest"])
            .arg(path)
            .output()
            .expect("flatpak-builder-lint should execute");
        assert!(
            output.status.success(),
            "flatpak-builder-lint manifest failed for {}:\n{}\nstdout:\n{}\nstderr:\n{}",
            path.display(),
            std::fs::read_to_string(path).unwrap(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
    }
}

fn git_in(dir: &Path, args: &[&str]) -> std::process::Output {
    let mut cmd = Command::new("git");
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    ] {
        cmd.env_remove(var);
    }
    let output = cmd
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "Yard Test")
        .env("GIT_AUTHOR_EMAIL", "test@yard.invalid")
        .env("GIT_COMMITTER_NAME", "Yard Test")
        .env("GIT_COMMITTER_EMAIL", "test@yard.invalid")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        .args(args)
        .output()
        .unwrap_or_else(|err| panic!("git {args:?} failed to launch: {err}"));
    assert!(
        output.status.success(),
        "git {args:?} failed in {}:\nstdout:\n{}\nstderr:\n{}",
        dir.display(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    output
}

fn init_temp_git_repo(dir: &Path, lock_contents: &str) -> String {
    std::fs::create_dir_all(dir.join("app/yard/src")).unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        "[workspace]\nresolver = \"2\"\nmembers = [\"app/yard\"]\ndefault-members = [\"app/yard\"]\n",
    )
    .unwrap();
    std::fs::write(dir.join("Cargo.lock"), lock_contents).unwrap();
    std::fs::write(
        dir.join("app/yard/Cargo.toml"),
        "[package]\nname = \"yard\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("app/yard/src/main.rs"), "fn main() {}\n").unwrap();
    write_config(
        &dir.join("app/yard"),
        "Yard",
        "0.1.0",
        "org.yardtest.yard",
        "yard",
        None,
        "",
    );
    git_in(dir, &["init"]);
    git_in(dir, &["config", "commit.gpgsign", "false"]);
    git_in(dir, &["add", "."]);
    git_in(dir, &["commit", "-m", "initial snapshot"]);
    let rev = git_in(dir, &["rev-parse", "HEAD"]);
    String::from_utf8(rev.stdout).unwrap().trim().to_owned()
}

struct EventMessage(String);

impl tracing::field::Visit for EventMessage {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            self.0 = value.to_owned();
        }
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let formatted = format!("{value:?}");
            self.0 = formatted
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(&formatted)
                .to_owned();
        }
    }
}

struct InterruptOnEvent {
    target_message: &'static str,
    interrupt: Interrupt,
    fired: Arc<AtomicBool>,
    check_committed_out: Option<(PathBuf, Arc<AtomicBool>)>,
}

impl tracing::Subscriber for InterruptOnEvent {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut msg = EventMessage(String::new());
        event.record(&mut msg);
        if msg.0 == self.target_message {
            if let Some((out, committed)) = &self.check_committed_out {
                let manifest_updated = std::fs::read_to_string(out.join("test.yard.lab.json"))
                    .is_ok_and(|text| {
                        text != "previous-manifest"
                            && serde_json::from_str::<Value>(&text)
                                .is_ok_and(|doc| doc["id"].as_str() == Some("test.yard.lab"))
                    });
                let staging_gone = !entries(out).iter().any(|name| name.starts_with(".bundle-"));
                committed.store(manifest_updated && staging_gone, Ordering::SeqCst);
            }
            self.fired.store(true, Ordering::SeqCst);
            self.interrupt.set();
        }
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

#[test]
fn flatpak_id_forbids_hyphens_outside_the_last_component() {
    let _guard = trace_lock();
    let target = yard_target();

    for (label, bad_id) in [
        ("hyphen-in-middle-component", "org.example-site.App"),
        ("hyphen-in-first-component", "org-x.example.App"),
        (
            "hyphen-in-non-last-of-four-components",
            "org.example.sub-site.App",
        ),
    ] {
        let direct_err = flatpak_manifest(&synthetic_product(bad_id, false), &target)
            .expect_err(&format!("{label}: {bad_id:?} must be refused"));
        assert!(
            direct_err.contains("identifier"),
            "{label}: direct manifest refusal must name `identifier`: {direct_err}"
        );

        let temp = tempdir();
        let config = write_config(
            &temp.path().join("product"),
            "App",
            "1.0.0",
            bad_id,
            "exampleapp",
            None,
            "",
        );
        let host = host_with_generator(temp.path(), "macos");

        // Non-existent --out must not be created.
        let absent_out = temp.path().join("out-absent");
        let mut runner = FlatpakRunner::new(temp.path());
        let failure = bundle_linux_flatpak(
            &flatpak_args(&config, &absent_out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .expect_err(&format!("{label}: {bad_id:?} must be refused"));
        assert!(
            failure.is_refusal(),
            "{label}: must be a refusal, got {failure:?}"
        );
        assert!(
            failure.reason.contains("identifier"),
            "{label}: refusal must name `identifier`: {failure}"
        );
        assert!(
            !runner.programs().contains(&"flatpak-cargo-generator"),
            "{label}: generator must not run on bad id"
        );
        assert!(
            !absent_out.exists(),
            "{label}: must not create --out on refusal"
        );

        // Pre-existing --out must remain untouched.
        let existing_out = temp.path().join("out-existing");
        std::fs::create_dir_all(&existing_out).unwrap();
        std::fs::write(existing_out.join("keep.txt"), b"untouched").unwrap();
        let before = dir_snapshot(&existing_out);
        let mut runner = FlatpakRunner::new(temp.path());
        let failure = bundle_linux_flatpak(
            &flatpak_args(&config, &existing_out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .expect_err(&format!(
            "{label}: {bad_id:?} must be refused with existing --out"
        ));
        assert!(failure.is_refusal(), "{label}: {failure:?}");
        assert!(failure.reason.contains("identifier"), "{label}: {failure}");
        assert_eq!(
            dir_snapshot(&existing_out),
            before,
            "{label}: existing --out must stay untouched"
        );
    }

    // A hyphen in the last component is valid per Flatpak conventions.
    let valid_id = "org.example.My-App";
    let direct_raw = flatpak_manifest(&synthetic_product(valid_id, false), &target)
        .unwrap_or_else(|err| panic!("{valid_id:?} must be accepted: {err}"));
    let direct_json: Value = serde_json::from_str(&direct_raw).unwrap();
    assert_eq!(direct_json["id"].as_str(), Some(valid_id));

    let temp = tempdir();
    let config = write_config(
        &temp.path().join("product"),
        "My App",
        "1.0.0",
        valid_id,
        "myapp",
        None,
        "",
    );
    let out = temp.path().join("out-valid");
    let host = host_with_generator(temp.path(), "macos");
    let mut runner = FlatpakRunner::new(temp.path());
    let bundled = bundle_linux_flatpak(
        &flatpak_args(&config, &out),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap_or_else(|err| panic!("{valid_id:?} must be accepted by bundle_linux_flatpak: {err}"));
    assert_eq!(bundled.manifest, out.join("org.example.My-App.json"));
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&bundled.manifest).unwrap()).unwrap();
    assert_eq!(manifest["id"].as_str(), Some(valid_id));
}

#[test]
fn dirty_cargo_lock_or_manifest_is_refused_before_writing_anything() {
    let _guard = trace_lock();
    let temp = tempdir();
    let fake_repo = temp.path().join("repo");
    let committed_lock = "# committed-lock-dirty-check\nversion = 4\n\n[[package]]\nname = \"yard\"\nversion = \"0.1.0\"\n";
    init_temp_git_repo(&fake_repo, committed_lock);

    let config = write_config(
        &temp.path().join("external-product"),
        "Lab",
        "1.0.0",
        "org.yardtest.lab",
        "yardlab",
        None,
        "",
    );
    let host = host_with_generator(temp.path(), "macos");

    // 1. Dirty Cargo.lock is refused naming `Cargo.lock` before anything is written.
    std::fs::write(
        fake_repo.join("Cargo.lock"),
        format!("{committed_lock}# dirty working tree change\n"),
    )
    .unwrap();

    let absent_out = temp.path().join("out-dirty-lock-absent");
    let mut runner = FlatpakRunner::with_git_repo(temp.path(), &fake_repo);
    let failure = bundle_linux_flatpak(
        &flatpak_args(&config, &absent_out),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .expect_err("dirty Cargo.lock must be refused");
    assert!(
        failure.is_refusal(),
        "dirty Cargo.lock must be a refusal, got {failure:?}"
    );
    assert!(
        failure.reason.contains("Cargo.lock"),
        "dirty Cargo.lock refusal must name Cargo.lock: {failure}"
    );
    assert!(
        !runner.programs().contains(&"flatpak-cargo-generator"),
        "generator must not run when Cargo.lock is dirty"
    );
    assert!(
        !absent_out.exists(),
        "dirty Cargo.lock must not create --out"
    );

    let existing_out = temp.path().join("out-dirty-lock-existing");
    std::fs::create_dir_all(&existing_out).unwrap();
    std::fs::write(existing_out.join("keep.txt"), b"untouched").unwrap();
    let before = dir_snapshot(&existing_out);
    let mut runner = FlatpakRunner::with_git_repo(temp.path(), &fake_repo);
    let failure = bundle_linux_flatpak(
        &flatpak_args(&config, &existing_out),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .expect_err("dirty Cargo.lock must be refused with existing --out");
    assert!(failure.is_refusal(), "{failure:?}");
    assert!(failure.reason.contains("Cargo.lock"), "{failure}");
    assert_eq!(dir_snapshot(&existing_out), before);

    // Restore Cargo.lock, then dirty root Cargo.toml.
    std::fs::write(fake_repo.join("Cargo.lock"), committed_lock).unwrap();
    let root_toml = std::fs::read_to_string(fake_repo.join("Cargo.toml")).unwrap();
    std::fs::write(
        fake_repo.join("Cargo.toml"),
        format!("{root_toml}# dirty root manifest\n"),
    )
    .unwrap();

    let out_toml = temp.path().join("out-dirty-toml");
    let mut runner = FlatpakRunner::with_git_repo(temp.path(), &fake_repo);
    let failure = bundle_linux_flatpak(
        &flatpak_args(&config, &out_toml),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .expect_err("dirty root Cargo.toml must be refused");
    assert!(failure.is_refusal(), "{failure:?}");
    assert!(
        failure.reason.contains("Cargo.toml"),
        "dirty root Cargo.toml refusal must name Cargo.toml: {failure}"
    );
    assert!(!runner.programs().contains(&"flatpak-cargo-generator"));
    assert!(!out_toml.exists());

    // Restore root Cargo.toml, then modify a tracked file in the selected package directory.
    std::fs::write(fake_repo.join("Cargo.toml"), root_toml).unwrap();
    std::fs::write(
        fake_repo.join("app/yard/src/main.rs"),
        "fn main() { println!(\"dirty\"); }\n",
    )
    .unwrap();

    let out_pkg = temp.path().join("out-dirty-pkg");
    let mut runner = FlatpakRunner::with_git_repo(temp.path(), &fake_repo);
    let failure = bundle_linux_flatpak(
        &flatpak_args(&config, &out_pkg),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .expect_err("tracked modification in selected package directory must be refused");
    assert!(failure.is_refusal(), "{failure:?}");
    assert!(
        failure.reason.contains("app/yard") || failure.reason.contains("main.rs"),
        "dirty package refusal must name what differs: {failure}"
    );
    assert!(!runner.programs().contains(&"flatpak-cargo-generator"));
    assert!(!out_pkg.exists());
}

#[test]
fn untracked_file_in_package_directory_is_refused_before_writing_anything() {
    let _guard = trace_lock();
    let temp = tempdir();
    let fake_repo = temp.path().join("repo");
    init_temp_git_repo(
        &fake_repo,
        "# committed-lock-untracked-check\nversion = 4\n",
    );

    std::fs::write(
        fake_repo.join("app/yard/untracked_helper.rs"),
        "pub fn extra() {}\n",
    )
    .unwrap();

    let config = write_config(
        &temp.path().join("external-product"),
        "Lab",
        "1.0.0",
        "org.yardtest.lab",
        "yardlab",
        None,
        "",
    );
    let host = host_with_generator(temp.path(), "macos");

    let absent_out = temp.path().join("out-absent");
    let mut runner = FlatpakRunner::with_git_repo(temp.path(), &fake_repo);
    let failure = bundle_linux_flatpak(
        &flatpak_args(&config, &absent_out),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .expect_err("untracked file in selected package directory must be refused");
    assert!(
        failure.is_refusal(),
        "untracked package file must be a refusal, got {failure:?}"
    );
    assert!(
        failure.reason.contains("app/yard") || failure.reason.contains("untracked_helper.rs"),
        "untracked package file refusal must name what differs: {failure}"
    );
    assert!(
        !runner.programs().contains(&"flatpak-cargo-generator"),
        "generator must not run when package directory has an untracked file"
    );
    assert!(!absent_out.exists(), "must not create --out on refusal");

    let existing_out = temp.path().join("out-existing");
    std::fs::create_dir_all(&existing_out).unwrap();
    std::fs::write(existing_out.join("keep.txt"), b"untouched").unwrap();
    let before = dir_snapshot(&existing_out);
    let mut runner = FlatpakRunner::with_git_repo(temp.path(), &fake_repo);
    let failure = bundle_linux_flatpak(
        &flatpak_args(&config, &existing_out),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .expect_err("untracked file in package dir must be refused with existing --out");
    assert!(failure.is_refusal(), "{failure:?}");
    assert!(
        failure.reason.contains("app/yard") || failure.reason.contains("untracked_helper.rs"),
        "{failure}"
    );
    assert_eq!(dir_snapshot(&existing_out), before);
}

#[test]
fn external_product_config_and_icon_appear_as_file_sources_with_product_config_env() {
    let _guard = trace_lock();
    let temp = tempdir();
    let fake_repo = temp.path().join("repo");
    let head_commit = init_temp_git_repo(
        &fake_repo,
        "# committed-lock-external-config\nversion = 4\n",
    );

    // Product config and icon live in a separate temporary directory outside the repo.
    let external_dir = tempdir();
    assert!(
        !external_dir.path().starts_with(xtask::repository())
            && !external_dir.path().starts_with(&fake_repo),
        "external config must live outside the repository"
    );
    let config = write_config(
        external_dir.path(),
        "Outside App",
        "2.0.0",
        "org.yardtest.outside",
        "yardoutside",
        Some(512),
        "",
    );
    let icon_path = external_dir.path().join("icon.png");
    let icon_bytes = std::fs::read(&icon_path).unwrap();

    let out = temp.path().join("out");
    let host = host_with_generator(temp.path(), "macos");
    let mut runner = FlatpakRunner::with_git_repo(temp.path(), &fake_repo);
    let bundled = bundle_linux_flatpak(
        &flatpak_args(&config, &out),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap_or_else(|err| panic!("external product config must be accepted: {err}"));

    let raw = std::fs::read_to_string(&bundled.manifest).unwrap();
    let manifest: Value = serde_json::from_str(&raw).unwrap();
    let app_module = manifest["modules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["buildsystem"].as_str() == Some("simple"))
        .expect("simple application module");

    // 1. PRODUCT_CONFIG is set in the build environment.
    let product_config_env = [&manifest["build-options"], &app_module["build-options"]]
        .iter()
        .find_map(|opts| opts["env"]["PRODUCT_CONFIG"].as_str())
        .unwrap_or_else(|| panic!("manifest must set PRODUCT_CONFIG in build-options.env:\n{raw}"));
    let product_config_filename = Path::new(product_config_env)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_else(|| panic!("PRODUCT_CONFIG must name a file: {product_config_env:?}"));
    assert!(
        product_config_filename.ends_with(".toml"),
        "PRODUCT_CONFIG must point at a .toml file, got {product_config_env:?}:\n{raw}"
    );

    let sources = app_module["sources"]
        .as_array()
        .expect("module sources array");

    // 2. The product config itself appears as a `file` source (not inline).
    let manifest_dir = bundled.manifest.parent().unwrap();
    let has_config_file_source = sources.iter().any(|src| {
        let Some(obj) = src.as_object() else {
            return false;
        };
        if obj.get("type").and_then(Value::as_str) != Some("file") {
            return false;
        }
        let Some(path_str) = obj.get("path").and_then(Value::as_str) else {
            return false;
        };
        let dest_name = obj
            .get("dest-filename")
            .and_then(Value::as_str)
            .or_else(|| Path::new(path_str).file_name().and_then(|n| n.to_str()));
        let resolved = {
            let p = Path::new(path_str);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                manifest_dir.join(p)
            }
        };
        dest_name == Some(product_config_filename) && resolved.is_file()
    });
    assert!(
        has_config_file_source,
        "external product config must appear in module sources as a `file` source matching PRODUCT_CONFIG ({product_config_env:?}):\n{raw}"
    );

    // 3. The product icon also appears as a `file` source pointing at the external icon.
    let has_icon_file_source = sources.iter().any(|src| {
        let Some(obj) = src.as_object() else {
            return false;
        };
        if obj.get("type").and_then(Value::as_str) != Some("file") {
            return false;
        }
        let Some(path_str) = obj.get("path").and_then(Value::as_str) else {
            return false;
        };
        let resolved = {
            let p = Path::new(path_str);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                manifest_dir.join(p)
            }
        };
        std::fs::read(&resolved).is_ok_and(|bytes| bytes == icon_bytes)
    });
    assert!(
        has_icon_file_source,
        "external product icon must appear in module sources as a `file` source:\n{raw}"
    );

    // 4. The git source pins the application commit from the runner's repository HEAD.
    let git_commit = sources.iter().find_map(|src| {
        let obj = src.as_object()?;
        (obj.get("type").and_then(Value::as_str) == Some("git"))
            .then(|| obj.get("commit").and_then(Value::as_str))
            .flatten()
    });
    assert_eq!(
        git_commit,
        Some(head_commit.as_str()),
        "manifest git source must pin the repository HEAD commit:\n{raw}"
    );
}

#[test]
fn cargo_sources_generator_receives_committed_cargo_lock_content() {
    let _guard = trace_lock();
    let temp = tempdir();
    let fake_repo = temp.path().join("repo");
    const COMMITTED_LOCK: &str = "# committed-snapshot-lock-39b-unique\nversion = 4\n\n[[package]]\nname = \"yard\"\nversion = \"0.1.0\"\n";
    let head_commit = init_temp_git_repo(&fake_repo, COMMITTED_LOCK);

    let config = write_config(
        &temp.path().join("external-product"),
        "Lab",
        "1.0.0",
        "org.yardtest.lab",
        "yardlab",
        None,
        "",
    );
    let out = temp.path().join("out");
    let host = host_with_generator(temp.path(), "macos");

    let seen_lock_bytes = Arc::new(Mutex::new(None::<Vec<u8>>));
    let seen_hook = Arc::clone(&seen_lock_bytes);
    let mut runner = FlatpakRunner::with_git_repo(temp.path(), &fake_repo);
    runner.on_generator = Some(Box::new(move |recorded| {
        let lock_path = FlatpakRunner::generator_lockfile_path(recorded)
            .expect("flatpak-cargo-generator must receive a Cargo.lock path argument");
        let bytes = std::fs::read(&lock_path).unwrap_or_else(|err| {
            panic!(
                "lockfile {} passed to generator must exist and be readable: {err}",
                lock_path.display()
            )
        });
        *seen_hook.lock().unwrap() = Some(bytes);
    }));

    let bundled = bundle_linux_flatpak(
        &flatpak_args(&config, &out),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap_or_else(|err| panic!("clean snapshot run should succeed: {err}"));

    let actual_lock = seen_lock_bytes
        .lock()
        .unwrap()
        .clone()
        .expect("flatpak-cargo-generator should have run");
    assert_eq!(
        actual_lock,
        COMMITTED_LOCK.as_bytes(),
        "flatpak-cargo-generator must receive Cargo.lock read from the pinned commit, not the live working tree"
    );

    let raw = std::fs::read_to_string(&bundled.manifest).unwrap();
    let manifest: Value = serde_json::from_str(&raw).unwrap();
    let git_commit = manifest["modules"][0]["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|src| {
            let obj = src.as_object()?;
            (obj.get("type").and_then(Value::as_str) == Some("git"))
                .then(|| obj.get("commit").and_then(Value::as_str))
                .flatten()
        });
    assert_eq!(
        git_commit,
        Some(head_commit.as_str()),
        "manifest must pin the same commit whose Cargo.lock was passed to the generator:\n{raw}"
    );
}

#[test]
fn interrupt_right_before_publish_commit_rolls_back_and_reports_interrupted() {
    let _guard = trace_lock();
    let temp = tempdir();
    let config = under_test("plain");
    let host = host_with_generator(temp.path(), "macos");
    let out = temp.path().join("out");
    populate_previous_flatpak_out(&out);
    let before = dir_snapshot(&out);

    let interrupt = Interrupt::default();
    let fired = Arc::new(AtomicBool::new(false));
    let subscriber = InterruptOnEvent {
        target_message: "publish",
        interrupt: interrupt.clone(),
        fired: Arc::clone(&fired),
        check_committed_out: None,
    };
    let mut runner = FlatpakRunner::new(temp.path());
    let result = tracing::subscriber::with_default(subscriber, || {
        tracing::callsite::rebuild_interest_cache();
        bundle_linux_flatpak(&flatpak_args(&config, &out), &host, &interrupt, &mut runner)
    });

    assert!(
        fired.load(Ordering::SeqCst),
        "test hook must observe the `publish` step event before staging commits"
    );
    let err = result.expect_err("interrupt right before commit must report interrupted");
    assert_eq!(err.reason, "interrupted", "{err:?}");
    assert_eq!(
        dir_snapshot(&out),
        before,
        "interrupt before commit must roll back and leave --out byte-for-byte unchanged"
    );
    assert_eq!(
        entries(&out),
        [
            "cargo-sources.json",
            "keep.txt",
            "share",
            "test.yard.lab.json"
        ],
        "no leftover staging dir in --out after rollback"
    );
}

#[test]
fn interrupt_after_publish_commit_still_succeeds_with_output_present() {
    let _guard = trace_lock();
    let temp = tempdir();
    let config = under_test("plain");
    let host = host_with_generator(temp.path(), "macos");
    let out = temp.path().join("out");
    populate_previous_flatpak_out(&out);

    let interrupt = Interrupt::default();
    let fired = Arc::new(AtomicBool::new(false));
    let committed = Arc::new(AtomicBool::new(false));
    let subscriber = InterruptOnEvent {
        target_message: "published",
        interrupt: interrupt.clone(),
        fired: Arc::clone(&fired),
        check_committed_out: Some((out.clone(), Arc::clone(&committed))),
    };
    let mut runner = FlatpakRunner::new(temp.path());
    let result = tracing::subscriber::with_default(subscriber, || {
        tracing::callsite::rebuild_interest_cache();
        bundle_linux_flatpak(&flatpak_args(&config, &out), &host, &interrupt, &mut runner)
    });

    assert!(
        fired.load(Ordering::SeqCst),
        "expected a post-commit `published` trace event once staging has committed --out"
    );
    assert!(
        committed.load(Ordering::SeqCst),
        "`published` event must fire after --out holds the new manifest and staging is closed"
    );
    let bundled =
        result.expect("an interrupt arriving after publish has committed must still return Ok");
    assert_eq!(bundled.manifest, out.join("test.yard.lab.json"));
    assert_eq!(bundled.sources, Some(out.join("cargo-sources.json")));
    assert_eq!(bundled.share, out.join("share"));

    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&bundled.manifest).unwrap()).unwrap();
    assert_eq!(manifest["id"].as_str(), Some("test.yard.lab"));
    assert_eq!(
        std::fs::read(out.join("cargo-sources.json")).unwrap(),
        FAKE_CARGO_SOURCES.as_bytes()
    );
    assert!(
        bundled
            .share
            .join("applications/test.yard.lab.desktop")
            .is_file()
    );
    assert_eq!(std::fs::read(out.join("keep.txt")).unwrap(), b"untouched");
    assert_eq!(
        entries(&out),
        [
            "cargo-sources.json",
            "keep.txt",
            "share",
            "test.yard.lab.json"
        ],
        "no leftover staging dir in --out after committed publication"
    );
}
