#![cfg(feature = "dev")]
//! Logging contract for `windows-msix` part A (YARD #38) in `preview_msix` and
//! `bundle_windows`:
//! - `bundle-windows` span carries a `format` field (`"msix"` for MSIX runs,
//!   `"inno"` for the default Inno + ZIP runs);
//! - inside `bundle-windows` for an MSIX preview run, `DEBUG` step lines
//!   include `"manifest"`, `"assets"`, and `"publish"` in that order, with no
//!   `WARN` or `ERROR` lines;
//! - refusals (including `bundle_windows` with `--manifest-only`) log an `INFO`
//!   line starting with `"refused: "` and never `ERROR`;
//! - in both rendered span fields and events, the only path allowed is the
//!   product config's own path; no other path, publisher subject, publisher
//!   display name, certificate thumbprint/secret, or manifest XML content
//!   appears anywhere.
//!
//! Seams required by this test:
//! - `xtask::WindowsFormat` (`Inno`, `Msix`)
//! - `xtask::MsixProfile` (`Store`, `Sideload`)
//! - `xtask::MsixPreview` and `xtask::preview_msix`
//! - New public fields on `xtask::WindowsArgs`: `format`, `msix_profile`,
//!   `manifest_only`, `arch`
//! - `yard_build_config::MsixConfig` and `yard_build_config::WindowsRelease::msix`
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
    Interrupt, MsixProfile, WindowsArgs, WindowsFormat, WindowsHost, WindowsSecrets,
    bundle_windows, preview_msix,
};

const PLANTED_PUBLISHER: &str = "CN=PLANTED_MSIX_SUBJECT_8421, O=PLANTED_ORG_5190, C=US";
const PLANTED_PUB_TOKEN: &str = "PLANTED_MSIX_SUBJECT_8421";
const PLANTED_ORG_TOKEN: &str = "PLANTED_ORG_5190";
const PLANTED_DISPLAY: &str = "PLANTED_MSIX_DISPLAY_7732";
const PLANTED_IDENTITY: &str = "Planted.MsixApp.6291";
const PLANTED_CERT_BYTES: &[u8] = b"planted pfx payload 3104";
const PLANTED_CERT_PASS: &str = "planted-cert-pass-5587";
const PLANTED_ICON_NAME: &str = "planted_msix_icon_7711.png";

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
    unsafe { std::env::set_var("XTASK_MSIX_LOG_LIFECYCLE", "off") };
    yard_log::start(yard_product::Product::new(
        "xtask-msix-log",
        "0.1.0",
        "dev.yard.xtask-msix-log",
    ));
}

fn write_msix_config(
    dir: &Path,
    filename: &str,
    product_version: &str,
    version_override: Option<&str>,
) -> PathBuf {
    let icon = dir.join(PLANTED_ICON_NAME);
    if !icon.exists() {
        std::fs::copy(under_test("plain").with_file_name("icon.png"), &icon).unwrap();
    }
    let version_line = version_override
        .map(|v| format!("version = {v:?}\n"))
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
             {version_line}"
        ),
    )
    .unwrap();
    path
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

fn fake_windows_host(temp: &Path) -> WindowsHost {
    let inno = temp.join("inno");
    std::fs::create_dir_all(&inno).unwrap();
    std::fs::write(inno.join("ISCC.exe"), b"").unwrap();
    let root = temp.join("Windows");
    std::fs::create_dir_all(root.join("System32")).unwrap();
    for tool in ["tar.exe", "certutil.exe"] {
        std::fs::write(root.join("System32").join(tool), b"").unwrap();
    }
    WindowsHost {
        system: "windows".into(),
        path: Some(inno.into_os_string()),
        program_files_x86: None,
        system_root: Some(root.into_os_string()),
        xtask: None,
    }
}

fn capture_preview_run(
    temp_root: &Path,
    args: &WindowsArgs,
    host: &WindowsHost,
) -> (Result<xtask::MsixPreview, xtask::Failure>, Vec<Record>) {
    let trace = Trace::default();
    let result = tracing::subscriber::with_default(trace.clone(), || {
        preview_msix(
            args,
            host,
            &Interrupt::default(),
            &mut FakeRunner::new(temp_root),
        )
    });
    let records = Arc::try_unwrap(trace.records)
        .expect("trace has no remaining clones")
        .into_inner()
        .unwrap();
    (result, records)
}

fn capture_bundle_run(
    temp_root: &Path,
    args: &WindowsArgs,
    host: &WindowsHost,
    secrets: &WindowsSecrets,
) -> (Result<(), xtask::Failure>, Vec<Record>) {
    let trace = Trace::default();
    let result = tracing::subscriber::with_default(trace.clone(), || {
        bundle_windows(
            args,
            host,
            secrets,
            &Interrupt::default(),
            &mut FakeRunner::new(temp_root),
        )
        .map(|_| ())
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

fn assert_no_paths_or_secrets_in_msix_run(
    label: &str,
    records: &[Record],
    allowed_config_path: &str,
    disallowed_path_markers: &[&str],
    manifest_text: Option<&str>,
) {
    assert!(
        records
            .iter()
            .all(|record| !matches!(record, Record::Line { group: None, .. })),
        "{label}: every line must be inside a group: {records:?}"
    );

    let cert_b64 = base64(PLANTED_CERT_BYTES);
    let secret_markers: Vec<&str> = vec![
        PLANTED_PUBLISHER,
        PLANTED_PUB_TOKEN,
        PLANTED_ORG_TOKEN,
        PLANTED_DISPLAY,
        PLANTED_IDENTITY,
        PLANTED_CERT_PASS,
        cert_b64.as_str(),
        THUMBPRINT,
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
        "\"%1\"",
        "&quot;%1&quot;",
    ];
    let manifest_lines: Vec<&str> = manifest_text
        .into_iter()
        .flat_map(str::lines)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();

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
                    "{label}: {kind} leaked sensitive/manifest token {marker:?} in {key:?}={text:?}: {record:?}"
                );
            }
            for line in &manifest_lines {
                assert!(
                    !text.contains(line),
                    "{label}: {kind} leaked manifest line {line:?} in {key:?}={text:?}: {record:?}"
                );
            }

            // In both rendered span fields and events, the only path allowed
            // is the product config's own path. (`log.file` is the Rust source
            // location added by `tracing_log` when bridging `log` records.)
            let scrubbed = text.replace(allowed_config_path, "");
            if key != "log.file" {
                assert!(
                    !scrubbed.contains('/')
                        && !scrubbed.contains('\\')
                        && !scrubbed.contains(".toml")
                        && !scrubbed.contains(".xml")
                        && !scrubbed.contains(".png")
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
fn bundle_windows_msix_logs_format_steps_and_redacts_paths_publisher_and_manifest() {
    start_logs();
    let temp = tempdir();

    const CFG_STORE_MARKER: &str = "planted_msix_cfg_9182.toml";
    const CFG_ZERO_MAJOR_MARKER: &str = "planted_msix_zero_9184.toml";
    const BAD_REV_CFG_MARKER: &str = "planted_msix_rev_9183.toml";
    const OUT_STORE_MARKER: &str = "planted_msix_out_store_4409";
    const OUT_SIDELOAD_MARKER: &str = "planted_msix_out_sideload_4410";

    let cfg_store_path = write_msix_config(temp.path(), CFG_STORE_MARKER, "1.0.0", None);
    let cfg_zero_major_path = write_msix_config(temp.path(), CFG_ZERO_MAJOR_MARKER, "0.1.0", None);
    let bad_rev_cfg = write_msix_config(temp.path(), BAD_REV_CFG_MARKER, "1.0.0", Some("1.2.3.1"));
    let out_store = temp.path().join(OUT_STORE_MARKER);
    let out_sideload = temp.path().join(OUT_SIDELOAD_MARKER);
    let temp_root_str = temp.path().display().to_string();

    let secrets = WindowsSecrets {
        certificate: Some(base64(PLANTED_CERT_BYTES)),
        certificate_password: Some(PLANTED_CERT_PASS.into()),
    };

    let disallowed_path_markers = [
        PLANTED_ICON_NAME,
        OUT_STORE_MARKER,
        OUT_SIDELOAD_MARKER,
        temp_root_str.as_str(),
    ];

    // 1. Successful MSIX preview runs (store on macos, sideload on linux).
    for (label, cfg_path, profile, system, out_dir) in [
        (
            "msix-store",
            &cfg_store_path,
            MsixProfile::Store,
            "macos",
            &out_store,
        ),
        (
            "msix-sideload",
            &cfg_zero_major_path,
            MsixProfile::Sideload,
            "linux",
            &out_sideload,
        ),
    ] {
        let args = WindowsArgs {
            config: Some(cfg_path.clone()),
            out: Some(out_dir.clone()),
            format: WindowsFormat::Msix,
            msix_profile: Some(profile),
            manifest_only: true,
            arch: Some("x64".into()),
            ..WindowsArgs::default()
        };
        let (result, records) = capture_preview_run(temp.path(), &args, &non_windows_host(system));
        let preview = result.unwrap_or_else(|e| panic!("{label} should succeed: {e}"));
        assert_eq!(preview.manifest, out_dir.join("AppxManifest.xml"));
        assert_eq!(preview.assets, out_dir.join("Assets"));

        let (group_id, group_fields) = bundle_windows_group(&records);
        assert!(
            group_fields
                .iter()
                .any(|(k, v)| k == "format" && v.as_text() == "msix"),
            "{label}: bundle-windows group must have format=\"msix\": {group_fields:?}"
        );

        let parents = span_parents(&records);
        let direct_lines: Vec<(Level, String)> = records
            .iter()
            .filter_map(|record| match record {
                Record::Line {
                    group,
                    level,
                    fields,
                } if group.as_ref() == Some(&group_id) => Some((*level, message_of(fields))),
                _ => None,
            })
            .collect();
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
            "{label}: successful run must not log WARN or ERROR: {all_subtree_lines:?}"
        );
        let step_pos = |name: &str| {
            direct_lines
                .iter()
                .position(|(level, msg)| *level == Level::DEBUG && msg == name)
                .unwrap_or_else(|| {
                    panic!("{label}: expected DEBUG step `{name}` inside bundle-windows: {direct_lines:?}")
                })
        };
        let manifest_pos = step_pos("manifest");
        let assets_pos = step_pos("assets");
        let publish_pos = step_pos("publish");
        assert!(
            manifest_pos < assets_pos && assets_pos < publish_pos,
            "{label}: expected DEBUG steps manifest < assets < publish, got ({manifest_pos}, {assets_pos}, {publish_pos}): {direct_lines:?}"
        );

        let manifest_text = std::fs::read_to_string(&preview.manifest).unwrap();
        let allowed_cfg = cfg_path.display().to_string();
        assert_no_paths_or_secrets_in_msix_run(
            label,
            &records,
            &allowed_cfg,
            &disallowed_path_markers,
            Some(&manifest_text),
        );
    }

    // 2. Refused MSIX preview runs: INFO refusal, never ERROR, no leaked paths/secrets.
    let refused_preview_cases = [
        (
            "msix-dev-refused",
            cfg_store_path.clone(),
            WindowsArgs {
                config: Some(cfg_store_path.clone()),
                out: Some(temp.path().join("out-refused-dev")),
                dev: true,
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Store),
                manifest_only: true,
                arch: Some("x64".into()),
                ..WindowsArgs::default()
            },
            non_windows_host("macos"),
        ),
        (
            "msix-arch-refused",
            cfg_store_path.clone(),
            WindowsArgs {
                config: Some(cfg_store_path.clone()),
                out: Some(temp.path().join("out-refused-arch")),
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Store),
                manifest_only: true,
                arch: Some("arm64".into()),
                ..WindowsArgs::default()
            },
            non_windows_host("macos"),
        ),
        (
            "msix-store-rev-refused",
            bad_rev_cfg.clone(),
            WindowsArgs {
                config: Some(bad_rev_cfg.clone()),
                out: Some(temp.path().join("out-refused-rev")),
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Store),
                manifest_only: true,
                arch: Some("x64".into()),
                ..WindowsArgs::default()
            },
            non_windows_host("macos"),
        ),
        (
            "msix-store-zero-major-refused",
            cfg_zero_major_path.clone(),
            WindowsArgs {
                config: Some(cfg_zero_major_path.clone()),
                out: Some(temp.path().join("out-refused-zero-major")),
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Store),
                manifest_only: true,
                arch: Some("x64".into()),
                ..WindowsArgs::default()
            },
            non_windows_host("macos"),
        ),
    ];

    for (label, cfg_path, args, host) in refused_preview_cases {
        let (result, records) = capture_preview_run(temp.path(), &args, &host);
        assert!(result.is_err(), "{label} must be refused");

        let (group_id, group_fields) = bundle_windows_group(&records);
        assert!(
            group_fields
                .iter()
                .any(|(k, v)| k == "format" && v.as_text() == "msix"),
            "{label}: bundle-windows group must have format=\"msix\": {group_fields:?}"
        );
        assert!(
            !records.iter().any(|record| matches!(
                record,
                Record::Line {
                    level: Level::ERROR,
                    ..
                }
            )),
            "{label}: refusal must never log ERROR: {records:?}"
        );
        assert!(
            records.iter().any(|record| match record {
                Record::Line {
                    group,
                    level: Level::INFO,
                    fields,
                } if group.as_ref() == Some(&group_id) => {
                    message_of(fields).starts_with("refused: ")
                }
                _ => false,
            }),
            "{label}: refusal must log an INFO `refused: ...` line: {records:?}"
        );
        let allowed_cfg = cfg_path.display().to_string();
        assert_no_paths_or_secrets_in_msix_run(
            label,
            &records,
            &allowed_cfg,
            &disallowed_path_markers,
            None,
        );
    }

    // 3. Refused `bundle_windows` runs (including `--manifest-only`, which
    //    must refuse at INFO before anything and point to preview).
    let plain_cfg = under_test("plain");
    let refused_bundle_cases = [
        (
            "bundle-windows-manifest-only-refused",
            cfg_store_path.clone(),
            WindowsArgs {
                config: Some(cfg_store_path.clone()),
                out: Some(temp.path().join("out-refused-manifest-only")),
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Store),
                manifest_only: true,
                arch: Some("x64".into()),
                ..WindowsArgs::default()
            },
            "msix",
            non_windows_host("macos"),
            Some("preview"),
        ),
        (
            "msix-profile-without-msix-format",
            plain_cfg.clone(),
            WindowsArgs {
                config: Some(plain_cfg),
                out: Some(temp.path().join("out-refused-profile")),
                format: WindowsFormat::Inno,
                msix_profile: Some(MsixProfile::Store),
                ..WindowsArgs::default()
            },
            "inno",
            fake_windows_host(temp.path()),
            None,
        ),
    ];

    for (label, cfg_path, args, expected_format, host, expected_hint) in refused_bundle_cases {
        let (result, records) = capture_bundle_run(temp.path(), &args, &host, &secrets);
        let Err(err) = result else {
            panic!("{label} must be refused");
        };
        if let Some(hint) = expected_hint {
            assert!(
                err.reason.to_ascii_lowercase().contains(hint),
                "{label}: refusal must point to {hint:?}: {err}"
            );
        }

        let (group_id, group_fields) = bundle_windows_group(&records);
        assert!(
            group_fields
                .iter()
                .any(|(k, v)| k == "format" && v.as_text() == expected_format),
            "{label}: bundle-windows group must have format={expected_format:?}: {group_fields:?}"
        );
        assert!(
            !records.iter().any(|record| matches!(
                record,
                Record::Line {
                    level: Level::ERROR,
                    ..
                }
            )),
            "{label}: refusal must never log ERROR: {records:?}"
        );
        assert!(
            records.iter().any(|record| match record {
                Record::Line {
                    group,
                    level: Level::INFO,
                    fields,
                } if group.as_ref() == Some(&group_id) => {
                    message_of(fields).starts_with("refused: ")
                }
                _ => false,
            }),
            "{label}: refusal must log an INFO `refused: ...` line: {records:?}"
        );
        let allowed_cfg = cfg_path.display().to_string();
        assert_no_paths_or_secrets_in_msix_run(
            label,
            &records,
            &allowed_cfg,
            &disallowed_path_markers,
            None,
        );
    }

    // 4. Default Inno run also logs format="inno" on bundle-windows.
    let inno_args = WindowsArgs {
        config: Some(under_test("plain")),
        out: Some(temp.path().join("out-inno")),
        ..WindowsArgs::default()
    };
    let (result, records) = capture_bundle_run(
        temp.path(),
        &inno_args,
        &fake_windows_host(temp.path()),
        &WindowsSecrets::default(),
    );
    result.expect("default Inno run should succeed");
    let (_, group_fields) = bundle_windows_group(&records);
    assert!(
        group_fields
            .iter()
            .any(|(k, v)| k == "format" && v.as_text() == "inno"),
        "default Inno run must have format=\"inno\" on bundle-windows: {group_fields:?}"
    );
}
