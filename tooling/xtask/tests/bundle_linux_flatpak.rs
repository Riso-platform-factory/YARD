#![cfg(feature = "dev")]
//! Acceptance tests for `linux-flatpak` part B (YARD #39): the Flatpak manifest
//! (`<identifier>.json`), staged `/app/share` metadata, offline dependency
//! vendoring via `cargo vendor --locked --versioned-dirs` packed in Rust into a
//! deterministic uncompressed ustar archive (`vendor.tar`) with its SHA-256
//! and `cargo-config.toml`, `--manifest-only`, Flatpak ID validation,
//! `[release.linux] network`, rollback on failure/interrupt, deterministic
//! output, and `flatpak-builder-lint manifest` when installed.
//!
//! Seams required by these tests (all already exposed on `xtask` and
//! `yard_build_config`):
//! - In `yard_build_config`:
//!   - `yard_build_config::LinuxRelease::network: bool` (defaults to `false`;
//!     parsed from optional `[release.linux] network = true|false`, refusing
//!     non-booleans naming `` `release.linux.network` ``).
//! - In `xtask`:
//!   - `xtask::LinuxFormat` (`Tarball`, `Flatpak`, `Deb`, `Rpm`).
//!   - `xtask::LinuxArgs::{format, manifest_only}`.
//!   - `xtask::LinuxHost { system, path }` (`path` is searched for `cargo` when
//!     vendoring; `--manifest-only` needs no `cargo` on `path`).
//!   - `xtask::FlatpakBundled { manifest, share, sources }`: in a full run,
//!     `sources` holds `Some(<out>/vendor.tar)` and `<out>/cargo-config.toml`
//!     is published beside it; in `--manifest-only` mode, `sources` is `None`
//!     and neither the archive nor `cargo-config.toml` is written.
//!   - `xtask::bundle_linux_flatpak(options, host, interrupt, runner) -> Result<FlatpakBundled, Failure>`:
//!     - Exports/checks out the pinned commit (not the working tree) through
//!       `runner` (`git archive` / `git worktree add` / `git clone`) into
//!       staging, runs `cargo vendor --locked --versioned-dirs` against that
//!       checkout with an isolated `CARGO_HOME`, captures stdout as
//!       `cargo-config.toml`, and packs the vendored tree directly in Rust as
//!       an uncompressed POSIX ustar archive (`vendor.tar`) without running
//!       `tar`: entries sorted by path, mtime 0, uid/gid 0, empty user/group
//!       names, mode 0644 for files and 0755 for directories and executable
//!       files, regular files and directories only (symlinks and other kinds
//!       fail), long paths through the ustar `prefix` field or POSIX.1-2001
//!       PAX extended headers (`typeflag = 'x'` with `path` records) when they
//!       do not fit ustar.
//!     - Emits the app module's `type: archive` source (`path: "vendor.tar"`,
//!       `dest: "vendor"`, `sha256` equal to the archive's digest) and
//!       `type: file` source for `cargo-config.toml` placed at
//!       `.cargo/config.toml` or `$CARGO_HOME/config.toml`. Never mentions
//!       `flatpak-cargo-generator` or `cargo-sources.json`.
//!     - In `--manifest-only` mode (and the pure `xtask::flatpak_manifest`
//!       seam), omits the not-yet-made vendor archive and `cargo-config.toml`
//!       entries from `modules[0].sources` rather than emitting a placeholder
//!       digest.
//!     - Also serves as the seam for unit-level archive determinism checks (two
//!       runs packing the same fake vendor tree written in opposite order with
//!       different mtimes produce byte-identical `vendor.tar` archives).
//!   - `xtask::flatpak_manifest(product, target) -> Result<String, String>`.
//!   - `xtask::bundle_linux` refuses `format: LinuxFormat::Flatpak` or
//!     `manifest_only: true` at step `"arguments"`; `xtask::bundle_linux_flatpak`
//!     refuses `format != LinuxFormat::Flatpak` at step `"arguments"`.

#[allow(dead_code)]
mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use clap::Parser;
use serde_json::Value;
use sha2::{Digest as _, Sha256};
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

const FAKE_GIT_SOURCE_URL: &str = "https://github.com/zed-industries/zed";
const FAKE_GIT_SOURCE_REV: &str = "ddb90e5e89d346f21847281727e1644b8bb2cc37";
const UNTRACKED_WORKING_TREE_MARKER: &str = "untracked_working_tree_marker.txt";

fn fake_vendor_config(directory: &str) -> String {
    format!(
        "[source.crates-io]\n\
         replace-with = \"vendored-sources\"\n\
         \n\
         [source.\"git+{FAKE_GIT_SOURCE_URL}?rev={FAKE_GIT_SOURCE_REV}\"]\n\
         git = \"{FAKE_GIT_SOURCE_URL}\"\n\
         rev = \"{FAKE_GIT_SOURCE_REV}\"\n\
         replace-with = \"vendored-sources\"\n\
         \n\
         [source.vendored-sources]\n\
         directory = {}\n",
        toml_basic_string(directory),
    )
}

#[derive(Debug, Clone)]
struct VendorCrateFile {
    rel_path: &'static str,
    contents: &'static [u8],
    executable: bool,
}

#[cfg(unix)]
#[derive(Debug, Clone)]
struct VendorSymlink {
    rel_path: &'static str,
    target: &'static str,
}

#[derive(Debug, Clone)]
struct VendorTreeSpec {
    files: Vec<VendorCrateFile>,
    #[cfg(unix)]
    symlinks: Vec<VendorSymlink>,
    mtime_secs: u64,
}

impl VendorTreeSpec {
    fn default_tree() -> Self {
        Self {
            files: vec![
                VendorCrateFile {
                    rel_path: "alpha-0.1.0/.cargo-checksum.json",
                    contents:
                        br#"{"files":{"Cargo.toml":"aaa","src/lib.rs":"bbb"},"package":"ccc"}"#,
                    executable: false,
                },
                VendorCrateFile {
                    rel_path: "alpha-0.1.0/Cargo.toml",
                    contents:
                        b"[package]\nname = \"alpha\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
                    executable: false,
                },
                VendorCrateFile {
                    rel_path: "alpha-0.1.0/src/lib.rs",
                    contents: b"pub fn alpha() -> u32 { 1 }\n",
                    executable: false,
                },
                VendorCrateFile {
                    rel_path: "beta-0.2.0/.cargo-checksum.json",
                    contents:
                        br#"{"files":{"Cargo.toml":"ddd","src/lib.rs":"eee"},"package":null}"#,
                    executable: false,
                },
                VendorCrateFile {
                    rel_path: "beta-0.2.0/Cargo.toml",
                    contents:
                        b"[package]\nname = \"beta\"\nversion = \"0.2.0\"\nedition = \"2021\"\n",
                    executable: false,
                },
                VendorCrateFile {
                    rel_path: "beta-0.2.0/src/lib.rs",
                    contents: b"pub fn beta() -> u32 { 2 }\n",
                    executable: false,
                },
            ],
            #[cfg(unix)]
            symlinks: Vec::new(),
            mtime_secs: 1_700_000_000,
        }
    }
}

#[derive(Debug, Clone)]
struct VendorInspection {
    recorded: Recorded,
    checkout_dir: PathBuf,
    lock_bytes: Option<Vec<u8>>,
    has_untracked_marker: bool,
    vendor_dir: PathBuf,
    vendor_arg: Option<String>,
}

/// Wraps `support::FakeRunner` and handles `cargo vendor` and `git` whether
/// invoked through `Runner::run`, `Runner::output`, `Runner::report`, or
/// `Runner::capture`. When `git_repo` is set, `git` commands are executed
/// against that temporary repository instead of the live workspace.
struct FlatpakRunner {
    inner: FakeRunner,
    git_repo: Option<PathBuf>,
    vendor_exit_code: i32,
    vendor_writes_dir: bool,
    vendor_tree: VendorTreeSpec,
    vendor_stdout_override: Option<String>,
    vendor_stderr: String,
    interrupt_on_vendor: Option<Interrupt>,
    vendor_inspections: Vec<VendorInspection>,
}

impl FlatpakRunner {
    fn new(folder: &Path) -> Self {
        Self {
            inner: FakeRunner::new(folder),
            git_repo: None,
            vendor_exit_code: 0,
            vendor_writes_dir: true,
            vendor_tree: VendorTreeSpec::default_tree(),
            vendor_stdout_override: None,
            vendor_stderr: String::new(),
            interrupt_on_vendor: None,
            vendor_inspections: Vec::new(),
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

    fn vendor_commands(&self) -> Vec<&Recorded> {
        self.inner
            .commands
            .iter()
            .filter(|cmd| cmd.program == "cargo" && Self::is_vendor_args(&cmd.args))
            .collect()
    }

    fn ran_cargo_vendor(&self) -> bool {
        !self.vendor_commands().is_empty()
    }

    fn program_stem(command: &Command) -> String {
        let name = Path::new(command.get_program())
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        name.strip_suffix(".exe")
            .or_else(|| name.strip_suffix(".EXE"))
            .unwrap_or(&name)
            .to_owned()
    }

    fn is_git(command: &Command) -> bool {
        Self::program_stem(command) == "git"
    }

    fn is_tar(command: &Command) -> bool {
        Self::program_stem(command) == "tar"
    }

    fn is_cargo_vendor(command: &Command) -> bool {
        if Self::program_stem(command) != "cargo" {
            return false;
        }
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        Self::is_vendor_args(&args)
    }

    fn is_vendor_args(args: &[String]) -> bool {
        let mut idx = 0;
        while idx < args.len() {
            let arg = args[idx].as_str();
            if arg == "vendor" {
                return true;
            }
            if arg.starts_with('+') {
                idx += 1;
                continue;
            }
            if matches!(arg, "-C" | "--config" | "-Z" | "--color") {
                idx += 2;
                continue;
            }
            if arg.starts_with('-') {
                idx += 1;
                continue;
            }
            return false;
        }
        false
    }

    fn vendor_subcommand_args(args: &[String]) -> &[String] {
        let pos = args
            .iter()
            .position(|arg| arg == "vendor")
            .map_or(args.len(), |i| i + 1);
        &args[pos..]
    }

    fn vendor_manifest_path(recorded: &Recorded) -> Option<PathBuf> {
        let sub = Self::vendor_subcommand_args(&recorded.args);
        let mut iter = sub.iter();
        while let Some(arg) = iter.next() {
            if arg == "--manifest-path" || arg == "-m" {
                let raw = iter.next()?;
                let p = Path::new(raw);
                return Some(if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    recorded
                        .dir
                        .clone()
                        .unwrap_or_else(xtask::repository)
                        .join(p)
                });
            }
            if let Some(raw) = arg.strip_prefix("--manifest-path=") {
                let p = Path::new(raw);
                return Some(if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    recorded
                        .dir
                        .clone()
                        .unwrap_or_else(xtask::repository)
                        .join(p)
                });
            }
        }
        None
    }

    fn vendor_positional_arg(recorded: &Recorded) -> Option<String> {
        let sub = Self::vendor_subcommand_args(&recorded.args);
        let mut idx = 0;
        while idx < sub.len() {
            let arg = sub[idx].as_str();
            if matches!(
                arg,
                "-s" | "--sync" | "-m" | "--manifest-path" | "--color" | "--config" | "-Z"
            ) {
                idx += 2;
                continue;
            }
            if arg.starts_with('-') {
                idx += 1;
                continue;
            }
            return Some(arg.to_owned());
        }
        None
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

    fn record_vendor(&mut self, command: &Command) -> VendorInspection {
        let recorded = Self::record_command("cargo", command);
        self.inner.commands.push(recorded.clone());

        let base_dir = recorded.dir.clone().unwrap_or_else(xtask::repository);
        let checkout_dir = Self::vendor_manifest_path(&recorded)
            .and_then(|manifest| manifest.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| base_dir.clone());
        let lock_bytes = std::fs::read(checkout_dir.join("Cargo.lock")).ok();
        let has_untracked_marker = checkout_dir.join(UNTRACKED_WORKING_TREE_MARKER).exists();
        let vendor_arg = Self::vendor_positional_arg(&recorded);
        let vendor_dir = match &vendor_arg {
            Some(arg) => {
                let candidate = Path::new(arg);
                if candidate.is_absolute() {
                    candidate.to_path_buf()
                } else {
                    base_dir.join(candidate)
                }
            }
            None => base_dir.join("vendor"),
        };

        let inspection = VendorInspection {
            recorded,
            checkout_dir,
            lock_bytes,
            has_untracked_marker,
            vendor_dir,
            vendor_arg,
        };
        self.vendor_inspections.push(inspection.clone());
        if let Some(interrupt) = &self.interrupt_on_vendor {
            interrupt.set();
        }
        inspection
    }

    fn vendor_stdout_for(&self, inspection: &VendorInspection) -> String {
        if let Some(override_stdout) = &self.vendor_stdout_override {
            return override_stdout.clone();
        }
        let dir_label = inspection.vendor_arg.as_deref().unwrap_or("vendor");
        fake_vendor_config(dir_label)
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

    fn maybe_populate_vendor_dir(&self, inspection: &VendorInspection) {
        if self.vendor_exit_code != 0 || !self.vendor_writes_dir {
            return;
        }
        std::fs::create_dir_all(&inspection.vendor_dir).unwrap();
        let mtime = UNIX_EPOCH + Duration::from_secs(self.vendor_tree.mtime_secs);
        for spec in &self.vendor_tree.files {
            let path = inspection.vendor_dir.join(spec.rel_path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            let mut file = std::fs::File::create(&path).unwrap();
            file.write_all(spec.contents).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let perm_mode = if spec.executable { 0o755 } else { 0o644 };
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(perm_mode))
                    .unwrap();
            }
            file.set_modified(mtime).unwrap();
        }
        #[cfg(unix)]
        for link in &self.vendor_tree.symlinks {
            let path = inspection.vendor_dir.join(link.rel_path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::os::unix::fs::symlink(link.target, &path).unwrap();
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
        if Self::is_tar(command) {
            self.inner
                .commands
                .push(Self::record_command("tar", command));
            return Err("unexpected tar invocation: xtask writes vendor.tar directly".into());
        }
        if Self::is_git(command) {
            let output = self.run_git(command)?;
            if output.status.success() {
                return Ok(());
            }
            return Err(format!("git exited with {}", output.status));
        }
        if Self::is_cargo_vendor(command) {
            let inspection = self.record_vendor(command);
            if self.vendor_exit_code != 0 {
                return Err(format!(
                    "cargo vendor exited with exit status: {}",
                    self.vendor_exit_code
                ));
            }
            self.maybe_populate_vendor_dir(&inspection);
            return Ok(());
        }
        self.inner.run(command)
    }

    fn output(&mut self, command: &mut Command) -> Result<Vec<u8>, String> {
        if Self::is_tar(command) {
            self.inner
                .commands
                .push(Self::record_command("tar", command));
            return Err("unexpected tar invocation: xtask writes vendor.tar directly".into());
        }
        if Self::is_git(command) {
            let output = self.run_git(command)?;
            if output.status.success() {
                return Ok(output.stdout);
            }
            return Err(format!("git exited with {}", output.status));
        }
        if Self::is_cargo_vendor(command) {
            let inspection = self.record_vendor(command);
            if self.vendor_exit_code != 0 {
                return Err(format!(
                    "cargo vendor exited with exit status: {}",
                    self.vendor_exit_code
                ));
            }
            self.maybe_populate_vendor_dir(&inspection);
            return Ok(self.vendor_stdout_for(&inspection).into_bytes());
        }
        self.inner.output(command)
    }

    fn report(&mut self, command: &mut Command) -> Result<(bool, Vec<u8>), String> {
        if Self::is_tar(command) {
            self.inner
                .commands
                .push(Self::record_command("tar", command));
            return Err("unexpected tar invocation: xtask writes vendor.tar directly".into());
        }
        if Self::is_git(command) {
            let output = self.run_git(command)?;
            return Ok((output.status.success(), output.stdout));
        }
        self.inner.report(command)
    }

    fn input(&mut self, command: &mut Command, input: &[u8]) -> Result<Vec<u8>, String> {
        if Self::is_tar(command) {
            self.inner
                .commands
                .push(Self::record_command("tar", command));
            return Err("unexpected tar invocation: xtask writes vendor.tar directly".into());
        }
        self.inner.input(command, input)
    }

    fn capture(&mut self, command: &mut Command) -> Result<Captured, String> {
        if Self::is_tar(command) {
            self.inner
                .commands
                .push(Self::record_command("tar", command));
            return Err("unexpected tar invocation: xtask writes vendor.tar directly".into());
        }
        if Self::is_git(command) {
            let output = self.run_git(command)?;
            return Ok(Captured {
                success: output.status.success(),
                status: output.status.to_string(),
                stdout: output.stdout,
                stderr: output.stderr,
            });
        }
        if Self::is_cargo_vendor(command) {
            let inspection = self.record_vendor(command);
            self.maybe_populate_vendor_dir(&inspection);
            let success = self.vendor_exit_code == 0;
            let stdout = if success {
                self.vendor_stdout_for(&inspection).into_bytes()
            } else {
                self.vendor_stdout_override
                    .clone()
                    .unwrap_or_default()
                    .into_bytes()
            };
            return Ok(Captured {
                success,
                status: format!("exit status: {}", self.vendor_exit_code),
                stdout,
                stderr: self.vendor_stderr.as_bytes().to_vec(),
            });
        }
        self.inner.capture(command)
    }
}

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

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[cfg(not(unix))]
fn mode(_: &Path) -> u32 {
    0
}

fn host_with_cargo(temp: &Path, system: &str) -> LinuxHost {
    let bin = temp.join(format!("fake-bin-{system}"));
    std::fs::create_dir_all(&bin).unwrap();
    for name in ["cargo", "cargo.exe"] {
        let tool = bin.join(name);
        std::fs::write(&tool, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    LinuxHost {
        system: system.to_owned(),
        path: Some(OsString::from(bin)),
    }
}

fn host_without_cargo(system: &str, path: Option<OsString>) -> LinuxHost {
    LinuxHost {
        system: system.to_owned(),
        path,
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        write!(&mut hex, "{byte:02x}").unwrap();
    }
    hex
}

fn assert_vendor_archive_name(bundled: &FlatpakBundled, out: &Path) -> (PathBuf, String) {
    let archive = bundled
        .sources
        .as_ref()
        .expect("full Flatpak run must report the vendor archive in `sources`")
        .clone();
    assert_eq!(
        archive.parent(),
        Some(out),
        "vendor archive must live directly under --out: {}",
        archive.display()
    );
    let name = archive
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_owned();
    assert_eq!(
        name, "vendor.tar",
        "vendor archive must be uncompressed `vendor.tar`, got {name:?}"
    );
    assert!(
        archive.is_file(),
        "vendor archive must exist at {}",
        archive.display()
    );
    (archive, name)
}

fn assert_vendor_command_contract(inspection: &VendorInspection, out: &Path, label: &str) {
    let recorded = &inspection.recorded;
    let sub = FlatpakRunner::vendor_subcommand_args(&recorded.args);
    assert!(
        sub.iter().any(|arg| arg == "--locked"),
        "{label}: `cargo vendor` must pass `--locked`: {:?}",
        recorded.args
    );
    assert!(
        sub.iter().any(|arg| arg == "--versioned-dirs"),
        "{label}: `cargo vendor` must pass `--versioned-dirs`: {:?}",
        recorded.args
    );
    assert!(
        !sub.iter()
            .any(|arg| arg == "--offline" || arg == "--frozen"),
        "{label}: `cargo vendor` must not force --offline/--frozen with an isolated CARGO_HOME: {:?}",
        recorded.args
    );

    let cargo_home = recorded
        .envs
        .iter()
        .find(|(k, _)| k == "CARGO_HOME")
        .and_then(|(_, v)| v.as_deref())
        .unwrap_or_else(|| {
            panic!(
                "{label}: `cargo vendor` must set an isolated CARGO_HOME env var: {:?}",
                recorded.envs
            )
        });
    assert!(
        !cargo_home.is_empty(),
        "{label}: CARGO_HOME must not be empty"
    );
    if let Ok(ambient) = std::env::var("CARGO_HOME") {
        assert_ne!(
            cargo_home, ambient,
            "{label}: CARGO_HOME must be isolated from the user's ambient CARGO_HOME"
        );
    }
    if let Ok(home) = std::env::var("HOME") {
        let user_cargo = PathBuf::from(home).join(".cargo");
        assert!(
            !Path::new(cargo_home).starts_with(&user_cargo),
            "{label}: CARGO_HOME must not point into ~/.cargo: {cargo_home:?}"
        );
    }
    assert!(
        !Path::new(cargo_home).starts_with(xtask::repository()),
        "{label}: CARGO_HOME must not point inside the repository: {cargo_home:?}"
    );
    assert!(
        !inspection.vendor_dir.starts_with(out)
            || inspection
                .vendor_dir
                .strip_prefix(out)
                .ok()
                .and_then(|rel| rel.components().next())
                .is_some_and(|c| c.as_os_str().to_string_lossy().starts_with(".bundle-")),
        "{label}: vendor tree must be staged, not written directly into --out: {}",
        inspection.vendor_dir.display()
    );
}

fn assert_cargo_config_valid(config_path: &Path, out: &Path, label: &str) {
    assert!(
        config_path.is_file(),
        "{label}: missing cargo-config.toml at {}",
        config_path.display()
    );
    let text = std::fs::read_to_string(config_path).unwrap();
    assert!(
        !text.contains(".bundle-") && !text.contains(&out.display().to_string()),
        "{label}: cargo-config.toml must not leak staging or --out paths:\n{text}"
    );
    let parsed: toml::Value = toml::from_str(&text).unwrap_or_else(|err| {
        panic!("{label}: cargo-config.toml must be valid TOML: {err}\n{text}")
    });
    let sources = parsed
        .get("source")
        .and_then(toml::Value::as_table)
        .unwrap_or_else(|| panic!("{label}: cargo-config.toml missing [source]:\n{text}"));
    assert_eq!(
        sources
            .get("crates-io")
            .and_then(|t| t.get("replace-with"))
            .and_then(toml::Value::as_str),
        Some("vendored-sources"),
        "{label}: cargo-config.toml must replace crates-io with vendored-sources:\n{text}"
    );
    let git_key = format!("git+{FAKE_GIT_SOURCE_URL}?rev={FAKE_GIT_SOURCE_REV}");
    assert_eq!(
        sources
            .get(&git_key)
            .and_then(|t| t.get("replace-with"))
            .and_then(toml::Value::as_str),
        Some("vendored-sources"),
        "{label}: cargo-config.toml must preserve git source replacements printed by cargo vendor:\n{text}"
    );
    let vendor_dir = sources
        .get("vendored-sources")
        .and_then(|t| t.get("directory"))
        .and_then(toml::Value::as_str);
    assert!(
        matches!(vendor_dir, Some("vendor" | "/run/build/application/vendor")),
        "{label}: [source.vendored-sources].directory must point at `vendor` (not a host path), got {vendor_dir:?}:\n{text}"
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UstarKind {
    File,
    Dir,
}

#[derive(Debug, Clone)]
struct PaxExtendedHeader {
    name: String,
    mode: u32,
    uid: u64,
    gid: u64,
    mtime: u64,
    uname: String,
    gname: String,
    path: String,
}

#[derive(Debug, Clone)]
struct UstarEntry {
    path: String,
    name_field: String,
    prefix_field: String,
    mode: u32,
    uid: u64,
    gid: u64,
    mtime: u64,
    uname: String,
    gname: String,
    kind: UstarKind,
    contents: Vec<u8>,
    pax: Option<PaxExtendedHeader>,
}

fn fits_ustar_name_prefix(path: &str) -> bool {
    if path.len() <= 100 {
        return true;
    }
    path.match_indices('/').any(|(index, _)| {
        let (prefix, rest) = path.split_at(index);
        !prefix.is_empty() && prefix.len() <= 155 && rest.len() > 1 && rest.len() <= 101
    })
}

fn parse_pax_records(
    payload: &[u8],
    label: &str,
    header_offset: usize,
) -> BTreeMap<String, String> {
    assert!(
        !payload.is_empty(),
        "{label}: PAX extended header at offset {header_offset} must not be empty"
    );
    let mut records = BTreeMap::new();
    let mut pos = 0usize;
    while pos < payload.len() {
        let rest = &payload[pos..];
        let space = rest.iter().position(|&b| b == b' ').unwrap_or_else(|| {
            panic!(
                "{label}: PAX record at offset {header_offset}+{pos} missing length separator space: {:?}",
                String::from_utf8_lossy(rest)
            )
        });
        let len_text = std::str::from_utf8(&rest[..space]).unwrap_or_else(|err| {
            panic!("{label}: PAX record length at offset {header_offset}+{pos} is not UTF-8: {err}")
        });
        assert!(
            !len_text.is_empty()
                && len_text.bytes().all(|b| b.is_ascii_digit())
                && !len_text.starts_with('0'),
            "{label}: invalid PAX record length {len_text:?} at offset {header_offset}+{pos}"
        );
        let record_len: usize = len_text.parse().unwrap_or_else(|err| {
            panic!(
                "{label}: unparseable PAX record length {len_text:?} at offset {header_offset}+{pos}: {err}"
            )
        });
        assert!(
            record_len > space + 2 && pos + record_len <= payload.len(),
            "{label}: PAX record length {record_len} out of bounds at offset {header_offset}+{pos} (payload len {})",
            payload.len()
        );
        let record = &rest[..record_len];
        assert_eq!(
            record[record_len - 1],
            b'\n',
            "{label}: PAX record at offset {header_offset}+{pos} must end with newline: {:?}",
            String::from_utf8_lossy(record)
        );
        let body = &record[space + 1..record_len - 1];
        let eq = body.iter().position(|&b| b == b'=').unwrap_or_else(|| {
            panic!(
                "{label}: PAX record at offset {header_offset}+{pos} missing '=': {:?}",
                String::from_utf8_lossy(body)
            )
        });
        let keyword = std::str::from_utf8(&body[..eq]).unwrap_or_else(|err| {
            panic!("{label}: PAX keyword at offset {header_offset}+{pos} is not UTF-8: {err}")
        });
        assert!(
            !keyword.is_empty(),
            "{label}: PAX keyword at offset {header_offset}+{pos} must not be empty"
        );
        let value = std::str::from_utf8(&body[eq + 1..]).unwrap_or_else(|err| {
            panic!(
                "{label}: PAX value for {keyword:?} at offset {header_offset}+{pos} is not UTF-8: {err}"
            )
        });
        records.insert(keyword.to_owned(), value.to_owned());
        pos += record_len;
    }
    records
}

fn parse_tar_octal_strict(field: &[u8], label: &str, field_name: &str) -> u64 {
    assert!(
        field.first().is_none_or(|b| b & 0x80 == 0),
        "{label}: ustar {field_name} field must be ASCII octal, not base-256: {field:?}"
    );
    let text = std::str::from_utf8(field)
        .unwrap_or_else(|err| panic!("{label}: ustar {field_name} is not UTF-8: {err}"))
        .trim_matches(|c: char| c == '\0' || c == ' ');
    assert!(
        !text.is_empty(),
        "{label}: ustar {field_name} field must not be empty: {field:?}"
    );
    u64::from_str_radix(text, 8).unwrap_or_else(|err| {
        panic!("{label}: ustar {field_name} field {text:?} is not valid octal: {err}")
    })
}

fn parse_tar_cstr(field: &[u8]) -> String {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

fn parse_ustar_archive(tar_bytes: &[u8], label: &str) -> Vec<UstarEntry> {
    assert!(
        tar_bytes.len() >= 1024,
        "{label}: vendor.tar must be at least 1024 bytes (ustar EOF blocks), got {}",
        tar_bytes.len()
    );
    assert!(
        tar_bytes.len().is_multiple_of(512),
        "{label}: vendor.tar length must be a multiple of 512 bytes, got {}",
        tar_bytes.len()
    );
    assert!(
        !(tar_bytes[0] == 0x1f && tar_bytes[1] == 0x8b),
        "{label}: vendor.tar must be uncompressed tar, not gzip"
    );
    assert!(
        tar_bytes[..4] != [0x28, 0xb5, 0x2f, 0xfd],
        "{label}: vendor.tar must be uncompressed tar, not zstd"
    );

    let mut entries = Vec::new();
    let mut pending_pax: Option<PaxExtendedHeader> = None;
    let mut offset = 0usize;
    let mut saw_eof = false;
    while offset + 512 <= tar_bytes.len() {
        let header_offset = offset;
        let header = &tar_bytes[offset..offset + 512];
        offset += 512;
        if header.iter().all(|&b| b == 0) {
            assert!(
                pending_pax.is_none(),
                "{label}: dangling PAX extended header before EOF at offset {header_offset}"
            );
            assert!(
                offset + 512 <= tar_bytes.len()
                    && tar_bytes[offset..offset + 512].iter().all(|&b| b == 0),
                "{label}: vendor.tar must terminate with two consecutive 512-byte zero blocks"
            );
            assert!(
                tar_bytes[offset + 512..].iter().all(|&b| b == 0),
                "{label}: unexpected non-zero trailing bytes after EOF blocks in vendor.tar"
            );
            saw_eof = true;
            break;
        }

        let recorded_chksum = parse_tar_octal_strict(&header[148..156], label, "chksum");
        let computed_chksum: u64 = header[..148].iter().map(|&b| u64::from(b)).sum::<u64>()
            + 8 * u64::from(b' ')
            + header[156..].iter().map(|&b| u64::from(b)).sum::<u64>();
        assert_eq!(
            recorded_chksum, computed_chksum,
            "{label}: invalid ustar header checksum at offset {header_offset}"
        );

        assert_eq!(
            &header[257..263],
            b"ustar\0",
            "{label}: header at offset {header_offset} must carry POSIX ustar magic"
        );
        assert_eq!(
            &header[263..265],
            b"00",
            "{label}: header at offset {header_offset} must carry POSIX ustar version \"00\""
        );

        let name_field = parse_tar_cstr(&header[0..100]);
        let prefix_field = parse_tar_cstr(&header[345..500]);
        let header_path = if prefix_field.is_empty() {
            name_field.clone()
        } else {
            format!("{prefix_field}/{name_field}")
        };
        assert!(
            !header_path.is_empty(),
            "{label}: ustar entry at offset {header_offset} has empty path"
        );

        let mode = parse_tar_octal_strict(&header[100..108], label, "mode") as u32;
        let uid = parse_tar_octal_strict(&header[108..116], label, "uid");
        let gid = parse_tar_octal_strict(&header[116..124], label, "gid");
        let size = parse_tar_octal_strict(&header[124..136], label, "size") as usize;
        let mtime = parse_tar_octal_strict(&header[136..148], label, "mtime");
        let typeflag = header[156];
        let linkname = parse_tar_cstr(&header[157..257]);
        let uname = parse_tar_cstr(&header[265..297]);
        let gname = parse_tar_cstr(&header[297..329]);

        assert!(
            linkname.is_empty(),
            "{label}: ustar entry {header_path:?} must not set linkname ({linkname:?})"
        );

        let data_blocks = size.div_ceil(512) * 512;
        assert!(
            offset + data_blocks <= tar_bytes.len(),
            "{label}: truncated ustar data for entry {header_path:?} (need {data_blocks} bytes)"
        );
        let contents = tar_bytes[offset..offset + size].to_vec();
        assert!(
            tar_bytes[offset + size..offset + data_blocks]
                .iter()
                .all(|&b| b == 0),
            "{label}: non-zero padding bytes after data of ustar entry {header_path:?}"
        );
        offset += data_blocks;

        if typeflag == b'x' {
            assert!(
                pending_pax.is_none(),
                "{label}: consecutive PAX extended headers at offset {header_offset} without a regular entry"
            );
            assert!(
                size > 0,
                "{label}: PAX extended header at offset {header_offset} must have non-empty payload"
            );
            let records = parse_pax_records(&contents, label, header_offset);
            let pax_path = records.get("path").cloned().unwrap_or_else(|| {
                panic!(
                    "{label}: PAX extended header at offset {header_offset} must contain a `path` record, got {records:?}"
                )
            });
            assert!(
                !pax_path.is_empty(),
                "{label}: PAX `path` record at offset {header_offset} must not be empty"
            );
            pending_pax = Some(PaxExtendedHeader {
                name: header_path,
                mode,
                uid,
                gid,
                mtime,
                uname,
                gname,
                path: pax_path,
            });
            continue;
        }

        let pax = pending_pax.take();
        let path = pax
            .as_ref()
            .map_or_else(|| header_path.clone(), |header| header.path.clone());
        let kind = match typeflag {
            b'0' | 0 => UstarKind::File,
            b'5' => {
                assert_eq!(
                    size, 0,
                    "{label}: directory ustar entry {path:?} must have size 0, got {size}"
                );
                UstarKind::Dir
            }
            other => {
                panic!(
                    "{label}: ustar entry {path:?} has disallowed typeflag {other:#x} \
                     (only regular files, directories, and PAX extended headers are allowed)"
                );
            }
        };

        entries.push(UstarEntry {
            path,
            name_field,
            prefix_field,
            mode,
            uid,
            gid,
            mtime,
            uname,
            gname,
            kind,
            contents,
            pax,
        });
    }

    assert!(
        saw_eof,
        "{label}: vendor.tar must end with two 512-byte zero blocks"
    );
    entries
}

fn strip_entry_path(raw: &str, strip_components: u64, label: &str) -> String {
    let trimmed = raw.trim_start_matches("./");
    if strip_components == 0 {
        trimmed.to_owned()
    } else {
        assert_eq!(
            strip_components, 1,
            "{label}: expected strip-components 0 or 1, got {strip_components}"
        );
        match trimmed.split_once('/') {
            Some((_, rest)) => rest.to_owned(),
            None => String::new(),
        }
    }
}

fn assert_vendor_tar_matches_tree(
    tar_path: &Path,
    tar_bytes: &[u8],
    expected_files: &[VendorCrateFile],
    strip_components: u64,
    label: &str,
) {
    let entries = parse_ustar_archive(tar_bytes, label);
    assert!(
        !entries.is_empty(),
        "{label}: vendor.tar must not contain zero entries"
    );

    // 1. Entries are strictly sorted by path with no duplicates.
    let all_paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
    assert!(
        all_paths.windows(2).all(|w| w[0] < w[1]),
        "{label}: vendor.tar entries must be strictly sorted by path: {all_paths:?}"
    );

    // 2. Every entry has deterministic metadata: mtime 0, uid/gid 0, empty uname/gname,
    //    clean relative path, and valid ustar prefix splitting when > 100 bytes.
    for entry in &entries {
        assert_eq!(entry.uid, 0, "{label}: {} must fix uid = 0", entry.path);
        assert_eq!(entry.gid, 0, "{label}: {} must fix gid = 0", entry.path);
        assert!(
            entry.uname.is_empty(),
            "{label}: {} must leave uname empty, got {:?}",
            entry.path,
            entry.uname
        );
        assert!(
            entry.gname.is_empty(),
            "{label}: {} must leave gname empty, got {:?}",
            entry.path,
            entry.gname
        );
        assert_eq!(entry.mtime, 0, "{label}: {} must fix mtime = 0", entry.path);
        assert!(
            !entry.path.starts_with('/')
                && !entry.path.contains("..")
                && !entry.path.contains(".bundle-")
                && !entry.path.contains('\\'),
            "{label}: tar entry path must be clean and relative: {:?}",
            entry.path
        );
        if let Some(pax) = &entry.pax {
            assert!(
                !pax.name.is_empty()
                    && !pax.name.starts_with('/')
                    && !pax.name.contains("..")
                    && !pax.name.contains(".bundle-")
                    && !pax.name.contains('\\'),
                "{label}: PAX header name for {} must be clean and relative: {:?}",
                entry.path,
                pax.name
            );
            assert_eq!(
                pax.mode, 0o644,
                "{label}: PAX header for {} must have mode 0644, got {:04o}",
                entry.path, pax.mode
            );
            assert_eq!(
                pax.uid, 0,
                "{label}: PAX header for {} must fix uid = 0",
                entry.path
            );
            assert_eq!(
                pax.gid, 0,
                "{label}: PAX header for {} must fix gid = 0",
                entry.path
            );
            assert_eq!(
                pax.mtime, 0,
                "{label}: PAX header for {} must fix mtime = 0",
                entry.path
            );
            assert!(
                pax.uname.is_empty(),
                "{label}: PAX header for {} must leave uname empty, got {:?}",
                entry.path,
                pax.uname
            );
            assert!(
                pax.gname.is_empty(),
                "{label}: PAX header for {} must leave gname empty, got {:?}",
                entry.path,
                pax.gname
            );
            assert_eq!(
                pax.path, entry.path,
                "{label}: PAX path record must match resolved entry path"
            );
        }
        if !fits_ustar_name_prefix(&entry.path) {
            assert!(
                entry.pax.is_some(),
                "{label}: path {:?} does not fit ustar and must carry a PAX extended header",
                entry.path
            );
            assert!(
                !entry.name_field.is_empty()
                    && entry.name_field.len() <= 100
                    && entry.prefix_field.len() <= 155,
                "{label}: PAX entry {:?} must carry a valid fallback ustar header (prefix={:?}, name={:?})",
                entry.path,
                entry.prefix_field,
                entry.name_field
            );
        } else if entry.path.len() > 100 {
            assert!(
                entry.pax.is_none()
                    && !entry.prefix_field.is_empty()
                    && entry.prefix_field.len() <= 155
                    && entry.name_field.len() <= 100,
                "{label}: long path {:?} must split across ustar prefix/name (prefix={:?}, name={:?}, pax={:?})",
                entry.path,
                entry.prefix_field,
                entry.name_field,
                entry.pax
            );
        } else {
            assert!(
                entry.pax.is_none(),
                "{label}: short path {:?} fits ustar name and should not need a PAX header",
                entry.path
            );
        }
        if entry.kind == UstarKind::Dir {
            assert_eq!(
                entry.mode, 0o755,
                "{label}: directory {} must have mode 0755, got {:04o}",
                entry.path, entry.mode
            );
        }
    }

    // 3. Expected directories match emitted directory entries (mode 0755).
    let mut expected_dirs_set = BTreeSet::new();
    for spec in expected_files {
        let mut current = Path::new(spec.rel_path).parent();
        while let Some(dir) = current {
            let text = dir.to_string_lossy().replace('\\', "/");
            if text.is_empty() {
                break;
            }
            expected_dirs_set.insert(text);
            current = dir.parent();
        }
    }
    let expected_dirs: Vec<String> = expected_dirs_set.into_iter().collect();
    let actual_dirs: Vec<String> = entries
        .iter()
        .filter(|e| e.kind == UstarKind::Dir)
        .filter_map(|e| {
            let stripped = strip_entry_path(&e.path, strip_components, label);
            let normalized = stripped.trim_end_matches('/');
            (!normalized.is_empty()).then(|| normalized.to_owned())
        })
        .collect();
    assert_eq!(
        actual_dirs, expected_dirs,
        "{label}: directory entries in vendor.tar must match vendor tree directories in sorted order"
    );

    // 4. Regular files match expected tree in sorted order, mode (0644 / 0755), and exact contents.
    let mut expected_sorted: Vec<&VendorCrateFile> = expected_files.iter().collect();
    expected_sorted.sort_by_key(|f| f.rel_path);
    let file_entries: Vec<&UstarEntry> = entries
        .iter()
        .filter(|e| e.kind == UstarKind::File)
        .collect();
    assert_eq!(
        file_entries.len(),
        expected_sorted.len(),
        "{label}: vendor.tar file count mismatch: got {:?}",
        file_entries.iter().map(|e| &e.path).collect::<Vec<_>>()
    );
    for (entry, expected) in file_entries.iter().zip(&expected_sorted) {
        let normalized = strip_entry_path(&entry.path, strip_components, label);
        assert_eq!(
            normalized, expected.rel_path,
            "{label}: file path/order mismatch in vendor.tar"
        );
        let expected_mode = if cfg!(unix) && expected.executable {
            0o755
        } else {
            0o644
        };
        assert_eq!(
            entry.mode, expected_mode,
            "{label}: file {} mode must be {:04o}, got {:04o}",
            entry.path, expected_mode, entry.mode
        );
        assert_eq!(
            entry.contents.as_slice(),
            expected.contents,
            "{label}: file {} contents mismatch in vendor.tar",
            entry.path
        );
    }

    // 5. Extra sanity check with system `tar -tvf` and `tar -tf` when installed on PATH.
    assert_system_tar_lists_archive_if_present(
        tar_path,
        &expected_sorted,
        &expected_dirs,
        strip_components,
        label,
    );
}

fn assert_system_tar_lists_archive_if_present(
    tar_path: &Path,
    expected_files: &[&VendorCrateFile],
    expected_dirs: &[String],
    strip_components: u64,
    label: &str,
) {
    let Some(tar_bin) = find_on_path("tar") else {
        return;
    };
    let output = Command::new(&tar_bin)
        .args(["-tvf"])
        .arg(tar_path)
        .output()
        .unwrap_or_else(|err| panic!("{label}: failed to execute system tar -tvf: {err}"));
    assert!(
        output.status.success(),
        "{label}: system `tar -tvf` rejected vendor.tar:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let listing = String::from_utf8_lossy(&output.stdout);
    for spec in expected_files {
        assert!(
            listing.contains(spec.rel_path),
            "{label}: system `tar -tvf` listing missing {:?}:\n{listing}",
            spec.rel_path
        );
    }

    let tf_output = Command::new(&tar_bin)
        .args(["-tf"])
        .arg(tar_path)
        .output()
        .unwrap_or_else(|err| panic!("{label}: failed to execute system tar -tf: {err}"));
    assert!(
        tf_output.status.success(),
        "{label}: system `tar -tf` rejected vendor.tar:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&tf_output.stdout),
        String::from_utf8_lossy(&tf_output.stderr),
    );
    let tf_listing = String::from_utf8_lossy(&tf_output.stdout);
    let tf_entries: BTreeSet<String> = tf_listing
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| strip_entry_path(line, strip_components, label))
        .collect();
    for spec in expected_files {
        assert!(
            tf_entries.contains(spec.rel_path),
            "{label}: system `tar -tf` listing missing full file path {:?}:\n{tf_listing}",
            spec.rel_path
        );
    }
    let tf_dirs: BTreeSet<String> = tf_entries
        .iter()
        .filter(|entry| entry.ends_with('/'))
        .map(|entry| entry.trim_end_matches('/').to_owned())
        .filter(|entry| !entry.is_empty())
        .collect();
    for dir in expected_dirs {
        assert!(
            tf_dirs.contains(dir),
            "{label}: system `tar -tf` listing missing full directory path {:?}:\n{tf_listing}",
            dir
        );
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

struct ExpectedVendor<'a> {
    archive_name: &'a str,
    archive_sha256: &'a str,
}

struct ExpectedManifest<'a> {
    id: &'a str,
    command: &'a str,
    package: &'a str,
    binary: &'a str,
    network: bool,
    has_file_types: bool,
    has_metainfo: bool,
    vendored: Option<ExpectedVendor<'a>>,
}

fn assert_manifest_structure(raw: &str, expected: &ExpectedManifest<'_>) {
    assert!(
        !raw.contains("cargo-sources.json"),
        "manifest must never reference cargo-sources.json:\n{raw}"
    );
    assert!(
        !raw.contains("flatpak-cargo-generator"),
        "manifest must never reference flatpak-cargo-generator:\n{raw}"
    );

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

    // 5. Installs the staged share/ metadata under /app/share and never installs
    //    any icon larger than 512x512 (Flatpak `validate-icon` rejects >512px).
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
    assert_build_commands_install_no_oversized_icons(raw, None, expected.id, "manifest");

    // 6. Sources include the application git source, staged share dir, and (when
    //    vendored) the vendor archive with its SHA-256 + cargo-config.toml file
    //    source. Never cargo-sources.json.
    let sources = app_module["sources"]
        .as_array()
        .unwrap_or_else(|| panic!("module missing sources array:\n{raw}"));
    assert!(
        !sources
            .iter()
            .any(|s| s.as_str() == Some("cargo-sources.json")),
        "module sources must not include \"cargo-sources.json\":\n{raw}"
    );
    assert!(
        sources.iter().any(|s| s
            .as_object()
            .is_some_and(|obj| obj.get("type").and_then(Value::as_str) == Some("git"))),
        "module sources must include the application git source entry:\n{raw}"
    );

    let cargo_home_subdir = env_cargo_home.and_then(|v| {
        v.strip_prefix("/run/build/application/")
            .filter(|s| !s.is_empty())
    });

    match &expected.vendored {
        Some(vendor) => {
            let archive_source = sources
                .iter()
                .filter_map(Value::as_object)
                .find(|obj| {
                    obj.get("type").and_then(Value::as_str) == Some("archive")
                        && obj.get("dest").and_then(Value::as_str) == Some("vendor")
                })
                .unwrap_or_else(|| {
                    panic!(
                        "module sources must include `type: archive` with `dest: vendor`:\n{raw}"
                    )
                });
            assert_eq!(
                archive_source.get("path").and_then(Value::as_str),
                Some(vendor.archive_name),
                "vendor archive source must reference relative archive path {:?}:\n{raw}",
                vendor.archive_name
            );
            assert_eq!(
                archive_source.get("sha256").and_then(Value::as_str),
                Some(vendor.archive_sha256),
                "vendor archive source sha256 must match archive file digest:\n{raw}"
            );

            let config_source = sources
                .iter()
                .filter_map(Value::as_object)
                .find(|obj| {
                    obj.get("type").and_then(Value::as_str) == Some("file")
                        && obj.get("path").and_then(Value::as_str) == Some("cargo-config.toml")
                })
                .unwrap_or_else(|| {
                    panic!(
                        "module sources must include `type: file` for `cargo-config.toml`:\n{raw}"
                    )
                });
            assert_eq!(
                config_source.get("dest-filename").and_then(Value::as_str),
                Some("config.toml"),
                "cargo-config.toml file source must set `dest-filename: config.toml`:\n{raw}"
            );
            let config_dest = config_source.get("dest").and_then(Value::as_str);
            let valid_dest = config_dest == Some(".cargo")
                || (cargo_home_subdir.is_some() && config_dest == cargo_home_subdir);
            assert!(
                valid_dest,
                "cargo-config.toml file source must target `.cargo` or `$CARGO_HOME` ({cargo_home_subdir:?}), got {config_dest:?}:\n{raw}"
            );
        }
        None => {
            assert!(
                !sources.iter().filter_map(Value::as_object).any(|obj| {
                    obj.get("type").and_then(Value::as_str) == Some("archive")
                        && obj.get("dest").and_then(Value::as_str) == Some("vendor")
                }),
                "--manifest-only manifest must omit the not-yet-made vendor archive source:\n{raw}"
            );
            assert!(
                !sources.iter().filter_map(Value::as_object).any(|obj| {
                    obj.get("type").and_then(Value::as_str) == Some("file")
                        && obj.get("path").and_then(Value::as_str) == Some("cargo-config.toml")
                }),
                "--manifest-only manifest must omit the not-yet-made cargo-config.toml source:\n{raw}"
            );
        }
    }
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
fn flatpak_generates_manifest_staged_share_and_vendored_sources_on_any_host_without_building() {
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
        let host = host_with_cargo(temp.path(), host_os);
        let mut runner = FlatpakRunner::new(temp.path());

        let bundled = bundle_linux_flatpak(
            &flatpak_args(&config, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_or_else(|err| panic!("host {host_os} should succeed: {err}"));

        let (archive_path, archive_name) = assert_vendor_archive_name(&bundled, &out);
        assert_eq!(
            bundled,
            FlatpakBundled {
                manifest: out.join("org.yardtest.lab.json"),
                share: out.join("share"),
                sources: Some(archive_path.clone()),
            },
            "host {host_os}"
        );
        let mut expected_entries = vec![
            "cargo-config.toml".to_owned(),
            "org.yardtest.lab.json".to_owned(),
            "share".to_owned(),
            archive_name.clone(),
        ];
        expected_entries.sort();
        assert_eq!(
            entries(&out),
            expected_entries,
            "host {host_os}: only manifest, cargo-config.toml, vendor archive, and share stay (no cargo-sources.json, staging dir, or install.sh)"
        );
        assert!(!out.join("cargo-sources.json").exists());

        // No build, no stages check, no tar, no flatpak-cargo-generator.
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
            "host {host_os}: must not invoke system tar: {:?}",
            runner.programs()
        );
        assert!(
            !runner
                .commands()
                .iter()
                .any(|cmd| cmd.program.contains("flatpak-cargo-generator")),
            "host {host_os}: must never invoke flatpak-cargo-generator: {:?}",
            runner.commands()
        );

        assert_eq!(
            runner.vendor_inspections.len(),
            1,
            "host {host_os}: cargo vendor must run exactly once: {:?}",
            runner.commands()
        );
        let inspection = &runner.vendor_inspections[0];
        assert_vendor_command_contract(inspection, &out, host_os);
        assert_ne!(
            inspection.checkout_dir,
            xtask::repository(),
            "host {host_os}: cargo vendor must run against a pinned checkout, not the live working tree"
        );
        assert_eq!(
            inspection.lock_bytes.as_deref(),
            Some(head_lock.stdout.as_slice()),
            "host {host_os}: cargo vendor checkout must contain the pinned commit's Cargo.lock"
        );

        let archive_bytes = std::fs::read(&archive_path).unwrap();
        let archive_sha256 = sha256_hex(&archive_bytes);

        assert_cargo_config_valid(&out.join("cargo-config.toml"), &out, host_os);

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
                vendored: Some(ExpectedVendor {
                    archive_name: &archive_name,
                    archive_sha256: &archive_sha256,
                }),
            },
        );
        let manifest_json: Value = serde_json::from_str(&manifest_raw).unwrap();
        let strip_components = manifest_json["modules"][0]["sources"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_object)
            .find(|obj| {
                obj.get("type").and_then(Value::as_str) == Some("archive")
                    && obj.get("dest").and_then(Value::as_str) == Some("vendor")
            })
            .and_then(|obj| obj.get("strip-components").and_then(Value::as_u64))
            .unwrap_or(1);
        assert_vendor_tar_matches_tree(
            &archive_path,
            &archive_bytes,
            &runner.vendor_tree.files,
            strip_components,
            host_os,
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

        assert_flatpak_hicolor_icons(&bundled.share, "org.yardtest.lab", host_os);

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
    let host = host_with_cargo(temp.path(), "macos");
    let mut runner = FlatpakRunner::new(temp.path());

    let bundled = bundle_linux_flatpak(
        &flatpak_args(&config, &out),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();

    let (archive_path, archive_name) = assert_vendor_archive_name(&bundled, &out);
    let archive_sha256 = sha256_hex(&std::fs::read(&archive_path).unwrap());
    assert_cargo_config_valid(&out.join("cargo-config.toml"), &out, "minimal");
    assert!(!out.join("cargo-sources.json").exists());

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
            vendored: Some(ExpectedVendor {
                archive_name: &archive_name,
                archive_sha256: &archive_sha256,
            }),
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
        let host = host_with_cargo(temp.path(), "macos");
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
        assert!(
            !direct_raw.contains("cargo-sources.json")
                && !direct_raw.contains("flatpak-cargo-generator"),
            "{label}: pure flatpak_manifest must not mention cargo-sources.json or flatpak-cargo-generator:\n{direct_raw}"
        );
        let direct_json: Value = serde_json::from_str(&direct_raw).unwrap();
        assert_finish_args(&direct_json, expect_network, &direct_raw);
    }
}

#[test]
fn flatpak_manifest_only_writes_manifest_and_share_without_vendoring() {
    let _guard = trace_lock();
    for host_os in ["macos", "linux", "windows"] {
        let temp = tempdir();
        let out = temp.path().join("out");
        let config = under_test("plain");
        let args = LinuxArgs {
            manifest_only: true,
            ..flatpak_args(&config, &out)
        };
        // No cargo on PATH at all.
        let host = host_without_cargo(host_os, None);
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
            !runner.ran_cargo_vendor(),
            "manifest-only must not invoke cargo vendor: {:?}",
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
                vendored: None,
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
        &host_without_cargo("macos", None),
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
    let host = host_with_cargo(temp.path(), "macos");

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
        "two runs with the same input must produce byte-identical outputs (including vendor archive and cargo-config.toml)"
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
    let cargo_cfg = std::fs::read_to_string(out_a.join("cargo-config.toml")).unwrap();
    assert!(
        !cargo_cfg.contains("planted_out_alpha_1111")
            && !cargo_cfg.contains("planted_out_beta_2222")
            && !cargo_cfg.contains(".bundle-"),
        "cargo-config.toml must not embed --out or staging directory paths:\n{cargo_cfg}"
    );

    // Repeated direct calls must produce identical bytes and identical fixed key order.
    let target = yard_target();
    let full_product = yard_build_config::read(&config).unwrap();
    let min_product = synthetic_product("org.yardtest.min", false);

    let baseline = flatpak_manifest(&full_product, &target).unwrap();
    assert!(
        !baseline.contains("cargo-sources.json") && !baseline.contains("flatpak-cargo-generator"),
        "pure flatpak_manifest must not mention cargo-sources.json or flatpak-cargo-generator:\n{baseline}"
    );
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

/// Unit-level determinism and ustar format check through
/// `xtask::bundle_linux_flatpak`: packs the exact same small fake vendor tree
/// twice (regular files, an empty file, a multi-block file, an executable
/// script, nested subdirectories, and a >100-byte path requiring ustar
/// `prefix`), written in opposite file creation order and with mtimes
/// 100,000,000 seconds apart, and verifies that no `tar` command runs, both
/// `vendor.tar` archives are byte-identical, the manifest `sha256` equals the
/// file's digest, and every parsed 512-byte ustar header matches the expected
/// order, modes (0644/0755), mtime 0, uid/gid 0, empty uname/gname, and exact
/// contents (plus `tar -tvf` when installed).
#[test]
fn flatpak_vendor_archive_is_deterministic_across_file_order_and_mtimes() {
    let _guard = trace_lock();
    let temp = tempdir();
    let config = under_test("plain");
    let host = host_with_cargo(temp.path(), "macos");

    // 600 bytes (> 1 tar block) so multi-block payloads and zero-padding are verified.
    const MULTI_BLOCK_CONTENT: &[u8] = b"\
// Multi-block vendored source file for ustar archive verification.\n\
// Exercises ustar prefix splitting (>100-byte path) and >512-byte payload.\n\
pub const LINE_01: &str = \"0123456789abcdef0123456789abcdef0123456789abcdef\";\n\
pub const LINE_02: &str = \"0123456789abcdef0123456789abcdef0123456789abcdef\";\n\
pub const LINE_03: &str = \"0123456789abcdef0123456789abcdef0123456789abcdef\";\n\
pub const LINE_04: &str = \"0123456789abcdef0123456789abcdef0123456789abcdef\";\n\
pub const LINE_05: &str = \"0123456789abcdef0123456789abcdef0123456789abcdef\";\n\
pub const LINE_06: &str = \"0123456789abcdef0123456789abcdef0123456789abcdef\";\n\
pub const LINE_07: &str = \"0123456789abcdef0123456789abcdef0123456789abcdef\";\n\
";
    assert!(MULTI_BLOCK_CONTENT.len() > 512);

    const LONG_USTAR_PATH: &str = "zeta-1.0.0/long_segment_alpha_0123456789/long_segment_beta_0123456789/long_segment_gamma_0123456789/ustar_prefix_file.rs";
    assert!(LONG_USTAR_PATH.len() > 100);

    let forward_files = vec![
        VendorCrateFile {
            rel_path: "alpha-0.1.0/.cargo-checksum.json",
            contents: br#"{"files":{"Cargo.toml":"111","src/lib.rs":"222"},"package":"333"}"#,
            executable: false,
        },
        VendorCrateFile {
            rel_path: "alpha-0.1.0/Cargo.toml",
            contents: b"[package]\nname = \"alpha\"\nversion = \"0.1.0\"\n",
            executable: false,
        },
        VendorCrateFile {
            rel_path: "alpha-0.1.0/empty.txt",
            contents: b"",
            executable: false,
        },
        VendorCrateFile {
            rel_path: "alpha-0.1.0/src/lib.rs",
            contents: b"pub fn a() {}\n",
            executable: false,
        },
        VendorCrateFile {
            rel_path: "beta-0.2.0/Cargo.toml",
            contents: b"[package]\nname = \"beta\"\nversion = \"0.2.0\"\n",
            executable: false,
        },
        VendorCrateFile {
            rel_path: "beta-0.2.0/scripts/gen.sh",
            contents: b"#!/bin/sh\necho ok\n",
            executable: true,
        },
        VendorCrateFile {
            rel_path: "zeta-1.0.0/.cargo-checksum.json",
            contents: br#"{"files":{"Cargo.toml":"444"},"package":null}"#,
            executable: false,
        },
        VendorCrateFile {
            rel_path: "zeta-1.0.0/Cargo.toml",
            contents: b"[package]\nname = \"zeta\"\nversion = \"1.0.0\"\n",
            executable: false,
        },
        VendorCrateFile {
            rel_path: LONG_USTAR_PATH,
            contents: MULTI_BLOCK_CONTENT,
            executable: false,
        },
    ];
    let mut reverse_files = forward_files.clone();
    reverse_files.reverse();

    const MTIME_A: u64 = 1_700_000_000;
    const MTIME_B: u64 = 1_800_000_000;

    let out_a = temp.path().join("det-out-a");
    let mut runner_a = FlatpakRunner::new(temp.path());
    runner_a.vendor_tree = VendorTreeSpec {
        files: forward_files.clone(),
        #[cfg(unix)]
        symlinks: Vec::new(),
        mtime_secs: MTIME_A,
    };
    let bundled_a = bundle_linux_flatpak(
        &flatpak_args(&config, &out_a),
        &host,
        &Interrupt::default(),
        &mut runner_a,
    )
    .expect("first determinism run must succeed");
    assert!(
        !runner_a.programs().contains(&"tar"),
        "must not invoke system tar: {:?}",
        runner_a.programs()
    );

    let out_b = temp.path().join("det-out-b");
    let mut runner_b = FlatpakRunner::new(temp.path());
    runner_b.vendor_tree = VendorTreeSpec {
        files: reverse_files,
        #[cfg(unix)]
        symlinks: Vec::new(),
        mtime_secs: MTIME_B,
    };
    let bundled_b = bundle_linux_flatpak(
        &flatpak_args(&config, &out_b),
        &host,
        &Interrupt::default(),
        &mut runner_b,
    )
    .expect("second determinism run must succeed");
    assert!(
        !runner_b.programs().contains(&"tar"),
        "must not invoke system tar: {:?}",
        runner_b.programs()
    );

    let (archive_a, name_a) = assert_vendor_archive_name(&bundled_a, &out_a);
    let (archive_b, name_b) = assert_vendor_archive_name(&bundled_b, &out_b);
    assert_eq!(name_a, "vendor.tar");
    assert_eq!(name_a, name_b);

    let bytes_a = std::fs::read(&archive_a).unwrap();
    let bytes_b = std::fs::read(&archive_b).unwrap();
    assert_eq!(
        bytes_a, bytes_b,
        "packing the same vendor tree in reverse order with different mtimes must yield byte-identical vendor.tar archives"
    );

    let digest = sha256_hex(&bytes_a);
    let manifest_raw = std::fs::read_to_string(&bundled_a.manifest).unwrap();
    let manifest: Value = serde_json::from_str(&manifest_raw).unwrap();
    let archive_source = manifest["modules"][0]["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_object)
        .find(|obj| {
            obj.get("type").and_then(Value::as_str) == Some("archive")
                && obj.get("dest").and_then(Value::as_str) == Some("vendor")
        })
        .expect("manifest must contain vendor archive source");
    assert_eq!(
        archive_source.get("path").and_then(Value::as_str),
        Some("vendor.tar")
    );
    assert_eq!(
        archive_source.get("sha256").and_then(Value::as_str),
        Some(digest.as_str())
    );

    let strip_components = archive_source
        .get("strip-components")
        .and_then(Value::as_u64)
        .unwrap_or(1);
    assert_vendor_tar_matches_tree(
        &archive_a,
        &bytes_a,
        &forward_files,
        strip_components,
        "determinism",
    );
}

#[cfg(unix)]
#[test]
fn symlink_in_vendor_tree_fails_before_writing_anything_to_out() {
    let _guard = trace_lock();
    let config = under_test("plain");

    for (label, symlink) in [
        (
            "file-symlink",
            VendorSymlink {
                rel_path: "alpha-0.1.0/linked.rs",
                target: "Cargo.toml",
            },
        ),
        (
            "dir-symlink",
            VendorSymlink {
                rel_path: "alpha-0.1.0/linked-dir",
                target: "src",
            },
        ),
    ] {
        let temp = tempdir();
        let host = host_with_cargo(temp.path(), "macos");

        // 1. Non-existent --out must not be created.
        let absent_out = temp.path().join("out-absent");
        let mut runner = FlatpakRunner::new(temp.path());
        runner.vendor_tree.symlinks.push(symlink.clone());
        let err = bundle_linux_flatpak(
            &flatpak_args(&config, &absent_out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .expect_err(&format!("{label}: symlink in vendor tree must fail"));
        assert_eq!(err.step, "sources", "{label}: {err:?}");
        assert!(!err.is_refusal(), "{label}: {err:?}");
        assert!(
            !absent_out.exists(),
            "{label}: symlink failure must not create --out"
        );

        // 2. Pre-existing --out must stay byte-for-byte untouched with no leftover staging dir.
        let existing_out = temp.path().join("out-existing");
        populate_previous_flatpak_out(&existing_out);
        let before = dir_snapshot(&existing_out);
        let mut runner = FlatpakRunner::new(temp.path());
        runner.vendor_tree.symlinks.push(symlink);
        let err = bundle_linux_flatpak(
            &flatpak_args(&config, &existing_out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .expect_err(&format!(
            "{label}: symlink in vendor tree must fail with existing --out"
        ));
        assert_eq!(err.step, "sources", "{label}: {err:?}");
        assert!(!err.is_refusal(), "{label}: {err:?}");
        assert_eq!(
            dir_snapshot(&existing_out),
            before,
            "{label}: symlink failure must leave existing --out untouched"
        );
        assert_eq!(
            entries(&existing_out),
            PREVIOUS_OUT_ENTRIES,
            "{label}: no leftover staging dir in --out"
        );
    }
}

#[test]
fn overlong_vendor_paths_are_accepted_through_pax_extended_headers() {
    let _guard = trace_lock();
    let temp = tempdir();
    let config = under_test("plain");
    let host = host_with_cargo(temp.path(), "macos");

    // 317-byte nested path exceeds ustar's 100+155 byte total limit (and its
    // deeply nested parent directories also require PAX extended headers).
    const OVER_300_BYTE_PATH: &str = "deep-crate-1.2.3/\
        segment_one_0123456789_0123456789_0123456789/\
        segment_two_0123456789_0123456789_0123456789/\
        segment_three_0123456789_0123456789_0123456789/\
        segment_four_0123456789_0123456789_0123456789/\
        segment_five_0123456789_0123456789_0123456789/\
        segment_six_0123456789_0123456789_0123456789/\
        deep_nested_source_file.rs";
    const OVER_300_CONTENTS: &[u8] = b"\
// Vendored source file at a 300+ byte path stored via a PAX extended header.\n\
pub const DEEP_MARKER: &str = \"yard-39-pax-over-300-bytes\";\n\
";
    assert!(OVER_300_BYTE_PATH.len() > 300);
    assert!(!fits_ustar_name_prefix(OVER_300_BYTE_PATH));

    // 109-byte final path segment cannot be split at a `/` into ustar's
    // 100-byte `name` field even though the total path is <= 255 bytes.
    const OVERLONG_LEAF_PATH: &str = "alpha-0.1.0/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.txt";
    const OVERLONG_LEAF_CONTENTS: &[u8] = b"overlong leaf segment stored via pax\n";
    assert!(OVERLONG_LEAF_PATH.len() <= 255);
    assert!(OVERLONG_LEAF_PATH.rsplit('/').next().unwrap().len() > 100);
    assert!(!fits_ustar_name_prefix(OVERLONG_LEAF_PATH));

    // 169-byte path whose only `/` leaves a 162-byte prefix (> 155) cannot be
    // split at a `/` within ustar limits; its parent directory also needs PAX.
    const UNSPLITTABLE_PREFIX_PATH: &str = "gamma-0.3.0_gggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggg/run.sh";
    const UNSPLITTABLE_PREFIX_CONTENTS: &[u8] = b"#!/bin/sh\necho unsplittable-prefix-pax\n";
    assert!(UNSPLITTABLE_PREFIX_PATH.len() <= 255);
    assert!(UNSPLITTABLE_PREFIX_PATH.split_once('/').unwrap().0.len() > 155);
    assert!(!fits_ustar_name_prefix(UNSPLITTABLE_PREFIX_PATH));

    // Path > 100 bytes that still fits ustar prefix/name splitting without PAX.
    const USTAR_PREFIX_PATH: &str = "zeta-1.0.0/prefix_part_alpha_0123456789/prefix_part_beta_0123456789/prefix_part_gamma_0123456789/ustar_fits.rs";
    const USTAR_PREFIX_CONTENTS: &[u8] = b"pub fn ustar_prefix_only() {}\n";
    assert!(USTAR_PREFIX_PATH.len() > 100);
    assert!(fits_ustar_name_prefix(USTAR_PREFIX_PATH));

    let mut forward_files = VendorTreeSpec::default_tree().files;
    forward_files.extend([
        VendorCrateFile {
            rel_path: OVER_300_BYTE_PATH,
            contents: OVER_300_CONTENTS,
            executable: false,
        },
        VendorCrateFile {
            rel_path: OVERLONG_LEAF_PATH,
            contents: OVERLONG_LEAF_CONTENTS,
            executable: false,
        },
        VendorCrateFile {
            rel_path: UNSPLITTABLE_PREFIX_PATH,
            contents: UNSPLITTABLE_PREFIX_CONTENTS,
            executable: true,
        },
        VendorCrateFile {
            rel_path: USTAR_PREFIX_PATH,
            contents: USTAR_PREFIX_CONTENTS,
            executable: false,
        },
    ]);
    let mut reverse_files = forward_files.clone();
    reverse_files.reverse();

    let out_a = temp.path().join("pax-out-a");
    let mut runner_a = FlatpakRunner::new(temp.path());
    runner_a.vendor_tree = VendorTreeSpec {
        files: forward_files.clone(),
        #[cfg(unix)]
        symlinks: Vec::new(),
        mtime_secs: 1_700_000_000,
    };
    let bundled_a = bundle_linux_flatpak(
        &flatpak_args(&config, &out_a),
        &host,
        &Interrupt::default(),
        &mut runner_a,
    )
    .expect("overlong vendor paths must be accepted via PAX extended headers");
    assert!(
        !runner_a.programs().contains(&"tar"),
        "must not invoke system tar: {:?}",
        runner_a.programs()
    );

    let out_b = temp.path().join("pax-out-b");
    let mut runner_b = FlatpakRunner::new(temp.path());
    runner_b.vendor_tree = VendorTreeSpec {
        files: reverse_files,
        #[cfg(unix)]
        symlinks: Vec::new(),
        mtime_secs: 1_800_000_000,
    };
    let bundled_b = bundle_linux_flatpak(
        &flatpak_args(&config, &out_b),
        &host,
        &Interrupt::default(),
        &mut runner_b,
    )
    .expect("second PAX run in reverse order with different mtimes must succeed");
    assert!(
        !runner_b.programs().contains(&"tar"),
        "must not invoke system tar: {:?}",
        runner_b.programs()
    );

    let (archive_a, _) = assert_vendor_archive_name(&bundled_a, &out_a);
    let (archive_b, _) = assert_vendor_archive_name(&bundled_b, &out_b);
    let bytes_a = std::fs::read(&archive_a).unwrap();
    let bytes_b = std::fs::read(&archive_b).unwrap();
    assert_eq!(
        bytes_a, bytes_b,
        "PAX-encoded vendor.tar must remain byte-identical across runs with opposite order and different mtimes"
    );
    assert_eq!(
        dir_snapshot(&out_a),
        dir_snapshot(&out_b),
        "all published Flatpak outputs with PAX paths must remain byte-identical across runs"
    );

    let digest = sha256_hex(&bytes_a);
    let manifest_raw = std::fs::read_to_string(&bundled_a.manifest).unwrap();
    let manifest: Value = serde_json::from_str(&manifest_raw).unwrap();
    let archive_source = manifest["modules"][0]["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_object)
        .find(|obj| {
            obj.get("type").and_then(Value::as_str) == Some("archive")
                && obj.get("dest").and_then(Value::as_str) == Some("vendor")
        })
        .expect("manifest must contain vendor archive source");
    assert_eq!(
        archive_source.get("sha256").and_then(Value::as_str),
        Some(digest.as_str())
    );
    let strip_components = archive_source
        .get("strip-components")
        .and_then(Value::as_u64)
        .unwrap_or(1);

    assert_vendor_tar_matches_tree(
        &archive_a,
        &bytes_a,
        &forward_files,
        strip_components,
        "pax-long-paths",
    );

    let parsed = parse_ustar_archive(&bytes_a, "pax-long-paths");
    for (expected_path, expected_contents) in [
        (OVER_300_BYTE_PATH, OVER_300_CONTENTS),
        (OVERLONG_LEAF_PATH, OVERLONG_LEAF_CONTENTS),
        (UNSPLITTABLE_PREFIX_PATH, UNSPLITTABLE_PREFIX_CONTENTS),
    ] {
        let entry = parsed
            .iter()
            .find(|e| {
                e.kind == UstarKind::File
                    && strip_entry_path(&e.path, strip_components, "pax-long-paths")
                        == expected_path
            })
            .unwrap_or_else(|| panic!("missing PAX file entry {expected_path:?} in vendor.tar"));
        assert!(
            entry.pax.is_some(),
            "file {expected_path:?} must be stored through a PAX extended header"
        );
        assert_eq!(
            entry.contents.as_slice(),
            expected_contents,
            "file {expected_path:?} contents must read back identically"
        );
    }

    let deep_parent = Path::new(OVER_300_BYTE_PATH)
        .parent()
        .unwrap()
        .to_str()
        .unwrap();
    let unsplittable_parent = Path::new(UNSPLITTABLE_PREFIX_PATH)
        .parent()
        .unwrap()
        .to_str()
        .unwrap();
    for expected_dir in [deep_parent, unsplittable_parent] {
        let dir_entry = parsed
            .iter()
            .find(|e| {
                e.kind == UstarKind::Dir
                    && strip_entry_path(&e.path, strip_components, "pax-long-paths")
                        .trim_end_matches('/')
                        == expected_dir
            })
            .unwrap_or_else(|| {
                panic!("missing PAX directory entry {expected_dir:?} in vendor.tar")
            });
        assert!(
            dir_entry.pax.is_some(),
            "overlong directory {expected_dir:?} must be stored through a PAX extended header"
        );
    }

    let ustar_only = parsed
        .iter()
        .find(|e| {
            e.kind == UstarKind::File
                && strip_entry_path(&e.path, strip_components, "pax-long-paths")
                    == USTAR_PREFIX_PATH
        })
        .expect("missing ustar-prefix file entry");
    assert!(
        ustar_only.pax.is_none() && !ustar_only.prefix_field.is_empty(),
        "path fitting ustar prefix/name must keep using ustar prefix without PAX"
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
        let host = host_with_cargo(temp.path(), "macos");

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
            !failure.reason.contains("flatpak-cargo-generator"),
            "{label}: refusal must never mention flatpak-cargo-generator: {failure}"
        );
        assert!(
            !runner.ran_cargo_vendor(),
            "{label}: cargo vendor must not run on bad id: {:?}",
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
fn missing_cargo_is_refused_before_writing_anything() {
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
            &host_without_cargo("macos", path.clone()),
            &Interrupt::default(),
            &mut runner,
        )
        .expect_err(&format!("{label}: missing cargo must be refused"));

        assert_eq!(failure.step, "tools", "{label}: {failure:?}");
        assert!(failure.is_refusal(), "{label}: {failure:?}");
        assert!(
            failure.reason.contains("cargo"),
            "{label}: refusal must name `cargo`: {failure}"
        );
        assert!(
            !failure.reason.contains("flatpak-cargo-generator"),
            "{label}: refusal must never mention flatpak-cargo-generator: {failure}"
        );
        assert!(
            !runner.ran_cargo_vendor(),
            "{label}: must not invoke missing cargo vendor"
        );
        assert!(
            !absent_out.exists(),
            "{label}: must not create --out when cargo is missing"
        );

        // Pre-existing --out must stay untouched.
        let existing_out = temp.path().join(format!("out-existing-{label}"));
        std::fs::create_dir_all(&existing_out).unwrap();
        std::fs::write(existing_out.join("keep.txt"), b"keep").unwrap();
        let before = dir_snapshot(&existing_out);
        let mut runner = FlatpakRunner::new(temp.path());
        let failure = bundle_linux_flatpak(
            &flatpak_args(&config, &existing_out),
            &host_without_cargo("macos", path),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(failure.step, "tools", "{label}");
        assert!(failure.is_refusal(), "{label}");
        assert!(
            failure.reason.contains("cargo") && !failure.reason.contains("flatpak-cargo-generator"),
            "{label}: {failure}"
        );
        assert_eq!(dir_snapshot(&existing_out), before, "{label}");
    }
}

#[test]
fn mismatched_metainfo_is_refused_before_vendoring_or_writing() {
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
    let host = host_with_cargo(temp.path(), "macos");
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
    assert!(!runner.ran_cargo_vendor());
    assert!(!out.exists());
}

fn populate_previous_flatpak_out(out: &Path) {
    std::fs::create_dir_all(out.join("share/applications")).unwrap();
    std::fs::write(out.join("test.yard.lab.json"), b"previous-manifest").unwrap();
    std::fs::write(out.join("cargo-config.toml"), b"previous-cargo-config").unwrap();
    std::fs::write(out.join("vendor.tar"), b"previous-vendor-archive").unwrap();
    std::fs::write(
        out.join("share/applications/test.yard.lab.desktop"),
        b"previous-desktop",
    )
    .unwrap();
    std::fs::write(out.join("keep.txt"), b"untouched").unwrap();
}

const PREVIOUS_OUT_ENTRIES: [&str; 5] = [
    "cargo-config.toml",
    "keep.txt",
    "share",
    "test.yard.lab.json",
    "vendor.tar",
];

#[test]
fn failures_and_interrupts_leave_out_untouched() {
    let _guard = trace_lock();
    let config = under_test("plain");

    // 1. `cargo vendor` exits non-zero (existing --out and absent --out).
    {
        let temp = tempdir();
        let host = host_with_cargo(temp.path(), "macos");
        let out = temp.path().join("out-existing");
        populate_previous_flatpak_out(&out);
        let before = dir_snapshot(&out);

        let mut runner = FlatpakRunner::new(temp.path());
        runner.vendor_exit_code = 101;
        let err = bundle_linux_flatpak(
            &flatpak_args(&config, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(err.step, "sources", "{err:?}");
        assert!(
            !err.is_refusal(),
            "cargo vendor exit failure must not be a refusal: {err:?}"
        );
        assert!(
            !err.reason.contains("flatpak-cargo-generator"),
            "failure reason must never mention flatpak-cargo-generator: {err}"
        );
        assert_eq!(
            dir_snapshot(&out),
            before,
            "existing --out must be unchanged"
        );
        assert_eq!(
            entries(&out),
            PREVIOUS_OUT_ENTRIES,
            "no leftover staging dir in --out"
        );

        let absent_out = temp.path().join("out-absent");
        let mut runner = FlatpakRunner::new(temp.path());
        runner.vendor_exit_code = 1;
        let err = bundle_linux_flatpak(
            &flatpak_args(&config, &absent_out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(err.step, "sources", "{err:?}");
        assert!(!err.is_refusal());
        assert!(
            !absent_out.exists(),
            "failed run must not leave newly created --out behind"
        );
    }

    // 2. `cargo vendor` exits 0 without creating the vendor directory.
    {
        let temp = tempdir();
        let host = host_with_cargo(temp.path(), "macos");
        let out = temp.path().join("out");
        populate_previous_flatpak_out(&out);
        let before = dir_snapshot(&out);

        let mut runner = FlatpakRunner::new(temp.path());
        runner.vendor_writes_dir = false;
        let err = bundle_linux_flatpak(
            &flatpak_args(&config, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(err.step, "sources", "{err:?}");
        assert!(!err.is_refusal(), "{err:?}");
        assert_eq!(dir_snapshot(&out), before);
        assert_eq!(entries(&out), PREVIOUS_OUT_ENTRIES);
    }

    // 3. `cargo vendor` exits 0 with empty stdout (missing source-replacement config).
    {
        let temp = tempdir();
        let host = host_with_cargo(temp.path(), "macos");
        let out = temp.path().join("out");
        populate_previous_flatpak_out(&out);
        let before = dir_snapshot(&out);

        let mut runner = FlatpakRunner::new(temp.path());
        runner.vendor_stdout_override = Some(String::new());
        let err = bundle_linux_flatpak(
            &flatpak_args(&config, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(err.step, "sources", "{err:?}");
        assert!(!err.is_refusal(), "{err:?}");
        assert_eq!(dir_snapshot(&out), before);
        assert_eq!(entries(&out), PREVIOUS_OUT_ENTRIES);
    }

    // 4. Publish failure: a directory sits where `<id>.json` goes -> rolled back & kept.
    {
        let temp = tempdir();
        let host = host_with_cargo(temp.path(), "macos");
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
        assert_eq!(entries(&out), PREVIOUS_OUT_ENTRIES);
    }

    // 5. Publish failure: a regular file sits where `share/` goes -> rolled back & kept.
    {
        let temp = tempdir();
        let host = host_with_cargo(temp.path(), "macos");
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
            "failed share publish must roll back manifest, archive, and config"
        );
        assert_eq!(entries(&out), PREVIOUS_OUT_ENTRIES);
    }

    // 6. Publish failure: a directory sits where `cargo-config.toml` goes -> rolled back & kept.
    {
        let temp = tempdir();
        let host = host_with_cargo(temp.path(), "macos");
        let out = temp.path().join("out");
        populate_previous_flatpak_out(&out);
        std::fs::remove_file(out.join("cargo-config.toml")).unwrap();
        std::fs::create_dir_all(out.join("cargo-config.toml/inside")).unwrap();
        std::fs::write(out.join("cargo-config.toml/inside/kept"), b"kept").unwrap();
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
            "failed cargo-config.toml publish must roll back every sibling"
        );
        assert_eq!(entries(&out), PREVIOUS_OUT_ENTRIES);
    }

    // 7. Write failure: `--out` itself is a regular file.
    {
        let temp = tempdir();
        let host = host_with_cargo(temp.path(), "macos");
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

    // 8. Interrupt: pre-set before run.
    {
        let temp = tempdir();
        let host = host_with_cargo(temp.path(), "macos");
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
        assert!(!runner.ran_cargo_vendor());
        assert_eq!(dir_snapshot(&out), before);
    }

    // 9. Interrupt: arrives while `cargo vendor` is running.
    {
        let temp = tempdir();
        let host = host_with_cargo(temp.path(), "macos");
        let out = temp.path().join("out");
        populate_previous_flatpak_out(&out);
        let before = dir_snapshot(&out);

        let interrupt = Interrupt::default();
        let mut runner = FlatpakRunner::new(temp.path());
        runner.interrupt_on_vendor = Some(interrupt.clone());

        let err =
            bundle_linux_flatpak(&flatpak_args(&config, &out), &host, &interrupt, &mut runner)
                .unwrap_err();
        assert_eq!(err.reason, "interrupted");
        assert_eq!(dir_snapshot(&out), before);
        assert_eq!(
            entries(&out),
            PREVIOUS_OUT_ENTRIES,
            "staging dir must be cleaned up on interrupt"
        );
    }
}

#[test]
fn flatpak_manifest_passes_flatpak_builder_lint_when_installed() {
    let _guard = trace_lock();
    let temp = tempdir();
    let host = host_with_cargo(temp.path(), "macos");

    // Minimal manifest.
    let min_out = temp.path().join("out-min");
    let min_bundled = bundle_linux_flatpak(
        &flatpak_args(&under_test("plain"), &min_out),
        &host,
        &Interrupt::default(),
        &mut FlatpakRunner::new(temp.path()),
    )
    .unwrap();
    let (min_archive, min_archive_name) = assert_vendor_archive_name(&min_bundled, &min_out);
    let min_sha256 = sha256_hex(&std::fs::read(&min_archive).unwrap());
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
            vendored: Some(ExpectedVendor {
                archive_name: &min_archive_name,
                archive_sha256: &min_sha256,
            }),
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
    let (full_archive, full_archive_name) = assert_vendor_archive_name(&full_bundled, &full_out);
    let full_sha256 = sha256_hex(&std::fs::read(&full_archive).unwrap());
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
            vendored: Some(ExpectedVendor {
                archive_name: &full_archive_name,
                archive_sha256: &full_sha256,
            }),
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
    std::fs::write(dir.join(".gitattributes"), "/Cargo.lock text eol=lf\n").unwrap();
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
        let host = host_with_cargo(temp.path(), "macos");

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
            !runner.ran_cargo_vendor(),
            "{label}: cargo vendor must not run on bad id"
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
    let host = host_with_cargo(temp.path(), "macos");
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
    let host = host_with_cargo(temp.path(), "macos");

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
        !runner.ran_cargo_vendor(),
        "cargo vendor must not run when Cargo.lock is dirty"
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
    assert!(!runner.ran_cargo_vendor());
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
        failure
            .reason
            .contains(&Path::new("app").join("yard").display().to_string())
            || failure.reason.contains("main.rs"),
        "dirty package refusal must name what differs: {failure}"
    );
    assert!(!runner.ran_cargo_vendor());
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
    let host = host_with_cargo(temp.path(), "macos");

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
        failure
            .reason
            .contains(&Path::new("app").join("yard").display().to_string())
            || failure.reason.contains("untracked_helper.rs"),
        "untracked package file refusal must name what differs: {failure}"
    );
    assert!(
        !runner.ran_cargo_vendor(),
        "cargo vendor must not run when package directory has an untracked file"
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
        failure
            .reason
            .contains(&Path::new("app").join("yard").display().to_string())
            || failure.reason.contains("untracked_helper.rs"),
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
    let host = host_with_cargo(temp.path(), "macos");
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

    // 5. Vendored archive and cargo-config.toml are published alongside the external product config.
    let (archive_path, archive_name) = assert_vendor_archive_name(&bundled, &out);
    let archive_sha256 = sha256_hex(&std::fs::read(&archive_path).unwrap());
    assert_cargo_config_valid(&out.join("cargo-config.toml"), &out, "external-config");
    assert_manifest_structure(
        &raw,
        &ExpectedManifest {
            id: "org.yardtest.outside",
            command: "outside-app",
            package: "yard",
            binary: "yard",
            network: false,
            has_file_types: false,
            has_metainfo: false,
            vendored: Some(ExpectedVendor {
                archive_name: &archive_name,
                archive_sha256: &archive_sha256,
            }),
        },
    );
}

struct SandboxFileSource {
    path: PathBuf,
    dest: Option<String>,
    dest_filename: String,
}

struct SandboxInlineSource {
    dest: Option<String>,
    dest_filename: String,
    contents: String,
}

struct SandboxManifestInputs {
    product_config_filename: String,
    inline_config_contents: String,
    inline_sources: Vec<SandboxInlineSource>,
    file_sources: Vec<SandboxFileSource>,
}

struct RelativePathsFixture {
    root: support::TempDir,
    config: PathBuf,
    icon: PathBuf,
    metainfo: Option<PathBuf>,
    license_file: Option<PathBuf>,
    entitlements: PathBuf,
}

impl RelativePathsFixture {
    fn host_dir_markers() -> &'static [&'static str] {
        &[
            "host-secret-assets-dir",
            "host-secret-meta-dir",
            "host-secret-legal-dir",
            "host-secret-macos-dir",
            "nested-host-cfg-dir",
        ]
    }
}

struct PathKeyExpectation<'a> {
    key: &'a str,
    value: Option<&'a toml::Value>,
    expected_real_file: Option<&'a Path>,
    required: bool,
}

fn write_relative_paths_fixture(
    include_metainfo: bool,
    include_license_file: bool,
) -> RelativePathsFixture {
    let root = tempdir();
    let assets_dir = root.path().join("host-secret-assets-dir");
    let meta_dir = root.path().join("host-secret-meta-dir");
    let legal_dir = root.path().join("host-secret-legal-dir");
    let macos_dir = root.path().join("host-secret-macos-dir");
    let cfg_dir = root.path().join("nested-host-cfg-dir/sub");
    for dir in [&assets_dir, &meta_dir, &legal_dir, &macos_dir, &cfg_dir] {
        std::fs::create_dir_all(dir).unwrap();
    }

    let icon = assets_dir.join("icon.png");
    write_icon(&icon, 512);

    let metainfo = if include_metainfo {
        let path = meta_dir.join("metainfo.xml");
        std::fs::write(&path, TEMPLATE_METAINFO).unwrap();
        Some(path)
    } else {
        None
    };

    let license_file = if include_license_file {
        let path = legal_dir.join("LICENSE");
        std::fs::write(
            &path,
            "Fixture license text for Flatpak sandbox build-config verification.\n",
        )
        .unwrap();
        Some(path)
    } else {
        None
    };

    let entitlements = macos_dir.join("entitlements.plist");
    std::fs::write(
        &entitlements,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\"><dict/></plist>\n",
    )
    .unwrap();

    let mut linux_section = String::from(
        "[release.linux]\n\
         comment = \"Sandbox path resolution fixture\"\n\
         categories = [\"Utility\", \"Development\"]\n\
         license = \"MIT\"\n\
         description = \"Verifies relative paths resolve inside the Flatpak sandbox.\"\n\
         maintainer = \"Fixture Maintainer <maintainer@example.invalid>\"\n",
    );
    if include_metainfo {
        linux_section.push_str("metainfo = \"../../host-secret-meta-dir/metainfo.xml\"\n");
    }
    if include_license_file {
        linux_section.push_str("license_file = \"../../host-secret-legal-dir/LICENSE\"\n");
    }

    let config = cfg_dir.join("product.toml");
    std::fs::write(
        &config,
        format!(
            "name = \"Lab\"\n\
             version = \"1.2.3\"\n\
             identifier = \"org.yardtest.lab\"\n\
             url_scheme = \"yardlab\"\n\
             icon = \"../../host-secret-assets-dir/icon.png\"\n\
             \n\
             {linux_section}\n\
             [release.macos]\n\
             entitlements = \"../../host-secret-macos-dir/entitlements.plist\"\n"
        ),
    )
    .unwrap();

    yard_build_config::read(&config)
        .unwrap_or_else(|err| panic!("test fixture product.toml must be valid: {err}"));

    RelativePathsFixture {
        root,
        config,
        icon,
        metainfo,
        license_file,
        entitlements,
    }
}

fn extract_sandbox_manifest_inputs(raw: &str, manifest_dir: &Path) -> SandboxManifestInputs {
    let manifest: Value = serde_json::from_str(raw)
        .unwrap_or_else(|err| panic!("manifest must be valid JSON: {err}\n{raw}"));
    let app_module = manifest["modules"]
        .as_array()
        .expect("manifest modules array")
        .iter()
        .find(|m| m["buildsystem"].as_str() == Some("simple"))
        .expect("simple application module");

    let product_config_env = [&manifest["build-options"], &app_module["build-options"]]
        .iter()
        .find_map(|opts| opts["env"]["PRODUCT_CONFIG"].as_str())
        .unwrap_or_else(|| panic!("manifest must set PRODUCT_CONFIG in build-options.env:\n{raw}"));
    let product_config_filename = product_config_env
        .strip_prefix("/run/build/application/")
        .filter(|name| !name.is_empty() && !name.contains('/'))
        .unwrap_or_else(|| {
            panic!(
                "PRODUCT_CONFIG must point directly under /run/build/application/, got {product_config_env:?}:\n{raw}"
            )
        })
        .to_owned();

    let sources = app_module["sources"]
        .as_array()
        .expect("module sources array");
    let mut inline_sources = Vec::new();
    let mut file_sources = Vec::new();
    for src in sources {
        let Some(obj) = src.as_object() else {
            continue;
        };
        let kind = obj.get("type").and_then(Value::as_str);
        let dest = obj.get("dest").and_then(Value::as_str).map(str::to_owned);
        match kind {
            Some("inline") => {
                let dest_filename = obj
                    .get("dest-filename")
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| panic!("inline source missing dest-filename:\n{raw}"))
                    .to_owned();
                let contents = obj
                    .get("contents")
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| panic!("inline source missing contents:\n{raw}"))
                    .to_owned();
                inline_sources.push(SandboxInlineSource {
                    dest,
                    dest_filename,
                    contents,
                });
            }
            Some("file") => {
                let path_str = obj
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| panic!("file source missing path:\n{raw}"));
                let resolved = {
                    let candidate = Path::new(path_str);
                    if candidate.is_absolute() {
                        candidate.to_path_buf()
                    } else {
                        manifest_dir.join(candidate)
                    }
                };
                let dest_filename = obj
                    .get("dest-filename")
                    .and_then(Value::as_str)
                    .or_else(|| Path::new(path_str).file_name().and_then(|n| n.to_str()))
                    .unwrap_or_else(|| panic!("file source missing dest-filename:\n{raw}"))
                    .to_owned();
                file_sources.push(SandboxFileSource {
                    path: resolved,
                    dest,
                    dest_filename,
                });
            }
            _ => {}
        }
    }

    let matching_inline: Vec<&SandboxInlineSource> = inline_sources
        .iter()
        .filter(|src| {
            src.dest.as_deref().is_none_or(|d| d == ".")
                && src.dest_filename == "flatpak-build-product.toml"
        })
        .collect();
    assert_eq!(
        matching_inline.len(),
        1,
        "manifest must include exactly one inline `flatpak-build-product.toml` source:\n{raw}"
    );
    let inline_config_contents = matching_inline[0].contents.clone();

    if product_config_filename != "flatpak-build-product.toml" {
        let commands: Vec<&str> = app_module["build-commands"]
            .as_array()
            .expect("build-commands array")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let copy_idx = commands.iter().position(|cmd| {
            cmd.contains("flatpak-build-product.toml") && cmd.contains(&product_config_filename)
        });
        let cargo_idx = commands
            .iter()
            .position(|cmd| cmd.contains("cargo") && cmd.contains("build"));
        assert!(
            matches!((copy_idx, cargo_idx), (Some(cp), Some(build)) if cp < build),
            "build-commands must copy flatpak-build-product.toml to {product_config_filename:?} before running cargo build:\n{raw}"
        );
    }

    SandboxManifestInputs {
        product_config_filename,
        inline_config_contents,
        inline_sources,
        file_sources,
    }
}

fn assert_kept_path_key_has_sandbox_file_source(
    expectation: &PathKeyExpectation<'_>,
    file_sources: &[SandboxFileSource],
    inline_raw: &str,
    manifest_raw: &str,
) {
    let Some(value) = expectation.value else {
        assert!(
            !expectation.required,
            "inline flatpak-build-product.toml must keep required key `{}`:\n{inline_raw}",
            expectation.key
        );
        return;
    };

    let rel_path = value.as_str().unwrap_or_else(|| {
        panic!(
            "`{}` in flatpak-build-product.toml must be a string:\n{inline_raw}",
            expectation.key
        )
    });
    assert!(
        !rel_path.is_empty() && !rel_path.starts_with('/') && !rel_path.contains('\\'),
        "`{}` in flatpak-build-product.toml must be a relative sandbox filename, got {rel_path:?}:\n{inline_raw}",
        expectation.key
    );
    let parsed_rel = Path::new(rel_path);
    assert!(
        !parsed_rel.is_absolute()
            && parsed_rel
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_))),
        "`{}` in flatpak-build-product.toml must resolve inside /run/build/application/ without parent traversal, got {rel_path:?}:\n{inline_raw}",
        expectation.key
    );

    let expected_real = expectation.expected_real_file.unwrap_or_else(|| {
        panic!(
            "`{}` was unexpectedly present in flatpak-build-product.toml as {rel_path:?} when the input config did not set it:\n{inline_raw}",
            expectation.key
        )
    });

    let matched = file_sources
        .iter()
        .find(|src| src.dest.as_deref().is_none_or(|d| d == ".") && src.dest_filename == rel_path)
        .unwrap_or_else(|| {
            panic!(
                "inline flatpak-build-product.toml keeps `{}` = {rel_path:?}, so modules[0].sources must add a `file` source with `dest-filename` = {rel_path:?}:\n{manifest_raw}",
                expectation.key
            )
        });
    assert!(
        matched.path.is_file(),
        "file source for `{}` ({rel_path:?}) must point to an existing file, got {}:\n{manifest_raw}",
        expectation.key,
        matched.path.display()
    );
    assert_eq!(
        matched.path.canonicalize().unwrap(),
        expected_real.canonicalize().unwrap(),
        "file source for `{}` ({rel_path:?}) must point to the real file {}:\n{manifest_raw}",
        expectation.key,
        expected_real.display()
    );
    assert_eq!(
        std::fs::read(&matched.path).unwrap(),
        std::fs::read(expected_real).unwrap(),
        "file source bytes for `{}` must match the real file",
        expectation.key
    );
}

fn assert_all_inline_path_keys_valid(
    inputs: &SandboxManifestInputs,
    fixture: &RelativePathsFixture,
    manifest_raw: &str,
) {
    let parsed: toml::Value =
        toml::from_str(&inputs.inline_config_contents).unwrap_or_else(|err| {
            panic!(
                "inline flatpak-build-product.toml must be valid TOML: {err}\n{}",
                inputs.inline_config_contents
            )
        });
    let release = parsed.get("release");
    let linux = release.and_then(|r| r.get("linux"));
    let macos = release.and_then(|r| r.get("macos"));

    let expectations = [
        PathKeyExpectation {
            key: "icon",
            value: parsed.get("icon"),
            expected_real_file: Some(&fixture.icon),
            required: true,
        },
        PathKeyExpectation {
            key: "release.linux.metainfo",
            value: linux.and_then(|t| t.get("metainfo")),
            expected_real_file: fixture.metainfo.as_deref(),
            required: fixture.metainfo.is_some(),
        },
        PathKeyExpectation {
            key: "release.linux.license_file",
            value: linux.and_then(|t| t.get("license_file")),
            expected_real_file: fixture.license_file.as_deref(),
            required: fixture.license_file.is_some(),
        },
        PathKeyExpectation {
            key: "release.macos.entitlements",
            value: macos.and_then(|t| t.get("entitlements")),
            expected_real_file: Some(&fixture.entitlements),
            required: false,
        },
    ];
    for expectation in &expectations {
        assert_kept_path_key_has_sandbox_file_source(
            expectation,
            &inputs.file_sources,
            &inputs.inline_config_contents,
            manifest_raw,
        );
    }
}

fn assert_sandbox_build_config_parses(
    inputs: &SandboxManifestInputs,
    original_config: &Path,
    manifest_raw: &str,
) {
    let original = yard_build_config::read(original_config).unwrap();

    // Nest /run/build/application inside a fresh temp root so any unrewritten
    // relative `../../` path stays inside this empty sandbox and fails just as
    // it does under flatpak-builder.
    let sandbox_root = tempdir();
    let sandbox_app = sandbox_root.path().join("run/build/application");
    std::fs::create_dir_all(&sandbox_app).unwrap();

    for src in &inputs.file_sources {
        assert!(
            src.path.is_file(),
            "manifest file source {} must exist on host:\n{manifest_raw}",
            src.path.display()
        );
        let dest_dir = match &src.dest {
            Some(sub) => sandbox_app.join(sub),
            None => sandbox_app.clone(),
        };
        std::fs::create_dir_all(&dest_dir).unwrap();
        std::fs::copy(&src.path, dest_dir.join(&src.dest_filename)).unwrap();
    }

    for src in &inputs.inline_sources {
        let dest_dir = match &src.dest {
            Some(sub) => sandbox_app.join(sub),
            None => sandbox_app.clone(),
        };
        std::fs::create_dir_all(&dest_dir).unwrap();
        std::fs::write(dest_dir.join(&src.dest_filename), &src.contents).unwrap();
    }

    let sandbox_build_cfg = sandbox_app.join("flatpak-build-product.toml");
    let sandbox_product_cfg = sandbox_app.join(&inputs.product_config_filename);
    if sandbox_build_cfg != sandbox_product_cfg {
        std::fs::copy(&sandbox_build_cfg, &sandbox_product_cfg).unwrap();
    }

    let parsed = yard_build_config::read(&sandbox_product_cfg).unwrap_or_else(|err| {
        panic!(
            "simulated Flatpak sandbox product config must parse through yard_build_config::read: \
             {err}\ninline flatpak-build-product.toml:\n{}\nmanifest:\n{manifest_raw}",
            inputs.inline_config_contents
        )
    });

    assert_eq!(parsed.name, original.name);
    assert_eq!(parsed.version, original.version);
    assert_eq!(parsed.identifier, original.identifier);
    assert_eq!(parsed.url_scheme, original.url_scheme);
    assert_eq!(parsed.file_types, original.file_types);
    assert_eq!(parsed.linux.comment, original.linux.comment);
    assert_eq!(parsed.linux.categories, original.linux.categories);
    assert_eq!(parsed.linux.license, original.linux.license);
    assert_eq!(parsed.linux.description, original.linux.description);
    assert_eq!(parsed.linux.maintainer, original.linux.maintainer);
    assert_eq!(parsed.linux.network, original.linux.network);

    let sandbox_app_canon = sandbox_app.canonicalize().unwrap();
    assert!(
        parsed.icon.starts_with(&sandbox_app_canon),
        "sandbox icon must resolve inside /run/build/application/, got {}",
        parsed.icon.display()
    );
    assert_eq!(
        std::fs::read(&parsed.icon).unwrap(),
        std::fs::read(&original.icon).unwrap()
    );
    match (&parsed.linux.metainfo, &original.linux.metainfo) {
        (Some(sandbox_meta), Some(orig_meta)) => {
            assert!(
                sandbox_meta.starts_with(&sandbox_app_canon),
                "sandbox metainfo must resolve inside /run/build/application/, got {}",
                sandbox_meta.display()
            );
            assert_eq!(
                std::fs::read(sandbox_meta).unwrap(),
                std::fs::read(orig_meta).unwrap()
            );
        }
        (None, None) => {}
        (parsed_meta, orig_meta) => panic!(
            "sandbox config metainfo presence must match original: parsed={parsed_meta:?}, original={orig_meta:?}\ninline flatpak-build-product.toml:\n{}",
            inputs.inline_config_contents
        ),
    }
    match (&parsed.linux.license_file, &original.linux.license_file) {
        (Some(sandbox_license), Some(orig_license)) => {
            assert!(
                sandbox_license.starts_with(&sandbox_app_canon),
                "sandbox license_file must resolve inside /run/build/application/, got {}",
                sandbox_license.display()
            );
            assert_eq!(
                std::fs::read(sandbox_license).unwrap(),
                std::fs::read(orig_license).unwrap()
            );
        }
        (None, None) => {}
        (parsed_license, orig_license) => panic!(
            "sandbox config license_file presence must match original: parsed={parsed_license:?}, original={orig_license:?}\ninline flatpak-build-product.toml:\n{}",
            inputs.inline_config_contents
        ),
    }

    // Exercise the actual build script entry point against the simulated sandbox config.
    let build_out = sandbox_root.path().join("cargo-out");
    std::fs::create_dir_all(&build_out).unwrap();
    let directives = yard_build_config::build_script::directives(
        &sandbox_product_cfg,
        "linux",
        &build_out,
    )
    .unwrap_or_else(|err| {
        panic!(
            "yard_build_config::build_script::directives must succeed in the simulated sandbox: \
             {err}\ninline flatpak-build-product.toml:\n{}",
            inputs.inline_config_contents
        )
    });
    assert!(
        directives
            .iter()
            .any(|line| line == &format!("cargo:rustc-env=PRODUCT_NAME={}", original.name)),
        "build script directives must emit PRODUCT_NAME: {directives:?}"
    );
    assert!(
        directives.iter().any(|line| {
            line == &format!("cargo:rustc-env=PRODUCT_IDENTIFIER={}", original.identifier)
        }),
        "build script directives must emit PRODUCT_IDENTIFIER: {directives:?}"
    );
    assert!(
        build_out.join("window_icon.png").is_file(),
        "build script directives for linux must produce window_icon.png in OUT_DIR"
    );
}

fn assert_no_host_paths_leak(
    inputs: &SandboxManifestInputs,
    fixture: &RelativePathsFixture,
    extra_host_roots: &[&Path],
    manifest_raw: &str,
) {
    let mut forbidden: Vec<String> = RelativePathsFixture::host_dir_markers()
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    forbidden.push("..".to_owned());
    for root in std::iter::once(fixture.root.path())
        .chain(extra_host_roots.iter().copied())
        .chain(std::iter::once(xtask::repository().as_path()))
    {
        forbidden.push(root.display().to_string());
        if let Ok(canon) = root.canonicalize() {
            let text = canon.display().to_string();
            if !forbidden.contains(&text) {
                forbidden.push(text);
            }
        }
    }

    for marker in &forbidden {
        assert!(
            !inputs.inline_config_contents.contains(marker),
            "inline flatpak-build-product.toml must not contain host path or traversal {marker:?}:\n{}",
            inputs.inline_config_contents
        );
    }

    // Outside `file` sources' `path` fields (and `git` sources' `url`), no
    // fixture host path may appear anywhere in the manifest.
    let fixture_markers: Vec<String> = RelativePathsFixture::host_dir_markers()
        .iter()
        .map(|s| (*s).to_owned())
        .chain(std::iter::once(fixture.root.path().display().to_string()))
        .collect();
    fn visit(value: &Value, fixture_markers: &[String], manifest_raw: &str) {
        match value {
            Value::String(text) => {
                for marker in fixture_markers {
                    assert!(
                        !text.contains(marker),
                        "manifest string outside file-source `path` must not contain fixture host path {marker:?}: {text:?}\n{manifest_raw}"
                    );
                }
            }
            Value::Array(items) => {
                for item in items {
                    visit(item, fixture_markers, manifest_raw);
                }
            }
            Value::Object(map) => {
                let kind = map.get("type").and_then(Value::as_str);
                for (key, val) in map {
                    if (kind == Some("file") && key == "path")
                        || (kind == Some("git") && key == "url")
                    {
                        continue;
                    }
                    visit(val, fixture_markers, manifest_raw);
                }
            }
            _ => {}
        }
    }
    let manifest: Value = serde_json::from_str(manifest_raw).unwrap();
    visit(&manifest, &fixture_markers, manifest_raw);
}

#[test]
fn flatpak_inline_product_config_resolves_relative_license_file_and_metainfo_in_sandbox() {
    let _guard = trace_lock();
    let temp = tempdir();
    let fake_repo = temp.path().join("repo");
    init_temp_git_repo(
        &fake_repo,
        "# committed-lock-license-sandbox\nversion = 4\n",
    );
    let host = host_with_cargo(temp.path(), "macos");

    // Exercise both a config with `license_file` + `metainfo` (matching the
    // Linux packaging fixture) and a config with `license_file` alone (so
    // `license_file` handling does not depend on `metainfo` being set).
    for (label, include_metainfo) in [("with-metainfo", true), ("without-metainfo", false)] {
        let fixture = write_relative_paths_fixture(include_metainfo, true);
        let out = temp.path().join(format!("out-{label}"));
        let mut runner = FlatpakRunner::with_git_repo(temp.path(), &fake_repo);
        let bundled = bundle_linux_flatpak(
            &flatpak_args(&fixture.config, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_or_else(|err| panic!("{label}: bundle_linux_flatpak must succeed: {err}"));

        let raw = std::fs::read_to_string(&bundled.manifest).unwrap();
        let manifest_dir = bundled.manifest.parent().unwrap();
        let inputs = extract_sandbox_manifest_inputs(&raw, manifest_dir);

        assert_all_inline_path_keys_valid(&inputs, &fixture, &raw);
        assert_sandbox_build_config_parses(&inputs, &fixture.config, &raw);
        assert_no_host_paths_leak(&inputs, &fixture, &[temp.path()], &raw);
    }
}

#[test]
fn flatpak_inline_product_config_with_license_file_parses_in_simulated_sandbox() {
    let _guard = trace_lock();
    let temp = tempdir();
    let fake_repo = temp.path().join("repo");
    init_temp_git_repo(
        &fake_repo,
        "# committed-lock-license-sandbox-read\nversion = 4\n",
    );
    let host = host_with_cargo(temp.path(), "macos");

    for (label, include_metainfo) in [("with-metainfo", true), ("without-metainfo", false)] {
        let fixture = write_relative_paths_fixture(include_metainfo, true);
        let out = temp.path().join(format!("out-{label}"));
        let mut runner = FlatpakRunner::with_git_repo(temp.path(), &fake_repo);
        let bundled = bundle_linux_flatpak(
            &flatpak_args(&fixture.config, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_or_else(|err| panic!("{label}: bundle_linux_flatpak must succeed: {err}"));

        let raw = std::fs::read_to_string(&bundled.manifest).unwrap();
        let manifest_dir = bundled.manifest.parent().unwrap();
        let inputs = extract_sandbox_manifest_inputs(&raw, manifest_dir);
        assert_sandbox_build_config_parses(&inputs, &fixture.config, &raw);
    }
}

#[test]
fn flatpak_inline_product_config_without_license_file_adds_no_extra_source() {
    let _guard = trace_lock();
    let temp = tempdir();
    let fake_repo = temp.path().join("repo");
    init_temp_git_repo(&fake_repo, "# committed-lock-no-license\nversion = 4\n");
    let host = host_with_cargo(temp.path(), "macos");

    for (label, include_metainfo) in [("with-metainfo", true), ("minimal", false)] {
        let fixture = write_relative_paths_fixture(include_metainfo, false);
        let out = temp.path().join(format!("out-{label}"));
        let mut runner = FlatpakRunner::with_git_repo(temp.path(), &fake_repo);
        let bundled = bundle_linux_flatpak(
            &flatpak_args(&fixture.config, &out),
            &host,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_or_else(|err| panic!("{label}: bundle_linux_flatpak must succeed: {err}"));

        let raw = std::fs::read_to_string(&bundled.manifest).unwrap();
        let manifest_dir = bundled.manifest.parent().unwrap();
        let inputs = extract_sandbox_manifest_inputs(&raw, manifest_dir);

        let inline_toml: toml::Value = toml::from_str(&inputs.inline_config_contents).unwrap();
        assert!(
            inline_toml
                .get("release")
                .and_then(|r| r.get("linux"))
                .and_then(|l| l.get("license_file"))
                .is_none(),
            "{label}: config without license_file must not synthesize release.linux.license_file:\n{}",
            inputs.inline_config_contents
        );

        let root_file_sources: Vec<&SandboxFileSource> = inputs
            .file_sources
            .iter()
            .filter(|src| src.dest.as_deref().is_none_or(|d| d == "."))
            .collect();
        let mut expected_paths: BTreeSet<PathBuf> = BTreeSet::from([
            fixture.config.canonicalize().unwrap(),
            fixture.icon.canonicalize().unwrap(),
        ]);
        if let Some(meta) = &fixture.metainfo {
            expected_paths.insert(meta.canonicalize().unwrap());
        }
        assert_eq!(
            root_file_sources.len(),
            expected_paths.len(),
            "{label}: config without license_file must add no extra root `file` source:\n{raw}"
        );
        let actual_paths: BTreeSet<PathBuf> = root_file_sources
            .iter()
            .map(|src| src.path.canonicalize().unwrap())
            .collect();
        assert_eq!(
            actual_paths, expected_paths,
            "{label}: root `file` sources must match only config, icon, and optional metainfo:\n{raw}"
        );
        assert_eq!(
            inputs.file_sources.len(),
            expected_paths.len() + 1,
            "{label}: total `file` sources must be only root inputs plus .cargo/config.toml:\n{raw}"
        );

        assert_all_inline_path_keys_valid(&inputs, &fixture, &raw);
        assert_sandbox_build_config_parses(&inputs, &fixture.config, &raw);
        assert_no_host_paths_leak(&inputs, &fixture, &[temp.path()], &raw);
    }
}

#[test]
fn flatpak_manifest_with_license_file_is_deterministic_and_leaks_no_host_paths() {
    let _guard = trace_lock();
    let temp = tempdir();
    let fake_repo = temp.path().join("repo");
    init_temp_git_repo(&fake_repo, "# committed-lock-license-det\nversion = 4\n");
    let host = host_with_cargo(temp.path(), "macos");
    let fixture = write_relative_paths_fixture(true, true);

    let out_a = temp.path().join("out-a");
    let mut runner_a = FlatpakRunner::with_git_repo(temp.path(), &fake_repo);
    let bundled_a = bundle_linux_flatpak(
        &flatpak_args(&fixture.config, &out_a),
        &host,
        &Interrupt::default(),
        &mut runner_a,
    )
    .unwrap_or_else(|err| panic!("first Flatpak run must succeed: {err}"));

    let out_b = temp.path().join("out-b");
    let mut runner_b = FlatpakRunner::with_git_repo(temp.path(), &fake_repo);
    let bundled_b = bundle_linux_flatpak(
        &flatpak_args(&fixture.config, &out_b),
        &host,
        &Interrupt::default(),
        &mut runner_b,
    )
    .unwrap_or_else(|err| panic!("second Flatpak run must succeed: {err}"));

    let raw_a = std::fs::read_to_string(&bundled_a.manifest).unwrap();
    let raw_b = std::fs::read_to_string(&bundled_b.manifest).unwrap();
    assert_eq!(
        raw_a, raw_b,
        "Flatpak manifest with license_file must be byte-for-byte identical across runs"
    );
    assert_eq!(
        json_object_keys_in_order(&raw_a),
        json_object_keys_in_order(&raw_b),
        "manifest key order must stay deterministic across runs"
    );

    let inputs = extract_sandbox_manifest_inputs(&raw_a, bundled_a.manifest.parent().unwrap());
    assert_no_host_paths_leak(&inputs, &fixture, &[temp.path()], &raw_a);
    assert_all_inline_path_keys_valid(&inputs, &fixture, &raw_a);
    assert_sandbox_build_config_parses(&inputs, &fixture.config, &raw_a);
}

#[test]
fn cargo_vendor_runs_against_pinned_commit_checkout_with_isolated_cargo_home() {
    let _guard = trace_lock();
    let temp = tempdir();
    let fake_repo = temp.path().join("repo");
    const COMMITTED_LOCK: &str = "# committed-snapshot-lock-39b-unique\nversion = 4\n\n[[package]]\nname = \"yard\"\nversion = \"0.1.0\"\n";
    let head_commit = init_temp_git_repo(&fake_repo, COMMITTED_LOCK);

    // Plant an untracked file outside Cargo.lock / Cargo.toml / app/yard so the
    // snapshot cleanliness check still passes, while proving `cargo vendor`
    // ran against a clean checkout/archive of the pinned commit rather than the
    // live working tree.
    std::fs::write(
        fake_repo.join(UNTRACKED_WORKING_TREE_MARKER),
        b"live working tree only",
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
    let out = temp.path().join("out");
    let host = host_with_cargo(temp.path(), "macos");

    let mut runner = FlatpakRunner::with_git_repo(temp.path(), &fake_repo);
    let bundled = bundle_linux_flatpak(
        &flatpak_args(&config, &out),
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap_or_else(|err| panic!("clean snapshot run should succeed: {err}"));

    assert_eq!(
        runner.vendor_inspections.len(),
        1,
        "cargo vendor must run exactly once: {:?}",
        runner.commands()
    );
    let inspection = &runner.vendor_inspections[0];
    assert_vendor_command_contract(inspection, &out, "pinned-commit");

    assert_ne!(
        inspection.checkout_dir, fake_repo,
        "cargo vendor must run against a staged checkout of the pinned commit, not fake_repo itself"
    );
    assert_ne!(
        inspection.checkout_dir,
        xtask::repository(),
        "cargo vendor must not run against the live repository working tree"
    );
    assert!(
        !inspection.has_untracked_marker,
        "checkout passed to cargo vendor must be exported from the pinned commit (not hold untracked working-tree files): {}",
        inspection.checkout_dir.display()
    );
    assert_eq!(
        inspection.lock_bytes.as_deref(),
        Some(COMMITTED_LOCK.as_bytes()),
        "checkout passed to cargo vendor must contain Cargo.lock from the pinned commit"
    );
    let ran_git_checkout = runner.commands().iter().any(|cmd| {
        cmd.program == "git"
            && cmd
                .args
                .iter()
                .any(|arg| matches!(arg.as_str(), "archive" | "worktree" | "checkout" | "clone"))
    });
    assert!(
        ran_git_checkout,
        "pinned commit checkout must be exported through git on the runner (e.g. git archive or git worktree): {:?}",
        runner.commands()
    );

    let (archive_path, archive_name) = assert_vendor_archive_name(&bundled, &out);
    let archive_sha256 = sha256_hex(&std::fs::read(&archive_path).unwrap());
    assert_cargo_config_valid(&out.join("cargo-config.toml"), &out, "pinned-commit");

    let raw = std::fs::read_to_string(&bundled.manifest).unwrap();
    assert_manifest_structure(
        &raw,
        &ExpectedManifest {
            id: "org.yardtest.lab",
            command: "lab",
            package: "yard",
            binary: "yard",
            network: false,
            has_file_types: false,
            has_metainfo: false,
            vendored: Some(ExpectedVendor {
                archive_name: &archive_name,
                archive_sha256: &archive_sha256,
            }),
        },
    );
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
        "manifest must pin the same commit that cargo vendor vendored:\n{raw}"
    );
}

#[test]
fn interrupt_right_before_publish_commit_rolls_back_and_reports_interrupted() {
    let _guard = trace_lock();
    let temp = tempdir();
    let config = under_test("plain");
    let host = host_with_cargo(temp.path(), "macos");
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
        PREVIOUS_OUT_ENTRIES,
        "no leftover staging dir in --out after rollback"
    );
}

#[test]
fn interrupt_after_publish_commit_still_succeeds_with_output_present() {
    let _guard = trace_lock();
    let temp = tempdir();
    let config = under_test("plain");
    let host = host_with_cargo(temp.path(), "macos");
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
    let (archive_path, archive_name) = assert_vendor_archive_name(&bundled, &out);
    assert_eq!(bundled.manifest, out.join("test.yard.lab.json"));
    assert_eq!(bundled.sources, Some(archive_path.clone()));
    assert_eq!(bundled.share, out.join("share"));

    let archive_bytes = std::fs::read(&archive_path).unwrap();
    let _ = parse_ustar_archive(&archive_bytes, "post-commit-interrupt");
    let archive_sha256 = sha256_hex(&archive_bytes);
    assert_cargo_config_valid(
        &out.join("cargo-config.toml"),
        &out,
        "post-commit-interrupt",
    );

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
            vendored: Some(ExpectedVendor {
                archive_name: &archive_name,
                archive_sha256: &archive_sha256,
            }),
        },
    );
    assert!(
        bundled
            .share
            .join("applications/test.yard.lab.desktop")
            .is_file()
    );
    assert_eq!(std::fs::read(out.join("keep.txt")).unwrap(), b"untouched");
    assert!(
        !entries(&out)
            .iter()
            .any(|name| name.starts_with(".bundle-")),
        "no leftover staging dir in --out after committed publication: {:?}",
        entries(&out)
    );
}

fn parse_hicolor_size_dir(name: &str) -> Option<(u32, u32)> {
    let (width, height) = name.split_once('x')?;
    if width.is_empty() || height.is_empty() {
        return None;
    }
    Some((width.parse().ok()?, height.parse().ok()?))
}

fn assert_flatpak_hicolor_icons(share: &Path, identifier: &str, label: &str) {
    let expected_mode = if cfg!(unix) { 0o644 } else { 0 };
    let hicolor = share.join("icons/hicolor");
    assert!(
        hicolor.is_dir(),
        "{label}: missing staged hicolor icon directory at {}",
        hicolor.display()
    );

    let icon_512 = hicolor.join(format!("512x512/apps/{identifier}.png"));
    assert!(
        icon_512.is_file(),
        "{label}: missing 512x512 Flatpak icon at {}",
        icon_512.display()
    );
    assert_eq!(
        image::image_dimensions(&icon_512).unwrap(),
        (512, 512),
        "{label}: 512x512 Flatpak icon must be 512x512 pixels"
    );
    assert_eq!(
        mode(&icon_512),
        expected_mode,
        "{label}: 512x512 Flatpak icon mode"
    );

    let size_dirs = entries(&hicolor);
    assert!(
        size_dirs.iter().any(|dir| dir == "512x512"),
        "{label}: staged hicolor directories must include 512x512: {size_dirs:?}"
    );
    assert!(
        !hicolor.join("1024x1024").exists(),
        "{label}: Flatpak must not stage icons/hicolor/1024x1024 (flatpak build-export validate-icon rejects icons larger than 512x512): {size_dirs:?}"
    );
    for dir in &size_dirs {
        if let Some((width, height)) = parse_hicolor_size_dir(dir) {
            assert!(
                width <= 512 && height <= 512,
                "{label}: Flatpak hicolor icon directory {dir:?} exceeds 512x512 maximum: {size_dirs:?}"
            );
        }
    }

    let icons_root = share.join("icons");
    for (rel_path, bytes) in dir_snapshot(&icons_root) {
        for segment in rel_path.split('/') {
            if let Some((width, height)) = parse_hicolor_size_dir(segment) {
                assert!(
                    width <= 512 && height <= 512,
                    "{label}: staged Flatpak icon path {rel_path:?} exceeds 512x512 maximum"
                );
            }
        }
        if Path::new(&rel_path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        {
            let decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                .unwrap_or_else(|err| {
                    panic!("{label}: staged icon {rel_path:?} is not a valid PNG: {err}")
                });
            assert!(
                decoded.width() <= 512 && decoded.height() <= 512,
                "{label}: staged Flatpak PNG {rel_path:?} is {}x{}, exceeding 512x512 maximum",
                decoded.width(),
                decoded.height()
            );
        }
    }
}

fn assert_build_commands_install_no_oversized_icons(
    manifest_raw: &str,
    staged_share: Option<&Path>,
    identifier: &str,
    label: &str,
) {
    let manifest: Value = serde_json::from_str(manifest_raw).unwrap_or_else(|err| {
        panic!("{label}: manifest must be valid JSON: {err}\n{manifest_raw}")
    });
    let app_module = manifest["modules"]
        .as_array()
        .unwrap_or_else(|| panic!("{label}: manifest missing modules array:\n{manifest_raw}"))
        .iter()
        .find(|m| m["buildsystem"].as_str() == Some("simple"))
        .unwrap_or_else(|| {
            panic!("{label}: manifest missing buildsystem \"simple\" module:\n{manifest_raw}")
        });
    let commands: Vec<&str> = app_module["build-commands"]
        .as_array()
        .unwrap_or_else(|| panic!("{label}: module missing build-commands:\n{manifest_raw}"))
        .iter()
        .map(|v| v.as_str().expect("build command must be a string"))
        .collect();

    for cmd in &commands {
        let touches_icons = cmd.contains("/app/share/icons") || cmd.contains("hicolor");
        if touches_icons {
            assert!(
                !(cmd.contains("flatpak-icon.png") && cmd.contains("/app/share/icons")),
                "{label}: build-command must not copy raw source flatpak-icon.png directly into /app/share/icons: {cmd:?}"
            );
            for token in cmd.split(|ch: char| {
                ch.is_whitespace() || matches!(ch, '\'' | '"' | ';' | '&' | '|' | '=' | '(' | ')')
            }) {
                for segment in token.split('/') {
                    if let Some((width, height)) = parse_hicolor_size_dir(segment) {
                        assert!(
                            width <= 512 && height <= 512,
                            "{label}: build-command installs oversized icon {segment:?} (> 512x512) into /app/share/icons: {cmd:?}"
                        );
                    }
                }
            }
        }
    }

    let copies_share_tree = commands
        .iter()
        .any(|cmd| cmd.contains("/app/share") && cmd.contains("share"));
    let installs_512_icon = commands.iter().any(|cmd| {
        cmd.contains(&format!(
            "/app/share/icons/hicolor/512x512/apps/{identifier}.png"
        ))
    });
    assert!(
        copies_share_tree || installs_512_icon,
        "{label}: build-commands must install staged icons into /app/share:\n{manifest_raw}"
    );

    if let Some(share) = staged_share {
        if copies_share_tree {
            let sources = app_module["sources"].as_array().unwrap_or_else(|| {
                panic!("{label}: module missing sources array:\n{manifest_raw}")
            });
            let stages_share_source = sources.iter().filter_map(Value::as_object).any(|obj| {
                obj.get("type").and_then(Value::as_str) == Some("dir")
                    && obj.get("path").and_then(Value::as_str) == Some("share")
            });
            assert!(
                stages_share_source,
                "{label}: manifest copying share/ into /app/share must declare the `share` dir source:\n{manifest_raw}"
            );
        }
        assert_flatpak_hicolor_icons(share, identifier, label);
    }
}

#[test]
fn flatpak_stages_512_icon_and_no_icon_larger_than_512_for_full_and_manifest_only() {
    let _guard = trace_lock();
    let identifier = "org.yardtest.lab";

    for (mode_label, manifest_only) in [("manifest-only", true), ("full", false)] {
        for source_size in [512u32, 1024, 1100] {
            let label = format!("{mode_label}-{source_size}px");
            let temp = tempdir();
            let cfg_dir = temp.path().join("product");
            let config = write_config(
                &cfg_dir,
                "Lab Notes",
                "1.0.0",
                identifier,
                "yardlab",
                Some(source_size),
                "",
            );
            let out = temp.path().join("out");
            let args = LinuxArgs {
                manifest_only,
                ..flatpak_args(&config, &out)
            };
            let host = if manifest_only {
                host_without_cargo("linux", None)
            } else {
                host_with_cargo(temp.path(), "linux")
            };
            let mut runner = FlatpakRunner::new(temp.path());

            let bundled = bundle_linux_flatpak(&args, &host, &Interrupt::default(), &mut runner)
                .unwrap_or_else(|err| {
                    panic!("{label}: bundle_linux_flatpak should succeed: {err}")
                });

            assert_flatpak_hicolor_icons(&bundled.share, identifier, &label);

            let icon_512 = bundled
                .share
                .join(format!("icons/hicolor/512x512/apps/{identifier}.png"));
            let staged_bytes = std::fs::read(&icon_512).unwrap();
            let source_bytes = std::fs::read(cfg_dir.join("icon.png")).unwrap();
            if source_size == 512 {
                assert_eq!(
                    staged_bytes, source_bytes,
                    "{label}: 512px source icon should be copied directly"
                );
            } else {
                assert_ne!(
                    staged_bytes, source_bytes,
                    "{label}: {source_size}px source icon must be downscaled to 512x512"
                );
            }

            let manifest_raw = std::fs::read_to_string(&bundled.manifest).unwrap();
            assert_build_commands_install_no_oversized_icons(
                &manifest_raw,
                Some(&bundled.share),
                identifier,
                &label,
            );
        }
    }
}

#[test]
fn flatpak_manifest_build_commands_install_no_icon_larger_than_512() {
    let _guard = trace_lock();
    let identifier = "org.yardtest.lab";
    let temp = tempdir();
    let cfg_dir = temp.path().join("product");
    let config = write_config(
        &cfg_dir,
        "Lab Notes",
        "1.0.0",
        identifier,
        "yardlab",
        Some(1024),
        "",
    );

    // Pure `flatpak_manifest` seam with a 1024px source icon.
    let product = yard_build_config::read(&config).unwrap();
    let direct_manifest = flatpak_manifest(&product, &yard_target()).unwrap();
    assert_build_commands_install_no_oversized_icons(
        &direct_manifest,
        None,
        identifier,
        "pure-flatpak-manifest-1024px",
    );

    // Both `--manifest-only` and full generation copy or install into `/app/share/icons`
    // without installing any icon directory or PNG larger than 512x512.
    for (mode_label, manifest_only) in [("manifest-only", true), ("full", false)] {
        let out = temp.path().join(format!("out-{mode_label}"));
        let args = LinuxArgs {
            manifest_only,
            ..flatpak_args(&config, &out)
        };
        let host = if manifest_only {
            host_without_cargo("macos", None)
        } else {
            host_with_cargo(temp.path(), "macos")
        };
        let mut runner = FlatpakRunner::new(temp.path());

        let bundled = bundle_linux_flatpak(&args, &host, &Interrupt::default(), &mut runner)
            .unwrap_or_else(|err| {
                panic!("{mode_label}: bundle_linux_flatpak should succeed: {err}")
            });

        let manifest_raw = std::fs::read_to_string(&bundled.manifest).unwrap();
        assert_build_commands_install_no_oversized_icons(
            &manifest_raw,
            Some(&bundled.share),
            identifier,
            mode_label,
        );
    }
}
