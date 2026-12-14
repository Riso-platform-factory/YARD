#![cfg(feature = "dev")]
//! Logging contract for `linux-flatpak` part B (YARD #39) in
//! `bundle_linux_flatpak` and `bundle_linux`:
//! - `bundle-linux` span carries `format = "flatpak"` for Flatpak runs (and
//!   `format = "tarball"` for default tarball runs);
//! - full Flatpak run logs `DEBUG` steps `metadata` < `sources` < `manifest` <
//!   `publish` inside `bundle-linux`, plus a `DEBUG` event with tool name
//!   `cargo vendor` and exit status `0`, with no `WARN` or `ERROR`;
//! - `--manifest-only` Flatpak run logs `metadata` < `manifest` < `publish`
//!   without `sources`, and no `WARN` or `ERROR`;
//! - refusals (wrong Flatpak id, missing `cargo`) log an `INFO`
//!   `"refused: ..."` line and never `ERROR` in either log, and never mention
//!   `flatpak-cargo-generator`;
//! - interrupts log an `INFO` `"stopped: interrupted"` line and never `ERROR`;
//! - `cargo vendor` failure (non-zero exit) logs an `ERROR` inside
//!   `bundle-linux` and to the diagnostic log naming `cargo vendor` and its
//!   exit status;
//! - no path other than the product config's own, no environment value
//!   (including ambient `CARGO_HOME`), no planted metadata/XML content, and no
//!   raw tool output appears in any span field, event line, diagnostic log
//!   line, or returned failure.
//!
//! Seams required by this test:
//! - `yard_build_config::LinuxRelease::network: bool`
//! - `xtask::LinuxFormat` (`Tarball`, `Flatpak`, `Deb`, `Rpm`)
//! - `xtask::LinuxArgs::{format, manifest_only}`
//! - `xtask::LinuxHost { system, path }`
//! - `xtask::FlatpakBundled` and `xtask::bundle_linux_flatpak`
//! - `bundle-linux` span carrying `format` (`"flatpak"` / `"tarball"`).
//!
//! `yard_log::start` installs a process-wide `log` logger and opens the
//! diagnostic log file, so this test is alone in its file.

#[allow(dead_code)]
mod support;

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use support::{FakeRunner, Recorded, tempdir, under_test};
use tracing::Level;
use xtask::{
    Captured, FlatpakBundled, Interrupt, LinuxArgs, LinuxFormat, LinuxHost, Runner, bundle_linux,
    bundle_linux_flatpak,
};

const PLANTED_ENV_KEY: &str = "FLATPAK_TEST_SECRET_8931";
const PLANTED_ENV_SECRET: &str = "PLANTED_FLATPAK_ENV_VALUE_8931";
const PLANTED_AMBIENT_CARGO_HOME: &str = "planted_ambient_cargo_home_8932";
const PLANTED_COMMENT_TOKEN: &str = "PLANTED_FLATPAK_COMMENT_7201";
const PLANTED_META_DIR: &str = "planted_flatpak_meta_dir_7202";
const PLANTED_META_FILE: &str = "planted_flatpak_meta_7203.metainfo.xml";
const PLANTED_META_SUMMARY: &str = "PLANTED_FLATPAK_SUMMARY_7204";
const PLANTED_ICON_NAME: &str = "planted_flatpak_icon_7205.png";
const PLANTED_BIN_DIR: &str = "planted_flatpak_bin_dir_7206";
const PLANTED_VENDOR_STDOUT: &str = "RAW_FLATPAK_VENDOR_STDOUT_7207";
const PLANTED_VENDOR_STDERR: &str = "RAW_FLATPAK_VENDOR_STDERR_7208";

fn fake_vendor_stdout(directory: &str) -> String {
    format!(
        "# {PLANTED_VENDOR_STDOUT} {PLANTED_ENV_SECRET}\n\
         [source.crates-io]\n\
         replace-with = \"vendored-sources\"\n\
         \n\
         [source.vendored-sources]\n\
         directory = \"{directory}\"\n"
    )
}

type FieldList = Vec<(String, FieldValue)>;
type SpanParents = HashMap<tracing::span::Id, Option<tracing::span::Id>>;

#[derive(Debug, Clone, PartialEq, Eq)]
enum FieldValue {
    Str(String),
    U64(u64),
    I64(i64),
    Bool(bool),
    Debug(String),
}

impl FieldValue {
    fn as_text(&self) -> String {
        match self {
            Self::Str(v) | Self::Debug(v) => v.clone(),
            Self::U64(v) => v.to_string(),
            Self::I64(v) => v.to_string(),
            Self::Bool(v) => v.to_string(),
        }
    }
}

#[derive(Debug)]
enum Record {
    Group {
        id: tracing::span::Id,
        parent: Option<tracing::span::Id>,
        name: &'static str,
        fields: Vec<(String, FieldValue)>,
    },
    Line {
        group: Option<tracing::span::Id>,
        level: Level,
        fields: Vec<(String, FieldValue)>,
    },
}

#[derive(Default)]
struct Fields(Vec<(String, FieldValue)>);
impl tracing::field::Visit for Fields {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0
            .push((field.name().into(), FieldValue::Str(value.into())));
    }
    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.0.push((field.name().into(), FieldValue::U64(value)));
    }
    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.0.push((field.name().into(), FieldValue::I64(value)));
    }
    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.0.push((field.name().into(), FieldValue::Bool(value)));
    }
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let debug = format!("{value:?}");
        let value = debug
            .strip_prefix('"')
            .and_then(|inner| inner.strip_suffix('"'))
            .unwrap_or(debug.as_str());
        self.0
            .push((field.name().into(), FieldValue::Debug(value.into())));
    }
}

#[derive(Clone, Default)]
struct Trace {
    records: Arc<Mutex<Vec<Record>>>,
    open: Arc<Mutex<Vec<tracing::span::Id>>>,
}

impl tracing::Subscriber for Trace {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        let parent = self.open.lock().unwrap().last().cloned();
        let mut records = self.records.lock().unwrap();
        let id = tracing::span::Id::from_u64(records.len() as u64 + 1);
        records.push(Record::Group {
            id: id.clone(),
            parent,
            name: attributes.metadata().name(),
            fields: fields.0,
        });
        id
    }
    fn record(&self, id: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        let mut records = self.records.lock().unwrap();
        for record in records.iter_mut() {
            if let Record::Group {
                id: span_id,
                fields: span_fields,
                ..
            } = record
                && span_id == id
            {
                span_fields.extend(fields.0);
                break;
            }
        }
    }
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let group = self.open.lock().unwrap().last().cloned();
        self.records.lock().unwrap().push(Record::Line {
            group,
            level: *event.metadata().level(),
            fields: fields.0,
        });
    }
    fn enter(&self, id: &tracing::span::Id) {
        self.open.lock().unwrap().push(id.clone());
    }
    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(self.open.lock().unwrap().pop().as_ref(), Some(id));
    }
}

struct FlatpakRunner {
    inner: FakeRunner,
    vendor_exit_code: i32,
    interrupt_on_vendor: Option<Interrupt>,
}

impl FlatpakRunner {
    fn new(folder: &Path) -> Self {
        Self {
            inner: FakeRunner::new(folder),
            vendor_exit_code: 0,
            interrupt_on_vendor: None,
        }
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

    fn run_git(&mut self, command: &Command) -> Result<std::process::Output, String> {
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
        git.current_dir(
            command
                .get_current_dir()
                .map(Path::to_path_buf)
                .unwrap_or_else(xtask::repository),
        );
        git.args(command.get_args());
        git.output()
            .map_err(|err| format!("could not run git: {err}"))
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

    fn vendor_positional_arg(args: &[String]) -> Option<String> {
        let pos = args
            .iter()
            .position(|arg| arg == "vendor")
            .map_or(args.len(), |i| i + 1);
        let sub = &args[pos..];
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

    fn record_vendor(&mut self, command: &Command) -> Recorded {
        let recorded = Recorded {
            program: "cargo".to_owned(),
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
        if let Some(interrupt) = &self.interrupt_on_vendor {
            interrupt.set();
        }
        recorded
    }

    fn populate_vendor_if_ok(&self, recorded: &Recorded) -> String {
        let vendor_arg = Self::vendor_positional_arg(&recorded.args);
        let dir_label = vendor_arg.as_deref().unwrap_or("vendor");
        if self.vendor_exit_code == 0 {
            let base = recorded.dir.clone().unwrap_or_else(xtask::repository);
            let vendor_dir = {
                let p = Path::new(dir_label);
                if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    base.join(p)
                }
            };
            let crate_dir = vendor_dir.join("alpha-0.1.0");
            std::fs::create_dir_all(crate_dir.join("src")).unwrap();
            std::fs::write(
                crate_dir.join("Cargo.toml"),
                "[package]\nname = \"alpha\"\nversion = \"0.1.0\"\n",
            )
            .unwrap();
            std::fs::write(crate_dir.join("src/lib.rs"), "pub fn alpha() {}\n").unwrap();
            std::fs::write(
                crate_dir.join(".cargo-checksum.json"),
                r#"{"files":{},"package":null}"#,
            )
            .unwrap();
        }
        fake_vendor_stdout(dir_label)
    }
}

impl Runner for FlatpakRunner {
    fn run(&mut self, command: &mut Command) -> Result<(), String> {
        if Self::is_tar(command) {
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
            let recorded = self.record_vendor(command);
            if self.vendor_exit_code != 0 {
                return Err(format!(
                    "cargo vendor exited with exit status: {}",
                    self.vendor_exit_code
                ));
            }
            let _ = self.populate_vendor_if_ok(&recorded);
            return Ok(());
        }
        self.inner.run(command)
    }

    fn output(&mut self, command: &mut Command) -> Result<Vec<u8>, String> {
        if Self::is_tar(command) {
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
            let recorded = self.record_vendor(command);
            if self.vendor_exit_code != 0 {
                return Err(format!(
                    "cargo vendor exited with exit status: {}",
                    self.vendor_exit_code
                ));
            }
            let stdout = self.populate_vendor_if_ok(&recorded);
            return Ok(stdout.into_bytes());
        }
        self.inner.output(command)
    }

    fn report(&mut self, command: &mut Command) -> Result<(bool, Vec<u8>), String> {
        if Self::is_tar(command) {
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
            return Err("unexpected tar invocation: xtask writes vendor.tar directly".into());
        }
        self.inner.input(command, input)
    }

    fn capture(&mut self, command: &mut Command) -> Result<Captured, String> {
        if Self::is_tar(command) {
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
            let recorded = self.record_vendor(command);
            let stdout = self.populate_vendor_if_ok(&recorded);
            return Ok(Captured {
                success: self.vendor_exit_code == 0,
                status: format!("exit status: {}", self.vendor_exit_code),
                stdout: stdout.into_bytes(),
                stderr: format!("{PLANTED_VENDOR_STDERR} {PLANTED_ENV_SECRET}\n").into_bytes(),
            });
        }
        self.inner.capture(command)
    }
}

fn capture_flatpak(
    args: &LinuxArgs,
    host: &LinuxHost,
    interrupt: &Interrupt,
    runner: &mut FlatpakRunner,
) -> (Result<FlatpakBundled, xtask::Failure>, Vec<Record>) {
    let trace = Trace::default();
    let result = tracing::subscriber::with_default(trace.clone(), || {
        bundle_linux_flatpak(args, host, interrupt, runner)
    });
    let records = Arc::try_unwrap(trace.records)
        .expect("trace has no remaining clones")
        .into_inner()
        .unwrap();
    (result, records)
}

fn span_parents(records: &[Record]) -> SpanParents {
    records
        .iter()
        .filter_map(|record| match record {
            Record::Group { id, parent, .. } => Some((id.clone(), parent.clone())),
            Record::Line { .. } => None,
        })
        .collect()
}

fn in_subtree<'a>(
    parents: &'a SpanParents,
    mut current: Option<&'a tracing::span::Id>,
    root: &tracing::span::Id,
) -> bool {
    while let Some(id) = current {
        if id == root {
            return true;
        }
        current = parents.get(id).and_then(|parent| parent.as_ref());
    }
    false
}

fn bundle_linux_group(records: &[Record]) -> (tracing::span::Id, FieldList) {
    let groups: Vec<_> = records
        .iter()
        .filter_map(|record| match record {
            Record::Group {
                id, name, fields, ..
            } if *name == "bundle-linux" => Some((id.clone(), fields.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        groups.len(),
        1,
        "expected exactly one bundle-linux group: {records:?}"
    );
    groups.into_iter().next().unwrap()
}

fn message_of(fields: &[(String, FieldValue)]) -> String {
    fields
        .iter()
        .find(|(k, _)| k == "message")
        .map(|(_, v)| v.as_text())
        .unwrap_or_default()
}

fn event_reports_vendor_status(fields: &[(String, FieldValue)], expected_code: i64) -> bool {
    let expected_str = expected_code.to_string();
    let mentions_tool = fields
        .iter()
        .any(|(_, v)| v.as_text().contains("cargo vendor"));
    if !mentions_tool {
        return false;
    }
    fields.iter().any(|(k, v)| {
        let key = k.to_ascii_lowercase();
        let status_key = key.contains("status") || key.contains("exit") || key.contains("code");
        match v {
            FieldValue::U64(n) if status_key => expected_code >= 0 && *n == expected_code as u64,
            FieldValue::I64(n) if status_key => *n == expected_code,
            FieldValue::Str(text) | FieldValue::Debug(text) => {
                if status_key {
                    text == &expected_str
                        || text.contains(&format!("exit status: {expected_str}"))
                        || text.contains(&format!("exit code: {expected_str}"))
                } else if key == "message" {
                    text.contains(&format!("exit status: {expected_str}"))
                        || text.contains(&format!("exit code: {expected_str}"))
                        || text.contains(&format!("status {expected_str}"))
                        || text.contains(&format!("status={expected_str}"))
                } else {
                    false
                }
            }
            _ => false,
        }
    })
}

fn assert_redacted_text(
    label: &str,
    where_found: &str,
    text: &str,
    allowed_config_paths: &[&str],
    disallowed_markers: &[&str],
) {
    let secret_markers = [
        PLANTED_ENV_SECRET,
        PLANTED_ENV_KEY,
        PLANTED_AMBIENT_CARGO_HOME,
        PLANTED_COMMENT_TOKEN,
        PLANTED_META_DIR,
        PLANTED_META_FILE,
        PLANTED_META_SUMMARY,
        PLANTED_ICON_NAME,
        PLANTED_BIN_DIR,
        PLANTED_VENDOR_STDOUT,
        PLANTED_VENDOR_STDERR,
        "<component",
        "<summary",
        "flatpak-cargo-generator",
        "cargo-sources.json",
        "cargo-config.toml",
        "Cargo.lock",
        "vendored-sources",
        "vendor.tar",
    ];
    for marker in secret_markers {
        assert!(
            !text.contains(marker),
            "{label}: {where_found} leaked forbidden token {marker:?} in {text:?}"
        );
    }

    let mut scrubbed = text.to_owned();
    for allowed in allowed_config_paths {
        scrubbed = scrubbed.replace(allowed, "");
    }
    assert!(
        !scrubbed.contains('/')
            && !scrubbed.contains('\\')
            && !scrubbed.contains(".toml")
            && !scrubbed.contains(".json")
            && !scrubbed.contains(".xml")
            && !scrubbed.contains(".png")
            && !scrubbed.contains(".lock")
            && !scrubbed.contains(".tar")
            && !scrubbed.contains(".gz")
            && !scrubbed.contains(".zst")
            && !scrubbed.contains(".bundle-"),
        "{label}: {where_found} leaked disallowed path in {text:?} (allowed only {allowed_config_paths:?})"
    );
    for marker in disallowed_markers {
        assert!(
            !scrubbed.contains(marker),
            "{label}: {where_found} leaked disallowed marker {marker:?} in {text:?}"
        );
    }
}

fn assert_redacted_trace(
    label: &str,
    records: &[Record],
    allowed_config_path: &str,
    disallowed_markers: &[&str],
) {
    assert!(
        records
            .iter()
            .all(|record| !matches!(record, Record::Line { group: None, .. })),
        "{label}: every line must be inside a group: {records:?}"
    );
    for record in records {
        let (kind, fields) = match record {
            Record::Group { fields, .. } => ("span", fields.as_slice()),
            Record::Line { fields, .. } => ("event", fields.as_slice()),
        };
        for (key, value) in fields {
            if key == "log.file" {
                let text = value.as_text();
                for marker in disallowed_markers {
                    assert!(
                        !text.contains(marker),
                        "{label}: {kind} field {key:?} leaked marker {marker:?}: {text:?}"
                    );
                }
                continue;
            }
            assert_redacted_text(
                label,
                &format!("{kind} field {key:?}"),
                &value.as_text(),
                &[allowed_config_path],
                disallowed_markers,
            );
        }
    }
}

fn write_config(dir: &Path, filename: &str, identifier: &str, extra: &str) -> PathBuf {
    let icon = dir.join(PLANTED_ICON_NAME);
    if !icon.exists() {
        std::fs::copy(under_test("plain").with_file_name("icon.png"), &icon).unwrap();
    }
    let path = dir.join(filename);
    std::fs::write(
        &path,
        format!(
            "name = \"Lab\"\n\
             version = \"1.0.0\"\n\
             identifier = {identifier:?}\n\
             url_scheme = \"yardlab\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n\
             {extra}"
        ),
    )
    .unwrap();
    path
}

fn host_with_cargo(temp: &Path) -> LinuxHost {
    let bin = temp.join(PLANTED_BIN_DIR);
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
        system: "macos".into(),
        path: Some(OsString::from(bin)),
    }
}

struct RefusedCase {
    label: &'static str,
    config_path: PathBuf,
    args: LinuxArgs,
    host: LinuxHost,
}

#[test]
fn bundle_linux_flatpak_logs_format_steps_tool_status_and_redacts_paths_env_and_tool_output() {
    let logs = tempdir();
    let fixture = tempdir();
    let ambient_cargo_home = fixture.path().join(PLANTED_AMBIENT_CARGO_HOME);
    // SAFETY: this test is alone in its binary and sets env vars before any
    // thread reads them.
    unsafe {
        std::env::set_var("XTASK_FLATPAK_LOG_LIFECYCLE", "off");
        std::env::set_var(PLANTED_ENV_KEY, PLANTED_ENV_SECRET);
        std::env::set_var("CARGO_HOME", &ambient_cargo_home);
    }
    yard_log::start(yard_product::Product::new(
        "xtask-flatpak-log",
        "0.1.0",
        "dev.yard.xtask-flatpak-log",
    ));
    yard_log::open_files(logs.path());

    let fixture_root = fixture.path().display().to_string();
    let repo_root = xtask::repository().display().to_string();
    let diag_path = logs.path().join("xtask-flatpak-log.log");

    let meta_dir = fixture.path().join(PLANTED_META_DIR);
    std::fs::create_dir_all(&meta_dir).unwrap();
    std::fs::write(
        meta_dir.join(PLANTED_META_FILE),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <component type=\"desktop-application\">\n\
               <id>org.yardtest.lab</id>\n\
               <metadata_license>CC0-1.0</metadata_license>\n\
               <project_license>MIT</project_license>\n\
               <summary>{PLANTED_META_SUMMARY}</summary>\n\
               <description><p>Structured notes.</p></description>\n\
             </component>\n"
        ),
    )
    .unwrap();

    let cfg_full = write_config(
        fixture.path(),
        "planted_flatpak_full_9101.toml",
        "org.yardtest.lab",
        &format!(
            "[release.linux]\n\
             comment = \"{PLANTED_COMMENT_TOKEN}\"\n\
             categories = [\"Utility\", \"TextEditor\"]\n\
             metainfo = \"{PLANTED_META_DIR}/{PLANTED_META_FILE}\"\n\
             network = true\n"
        ),
    );
    let cfg_bad_id = write_config(
        fixture.path(),
        "planted_flatpak_bad_id_9102.toml",
        "com.example",
        "",
    );

    const OUT_FULL: &str = "planted_flatpak_out_full_9201";
    const OUT_MANIFEST_ONLY: &str = "planted_flatpak_out_only_9202";
    const OUT_REFUSED_ID: &str = "planted_flatpak_out_refid_9203";
    const OUT_REFUSED_TOOL: &str = "planted_flatpak_out_reftool_9204";
    const OUT_INTERRUPT: &str = "planted_flatpak_out_int_9205";
    const OUT_FAIL: &str = "planted_flatpak_out_fail_9206";

    let disallowed_markers = [
        OUT_FULL,
        OUT_MANIFEST_ONLY,
        OUT_REFUSED_ID,
        OUT_REFUSED_TOOL,
        OUT_INTERRUPT,
        OUT_FAIL,
        fixture_root.as_str(),
        repo_root.as_str(),
    ];
    let host = host_with_cargo(fixture.path());

    // 1. Successful full Flatpak run: format="flatpak", steps metadata < sources < manifest < publish,
    //    and tool name `cargo vendor` + exit status 0 logged at DEBUG, no WARN/ERROR.
    {
        let args = LinuxArgs {
            format: LinuxFormat::Flatpak,
            config: Some(cfg_full.clone()),
            out: Some(fixture.path().join(OUT_FULL)),
            ..LinuxArgs::default()
        };
        let mut runner = FlatpakRunner::new(fixture.path());
        let (result, records) = capture_flatpak(&args, &host, &Interrupt::default(), &mut runner);
        let bundled = result.expect("full Flatpak run should succeed");
        assert_eq!(
            bundled.sources,
            Some(fixture.path().join(OUT_FULL).join("vendor.tar")),
            "full Flatpak run must publish uncompressed vendor.tar"
        );
        assert!(
            !runner.inner.programs().contains(&"tar"),
            "Flatpak run must not invoke system tar: {:?}",
            runner.inner.programs()
        );

        let (group_id, group_fields) = bundle_linux_group(&records);
        assert!(
            group_fields
                .iter()
                .any(|(k, v)| k == "format" && v.as_text() == "flatpak"),
            "bundle-linux span must have format=\"flatpak\": {group_fields:?}"
        );

        let parents = span_parents(&records);
        let subtree_lines: Vec<(Level, &[(String, FieldValue)])> = records
            .iter()
            .filter_map(|r| match r {
                Record::Line {
                    group,
                    level,
                    fields,
                } if in_subtree(&parents, group.as_ref(), &group_id) => {
                    Some((*level, fields.as_slice()))
                }
                _ => None,
            })
            .collect();

        assert!(
            !subtree_lines
                .iter()
                .any(|(level, _)| matches!(*level, Level::WARN | Level::ERROR)),
            "successful run must not log WARN or ERROR: {subtree_lines:?}"
        );

        let step_pos = |name: &str| {
            subtree_lines
                .iter()
                .position(|(level, fields)| *level == Level::DEBUG && message_of(fields) == name)
                .unwrap_or_else(|| {
                    panic!("expected DEBUG step `{name}` inside bundle-linux: {subtree_lines:?}")
                })
        };
        let positions = [
            step_pos("metadata"),
            step_pos("sources"),
            step_pos("manifest"),
            step_pos("publish"),
        ];
        assert!(
            positions.windows(2).all(|w| w[0] < w[1]),
            "expected DEBUG steps metadata < sources < manifest < publish, got {positions:?}: {subtree_lines:?}"
        );

        assert!(
            subtree_lines
                .iter()
                .any(|(level, fields)| *level == Level::DEBUG
                    && event_reports_vendor_status(fields, 0)),
            "expected a DEBUG event recording `cargo vendor` and exit status 0: {subtree_lines:?}"
        );

        assert_redacted_trace(
            "flatpak-full",
            &records,
            &cfg_full.display().to_string(),
            &disallowed_markers,
        );
    }

    // 2. Successful `--manifest-only` run: metadata < manifest < publish, no sources, no WARN/ERROR.
    {
        let args = LinuxArgs {
            format: LinuxFormat::Flatpak,
            manifest_only: true,
            config: Some(cfg_full.clone()),
            out: Some(fixture.path().join(OUT_MANIFEST_ONLY)),
            ..LinuxArgs::default()
        };
        let no_tool_host = LinuxHost {
            system: "macos".into(),
            path: None,
        };
        let mut runner = FlatpakRunner::new(fixture.path());
        let (result, records) =
            capture_flatpak(&args, &no_tool_host, &Interrupt::default(), &mut runner);
        result.expect("manifest-only Flatpak run should succeed");

        let (group_id, group_fields) = bundle_linux_group(&records);
        assert!(
            group_fields
                .iter()
                .any(|(k, v)| k == "format" && v.as_text() == "flatpak"),
            "manifest-only: bundle-linux span must have format=\"flatpak\": {group_fields:?}"
        );
        let parents = span_parents(&records);
        let subtree_lines: Vec<(Level, String)> = records
            .iter()
            .filter_map(|r| match r {
                Record::Line {
                    group,
                    level,
                    fields,
                } if in_subtree(&parents, group.as_ref(), &group_id) => {
                    Some((*level, message_of(fields)))
                }
                _ => None,
            })
            .collect();
        assert!(
            !subtree_lines
                .iter()
                .any(|(level, _)| matches!(*level, Level::WARN | Level::ERROR)),
            "manifest-only: must not log WARN or ERROR: {subtree_lines:?}"
        );
        let step_pos = |name: &str| {
            subtree_lines
                .iter()
                .position(|(level, msg)| *level == Level::DEBUG && msg == name)
                .unwrap_or_else(|| {
                    panic!("manifest-only: expected DEBUG step `{name}`: {subtree_lines:?}")
                })
        };
        let positions = [
            step_pos("metadata"),
            step_pos("manifest"),
            step_pos("publish"),
        ];
        assert!(
            positions.windows(2).all(|w| w[0] < w[1]),
            "manifest-only: expected metadata < manifest < publish: {subtree_lines:?}"
        );
        assert!(
            !subtree_lines.iter().any(|(_, msg)| msg == "sources"),
            "manifest-only: must not log sources step: {subtree_lines:?}"
        );
        assert_redacted_trace(
            "flatpak-manifest-only",
            &records,
            &cfg_full.display().to_string(),
            &disallowed_markers,
        );
    }

    // 3. Refusals (wrong Flatpak id, missing cargo): INFO `refused: ...`, never ERROR.
    let refused_cases = [
        RefusedCase {
            label: "wrong-flatpak-id",
            config_path: cfg_bad_id.clone(),
            args: LinuxArgs {
                format: LinuxFormat::Flatpak,
                config: Some(cfg_bad_id.clone()),
                out: Some(fixture.path().join(OUT_REFUSED_ID)),
                ..LinuxArgs::default()
            },
            host: host.clone(),
        },
        RefusedCase {
            label: "missing-cargo",
            config_path: cfg_full.clone(),
            args: LinuxArgs {
                format: LinuxFormat::Flatpak,
                config: Some(cfg_full.clone()),
                out: Some(fixture.path().join(OUT_REFUSED_TOOL)),
                ..LinuxArgs::default()
            },
            host: LinuxHost {
                system: "macos".into(),
                path: None,
            },
        },
    ];
    for case in refused_cases {
        let mut runner = FlatpakRunner::new(fixture.path());
        let (result, records) =
            capture_flatpak(&case.args, &case.host, &Interrupt::default(), &mut runner);
        let err = result.expect_err(&format!("{} must be refused", case.label));
        assert!(err.is_refusal(), "{}: {err:?}", case.label);
        assert!(
            !err.reason.contains("flatpak-cargo-generator"),
            "{}: refusal must never mention flatpak-cargo-generator: {err}",
            case.label
        );

        let (group_id, group_fields) = bundle_linux_group(&records);
        assert!(
            group_fields
                .iter()
                .any(|(k, v)| k == "format" && v.as_text() == "flatpak"),
            "{}: bundle-linux span must have format=\"flatpak\": {group_fields:?}",
            case.label
        );
        assert!(
            !records.iter().any(|r| matches!(
                r,
                Record::Line {
                    level: Level::ERROR,
                    ..
                }
            )),
            "{}: refusal must never log ERROR: {records:?}",
            case.label
        );
        assert!(
            records.iter().any(|r| match r {
                Record::Line {
                    group,
                    level: Level::INFO,
                    fields,
                } if group.as_ref() == Some(&group_id) => {
                    message_of(fields).starts_with("refused: ")
                }
                _ => false,
            }),
            "{}: refusal must log INFO `refused: ...`: {records:?}",
            case.label
        );
        assert_redacted_trace(
            case.label,
            &records,
            &case.config_path.display().to_string(),
            &disallowed_markers,
        );
    }

    // 4. Interrupt during `cargo vendor`: INFO `stopped: interrupted`, never ERROR.
    {
        let interrupt = Interrupt::default();
        let mut runner = FlatpakRunner::new(fixture.path());
        runner.interrupt_on_vendor = Some(interrupt.clone());
        let args = LinuxArgs {
            format: LinuxFormat::Flatpak,
            config: Some(cfg_full.clone()),
            out: Some(fixture.path().join(OUT_INTERRUPT)),
            ..LinuxArgs::default()
        };
        let (result, records) = capture_flatpak(&args, &host, &interrupt, &mut runner);
        assert!(result.is_err());

        let (group_id, group_fields) = bundle_linux_group(&records);
        assert!(
            group_fields
                .iter()
                .any(|(k, v)| k == "format" && v.as_text() == "flatpak"),
            "interrupt: bundle-linux span must have format=\"flatpak\": {group_fields:?}"
        );
        assert!(
            !records.iter().any(|r| matches!(
                r,
                Record::Line {
                    level: Level::ERROR,
                    ..
                }
            )),
            "interrupt must never log ERROR: {records:?}"
        );
        assert!(
            records.iter().any(|r| match r {
                Record::Line {
                    group,
                    level: Level::INFO,
                    fields,
                } if group.as_ref() == Some(&group_id) => {
                    message_of(fields) == "stopped: interrupted"
                }
                _ => false,
            }),
            "interrupt must log INFO `stopped: interrupted`: {records:?}"
        );
        assert_redacted_trace(
            "flatpak-interrupt",
            &records,
            &cfg_full.display().to_string(),
            &disallowed_markers,
        );
    }

    log::logger().flush();
    let diag_before_failure = std::fs::read_to_string(&diag_path).unwrap_or_default();
    assert!(
        !diag_before_failure.contains("ERROR"),
        "no ERROR should appear in diagnostic log before a real failure:\n{diag_before_failure}"
    );

    // 5. Real failure: `cargo vendor` exits with status 101 (with planted raw stdout/stderr + env value).
    {
        let args = LinuxArgs {
            format: LinuxFormat::Flatpak,
            config: Some(cfg_full.clone()),
            out: Some(fixture.path().join(OUT_FAIL)),
            ..LinuxArgs::default()
        };
        let mut runner = FlatpakRunner::new(fixture.path());
        runner.vendor_exit_code = 101;
        let (result, records) = capture_flatpak(&args, &host, &Interrupt::default(), &mut runner);
        let err = result.expect_err("cargo vendor failure must fail");
        assert!(!err.is_refusal(), "{err:?}");

        for forbidden in [
            PLANTED_VENDOR_STDOUT,
            PLANTED_VENDOR_STDERR,
            PLANTED_ENV_SECRET,
            PLANTED_AMBIENT_CARGO_HOME,
            PLANTED_BIN_DIR,
            "flatpak-cargo-generator",
        ] {
            assert!(
                !err.reason.contains(forbidden),
                "failure reason leaked {forbidden:?}: {}",
                err.reason
            );
        }

        let (group_id, group_fields) = bundle_linux_group(&records);
        assert!(
            group_fields
                .iter()
                .any(|(k, v)| k == "format" && v.as_text() == "flatpak"),
            "failure: bundle-linux span must have format=\"flatpak\": {group_fields:?}"
        );
        let parents = span_parents(&records);
        let subtree_lines: Vec<(Level, &[(String, FieldValue)])> = records
            .iter()
            .filter_map(|r| match r {
                Record::Line {
                    group,
                    level,
                    fields,
                } if in_subtree(&parents, group.as_ref(), &group_id) => {
                    Some((*level, fields.as_slice()))
                }
                _ => None,
            })
            .collect();
        assert!(
            subtree_lines
                .iter()
                .any(|(level, _)| *level == Level::ERROR),
            "cargo vendor failure must log ERROR inside bundle-linux: {subtree_lines:?}"
        );
        assert!(
            subtree_lines
                .iter()
                .any(|(_, fields)| event_reports_vendor_status(fields, 101)),
            "cargo vendor failure must log tool name `cargo vendor` and exit status 101: {subtree_lines:?}"
        );

        assert_redacted_trace(
            "flatpak-vendor-failure",
            &records,
            &cfg_full.display().to_string(),
            &disallowed_markers,
        );

        log::logger().flush();
        let diag = std::fs::read_to_string(&diag_path).unwrap();
        let error_lines: Vec<&str> = diag.lines().filter(|l| l.contains("ERROR")).collect();
        assert!(
            !error_lines.is_empty(),
            "cargo vendor failure must write ERROR to diagnostic log:\n{diag}"
        );
        assert!(
            error_lines
                .iter()
                .any(|l| l.contains("cargo vendor") && l.contains("101")),
            "diagnostic log ERROR must record tool name `cargo vendor` and exit status 101:\n{diag}"
        );
        for line in &error_lines {
            assert_redacted_text(
                "flatpak-vendor-failure",
                "diagnostic log ERROR line",
                line,
                &[&cfg_full.display().to_string()],
                &disallowed_markers,
            );
        }
        for step_name in ["metadata", "sources", "manifest", "publish"] {
            assert!(
                !diag
                    .lines()
                    .any(|line| line.ends_with(&format!(" {step_name}"))),
                "tracing DEBUG step {step_name:?} must stay out of diagnostic log:\n{diag}"
            );
        }
    }

    // 6. Default tarball run also logs `format="tarball"` on `bundle-linux`.
    {
        let tarball_args = LinuxArgs {
            config: Some(under_test("plain")),
            out: Some(fixture.path().join("out-tarball")),
            ..LinuxArgs::default()
        };
        let trace = Trace::default();
        let result = tracing::subscriber::with_default(trace.clone(), || {
            bundle_linux(
                &tarball_args,
                "linux",
                &Interrupt::default(),
                &mut FakeRunner::new(fixture.path()),
            )
        });
        result.expect("default tarball run should succeed");
        let records = Arc::try_unwrap(trace.records)
            .expect("trace has no remaining clones")
            .into_inner()
            .unwrap();
        let (_, group_fields) = bundle_linux_group(&records);
        assert!(
            group_fields
                .iter()
                .any(|(k, v)| k == "format" && v.as_text() == "tarball"),
            "default tarball run must log format=\"tarball\" on bundle-linux: {group_fields:?}"
        );
    }
}
