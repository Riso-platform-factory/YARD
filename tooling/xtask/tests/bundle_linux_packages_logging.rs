#![cfg(feature = "dev")]
//! Logging contract for `linux-flatpak` part C (YARD #39) in
//! `bundle_linux_package`:
//! - `bundle-linux` span carries `format = "deb"` or `format = "rpm"`;
//! - successful `.deb` and `.rpm` runs log `DEBUG` steps `build`, `metadata`,
//!   `stage`, `package`, and `publish` inside `bundle-linux` (with
//!   `build < stage < package < publish` and `metadata < package`), plus a
//!   `DEBUG` event with the tool name (`cargo-deb` / `cargo-generate-rpm`) and
//!   exit status `0`, and no `WARN` or `ERROR`;
//! - refusals (missing tool, non-Linux host, missing `release.linux.maintainer`
//!   for `.deb`, missing `release.linux.license`, missing
//!   `release.linux.license_file`, missing `release.linux.description`/
//!   `comment`, invalid `version` for `.deb` or `.rpm`, bad
//!   `release.linux.metainfo`) log an `INFO` `"refused: ..."` line inside
//!   `bundle-linux` (naming the backticked config field for config refusals)
//!   and never `ERROR` in either log;
//! - interrupts log an `INFO` `"stopped: interrupted"` line inside
//!   `bundle-linux` and never `ERROR`;
//! - packaging tool failures (non-zero exit) log an `ERROR` inside
//!   `bundle-linux` and to the diagnostic log naming the tool (`cargo-deb` /
//!   `cargo-generate-rpm`) and its numeric exit status;
//! - no path other than the product config's own, no user/environment value,
//!   no maintainer name or maintainer address, no planted metadata/description/
//!   license-file/XML content, and no raw tool output appears in any span
//!   field, event line, diagnostic log line, or returned tool failure.
//!
//! Seams required by this test:
//! - `yard_build_config::LinuxRelease::{license, license_file, description, maintainer}`
//! - `xtask::LinuxFormat::{Deb, Rpm}`
//! - `xtask::LinuxHost { system, path }`
//! - `xtask::LinuxPackageBundled` and `xtask::bundle_linux_package`
//! - `bundle-linux` span carrying `format = "deb"` / `"rpm"`, `DEBUG` steps
//!   `build`, `metadata`, `stage`, `package`, `publish`, tool name + exit
//!   status logging, and sanitized config refusals naming
//!   `` `release.linux.maintainer` ``, `` `release.linux.license` ``,
//!   `` `release.linux.license_file` ``, `` `release.linux.description` ``,
//!   `` `version` ``, and `` `release.linux.metainfo` ``.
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
    Captured, Interrupt, LinuxArgs, LinuxFormat, LinuxHost, LinuxPackageBundled, Runner,
    bundle_linux_package,
};

const PLANTED_ENV_KEY: &str = "LINUX_PKG_TEST_SECRET_8401";
const PLANTED_ENV_SECRET: &str = "PLANTED_LINUX_PKG_ENV_VALUE_8401";
const PLANTED_MAINTAINER_NAME: &str = "PLANTED_PKG_MAINT_NAME_7401";
const PLANTED_MAINTAINER_ADDR: &str = "PLANTED_PKG_MAINT_ADDR_7402";
const PLANTED_MAINTAINER: &str = "PLANTED_PKG_MAINT_NAME_7401 <PLANTED_PKG_MAINT_ADDR_7402>";
const PLANTED_COMMENT_TOKEN: &str = "PLANTED_PKG_COMMENT_7403";
const PLANTED_DESCRIPTION_TOKEN: &str = "PLANTED_PKG_DESCRIPTION_7404";
const PLANTED_META_DIR: &str = "planted_pkg_meta_dir_7405";
const PLANTED_META_FILE: &str = "planted_pkg_meta_7406.metainfo.xml";
const PLANTED_BAD_META_FILE: &str = "planted_pkg_bad_meta_7407.metainfo.xml";
const PLANTED_META_SUMMARY: &str = "PLANTED_PKG_META_SUMMARY_7408";
const PLANTED_WRONG_ID: &str = "PLANTED_PKG_WRONG_ID_7409";
const PLANTED_ICON_NAME: &str = "planted_pkg_icon_7410.png";
const PLANTED_BIN_DIR: &str = "planted_pkg_bin_dir_7411";
const PLANTED_DEB_STDOUT: &str = "RAW_CARGO_DEB_STDOUT_7412";
const PLANTED_DEB_STDERR: &str = "RAW_CARGO_DEB_STDERR_7413";
const PLANTED_RPM_STDOUT: &str = "RAW_CARGO_RPM_STDOUT_7414";
const PLANTED_RPM_STDERR: &str = "RAW_CARGO_RPM_STDERR_7415";
const PLANTED_LICENSE_DIR: &str = "planted_pkg_lic_dir_7416";
const PLANTED_LICENSE_FILE: &str = "planted_pkg_lic_7417.txt";
const PLANTED_LICENSE_TEXT: &str = "PLANTED_PKG_LICENSE_TEXT_7418\n";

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

type ToolHook = Box<dyn FnMut(&Recorded)>;

struct PackageLogRunner {
    inner: FakeRunner,
    tool_exit_code: i32,
    on_tool: Option<ToolHook>,
}

impl PackageLogRunner {
    fn new(folder: &Path) -> Self {
        Self {
            inner: FakeRunner::new(folder),
            tool_exit_code: 0,
            on_tool: None,
        }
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

    fn write_package_if_ok(&self, tool: &'static str, recorded: &Recorded) {
        if self.tool_exit_code != 0 {
            return;
        }
        let mut iter = recorded.args.iter();
        let mut out = None;
        while let Some(arg) = iter.next() {
            if arg == "-o" || arg == "--output" {
                out = iter.next().map(PathBuf::from);
                break;
            }
            if let Some(val) = arg
                .strip_prefix("--output=")
                .or_else(|| arg.strip_prefix("-o="))
            {
                out = Some(PathBuf::from(val));
                break;
            }
        }
        let raw = out.unwrap_or_else(|| panic!("{tool} must pass -o / --output"));
        let path = if raw.is_absolute() {
            raw
        } else {
            recorded
                .dir
                .clone()
                .unwrap_or_else(xtask::repository)
                .join(raw)
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, b"fake-package-payload").unwrap();
    }

    fn planted_output(tool: &'static str) -> (String, String) {
        match tool {
            "cargo-deb" => (
                format!("{PLANTED_DEB_STDOUT} {PLANTED_MAINTAINER_ADDR} {PLANTED_ENV_SECRET}\n"),
                format!("{PLANTED_DEB_STDERR} {PLANTED_MAINTAINER_ADDR} {PLANTED_ENV_SECRET}\n"),
            ),
            "cargo-generate-rpm" => (
                format!("{PLANTED_RPM_STDOUT} {PLANTED_MAINTAINER_ADDR} {PLANTED_ENV_SECRET}\n"),
                format!("{PLANTED_RPM_STDERR} {PLANTED_MAINTAINER_ADDR} {PLANTED_ENV_SECRET}\n"),
            ),
            _ => unreachable!(),
        }
    }
}

impl Runner for PackageLogRunner {
    fn run(&mut self, command: &mut Command) -> Result<(), String> {
        if let Some(tool) = Self::tool_name(command) {
            let recorded = self.record_tool(tool, command);
            if self.tool_exit_code != 0 {
                return Err(format!(
                    "{tool} exited with exit status: {}",
                    self.tool_exit_code
                ));
            }
            self.write_package_if_ok(tool, &recorded);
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
            self.write_package_if_ok(tool, &recorded);
            return Ok(Self::planted_output(tool).0.into_bytes());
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
            self.write_package_if_ok(tool, &recorded);
            let (stdout, stderr) = Self::planted_output(tool);
            return Ok(Captured {
                success: self.tool_exit_code == 0,
                status: format!("exit status: {}", self.tool_exit_code),
                stdout: stdout.into_bytes(),
                stderr: stderr.into_bytes(),
            });
        }
        self.inner.capture(command)
    }
}

fn capture_package(
    args: &LinuxArgs,
    host: &LinuxHost,
    interrupt: &Interrupt,
    runner: &mut PackageLogRunner,
) -> (Result<LinuxPackageBundled, xtask::Failure>, Vec<Record>) {
    let trace = Trace::default();
    let result = tracing::subscriber::with_default(trace.clone(), || {
        bundle_linux_package(args, host, interrupt, runner)
    });
    let records = Arc::try_unwrap(trace.records)
        .expect("trace has no remaining clones")
        .into_inner()
        .unwrap();
    (result, records)
}

fn span_parents(records: &[Record]) -> HashMap<tracing::span::Id, Option<tracing::span::Id>> {
    records
        .iter()
        .filter_map(|record| match record {
            Record::Group { id, parent, .. } => Some((id.clone(), parent.clone())),
            Record::Line { .. } => None,
        })
        .collect()
}

fn in_subtree<'a>(
    parents: &'a HashMap<tracing::span::Id, Option<tracing::span::Id>>,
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

fn bundle_linux_group(records: &[Record]) -> (tracing::span::Id, Vec<(String, FieldValue)>) {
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

fn field_of(fields: &[(String, FieldValue)], key: &str) -> Option<String> {
    fields
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_text())
}

fn message_of(fields: &[(String, FieldValue)]) -> String {
    field_of(fields, "message").unwrap_or_default()
}

fn event_reports_tool_status(
    fields: &[(String, FieldValue)],
    expected_tool: &str,
    expected_code: i64,
) -> bool {
    let expected_str = expected_code.to_string();
    let mentions_tool = fields
        .iter()
        .any(|(_, v)| v.as_text().contains(expected_tool));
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
        PLANTED_MAINTAINER_NAME,
        PLANTED_MAINTAINER_ADDR,
        PLANTED_MAINTAINER,
        PLANTED_COMMENT_TOKEN,
        PLANTED_DESCRIPTION_TOKEN,
        PLANTED_META_DIR,
        PLANTED_META_FILE,
        PLANTED_BAD_META_FILE,
        PLANTED_META_SUMMARY,
        PLANTED_WRONG_ID,
        PLANTED_ICON_NAME,
        PLANTED_BIN_DIR,
        PLANTED_DEB_STDOUT,
        PLANTED_DEB_STDERR,
        PLANTED_RPM_STDOUT,
        PLANTED_RPM_STDERR,
        PLANTED_LICENSE_DIR,
        PLANTED_LICENSE_FILE,
        "PLANTED_PKG_LICENSE_TEXT_7418",
        "<component",
        "<summary",
        "Cargo.toml",
        "yard-binary",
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
            && !scrubbed.contains(".deb")
            && !scrubbed.contains(".rpm")
            && !scrubbed.contains(".xml")
            && !scrubbed.contains(".png")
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

fn write_config(dir: &Path, filename: &str, extra: &str) -> PathBuf {
    write_config_version(dir, filename, "1.0.0", extra)
}

fn write_config_version(dir: &Path, filename: &str, version: &str, extra: &str) -> PathBuf {
    let icon = dir.join(PLANTED_ICON_NAME);
    if !icon.exists() {
        std::fs::copy(under_test("plain").with_file_name("icon.png"), &icon).unwrap();
    }
    let path = dir.join(filename);
    std::fs::write(
        &path,
        format!(
            "name = \"Lab\"\n\
             version = \"{version}\"\n\
             identifier = \"org.yardtest.lab\"\n\
             url_scheme = \"yardlab\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n\
             {extra}"
        ),
    )
    .unwrap();
    path
}

fn host_with_both_tools(temp: &Path) -> LinuxHost {
    let bin = temp.join(PLANTED_BIN_DIR);
    std::fs::create_dir_all(&bin).unwrap();
    for tool in ["cargo-deb", "cargo-generate-rpm"] {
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

#[test]
fn bundle_linux_packages_log_format_steps_tool_status_and_redact_paths_maintainer_and_tool_output()
{
    let logs = tempdir();
    // SAFETY: this test is alone in its binary and sets env vars before any
    // thread reads them.
    unsafe {
        std::env::set_var("XTASK_LINUX_PKG_LOG_LIFECYCLE", "off");
        std::env::set_var(PLANTED_ENV_KEY, PLANTED_ENV_SECRET);
    }
    yard_log::start(yard_product::Product::new(
        "xtask-linux-pkg-log",
        "0.1.0",
        "dev.yard.xtask-linux-pkg-log",
    ));
    yard_log::open_files(logs.path());

    let fixture = tempdir();
    let fixture_root = fixture.path().display().to_string();
    let repo_root = xtask::repository().display().to_string();
    let diag_path = logs.path().join("xtask-linux-pkg-log.log");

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
    std::fs::write(
        fixture.path().join(PLANTED_BAD_META_FILE),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <component type=\"desktop-application\">\n\
               <id>org.other.{PLANTED_WRONG_ID}</id>\n\
               <metadata_license>CC0-1.0</metadata_license>\n\
               <project_license>MIT</project_license>\n\
               <summary>{PLANTED_META_SUMMARY}</summary>\n\
             </component>\n"
        ),
    )
    .unwrap();

    let lic_dir = fixture.path().join(PLANTED_LICENSE_DIR);
    std::fs::create_dir_all(&lic_dir).unwrap();
    std::fs::write(lic_dir.join(PLANTED_LICENSE_FILE), PLANTED_LICENSE_TEXT).unwrap();

    let cfg_full = write_config(
        fixture.path(),
        "planted_pkg_full_9301.toml",
        &format!(
            "[release.linux]\n\
             comment = \"{PLANTED_COMMENT_TOKEN}\"\n\
             description = \"{PLANTED_DESCRIPTION_TOKEN}\"\n\
             license = \"MIT\"\n\
             license_file = \"{PLANTED_LICENSE_DIR}/{PLANTED_LICENSE_FILE}\"\n\
             maintainer = \"{PLANTED_MAINTAINER}\"\n\
             categories = [\"Utility\", \"TextEditor\"]\n\
             metainfo = \"{PLANTED_META_DIR}/{PLANTED_META_FILE}\"\n"
        ),
    );
    let cfg_no_maint = write_config(
        fixture.path(),
        "planted_pkg_no_maint_9302.toml",
        &format!(
            "[release.linux]\n\
             description = \"{PLANTED_DESCRIPTION_TOKEN}\"\n\
             license = \"MIT\"\n\
             license_file = \"{PLANTED_LICENSE_DIR}/{PLANTED_LICENSE_FILE}\"\n"
        ),
    );
    let cfg_no_license = write_config(
        fixture.path(),
        "planted_pkg_no_lic_9303.toml",
        &format!(
            "[release.linux]\n\
             description = \"{PLANTED_DESCRIPTION_TOKEN}\"\n\
             license_file = \"{PLANTED_LICENSE_DIR}/{PLANTED_LICENSE_FILE}\"\n\
             maintainer = \"{PLANTED_MAINTAINER}\"\n"
        ),
    );
    let cfg_no_license_file = write_config(
        fixture.path(),
        "planted_pkg_no_lic_file_9306.toml",
        &format!(
            "[release.linux]\n\
             description = \"{PLANTED_DESCRIPTION_TOKEN}\"\n\
             license = \"MIT\"\n\
             maintainer = \"{PLANTED_MAINTAINER}\"\n"
        ),
    );
    let cfg_no_desc = write_config(
        fixture.path(),
        "planted_pkg_no_desc_9304.toml",
        &format!(
            "[release.linux]\n\
             license = \"MIT\"\n\
             license_file = \"{PLANTED_LICENSE_DIR}/{PLANTED_LICENSE_FILE}\"\n\
             maintainer = \"{PLANTED_MAINTAINER}\"\n"
        ),
    );
    let cfg_bad_meta = write_config(
        fixture.path(),
        "planted_pkg_bad_meta_9305.toml",
        &format!(
            "[release.linux]\n\
             description = \"{PLANTED_DESCRIPTION_TOKEN}\"\n\
             license = \"MIT\"\n\
             license_file = \"{PLANTED_LICENSE_DIR}/{PLANTED_LICENSE_FILE}\"\n\
             maintainer = \"{PLANTED_MAINTAINER}\"\n\
             metainfo = \"{PLANTED_BAD_META_FILE}\"\n"
        ),
    );
    let cfg_bad_rpm_version = write_config_version(
        fixture.path(),
        "planted_pkg_bad_rpm_ver_9307.toml",
        "1.0:2",
        &format!(
            "[release.linux]\n\
             description = \"{PLANTED_DESCRIPTION_TOKEN}\"\n\
             license = \"MIT\"\n\
             license_file = \"{PLANTED_LICENSE_DIR}/{PLANTED_LICENSE_FILE}\"\n\
             maintainer = \"{PLANTED_MAINTAINER}\"\n"
        ),
    );
    let cfg_bad_deb_version = write_config_version(
        fixture.path(),
        "planted_pkg_bad_deb_ver_9308.toml",
        "1.0-",
        &format!(
            "[release.linux]\n\
             description = \"{PLANTED_DESCRIPTION_TOKEN}\"\n\
             license = \"MIT\"\n\
             license_file = \"{PLANTED_LICENSE_DIR}/{PLANTED_LICENSE_FILE}\"\n\
             maintainer = \"{PLANTED_MAINTAINER}\"\n"
        ),
    );

    const OUT_DEB_OK: &str = "planted_pkg_out_deb_ok_9401";
    const OUT_RPM_OK: &str = "planted_pkg_out_rpm_ok_9402";
    const OUT_REFUSE: &str = "planted_pkg_out_refuse_9403";
    const OUT_INT_DEB: &str = "planted_pkg_out_int_deb_9404";
    const OUT_INT_RPM: &str = "planted_pkg_out_int_rpm_9405";
    const OUT_FAIL_DEB: &str = "planted_pkg_out_fail_deb_9406";
    const OUT_FAIL_RPM: &str = "planted_pkg_out_fail_rpm_9407";

    let disallowed_markers = [
        OUT_DEB_OK,
        OUT_RPM_OK,
        OUT_REFUSE,
        OUT_INT_DEB,
        OUT_INT_RPM,
        OUT_FAIL_DEB,
        OUT_FAIL_RPM,
        fixture_root.as_str(),
        repo_root.as_str(),
    ];
    let host = host_with_both_tools(fixture.path());

    // 1. Successful `.deb` and `.rpm` runs:
    //    - bundle-linux{format = "deb" | "rpm"}
    //    - DEBUG steps: build, metadata, stage, package, publish
    //    - DEBUG tool event with tool name + exit status 0
    //    - no WARN or ERROR, and full redaction.
    for (format, format_str, tool_name, out_name) in [
        (LinuxFormat::Deb, "deb", "cargo-deb", OUT_DEB_OK),
        (LinuxFormat::Rpm, "rpm", "cargo-generate-rpm", OUT_RPM_OK),
    ] {
        let args = LinuxArgs {
            format,
            config: Some(cfg_full.clone()),
            out: Some(fixture.path().join(out_name)),
            ..LinuxArgs::default()
        };
        let mut runner = PackageLogRunner::new(fixture.path());
        let (result, records) = capture_package(&args, &host, &Interrupt::default(), &mut runner);
        result.unwrap_or_else(|err| panic!("{format_str} run should succeed: {err:?}"));

        let (group_id, group_fields) = bundle_linux_group(&records);
        assert!(
            group_fields
                .iter()
                .any(|(k, v)| k == "format" && v.as_text() == format_str),
            "{format_str}: bundle-linux span must have format={format_str:?}: {group_fields:?}"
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
            "{format_str}: successful run must not log WARN or ERROR: {subtree_lines:?}"
        );

        let step_pos = |name: &str| {
            subtree_lines
                .iter()
                .position(|(level, fields)| *level == Level::DEBUG && message_of(fields) == name)
                .unwrap_or_else(|| {
                    panic!(
                        "{format_str}: expected DEBUG step `{name}` inside bundle-linux: {subtree_lines:?}"
                    )
                })
        };
        let build = step_pos("build");
        let metadata = step_pos("metadata");
        let stage = step_pos("stage");
        let package = step_pos("package");
        let publish = step_pos("publish");
        assert!(
            build < stage && stage < package && package < publish && metadata < package,
            "{format_str}: unexpected step order build={build}, metadata={metadata}, stage={stage}, package={package}, publish={publish}"
        );

        assert!(
            subtree_lines.iter().any(|(level, fields)| {
                *level == Level::DEBUG && event_reports_tool_status(fields, tool_name, 0)
            }),
            "{format_str}: expected DEBUG event recording {tool_name} and exit status 0: {subtree_lines:?}"
        );

        assert_redacted_trace(
            &format!("{format_str}-success"),
            &records,
            &cfg_full.display().to_string(),
            &disallowed_markers,
        );
    }

    // 2. Refusals (missing tool, wrong OS, missing/bad config fields):
    //    INFO `refused: ...` (naming backticked field for config refusals), never ERROR.
    let no_tools_host = LinuxHost {
        system: "linux".into(),
        path: None,
    };
    let macos_host = LinuxHost {
        system: "macos".into(),
        path: host.path.clone(),
    };
    struct RefusalCase<'a> {
        label: &'a str,
        format: LinuxFormat,
        format_str: &'a str,
        cfg_path: PathBuf,
        test_host: LinuxHost,
        expected_field: Option<&'a str>,
    }
    let refusal_cases: Vec<RefusalCase<'_>> = vec![
        RefusalCase {
            label: "deb-missing-tool",
            format: LinuxFormat::Deb,
            format_str: "deb",
            cfg_path: cfg_full.clone(),
            test_host: no_tools_host.clone(),
            expected_field: None,
        },
        RefusalCase {
            label: "rpm-missing-tool",
            format: LinuxFormat::Rpm,
            format_str: "rpm",
            cfg_path: cfg_full.clone(),
            test_host: no_tools_host,
            expected_field: None,
        },
        RefusalCase {
            label: "deb-wrong-os",
            format: LinuxFormat::Deb,
            format_str: "deb",
            cfg_path: cfg_full.clone(),
            test_host: macos_host,
            expected_field: None,
        },
        RefusalCase {
            label: "deb-missing-maintainer",
            format: LinuxFormat::Deb,
            format_str: "deb",
            cfg_path: cfg_no_maint.clone(),
            test_host: host.clone(),
            expected_field: Some("`release.linux.maintainer`"),
        },
        RefusalCase {
            label: "deb-missing-license",
            format: LinuxFormat::Deb,
            format_str: "deb",
            cfg_path: cfg_no_license.clone(),
            test_host: host.clone(),
            expected_field: Some("`release.linux.license`"),
        },
        RefusalCase {
            label: "rpm-missing-license",
            format: LinuxFormat::Rpm,
            format_str: "rpm",
            cfg_path: cfg_no_license.clone(),
            test_host: host.clone(),
            expected_field: Some("`release.linux.license`"),
        },
        RefusalCase {
            label: "deb-missing-license-file",
            format: LinuxFormat::Deb,
            format_str: "deb",
            cfg_path: cfg_no_license_file.clone(),
            test_host: host.clone(),
            expected_field: Some("`release.linux.license_file`"),
        },
        RefusalCase {
            label: "rpm-missing-license-file",
            format: LinuxFormat::Rpm,
            format_str: "rpm",
            cfg_path: cfg_no_license_file,
            test_host: host.clone(),
            expected_field: Some("`release.linux.license_file`"),
        },
        RefusalCase {
            label: "rpm-missing-description",
            format: LinuxFormat::Rpm,
            format_str: "rpm",
            cfg_path: cfg_no_desc.clone(),
            test_host: host.clone(),
            expected_field: Some("`release.linux.description`"),
        },
        RefusalCase {
            label: "deb-bad-metainfo",
            format: LinuxFormat::Deb,
            format_str: "deb",
            cfg_path: cfg_bad_meta.clone(),
            test_host: host.clone(),
            expected_field: Some("`release.linux.metainfo`"),
        },
        RefusalCase {
            label: "rpm-bad-version",
            format: LinuxFormat::Rpm,
            format_str: "rpm",
            cfg_path: cfg_bad_rpm_version,
            test_host: host.clone(),
            expected_field: Some("`version`"),
        },
        RefusalCase {
            label: "deb-bad-version",
            format: LinuxFormat::Deb,
            format_str: "deb",
            cfg_path: cfg_bad_deb_version,
            test_host: host.clone(),
            expected_field: Some("`version`"),
        },
    ];

    for case in refusal_cases {
        let RefusalCase {
            label,
            format,
            format_str,
            cfg_path,
            test_host,
            expected_field,
        } = case;
        let args = LinuxArgs {
            format,
            config: Some(cfg_path.clone()),
            out: Some(fixture.path().join(OUT_REFUSE)),
            ..LinuxArgs::default()
        };
        let mut runner = PackageLogRunner::new(fixture.path());
        let (result, records) =
            capture_package(&args, &test_host, &Interrupt::default(), &mut runner);
        let err = result.expect_err(&format!("{label}: must be refused"));
        assert!(err.is_refusal(), "{label}: {err:?}");

        let (group_id, group_fields) = bundle_linux_group(&records);
        assert!(
            group_fields
                .iter()
                .any(|(k, v)| k == "format" && v.as_text() == format_str),
            "{label}: bundle-linux span must carry format={format_str:?}: {group_fields:?}"
        );
        assert!(
            !records.iter().any(|r| matches!(
                r,
                Record::Line {
                    level: Level::ERROR,
                    ..
                }
            )),
            "{label}: refusal must never log ERROR: {records:?}"
        );
        let refused_lines: Vec<String> = records
            .iter()
            .filter_map(|r| match r {
                Record::Line {
                    group,
                    level: Level::INFO,
                    fields,
                } if group.as_ref() == Some(&group_id)
                    && message_of(fields).starts_with("refused: ") =>
                {
                    Some(message_of(fields))
                }
                _ => None,
            })
            .collect();
        assert!(
            !refused_lines.is_empty(),
            "{label}: refusal must log INFO `refused: ...`: {records:?}"
        );
        if let Some(field) = expected_field {
            assert!(
                refused_lines.iter().any(|msg| msg.contains(field)),
                "{label}: config refusal must name {field} in INFO line, got {refused_lines:?}"
            );
        }
        assert_redacted_trace(
            label,
            &records,
            &cfg_path.display().to_string(),
            &disallowed_markers,
        );
    }

    // 3. Interrupt during `cargo-deb` and `cargo-generate-rpm`:
    //    INFO `stopped: interrupted`, never ERROR, full redaction.
    for (format, format_str, out_name) in [
        (LinuxFormat::Deb, "deb", OUT_INT_DEB),
        (LinuxFormat::Rpm, "rpm", OUT_INT_RPM),
    ] {
        let interrupt = Interrupt::default();
        let signal = interrupt.clone();
        let mut runner = PackageLogRunner::new(fixture.path());
        runner.on_tool = Some(Box::new(move |_| signal.set()));
        let args = LinuxArgs {
            format,
            config: Some(cfg_full.clone()),
            out: Some(fixture.path().join(out_name)),
            ..LinuxArgs::default()
        };
        let (result, records) = capture_package(&args, &host, &interrupt, &mut runner);
        assert!(result.is_err(), "{format_str}: interrupted run must fail");

        let (group_id, group_fields) = bundle_linux_group(&records);
        assert!(
            group_fields
                .iter()
                .any(|(k, v)| k == "format" && v.as_text() == format_str),
            "{format_str}-interrupt: span format mismatch: {group_fields:?}"
        );
        assert!(
            !records.iter().any(|r| matches!(
                r,
                Record::Line {
                    level: Level::ERROR,
                    ..
                }
            )),
            "{format_str}-interrupt: must never log ERROR: {records:?}"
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
            "{format_str}-interrupt: must log INFO `stopped: interrupted`: {records:?}"
        );
        assert_redacted_trace(
            &format!("{format_str}-interrupt"),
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

    // 4. Real tool failures (`cargo-deb` exit 2, `cargo-generate-rpm` exit 3):
    //    ERROR in bundle-linux AND diagnostic log with tool name & exit status,
    //    never leaking raw tool output, maintainer address, env secret, or paths.
    for (format, format_str, tool_name, exit_code, out_name) in [
        (LinuxFormat::Deb, "deb", "cargo-deb", 2, OUT_FAIL_DEB),
        (
            LinuxFormat::Rpm,
            "rpm",
            "cargo-generate-rpm",
            3,
            OUT_FAIL_RPM,
        ),
    ] {
        let args = LinuxArgs {
            format,
            config: Some(cfg_full.clone()),
            out: Some(fixture.path().join(out_name)),
            ..LinuxArgs::default()
        };
        let mut runner = PackageLogRunner::new(fixture.path());
        runner.tool_exit_code = exit_code;
        let (result, records) = capture_package(&args, &host, &Interrupt::default(), &mut runner);
        let err = result.expect_err(&format!("{format_str} tool failure must fail"));
        assert!(!err.is_refusal(), "{format_str}: {err:?}");

        for forbidden in [
            PLANTED_DEB_STDOUT,
            PLANTED_DEB_STDERR,
            PLANTED_RPM_STDOUT,
            PLANTED_RPM_STDERR,
            PLANTED_MAINTAINER_NAME,
            PLANTED_MAINTAINER_ADDR,
            PLANTED_ENV_SECRET,
            PLANTED_BIN_DIR,
        ] {
            assert!(
                !err.reason.contains(forbidden),
                "{format_str}: failure reason leaked {forbidden:?}: {}",
                err.reason
            );
        }

        let (group_id, group_fields) = bundle_linux_group(&records);
        assert!(
            group_fields
                .iter()
                .any(|(k, v)| k == "format" && v.as_text() == format_str),
            "{format_str}-failure: span format mismatch: {group_fields:?}"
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
            "{format_str}-failure: must log ERROR inside bundle-linux: {subtree_lines:?}"
        );
        assert!(
            subtree_lines
                .iter()
                .any(|(_, fields)| event_reports_tool_status(fields, tool_name, exit_code as i64)),
            "{format_str}-failure: must log {tool_name} and exit status {exit_code}: {subtree_lines:?}"
        );
        assert_redacted_trace(
            &format!("{format_str}-failure"),
            &records,
            &cfg_full.display().to_string(),
            &disallowed_markers,
        );

        log::logger().flush();
        let diag = std::fs::read_to_string(&diag_path).unwrap();
        let error_lines: Vec<&str> = diag.lines().filter(|l| l.contains("ERROR")).collect();
        assert!(
            error_lines
                .iter()
                .any(|l| l.contains(tool_name) && l.contains(&exit_code.to_string())),
            "{format_str}-failure: diagnostic log ERROR must record {tool_name} and exit status {exit_code}:\n{diag}"
        );
        for line in &error_lines {
            assert_redacted_text(
                &format!("{format_str}-failure"),
                "diagnostic log ERROR line",
                line,
                &[&cfg_full.display().to_string()],
                &disallowed_markers,
            );
        }
        for step_name in ["build", "metadata", "stage", "package", "publish"] {
            assert!(
                !diag
                    .lines()
                    .any(|line| line.ends_with(&format!(" {step_name}"))),
                "tracing DEBUG step {step_name:?} must stay out of diagnostic log:\n{diag}"
            );
        }
    }
}
