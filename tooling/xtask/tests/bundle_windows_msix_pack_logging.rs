#![cfg(feature = "dev")]
//! Lifecycle-trace logging contract for `windows-msix` part B (YARD #38) in
//! `bundle_windows_msix`:
//! - `bundle-windows` span carries `format = "msix"`;
//! - Store run logs `DEBUG` steps `build`, `manifest`, `assets`, `pack`,
//!   `publish` in that exact order, without `sign` or `verify`, and with no
//!   `WARN` or `ERROR`;
//! - Sideload run logs `DEBUG` steps `build`, `manifest`, `assets`, `pack`,
//!   `sign`, `verify`, `publish` in that exact order, with no `WARN` or
//!   `ERROR`;
//! - refusals log an `INFO` line starting with `"refused: "` and never `ERROR`;
//! - interrupts log an `INFO` line `"stopped: interrupted"` and never `ERROR`;
//! - in every span field and event field (including during build, pack, sign,
//!   and verify), the only path allowed is the product config's own path: no
//!   other path (binary, staging, `--out`, tool, PFX folder, `.msix`), no
//!   password, no base64 cert, no certificate thumbprint, no publisher subject
//!   or display name, no manifest XML content, and no raw tool output may
//!   appear.
//!
//! Seams required by this test:
//! - `xtask::MsixBundled { pub msix: (PathBuf, String) }`
//! - `xtask::bundle_windows_msix(options: &WindowsArgs, host: &WindowsHost, secrets: &WindowsSecrets, interrupt: &Interrupt, runner: &mut dyn Runner) -> Result<MsixBundled, Failure>`
//!
//! This test captures `tracing` output and starts `yard_log`, which installs a
//! process-wide `log` logger, so it is alone in its file and no other test in
//! this binary reaches the same log lines.

#[allow(dead_code)]
mod support;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use support::{FakeRunner, THUMBPRINT, base64, tempdir, under_test};
use tracing::Level;
use xtask::{
    Interrupt, MsixBundled, MsixProfile, WindowsArgs, WindowsFormat, WindowsHost, WindowsSecrets,
    bundle_windows_msix,
};

const PLANTED_PUBLISHER: &str = "CN=PLANTED_PACK_LOG_SUBJECT_8421, O=PLANTED_PACK_ORG_5190, C=US";
const PLANTED_PUB_TOKEN: &str = "PLANTED_PACK_LOG_SUBJECT_8421";
const PLANTED_ORG_TOKEN: &str = "PLANTED_PACK_ORG_5190";
const PLANTED_DISPLAY: &str = "PLANTED_PACK_LOG_DISPLAY_7732";
const PLANTED_IDENTITY: &str = "Planted.MsixPackLog.6291";
const PLANTED_CERT_BYTES: &[u8] = b"planted pack log pfx payload hunter2 3104";
const PLANTED_CERT_PASS: &str = "planted-pack-pass-hunter2-5587";
const PLANTED_ICON_NAME: &str = "planted_pack_icon_7711.png";
const PLANTED_MAKEAPPX_RAW: &str = "RAW_MAKEAPPX_LOG_TOKEN_4401";
const PLANTED_SIGNTOOL_RAW: &str = "RAW_SIGNTOOL_LOG_TOKEN_4402";
const PLANTED_VERIFY_RAW: &str = "RAW_VERIFY_LOG_TOKEN_4403";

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

fn start_logs() {
    // SAFETY: the only test of this binary sets it before any thread reads
    // the environment.
    unsafe { std::env::set_var("XTASK_MSIX_PACK_LOG_LIFECYCLE", "off") };
    yard_log::start(yard_product::Product::new(
        "xtask-msix-pack-log",
        "0.1.0",
        "dev.yard.xtask-msix-pack-log",
    ));
}

fn write_msix_config(
    dir: &Path,
    filename: &str,
    product_version: &str,
    version_override: Option<&str>,
    timestamp_url: Option<&str>,
) -> PathBuf {
    let icon = dir.join(PLANTED_ICON_NAME);
    if !icon.exists() {
        std::fs::copy(under_test("plain").with_file_name("icon.png"), &icon).unwrap();
    }
    let version_line = version_override
        .map(|v| format!("version = {v:?}\n"))
        .unwrap_or_default();
    let signing_block = timestamp_url
        .map(|url| format!("\n[release.windows.signing]\ntimestamp_url = {url:?}\n"))
        .unwrap_or_default();
    let path = dir.join(filename);
    std::fs::write(
        &path,
        format!(
            "name = \"Lab\"\n\
             version = {product_version:?}\n\
             identifier = \"test.yard.lab\"\n\
             url_scheme = \"yardlab\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n\
             \n\
             [[file_types]]\n\
             name = \"Lab Notes\"\n\
             extensions = [\"labnote\"]\n\
             mime_type = \"application/x-labnote\"\n\
             \n\
             [release.windows.msix]\n\
             identity_name = \"{PLANTED_IDENTITY}\"\n\
             publisher = \"{PLANTED_PUBLISHER}\"\n\
             publisher_display_name = \"{PLANTED_DISPLAY}\"\n\
             {version_line}\
             {signing_block}"
        ),
    )
    .unwrap();
    path
}

fn msix_host(temp: &Path, with_makeappx: bool, with_signtool: bool) -> WindowsHost {
    let sdk = temp.join("planted_sdk_dir_6610");
    std::fs::create_dir_all(&sdk).unwrap();
    if with_makeappx {
        std::fs::write(sdk.join("MakeAppx.exe"), b"").unwrap();
    }
    if with_signtool {
        std::fs::write(sdk.join("signtool.exe"), b"").unwrap();
    }
    let root = temp.join("planted_winroot_6611");
    let powershell = root.join("System32/WindowsPowerShell/v1.0");
    std::fs::create_dir_all(&powershell).unwrap();
    std::fs::write(powershell.join("powershell.exe"), b"").unwrap();
    std::fs::write(root.join("System32/certutil.exe"), b"").unwrap();
    WindowsHost {
        system: "windows".into(),
        path: Some(sdk.into_os_string()),
        program_files_x86: None,
        system_root: Some(root.into_os_string()),
        xtask: None,
    }
}

fn non_windows_host(system: &str) -> WindowsHost {
    WindowsHost {
        system: system.into(),
        path: None,
        program_files_x86: None,
        system_root: None,
        xtask: None,
    }
}

fn planted_runner(temp_root: &Path) -> FakeRunner {
    let mut runner = FakeRunner::new(temp_root);
    let release = runner.target_dir.join("x86_64-pc-windows-msvc/release");
    std::fs::create_dir_all(&release).unwrap();
    let pdb = release.join("yard.pdb");
    std::fs::write(&pdb, b"pdb bytes").unwrap();
    runner.pdb = Some(pdb);
    runner.makeappx_output =
        format!("MakeAppx: {PLANTED_MAKEAPPX_RAW} {PLANTED_PUBLISHER} {PLANTED_CERT_PASS}\r\n");
    runner.signtool_output = format!(
        "SignTool: {PLANTED_SIGNTOOL_RAW} {PLANTED_CERT_PASS} {THUMBPRINT} {PLANTED_PUBLISHER}\r\n"
    );
    runner.signtool_verify_output = Some(format!(
        "Verify: {PLANTED_VERIFY_RAW} {THUMBPRINT} {PLANTED_PUBLISHER}\r\n"
    ));
    runner
}

fn capture_run(
    args: &WindowsArgs,
    host: &WindowsHost,
    secrets: &WindowsSecrets,
    interrupt: &Interrupt,
    runner: &mut FakeRunner,
) -> (Result<MsixBundled, xtask::Failure>, Vec<Record>) {
    let trace = Trace::default();
    let result = tracing::subscriber::with_default(trace.clone(), || {
        bundle_windows_msix(args, host, secrets, interrupt, runner)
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

fn bundle_windows_group(records: &[Record]) -> (tracing::span::Id, Vec<(String, FieldValue)>) {
    let groups: Vec<_> = records
        .iter()
        .filter_map(|record| match record {
            Record::Group {
                id, name, fields, ..
            } if *name == "bundle-windows" => Some((id.clone(), fields.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        groups.len(),
        1,
        "expected exactly one bundle-windows group: {records:?}"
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

fn assert_redacted(
    label: &str,
    records: &[Record],
    allowed_config_path: &str,
    disallowed_path_markers: &[&str],
) {
    assert!(
        records
            .iter()
            .all(|record| !matches!(record, Record::Line { group: None, .. })),
        "{label}: every line must be inside a group: {records:?}"
    );

    let cert_b64 = base64(PLANTED_CERT_BYTES);
    let thumb_lower = THUMBPRINT.to_ascii_lowercase();
    let secret_markers: Vec<&str> = vec![
        PLANTED_PUBLISHER,
        PLANTED_PUB_TOKEN,
        PLANTED_ORG_TOKEN,
        PLANTED_DISPLAY,
        PLANTED_IDENTITY,
        PLANTED_CERT_PASS,
        "hunter2",
        cert_b64.as_str(),
        THUMBPRINT,
        thumb_lower.as_str(),
        PLANTED_MAKEAPPX_RAW,
        PLANTED_SIGNTOOL_RAW,
        PLANTED_VERIFY_RAW,
        "xtask-signing-",
        "certificate.pfx",
        "<Package",
        "<Identity",
        "<Properties",
        "<Applications",
        "<Capabilities",
        "Windows.FullTrustApplication",
        "packagedClassicApp",
        "mediumIL",
        "runFullTrust",
        "windows.protocol",
        "windows.fileTypeAssociation",
    ];

    for record in records {
        let (kind, fields) = match record {
            Record::Group { fields, .. } => ("span", fields.as_slice()),
            Record::Line { fields, .. } => ("event", fields.as_slice()),
        };
        for (key, value) in fields {
            let text = value.as_text();
            for marker in &secret_markers {
                assert!(
                    !key.contains(marker) && !text.contains(marker),
                    "{label}: {kind} leaked sensitive/raw token {marker:?} in {key:?}={text:?}: {record:?}"
                );
            }
            let scrubbed = text.replace(allowed_config_path, "");
            if key != "log.file" {
                assert!(
                    !scrubbed.contains('/')
                        && !scrubbed.contains('\\')
                        && !scrubbed.contains(".toml")
                        && !scrubbed.contains(".xml")
                        && !scrubbed.contains(".png")
                        && !scrubbed.contains(".msix")
                        && !scrubbed.contains(".exe")
                        && !scrubbed.contains(".pfx")
                        && !scrubbed.contains(".bundle-")
                        && !scrubbed.contains("AppxManifest"),
                    "{label}: {kind} leaked disallowed path in {key:?}={text:?} (allowed only {allowed_config_path:?}): {record:?}"
                );
            }
            for marker in disallowed_path_markers {
                assert!(
                    !key.contains(marker) && !scrubbed.contains(marker),
                    "{label}: {kind} leaked path marker {marker:?} in {key:?}={text:?}: {record:?}"
                );
            }
        }
    }
}

#[test]
fn bundle_windows_msix_pack_logs_ordered_steps_and_redacts_secrets_paths_and_tool_output() {
    start_logs();
    let temp = tempdir();
    let temp_root_str = temp.path().display().to_string();

    const CFG_STORE: &str = "planted_pack_store_9182.toml";
    const CFG_SIDELOAD: &str = "planted_pack_sideload_9183.toml";
    const CFG_BAD_REV: &str = "planted_pack_rev_9184.toml";
    const OUT_STORE: &str = "planted_pack_out_store_4409";
    const OUT_SIDELOAD: &str = "planted_pack_out_sideload_4410";

    let cfg_store = write_msix_config(temp.path(), CFG_STORE, "1.0.0", None, None);
    let cfg_sideload = write_msix_config(
        temp.path(),
        CFG_SIDELOAD,
        "0.1.0",
        None,
        Some("http://timestamp.example.test/rfc3161"),
    );
    let cfg_bad_rev = write_msix_config(temp.path(), CFG_BAD_REV, "1.0.0", Some("1.2.3.1"), None);
    let out_store = temp.path().join(OUT_STORE);
    let out_sideload = temp.path().join(OUT_SIDELOAD);

    let full_host = msix_host(temp.path(), true, true);
    let no_makeappx = msix_host(&temp.path().join("nomake"), false, true);
    let no_signtool = msix_host(&temp.path().join("nosign"), true, false);
    let secrets = WindowsSecrets {
        certificate: Some(base64(PLANTED_CERT_BYTES)),
        certificate_password: Some(PLANTED_CERT_PASS.into()),
    };

    let disallowed_path_markers = [
        PLANTED_ICON_NAME,
        OUT_STORE,
        OUT_SIDELOAD,
        "planted_sdk_dir_6610",
        "planted_winroot_6611",
        "yard-binary",
        temp_root_str.as_str(),
    ];

    // 1. Successful Store MSIX build: build < manifest < assets < pack < publish, no sign/verify.
    {
        let args = WindowsArgs {
            format: WindowsFormat::Msix,
            msix_profile: Some(MsixProfile::Store),
            arch: Some("x64".into()),
            config: Some(cfg_store.clone()),
            out: Some(out_store.clone()),
            ..WindowsArgs::default()
        };
        let mut runner = planted_runner(temp.path());
        let (result, records) = capture_run(
            &args,
            &no_signtool,
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut runner,
        );
        result.expect("store MSIX build should succeed");

        let (group_id, group_fields) = bundle_windows_group(&records);
        assert!(
            group_fields
                .iter()
                .any(|(k, v)| k == "format" && v.as_text() == "msix"),
            "store: bundle-windows must have format=\"msix\": {group_fields:?}"
        );
        let parents = span_parents(&records);
        let all_subtree_lines: Vec<(Level, String)> = records
            .iter()
            .filter_map(|record| match record {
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
            !all_subtree_lines
                .iter()
                .any(|(level, _)| matches!(*level, Level::WARN | Level::ERROR)),
            "store: successful run must not log WARN or ERROR: {all_subtree_lines:?}"
        );

        let step_pos = |name: &str| {
            all_subtree_lines
                .iter()
                .position(|(level, msg)| *level == Level::DEBUG && msg == name)
                .unwrap_or_else(|| {
                    panic!("store: expected DEBUG step `{name}` inside bundle-windows: {all_subtree_lines:?}")
                })
        };
        let positions = [
            step_pos("build"),
            step_pos("manifest"),
            step_pos("assets"),
            step_pos("pack"),
            step_pos("publish"),
        ];
        assert!(
            positions.windows(2).all(|w| w[0] < w[1]),
            "store: expected DEBUG steps build < manifest < assets < pack < publish, got {positions:?}: {all_subtree_lines:?}"
        );
        assert!(
            !all_subtree_lines
                .iter()
                .any(|(_, msg)| msg == "sign" || msg == "verify"),
            "store: must not log sign or verify steps: {all_subtree_lines:?}"
        );
        assert_redacted(
            "msix-store",
            &records,
            &cfg_store.display().to_string(),
            &disallowed_path_markers,
        );
    }

    // 2. Successful Sideload MSIX build: build < manifest < assets < pack < sign < verify < publish.
    {
        let args = WindowsArgs {
            format: WindowsFormat::Msix,
            msix_profile: Some(MsixProfile::Sideload),
            arch: Some("x64".into()),
            config: Some(cfg_sideload.clone()),
            out: Some(out_sideload.clone()),
            ..WindowsArgs::default()
        };
        let mut runner = planted_runner(temp.path());
        let (result, records) = capture_run(
            &args,
            &full_host,
            &secrets,
            &Interrupt::default(),
            &mut runner,
        );
        result.expect("sideload MSIX build should succeed");

        let (group_id, group_fields) = bundle_windows_group(&records);
        assert!(
            group_fields
                .iter()
                .any(|(k, v)| k == "format" && v.as_text() == "msix"),
            "sideload: bundle-windows must have format=\"msix\": {group_fields:?}"
        );
        let parents = span_parents(&records);
        let all_subtree_lines: Vec<(Level, String)> = records
            .iter()
            .filter_map(|record| match record {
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
            !all_subtree_lines
                .iter()
                .any(|(level, _)| matches!(*level, Level::WARN | Level::ERROR)),
            "sideload: successful run must not log WARN or ERROR: {all_subtree_lines:?}"
        );

        let step_pos = |name: &str| {
            all_subtree_lines
                .iter()
                .position(|(level, msg)| *level == Level::DEBUG && msg == name)
                .unwrap_or_else(|| {
                    panic!("sideload: expected DEBUG step `{name}` inside bundle-windows: {all_subtree_lines:?}")
                })
        };
        let positions = [
            step_pos("build"),
            step_pos("manifest"),
            step_pos("assets"),
            step_pos("pack"),
            step_pos("sign"),
            step_pos("verify"),
            step_pos("publish"),
        ];
        assert!(
            positions.windows(2).all(|w| w[0] < w[1]),
            "sideload: expected DEBUG steps build < manifest < assets < pack < sign < verify < publish, got {positions:?}: {all_subtree_lines:?}"
        );
        assert_redacted(
            "msix-sideload",
            &records,
            &cfg_sideload.display().to_string(),
            &disallowed_path_markers,
        );
    }

    // 3. Refused runs: INFO `refused: ...`, never ERROR, strictly redacted.
    let refused_cases = [
        (
            "non-windows-refused",
            cfg_store.clone(),
            WindowsArgs {
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Store),
                arch: Some("x64".into()),
                config: Some(cfg_store.clone()),
                out: Some(temp.path().join("out-ref-nonwin")),
                ..WindowsArgs::default()
            },
            non_windows_host("macos"),
            WindowsSecrets::default(),
        ),
        (
            "missing-makeappx-refused",
            cfg_store.clone(),
            WindowsArgs {
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Store),
                arch: Some("x64".into()),
                config: Some(cfg_store.clone()),
                out: Some(temp.path().join("out-ref-makeappx")),
                ..WindowsArgs::default()
            },
            no_makeappx,
            WindowsSecrets::default(),
        ),
        (
            "missing-signtool-refused",
            cfg_sideload.clone(),
            WindowsArgs {
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Sideload),
                arch: Some("x64".into()),
                config: Some(cfg_sideload.clone()),
                out: Some(temp.path().join("out-ref-signtool")),
                ..WindowsArgs::default()
            },
            no_signtool,
            secrets.clone(),
        ),
        (
            "missing-secrets-refused",
            cfg_sideload.clone(),
            WindowsArgs {
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Sideload),
                arch: Some("x64".into()),
                config: Some(cfg_sideload.clone()),
                out: Some(temp.path().join("out-ref-secrets")),
                ..WindowsArgs::default()
            },
            full_host.clone(),
            WindowsSecrets::default(),
        ),
        (
            "store-bad-rev-refused",
            cfg_bad_rev.clone(),
            WindowsArgs {
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Store),
                arch: Some("x64".into()),
                config: Some(cfg_bad_rev.clone()),
                out: Some(temp.path().join("out-ref-rev")),
                ..WindowsArgs::default()
            },
            full_host.clone(),
            WindowsSecrets::default(),
        ),
    ];

    for (label, cfg_path, args, host, sec) in refused_cases {
        let mut runner = planted_runner(temp.path());
        let (result, records) = capture_run(&args, &host, &sec, &Interrupt::default(), &mut runner);
        assert!(result.is_err(), "{label} must be refused");

        let (group_id, group_fields) = bundle_windows_group(&records);
        assert!(
            group_fields
                .iter()
                .any(|(k, v)| k == "format" && v.as_text() == "msix"),
            "{label}: bundle-windows must have format=\"msix\": {group_fields:?}"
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
            "{label}: refusal must log INFO `refused: ...`: {records:?}"
        );
        assert_redacted(
            label,
            &records,
            &cfg_path.display().to_string(),
            &disallowed_path_markers,
        );
    }

    // 4. Interrupted run: INFO `stopped: interrupted`, never ERROR, strictly redacted.
    {
        let interrupt = Interrupt::default();
        let signal = interrupt.clone();
        let mut runner = planted_runner(temp.path());
        runner.on_command = Some(Box::new(move |cmd| {
            if cmd.program.eq_ignore_ascii_case("makeappx") {
                signal.set();
            }
        }));
        let args = WindowsArgs {
            format: WindowsFormat::Msix,
            msix_profile: Some(MsixProfile::Sideload),
            arch: Some("x64".into()),
            config: Some(cfg_sideload.clone()),
            out: Some(temp.path().join("out-interrupted")),
            ..WindowsArgs::default()
        };
        let (result, records) = capture_run(&args, &full_host, &secrets, &interrupt, &mut runner);
        assert!(result.is_err(), "interrupted run must return Err");

        let (group_id, _) = bundle_windows_group(&records);
        assert!(
            !records.iter().any(|r| matches!(
                r,
                Record::Line {
                    level: Level::ERROR,
                    ..
                }
            )),
            "interrupted run must never log ERROR: {records:?}"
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
            "interrupted run must log INFO `stopped: interrupted`: {records:?}"
        );
        assert_redacted(
            "msix-interrupted",
            &records,
            &cfg_sideload.display().to_string(),
            &disallowed_path_markers,
        );
    }
}
