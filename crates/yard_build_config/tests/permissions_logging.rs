//! Logging contract for `[permissions.macos]` inside `build-config-read`:
//! - counts (descriptions, localizations, resources) are logged at `debug`;
//! - a refusal is an `info` line naming the field, never an `ERROR`;
//! - no planted description text, config file path, or line of the file appears
//!   in any log line, including when the TOML itself is invalid (and the TOML
//!   parser's error does not carry source text).
//!
//! This test captures `tracing` output and is alone in its file, so no other
//! test in this binary reaches the same log lines.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const ICON_BYTES: &[u8] = include_bytes!("configs/plain/icon.png");

/// A folder of its own under the system's temporary folder, removed when it
/// drops.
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
        "yard_build_config-permissions-logging-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    let canonical = path.canonicalize().unwrap();
    TempDir(canonical)
}

/// A group that opened, or a line logged inside one.
#[derive(Debug)]
enum Record {
    Group {
        id: tracing::span::Id,
        name: &'static str,
        fields: Vec<(String, String)>,
    },
    Line {
        group: Option<tracing::span::Id>,
        level: tracing::Level,
        fields: Vec<(String, String)>,
    },
}

/// The fields of a span or an event as `name=value` pairs. A `?`-formatted
/// string's quotes are stripped so `name`, `%name`, and `?name` all read as
/// the bare value.
#[derive(Default)]
struct Fields(Vec<(String, String)>);
impl tracing::field::Visit for Fields {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.push((field.name().into(), value.into()));
    }
    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.0.push((field.name().into(), value.to_string()));
    }
    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.0.push((field.name().into(), value.to_string()));
    }
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let debug = format!("{value:?}");
        let value = debug
            .strip_prefix('"')
            .and_then(|inner| inner.strip_suffix('"'))
            .unwrap_or(debug.as_str());
        self.0.push((field.name().into(), value.into()));
    }
}

/// The groups that opened and the lines logged, in order; each line keeps the
/// group it was logged in, `None` when no group is open.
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
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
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
fn permissions_logging_reports_counts_and_never_leaks_text_paths_or_source_lines() {
    let dir = tempdir();
    std::fs::write(dir.path().join("icon.png"), ICON_BYTES).unwrap();

    const PLANTED_CAM: &str = "PLANTED_CAMERA_DESC_4821";
    const PLANTED_MIC: &str = "PLANTED_MIC_DESC_9153";
    const PLANTED_CONTACTS: &str = "PLANTED_CONTACTS_DESC_2740";
    const PLANTED_VI: &str = "PLANTED_VI_LOC_7304";
    const PLANTED_EN_GB: &str = "PLANTED_EN_GB_LOC_6019";
    const PLANTED_REFUSED_TEXT: &str = "PLANTED_REFUSED_DESC_5512";
    const PLANTED_TOML_LINE: &str = "PLANTED_BROKEN_TOML_LINE_8845";
    const PLANTED_TOML_TOKEN: &str = "broken_toml_marker_3391";

    let valid_name = "planted_valid_cfg_101.toml";
    let valid_path = write_config(
        dir.path(),
        valid_name,
        &format!(
            "name = \"sample\"\n\
             version = \"1.0\"\n\
             identifier = \"com.example.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"icon.png\"\n\
             \n\
             [permissions.macos]\n\
             development_region = \"en\"\n\
             resource_access = [\"camera\"]\n\
             \n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"{PLANTED_CAM}\"\n\
             NSMicrophoneUsageDescription = \"{PLANTED_MIC}\"\n\
             NSContactsUsageDescription = \"{PLANTED_CONTACTS}\"\n\
             \n\
             [permissions.macos.localizations.vi]\n\
             NSCameraUsageDescription = \"{PLANTED_VI}\"\n\
             \n\
             [permissions.macos.localizations.\"en-GB\"]\n\
             NSCameraUsageDescription = \"{PLANTED_EN_GB}\"\n"
        ),
    );

    let refused_name = "planted_refused_cfg_202.toml";
    let refused_path = write_config(
        dir.path(),
        refused_name,
        &format!(
            "name = \"sample\"\n\
             version = \"1.0\"\n\
             identifier = \"com.example.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"icon.png\"\n\
             \n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"{PLANTED_REFUSED_TEXT}\\u0000\"\n"
        ),
    );

    let bad_toml_name = "planted_bad_toml_cfg_303.toml";
    let bad_toml_path = write_config(
        dir.path(),
        bad_toml_name,
        &format!(
            "name = \"sample\"\n\
             version = \"1.0\"\n\
             identifier = \"com.example.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"icon.png\"\n\
             \n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"{PLANTED_TOML_LINE}\" {PLANTED_TOML_TOKEN} =\n"
        ),
    );

    let trace = Trace::default();
    let (valid_result, refused_err, bad_toml_err) =
        tracing::subscriber::with_default(trace.clone(), || {
            let valid = yard_build_config::read(&valid_path);
            let refused = yard_build_config::read(&refused_path).unwrap_err();
            let bad_toml = yard_build_config::read(&bad_toml_path).unwrap_err();
            (valid, refused, bad_toml)
        });

    let parsed = valid_result.expect("valid permissions config should parse");
    assert_eq!(parsed.permissions.usage_descriptions.len(), 3);
    assert_eq!(parsed.permissions.localizations.len(), 2);
    assert_eq!(parsed.permissions.resource_access.len(), 1);

    assert!(
        refused_err.contains("`permissions.macos.usage_descriptions.NSCameraUsageDescription`"),
        "refused error should name the field: {refused_err}"
    );
    assert!(
        !bad_toml_err.contains(PLANTED_TOML_LINE) && !bad_toml_err.contains(PLANTED_TOML_TOKEN),
        "TOML parse error must not carry source text: {bad_toml_err}"
    );

    let records = trace.records.lock().unwrap();
    assert!(
        records
            .iter()
            .all(|record| !matches!(record, Record::Line { group: None, .. })),
        "every line is inside a group: {records:?}"
    );
    assert!(
        !records.iter().any(|record| matches!(
            record,
            Record::Line {
                level: tracing::Level::ERROR,
                ..
            }
        )),
        "neither accepted nor refused configs log at ERROR: {records:?}"
    );

    let group_for = |path: &Path| -> tracing::span::Id {
        let wanted = path.display().to_string();
        records
            .iter()
            .find_map(|record| match record {
                Record::Group { id, name, fields }
                    if *name == "build-config-read"
                        && fields.iter().any(|(k, v)| k == "file" && *v == wanted) =>
                {
                    Some(id.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no `build-config-read` group for {path:?}: {records:?}"))
    };
    let lines_in = |id: &tracing::span::Id| -> Vec<(tracing::Level, &Vec<(String, String)>)> {
        records
            .iter()
            .filter_map(|record| match record {
                Record::Line {
                    group,
                    level,
                    fields,
                } if group.as_ref() == Some(id) => Some((*level, fields)),
                _ => None,
            })
            .collect()
    };

    // 1. Valid read logs counts (descriptions=3, localizations=2, resources=1) at debug.
    let valid_lines = lines_in(&group_for(&valid_path));
    let debug_fields: Vec<(&str, &str)> = valid_lines
        .iter()
        .filter(|(level, _)| *level == tracing::Level::DEBUG)
        .flat_map(|(_, fields)| fields.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .collect();
    assert!(
        debug_fields
            .iter()
            .any(|(k, v)| k.contains("description") && *v == "3")
            && debug_fields
                .iter()
                .any(|(k, v)| k.contains("localization") && *v == "2")
            && debug_fields
                .iter()
                .any(|(k, v)| (k.contains("resource") || k.contains("entitlement")) && *v == "1"),
        "expected debug counts descriptions=3, localizations=2, resources=1 inside `build-config-read`: {valid_lines:?}"
    );

    // 2. Permission refusal logs an info line naming the field.
    let refused_lines = lines_in(&group_for(&refused_path));
    let has_refusal_info = refused_lines.iter().any(|(level, fields)| {
        *level == tracing::Level::INFO
            && fields.iter().any(|(_, v)| {
                v.contains("permissions.macos.usage_descriptions.NSCameraUsageDescription")
            })
    });
    assert!(
        has_refusal_info,
        "expected an info line naming the refused field: {refused_lines:?}"
    );

    // 3. Invalid TOML logs an info refusal line.
    let bad_toml_lines = lines_in(&group_for(&bad_toml_path));
    assert!(
        bad_toml_lines
            .iter()
            .any(|(level, _)| *level == tracing::Level::INFO),
        "expected an info line for invalid TOML refusal: {bad_toml_lines:?}"
    );

    // 4. Planted description text, file paths, and file lines must never appear in ANY log line.
    let valid_path_str = valid_path.display().to_string();
    let refused_path_str = refused_path.display().to_string();
    let bad_toml_path_str = bad_toml_path.display().to_string();
    let forbidden = [
        PLANTED_CAM,
        PLANTED_MIC,
        PLANTED_CONTACTS,
        PLANTED_VI,
        PLANTED_EN_GB,
        PLANTED_REFUSED_TEXT,
        PLANTED_TOML_LINE,
        PLANTED_TOML_TOKEN,
        valid_name,
        refused_name,
        bad_toml_name,
        valid_path_str.as_str(),
        refused_path_str.as_str(),
        bad_toml_path_str.as_str(),
    ];

    for record in records.iter() {
        if let Record::Line { fields, .. } = record {
            for (key, value) in fields {
                for secret in forbidden {
                    assert!(
                        !key.contains(secret) && !value.contains(secret),
                        "log line leaked forbidden text {secret:?} in field {key:?}={value:?}: {record:?}"
                    );
                }
            }
        }
    }
}
