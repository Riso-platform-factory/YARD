//! Logging contract for `[release.windows.msix]` inside `build-config-read`
//! (windows-msix part A, YARD #38):
//! - logs only presence or counts at `debug` (for example `windows_msix = true/false`
//!   on the `release` debug event or a `debug` event for msix presence);
//! - a refusal is an `info` line naming the field, never an `ERROR`;
//! - no planted publisher, publisher display name, identity name, or config
//!   file path appears in any event line (nor do planted publisher/display/identity
//!   values appear in any span field).
//!
//! Seams required in `yard_build_config`:
//! - `yard_build_config::MsixConfig` and `yard_build_config::WindowsRelease::msix`.
//!
//! This test captures `tracing` output and is alone in its file, so no other
//! test in this binary reaches the same log lines.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const ICON_BYTES: &[u8] = include_bytes!("configs/plain/icon.png");

struct TempDir(PathBuf);
impl TempDir {
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tempdir() -> TempDir {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "yard_build_config-msix-logging-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    TempDir(path.canonicalize().unwrap())
}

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
        level: tracing::Level,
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

fn write_config(dir: &Path, filename: &str, body: &str) -> PathBuf {
    let path = dir.join(filename);
    std::fs::write(&path, body).unwrap();
    path
}

#[test]
fn msix_config_logging_reports_presence_and_never_leaks_planted_publisher() {
    let dir = tempdir();
    const PLANTED_ICON_NAME: &str = "planted_msix_icon_7711.png";
    std::fs::write(dir.path().join(PLANTED_ICON_NAME), ICON_BYTES).unwrap();

    const PLANTED_PUBLISHER: &str = "CN=PLANTED_MSIX_PUBLISHER_7419, O=PLANTED_ORG_2851, C=US";
    const PLANTED_PUB_TOKEN: &str = "PLANTED_MSIX_PUBLISHER_7419";
    const PLANTED_ORG_TOKEN: &str = "PLANTED_ORG_2851";
    const PLANTED_DISPLAY: &str = "PLANTED_PUB_DISPLAY_6193";
    const PLANTED_IDENTITY: &str = "Planted.MsixIdentity.5042";
    const PLANTED_BAD_PUB: &str = "PLANTED_BAD_PUBLISHER_9038";
    const PLANTED_BAD_ID: &str = "PLANTED_BAD_IDENTITY_3317!";

    let with_msix_name = "planted_msix_cfg_101.toml";
    let with_msix_path = write_config(
        dir.path(),
        with_msix_name,
        &format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"com.example.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n\
             \n\
             [release.windows.msix]\n\
             identity_name = \"{PLANTED_IDENTITY}\"\n\
             publisher = \"{PLANTED_PUBLISHER}\"\n\
             publisher_display_name = \"{PLANTED_DISPLAY}\"\n\
             version = \"1.2.3.0\"\n"
        ),
    );

    let without_msix_name = "planted_plain_cfg_102.toml";
    let without_msix_path = write_config(
        dir.path(),
        without_msix_name,
        &format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"com.example.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n"
        ),
    );

    let bad_pub_name = "planted_bad_pub_cfg_103.toml";
    let bad_pub_path = write_config(
        dir.path(),
        bad_pub_name,
        &format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"com.example.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n\
             \n\
             [release.windows.msix]\n\
             identity_name = \"{PLANTED_IDENTITY}\"\n\
             publisher = \"{PLANTED_BAD_PUB}\"\n\
             publisher_display_name = \"{PLANTED_DISPLAY}\"\n"
        ),
    );

    let bad_id_name = "planted_bad_id_cfg_104.toml";
    let bad_id_path = write_config(
        dir.path(),
        bad_id_name,
        &format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"com.example.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n\
             \n\
             [release.windows.msix]\n\
             identity_name = \"{PLANTED_BAD_ID}\"\n\
             publisher = \"{PLANTED_PUBLISHER}\"\n\
             publisher_display_name = \"{PLANTED_DISPLAY}\"\n"
        ),
    );

    let trace = Trace::default();
    let (with_msix, without_msix, bad_pub_err, bad_id_err) =
        tracing::subscriber::with_default(trace.clone(), || {
            let with_msix = yard_build_config::read(&with_msix_path);
            let without_msix = yard_build_config::read(&without_msix_path);
            let bad_pub = yard_build_config::read(&bad_pub_path).unwrap_err();
            let bad_id = yard_build_config::read(&bad_id_path).unwrap_err();
            (with_msix, without_msix, bad_pub, bad_id)
        });

    assert!(with_msix.unwrap().windows.msix.is_some());
    assert!(without_msix.unwrap().windows.msix.is_none());
    assert!(bad_pub_err.contains("`release.windows.msix.publisher`"));
    assert!(bad_id_err.contains("`release.windows.msix.identity_name`"));

    let records = trace.records.lock().unwrap();
    assert!(
        records
            .iter()
            .all(|record| !matches!(record, Record::Line { group: None, .. })),
        "every line must be inside a group: {records:?}"
    );
    assert!(
        !records.iter().any(|record| matches!(
            record,
            Record::Line {
                level: tracing::Level::ERROR,
                ..
            }
        )),
        "neither accepted nor refused configs may log at ERROR: {records:?}"
    );

    let group_for = |path: &Path| -> tracing::span::Id {
        let wanted = path.display().to_string();
        records
            .iter()
            .find_map(|record| match record {
                Record::Group { id, name, fields }
                    if *name == "build-config-read"
                        && fields
                            .iter()
                            .any(|(k, v)| k == "file" && v.as_text() == wanted) =>
                {
                    Some(id.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no build-config-read group for {path:?}: {records:?}"))
    };
    let lines_in = |id: &tracing::span::Id| -> Vec<(tracing::Level, &[(String, FieldValue)])> {
        records
            .iter()
            .filter_map(|record| match record {
                Record::Line {
                    group,
                    level,
                    fields,
                } if group.as_ref() == Some(id) => Some((*level, fields.as_slice())),
                _ => None,
            })
            .collect()
    };

    // Valid config with `[release.windows.msix]` logs presence/counts at DEBUG
    // (a boolean `true` or integer field with `msix` in its name or event message).
    let with_lines = lines_in(&group_for(&with_msix_path));
    let has_msix_presence_true = with_lines.iter().any(|(level, fields)| {
        *level == tracing::Level::DEBUG
            && fields.iter().any(|(key, value)| {
                let msix_key = key.to_ascii_lowercase().contains("msix");
                let msix_msg = fields.iter().any(|(k, v)| {
                    k == "message" && v.as_text().to_ascii_lowercase().contains("msix")
                });
                (msix_key || msix_msg)
                    && matches!(
                        value,
                        FieldValue::Bool(true) | FieldValue::U64(1..) | FieldValue::I64(1..)
                    )
            })
    });
    assert!(
        has_msix_presence_true,
        "valid config with [release.windows.msix] should log msix presence/count at DEBUG: {with_lines:?}"
    );

    // Valid config without `[release.windows.msix]` does not report msix = true.
    let without_lines = lines_in(&group_for(&without_msix_path));
    let without_reports_true = without_lines.iter().any(|(level, fields)| {
        *level == tracing::Level::DEBUG
            && fields.iter().any(|(key, value)| {
                let msix_key = key.to_ascii_lowercase().contains("msix");
                let msix_msg = fields.iter().any(|(k, v)| {
                    k == "message" && v.as_text().to_ascii_lowercase().contains("msix")
                });
                (msix_key || msix_msg)
                    && matches!(
                        value,
                        FieldValue::Bool(true) | FieldValue::U64(1..) | FieldValue::I64(1..)
                    )
            })
    });
    assert!(
        !without_reports_true,
        "config without [release.windows.msix] must not log msix presence as true: {without_lines:?}"
    );

    // Refused configs log an INFO line naming the field.
    for (path, expected_field) in [
        (&bad_pub_path, "`release.windows.msix.publisher`"),
        (&bad_id_path, "`release.windows.msix.identity_name`"),
    ] {
        let lines = lines_in(&group_for(path));
        assert!(
            lines.iter().any(|(level, fields)| {
                *level == tracing::Level::INFO
                    && fields.iter().any(|(k, v)| {
                        k == "message"
                            && v.as_text().starts_with("refused: ")
                            && v.as_text().contains(expected_field)
                    })
            }),
            "refusal should log INFO naming {expected_field}: {lines:?}"
        );
    }

    // Never leak planted publisher, display name, or identity name anywhere
    // (spans or events); the only path allowed in rendered span fields is the
    // product config's own path, and no path appears in any event line.
    let planted_values = [
        PLANTED_PUBLISHER,
        PLANTED_PUB_TOKEN,
        PLANTED_ORG_TOKEN,
        PLANTED_DISPLAY,
        PLANTED_IDENTITY,
        PLANTED_BAD_PUB,
        PLANTED_BAD_ID,
    ];
    let allowed_config_paths = [
        with_msix_path.display().to_string(),
        without_msix_path.display().to_string(),
        bad_pub_path.display().to_string(),
        bad_id_path.display().to_string(),
    ];
    let dir_root = dir.path().display().to_string();
    let file_markers = [with_msix_name, without_msix_name, bad_pub_name, bad_id_name];
    for record in records.iter() {
        let (is_line, fields) = match record {
            Record::Group { fields, .. } => (false, fields),
            Record::Line { fields, .. } => (true, fields),
        };
        for (key, value) in fields {
            let text = value.as_text();
            for planted in planted_values {
                assert!(
                    !key.contains(planted) && !text.contains(planted),
                    "log leaked planted value {planted:?} in {key:?}={text:?}: {record:?}"
                );
            }
            if is_line {
                assert!(
                    !text.contains('/')
                        && !text.contains('\\')
                        && !text.contains(".toml")
                        && !text.contains(".png")
                        && !text.contains(&dir_root)
                        && !text.contains(PLANTED_ICON_NAME),
                    "event line leaked path in {key:?}={text:?}: {record:?}"
                );
                for marker in file_markers {
                    assert!(
                        !key.contains(marker) && !text.contains(marker),
                        "event line leaked config file path {marker:?} in {key:?}={text:?}: {record:?}"
                    );
                }
            } else {
                // Rendered span fields may carry only the product config's own path.
                let mut scrubbed = text.clone();
                for allowed in &allowed_config_paths {
                    scrubbed = scrubbed.replace(allowed, "");
                }
                assert!(
                    !scrubbed.contains('/')
                        && !scrubbed.contains('\\')
                        && !scrubbed.contains(".toml")
                        && !scrubbed.contains(".png")
                        && !scrubbed.contains(&dir_root)
                        && !scrubbed.contains(PLANTED_ICON_NAME),
                    "span field leaked disallowed path in {key:?}={text:?}: {record:?}"
                );
            }
        }
    }
}
