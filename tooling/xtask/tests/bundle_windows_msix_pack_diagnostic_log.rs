#![cfg(feature = "dev")]
//! Real-failure logging contract for `bundle_windows_msix` (`windows-msix`
//! part B, YARD #38):
//! - real failures (`MakeAppx` non-zero, `signtool sign` non-zero,
//!   `signtool verify` non-zero) fail with `!err.is_refusal()`, log an `ERROR`
//!   in the lifecycle trace inside `bundle-windows{format="msix"}` AND write a
//!   redacted `log::error!` line to the diagnostic log file;
//! - no path other than the product config's own, and no password, base64
//!   certificate, PFX path, certificate thumbprint, publisher subject/display/
//!   identity, manifest XML content, or raw tool output appears in any span
//!   field, event line, diagnostic log line, or returned error;
//! - `--out` stays byte-for-byte unchanged and the PFX folder is removed;
//! - lifecycle `DEBUG` step names stay out of the diagnostic log.
//!
//! Seams required by this test:
//! - `xtask::MsixBundled { pub msix: (PathBuf, String) }`
//! - `xtask::bundle_windows_msix(options: &WindowsArgs, host: &WindowsHost, secrets: &WindowsSecrets, interrupt: &Interrupt, runner: &mut dyn Runner) -> Result<MsixBundled, Failure>`
//!
//! `yard_log::start` installs a process-wide `log` logger and opens the
//! diagnostic log file, so this test is alone in its file.

#[allow(dead_code)]
mod support;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use support::{FakeRunner, THUMBPRINT, base64, tempdir, under_test};
use tracing::Level;
use xtask::{
    Interrupt, MsixProfile, WindowsArgs, WindowsFormat, WindowsHost, WindowsSecrets,
    bundle_windows_msix,
};

const PLANTED_PUBLISHER: &str = "CN=PLANTED_PDIAG_SUBJECT_9412, O=PLANTED_PDIAG_ORG_3185, C=US";
const PLANTED_PUB_TOKEN: &str = "PLANTED_PDIAG_SUBJECT_9412";
const PLANTED_ORG_TOKEN: &str = "PLANTED_PDIAG_ORG_3185";
const PLANTED_DISPLAY: &str = "PLANTED_PDIAG_DISPLAY_6504";
const PLANTED_IDENTITY: &str = "Planted.PackDiag.7819";
const PLANTED_CERT_BYTES: &[u8] = b"planted pack diag pfx hunter2 2201";
const PLANTED_CERT_PASS: &str = "planted-pdiag-pass-hunter2-8841";
const PLANTED_ICON_NAME: &str = "planted_pdiag_icon_7392.png";
const PLANTED_OUT_DIR: &str = "planted_pdiag_out_8812";
const PLANTED_MAKEAPPX_RAW: &str = "RAW_PDIAG_MAKEAPPX_ERR_5501";
const PLANTED_SIGNTOOL_RAW: &str = "RAW_PDIAG_SIGNTOOL_ERR_5502";
const PLANTED_VERIFY_RAW: &str = "RAW_PDIAG_VERIFY_ERR_5503";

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
        let mut records = self.records.lock().unwrap();
        let id = tracing::span::Id::from_u64(records.len() as u64 + 1);
        records.push(Record::Group {
            id: id.clone(),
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

fn write_config(dir: &Path, filename: &str) -> PathBuf {
    std::fs::copy(
        under_test("plain").with_file_name("icon.png"),
        dir.join(PLANTED_ICON_NAME),
    )
    .unwrap();
    let path = dir.join(filename);
    std::fs::write(
        &path,
        format!(
            "name = \"Lab\"\n\
             version = \"1.0.0\"\n\
             identifier = \"test.yard.lab\"\n\
             url_scheme = \"yardlab\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n\
             \n\
             [release.windows.msix]\n\
             identity_name = \"{PLANTED_IDENTITY}\"\n\
             publisher = \"{PLANTED_PUBLISHER}\"\n\
             publisher_display_name = \"{PLANTED_DISPLAY}\"\n\
             \n\
             [release.windows.signing]\n\
             timestamp_url = \"http://timestamp.example.test/rfc3161\"\n"
        ),
    )
    .unwrap();
    path
}

fn msix_host(temp: &Path) -> WindowsHost {
    let sdk = temp.join("planted_pdiag_sdk_7701");
    std::fs::create_dir_all(&sdk).unwrap();
    std::fs::write(sdk.join("MakeAppx.exe"), b"").unwrap();
    std::fs::write(sdk.join("signtool.exe"), b"").unwrap();
    let root = temp.join("planted_pdiag_win_7702");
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

fn dir_snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        if !dir.exists() {
            return;
        }
        for entry in std::fs::read_dir(dir).unwrap() {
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
                out.push((rel, std::fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn assert_redacted_text(
    label: &str,
    where_found: &str,
    text: &str,
    allowed_config_paths: &[&str],
    disallowed_markers: &[&str],
) {
    let cert_b64 = base64(PLANTED_CERT_BYTES);
    let thumb_lower = THUMBPRINT.to_ascii_lowercase();
    let secret_markers = [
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
    ];
    for secret in secret_markers {
        assert!(
            !text.contains(secret),
            "{label}: {where_found} leaked sensitive/raw token {secret:?}: {text:?}"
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
            && !scrubbed.contains(".xml")
            && !scrubbed.contains(".png")
            && !scrubbed.contains(".msix")
            && !scrubbed.contains(".exe")
            && !scrubbed.contains(".pfx")
            && !scrubbed.contains(".bundle-")
            && !scrubbed.contains("AppxManifest"),
        "{label}: {where_found} leaked disallowed path in {text:?} (allowed only {allowed_config_paths:?})"
    );
    for marker in disallowed_markers {
        assert!(
            !scrubbed.contains(marker),
            "{label}: {where_found} leaked disallowed marker {marker:?} in {text:?}"
        );
    }
}

fn assert_trace_failure_and_redaction(
    label: &str,
    records: &[Record],
    allowed_config_path: &str,
    disallowed_markers: &[&str],
) {
    let group_id = records
        .iter()
        .find_map(|record| match record {
            Record::Group { id, name, fields } if *name == "bundle-windows" => {
                assert!(
                    fields
                        .iter()
                        .any(|(k, v)| k == "format" && v.as_text() == "msix"),
                    "{label}: bundle-windows group must have format=\"msix\": {fields:?}"
                );
                Some(id.clone())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{label}: missing bundle-windows group: {records:?}"));

    assert!(
        records.iter().any(|record| matches!(
            record,
            Record::Line {
                group: Some(id),
                level: Level::ERROR,
                ..
            } if id == &group_id
        )),
        "{label}: real MSIX failure must log an ERROR in the lifecycle trace: {records:?}"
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
                        "{label}: {kind} field {key:?} leaked disallowed marker {marker:?}: {text:?}"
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

#[test]
fn real_msix_pack_and_sign_failures_log_redacted_errors_to_both_logs_and_leave_out_untouched() {
    let logs = tempdir();
    // SAFETY: this test is alone in its binary and sets the variable before
    // `yard_log::start` reads it.
    unsafe { std::env::set_var("XTASK_MSIX_PDIAG_LIFECYCLE", "off") };
    yard_log::start(yard_product::Product::new(
        "xtask-msix-pdiag",
        "0.1.0",
        "dev.yard.xtask-msix-pdiag",
    ));
    yard_log::open_files(logs.path());

    let fixture = tempdir();
    let fixture_root = fixture.path().display().to_string();
    let cfg_path = write_config(fixture.path(), "planted_pdiag_cfg_9201.toml");
    let cfg_str = cfg_path.display().to_string();
    let existing_out = fixture.path().join(PLANTED_OUT_DIR);
    std::fs::create_dir_all(&existing_out).unwrap();
    std::fs::write(existing_out.join("keep.txt"), b"untouched").unwrap();
    std::fs::write(existing_out.join("Lab-1.0.0-x64.msix"), b"previous-msix").unwrap();
    let out_before = dir_snapshot(&existing_out);

    let host = msix_host(fixture.path());
    let secrets = WindowsSecrets {
        certificate: Some(base64(PLANTED_CERT_BYTES)),
        certificate_password: Some(PLANTED_CERT_PASS.into()),
    };
    let args = WindowsArgs {
        format: WindowsFormat::Msix,
        msix_profile: Some(MsixProfile::Sideload),
        arch: Some("x64".into()),
        config: Some(cfg_path.clone()),
        out: Some(existing_out.clone()),
        ..WindowsArgs::default()
    };

    let disallowed_markers = [
        PLANTED_ICON_NAME,
        PLANTED_OUT_DIR,
        "planted_pdiag_sdk_7701",
        "planted_pdiag_win_7702",
        "yard-binary",
        fixture_root.as_str(),
    ];

    let mut previous_error_count = 0usize;

    for (label, fail_cmd) in [
        ("makeappx-fail", "MakeAppx"),
        ("signtool-sign-fail", "signtool sign"),
        ("signtool-verify-fail", "signtool verify"),
    ] {
        let mut runner = FakeRunner::new(fixture.path());
        runner.fail = Some(fail_cmd);
        runner.makeappx_output = format!(
            "MakeAppx fail {PLANTED_MAKEAPPX_RAW} {PLANTED_PUBLISHER} {PLANTED_CERT_PASS}\r\n"
        );
        runner.signtool_output = format!(
            "SignTool fail {PLANTED_SIGNTOOL_RAW} {PLANTED_CERT_PASS} {THUMBPRINT} {PLANTED_PUBLISHER}\r\n"
        );
        runner.signtool_verify_output = Some(format!(
            "Verify fail {PLANTED_VERIFY_RAW} {THUMBPRINT} {PLANTED_PUBLISHER}\r\n"
        ));

        let observed_pfx = Arc::new(Mutex::new(None::<PathBuf>));
        let seen_pfx = observed_pfx.clone();
        runner.on_command = Some(Box::new(move |cmd| {
            if cmd.program.eq_ignore_ascii_case("signtool")
                && cmd.args.first().map(String::as_str) == Some("sign")
                && let Some(pos) = cmd.args.iter().position(|a| a.eq_ignore_ascii_case("/f"))
                && let Some(path) = cmd.args.get(pos + 1)
            {
                *seen_pfx.lock().unwrap() = Some(PathBuf::from(path));
            }
        }));

        let trace = Trace::default();
        let err = tracing::subscriber::with_default(trace.clone(), || {
            bundle_windows_msix(&args, &host, &secrets, &Interrupt::default(), &mut runner)
        })
        .unwrap_err();

        assert!(
            !err.is_refusal(),
            "{label}: must be a real failure, not a refusal: {err:?}"
        );
        assert_eq!(
            dir_snapshot(&existing_out),
            out_before,
            "{label}: failed run must leave --out untouched"
        );
        if let Some(pfx) = observed_pfx.lock().unwrap().as_ref() {
            assert!(
                !pfx.parent().unwrap().exists(),
                "{label}: PFX folder must be removed on failure"
            );
        }

        // Returned error must not leak secrets, PFX path, thumbprint, publisher, or raw output.
        for forbidden in [
            PLANTED_CERT_PASS,
            "hunter2",
            PLANTED_PUBLISHER,
            PLANTED_PUB_TOKEN,
            PLANTED_ORG_TOKEN,
            PLANTED_DISPLAY,
            PLANTED_IDENTITY,
            THUMBPRINT,
            PLANTED_MAKEAPPX_RAW,
            PLANTED_SIGNTOOL_RAW,
            PLANTED_VERIFY_RAW,
            "xtask-signing-",
            "certificate.pfx",
        ] {
            assert!(
                !err.reason.contains(forbidden),
                "{label}: error leaked {forbidden:?}: {}",
                err.reason
            );
        }

        let records = trace.records.lock().unwrap();
        assert_trace_failure_and_redaction(label, &records, &cfg_str, &disallowed_markers);

        log::logger().flush();
        let diag = std::fs::read_to_string(logs.path().join("xtask-msix-pdiag.log")).unwrap();
        let errors: Vec<&str> = diag.lines().filter(|line| line.contains("ERROR")).collect();
        assert!(
            errors.len() > previous_error_count,
            "{label}: failure must write an ERROR to the diagnostic log:\n{diag}"
        );
        for line in &errors[previous_error_count..] {
            assert_redacted_text(
                label,
                "diagnostic log ERROR line",
                line,
                &[&cfg_str],
                &disallowed_markers,
            );
        }
        previous_error_count = errors.len();
    }

    let diag = std::fs::read_to_string(logs.path().join("xtask-msix-pdiag.log")).unwrap();
    for step_name in [
        "build", "manifest", "assets", "pack", "sign", "verify", "publish",
    ] {
        assert!(
            !diag
                .lines()
                .any(|line| line.ends_with(&format!(" {step_name}"))),
            "tracing step {step_name:?} must stay out of the diagnostic log:\n{diag}"
        );
    }
}
