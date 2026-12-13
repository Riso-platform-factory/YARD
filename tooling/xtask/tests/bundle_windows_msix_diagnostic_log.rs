#![cfg(feature = "dev")]
//! Real-failure logging contract for `preview_msix` (windows-msix part A,
//! YARD #38):
//! - a preview whose icon cannot be decoded, or whose `--out` cannot be
//!   written, fails (not a refusal) with an `ERROR` in the lifecycle trace AND
//!   a redacted `log::error!` in the diagnostic log;
//! - no path other than the product config's own, and no publisher subject,
//!   publisher display name, identity name, or manifest XML content, appears in
//!   any rendered span field, event line, or diagnostic log line;
//! - `--out` is left as it was on failure.
//!
//! `yard_log::start` installs a process-wide `log` logger and opens the
//! diagnostic log file, so this test is alone in its file.

#[allow(dead_code)]
mod support;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use support::{FakeRunner, tempdir, under_test};
use tracing::Level;
use xtask::{Interrupt, MsixProfile, WindowsArgs, WindowsFormat, WindowsHost, preview_msix};

const PLANTED_PUBLISHER: &str = "CN=PLANTED_DIAG_SUBJECT_9412, O=PLANTED_DIAG_ORG_3185, C=US";
const PLANTED_PUB_TOKEN: &str = "PLANTED_DIAG_SUBJECT_9412";
const PLANTED_ORG_TOKEN: &str = "PLANTED_DIAG_ORG_3185";
const PLANTED_DISPLAY: &str = "PLANTED_DIAG_DISPLAY_6504";
const PLANTED_IDENTITY: &str = "Planted.DiagApp.7819";
const PLANTED_BAD_ICON: &str = "planted_bad_icon_7391.png";
const PLANTED_OK_ICON: &str = "planted_ok_icon_7392.png";
const PLANTED_OUT_DIR: &str = "planted_out_fail_8812";
const PLANTED_OUT_FILE: &str = "planted_out_file_8813";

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

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn push_png_chunk(buf: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    buf.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = buf.len();
    buf.extend_from_slice(kind);
    buf.extend_from_slice(data);
    let checksum = crc32(&buf[start..]);
    buf.extend_from_slice(&checksum.to_be_bytes());
}

/// Builds a PNG with a valid 512x512 `IHDR` and valid chunk framing (so
/// `yard_build_config::read` accepts it), but an undecodable `IDAT` payload
/// so `image::open` fails during MSIX asset generation.
fn undecodable_512_png() -> Vec<u8> {
    let mut png = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&512u32.to_be_bytes());
    ihdr.extend_from_slice(&512u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    push_png_chunk(&mut png, b"IHDR", &ihdr);
    push_png_chunk(&mut png, b"IDAT", &[0xFF, 0xFF, 0xFF, 0xFF]);
    push_png_chunk(&mut png, b"IEND", &[]);
    png
}

fn write_config(dir: &Path, filename: &str, icon_name: &str) -> PathBuf {
    let path = dir.join(filename);
    std::fs::write(
        &path,
        format!(
            "name = \"Lab\"\n\
             version = \"1.0.0\"\n\
             identifier = \"test.yard.lab\"\n\
             url_scheme = \"yardlab\"\n\
             icon = {icon_name:?}\n\
             \n\
             [release.windows.msix]\n\
             identity_name = \"{PLANTED_IDENTITY}\"\n\
             publisher = \"{PLANTED_PUBLISHER}\"\n\
             publisher_display_name = \"{PLANTED_DISPLAY}\"\n"
        ),
    )
    .unwrap();
    path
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

fn non_windows_host() -> WindowsHost {
    WindowsHost {
        system: "macos".into(),
        path: None,
        program_files_x86: None,
        system_root: None,
        xtask: None,
    }
}

fn assert_redacted_text(
    label: &str,
    where_found: &str,
    text: &str,
    allowed_config_paths: &[&str],
    disallowed_markers: &[&str],
) {
    let secret_markers = [
        PLANTED_PUBLISHER,
        PLANTED_PUB_TOKEN,
        PLANTED_ORG_TOKEN,
        PLANTED_DISPLAY,
        PLANTED_IDENTITY,
        "<Package",
        "<Identity",
        "<Properties",
        "<Applications",
        "<Capabilities",
    ];
    for secret in secret_markers {
        assert!(
            !text.contains(secret),
            "{label}: {where_found} leaked sensitive/manifest token {secret:?}: {text:?}"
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
        "{label}: real preview failure must log an ERROR in the lifecycle trace: {records:?}"
    );

    for record in records {
        let (kind, fields) = match record {
            Record::Group { fields, .. } => ("span", fields.as_slice()),
            Record::Line { fields, .. } => ("event", fields.as_slice()),
        };
        for (key, value) in fields {
            if key == "log.file" {
                // `log.file` is the Rust source location synthesized by
                // `tracing_log` when bridging `log::error!`; still verify it
                // holds no planted values or runtime paths.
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
fn real_msix_preview_failures_log_redacted_errors_to_both_logs_and_leave_out_untouched() {
    let logs = tempdir();
    // SAFETY: this test is alone in its binary and sets the variable before
    // `yard_log::start` reads it.
    unsafe { std::env::set_var("XTASK_MSIX_DIAG_LIFECYCLE", "off") };
    yard_log::start(yard_product::Product::new(
        "xtask-msix-diag",
        "0.1.0",
        "dev.yard.xtask-msix-diag",
    ));
    yard_log::open_files(logs.path());

    let fixture = tempdir();
    let fixture_root = fixture.path().display().to_string();

    // Case 1: undecodable icon PNG fails at asset generation, leaving
    // pre-populated --out byte-for-byte unchanged.
    std::fs::write(fixture.path().join(PLANTED_BAD_ICON), undecodable_512_png()).unwrap();
    let bad_icon_cfg = write_config(
        fixture.path(),
        "planted_cfg_icon_9201.toml",
        PLANTED_BAD_ICON,
    );
    let existing_out = fixture.path().join(PLANTED_OUT_DIR);
    std::fs::create_dir_all(&existing_out).unwrap();
    std::fs::write(existing_out.join("keep.txt"), b"untouched").unwrap();
    std::fs::write(existing_out.join("AppxManifest.xml"), b"previous-manifest").unwrap();
    let out_before = dir_snapshot(&existing_out);

    let disallowed_markers = [
        PLANTED_BAD_ICON,
        PLANTED_OK_ICON,
        PLANTED_OUT_DIR,
        PLANTED_OUT_FILE,
        fixture_root.as_str(),
    ];

    let args_bad_icon = WindowsArgs {
        config: Some(bad_icon_cfg.clone()),
        out: Some(existing_out.clone()),
        format: WindowsFormat::Msix,
        msix_profile: Some(MsixProfile::Store),
        manifest_only: true,
        arch: Some("x64".into()),
        ..WindowsArgs::default()
    };

    let trace_icon = Trace::default();
    let err_icon = tracing::subscriber::with_default(trace_icon.clone(), || {
        preview_msix(
            &args_bad_icon,
            &non_windows_host(),
            &Interrupt::default(),
            &mut FakeRunner::new(fixture.path()),
        )
    })
    .expect_err("undecodable icon must fail preview_msix");
    assert!(
        !err_icon.is_refusal(),
        "undecodable icon must be a real failure, not a refusal: {err_icon:?}"
    );
    assert_eq!(
        dir_snapshot(&existing_out),
        out_before,
        "failed preview must leave --out untouched"
    );
    assert!(!existing_out.join("xtask-msix-diag.log").exists());

    let records_icon = trace_icon.records.lock().unwrap();
    let bad_icon_cfg_str = bad_icon_cfg.display().to_string();
    assert_trace_failure_and_redaction(
        "undecodable-icon",
        &records_icon,
        &bad_icon_cfg_str,
        &disallowed_markers,
    );

    log::logger().flush();
    let diag_after_icon = std::fs::read_to_string(logs.path().join("xtask-msix-diag.log")).unwrap();
    let icon_errors: Vec<&str> = diag_after_icon
        .lines()
        .filter(|line| line.contains("ERROR"))
        .collect();
    assert!(
        !icon_errors.is_empty(),
        "undecodable icon failure must write an ERROR to the diagnostic log:\n{diag_after_icon}"
    );
    for line in &icon_errors {
        assert_redacted_text(
            "undecodable-icon",
            "diagnostic log ERROR line",
            line,
            &[&bad_icon_cfg_str],
            &disallowed_markers,
        );
    }

    // Case 2: unwritable --out (points to an existing regular file) fails
    // without touching that file and logs an ERROR to both logs.
    std::fs::copy(
        under_test("plain").with_file_name("icon.png"),
        fixture.path().join(PLANTED_OK_ICON),
    )
    .unwrap();
    let ok_cfg = write_config(fixture.path(), "planted_cfg_out_9202.toml", PLANTED_OK_ICON);
    let out_file = fixture.path().join(PLANTED_OUT_FILE);
    std::fs::write(&out_file, b"existing-out-file").unwrap();

    let args_bad_out = WindowsArgs {
        config: Some(ok_cfg.clone()),
        out: Some(out_file.clone()),
        format: WindowsFormat::Msix,
        msix_profile: Some(MsixProfile::Store),
        manifest_only: true,
        arch: Some("x64".into()),
        ..WindowsArgs::default()
    };

    let trace_out = Trace::default();
    let err_out = tracing::subscriber::with_default(trace_out.clone(), || {
        preview_msix(
            &args_bad_out,
            &non_windows_host(),
            &Interrupt::default(),
            &mut FakeRunner::new(fixture.path()),
        )
    })
    .expect_err("unwritable --out must fail preview_msix");
    assert!(
        !err_out.is_refusal(),
        "unwritable --out must be a real failure, not a refusal: {err_out:?}"
    );
    assert_eq!(
        std::fs::read(&out_file).unwrap(),
        b"existing-out-file",
        "existing file at --out must remain untouched"
    );

    let records_out = trace_out.records.lock().unwrap();
    let ok_cfg_str = ok_cfg.display().to_string();
    assert_trace_failure_and_redaction(
        "unwritable-out",
        &records_out,
        &ok_cfg_str,
        &disallowed_markers,
    );

    log::logger().flush();
    let diag_after_out = std::fs::read_to_string(logs.path().join("xtask-msix-diag.log")).unwrap();
    let all_errors: Vec<&str> = diag_after_out
        .lines()
        .filter(|line| line.contains("ERROR"))
        .collect();
    assert!(
        all_errors.len() > icon_errors.len(),
        "unwritable --out failure must write an ERROR to the diagnostic log:\n{diag_after_out}"
    );
    for line in &all_errors[icon_errors.len()..] {
        assert_redacted_text(
            "unwritable-out",
            "diagnostic log ERROR line",
            line,
            &[&ok_cfg_str],
            &disallowed_markers,
        );
    }
    assert!(
        !diag_after_out
            .lines()
            .any(|line| line.ends_with("manifest") || line.ends_with("assets")),
        "tracing steps must stay out of the diagnostic log:\n{diag_after_out}"
    );
}
