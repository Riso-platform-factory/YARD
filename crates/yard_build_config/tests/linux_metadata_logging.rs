//! Logging contract for `[release.linux]` inside `build-config-read`
//! (linux-flatpak part A, YARD #39):
//! - logs only presence (comment, metainfo) and count (categories) at `debug`;
//! - a refusal is an `info` line naming the field, never an `ERROR`;
//! - no planted comment text, metainfo path, metainfo XML content, bad category
//!   value, or non-config file path appears in any event or span field (only
//!   the product config's own path is allowed on the `build-config-read` span,
//!   and no path appears in any event line).
//!
//! Seams required in `yard_build_config`:
//! - `yard_build_config::LinuxRelease` and `yard_build_config::BuildConfig::linux`.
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
        "yard_build_config-linux-meta-logging-{}-{}",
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
fn linux_release_config_logging_reports_counts_and_presence_without_leaking_values_or_paths() {
    let dir = tempdir();
    const PLANTED_ICON_NAME: &str = "planted_linux_icon_7711.png";
    std::fs::write(dir.path().join(PLANTED_ICON_NAME), ICON_BYTES).unwrap();

    const PLANTED_COMMENT: &str = "PLANTED_LINUX_COMMENT_8341 private note editor";
    const PLANTED_COMMENT_TOKEN: &str = "PLANTED_LINUX_COMMENT_8341";
    const PLANTED_META_DIR: &str = "planted_meta_dir_5512";
    const PLANTED_META_FILE: &str = "planted_metainfo_9024.metainfo.xml";
    const PLANTED_META_REL: &str = "planted_meta_dir_5512/planted_metainfo_9024.metainfo.xml";
    const PLANTED_META_SUMMARY: &str = "PLANTED_META_SUMMARY_3319";
    const PLANTED_BAD_CATEGORY: &str = "PLANTED_BAD_CAT_4418";
    const PLANTED_MISSING_META: &str = "planted_missing_meta_7729.metainfo.xml";
    const PLANTED_BAD_COMMENT_TOKEN: &str = "PLANTED_BAD_COMMENT_6601";

    let meta_dir = dir.path().join(PLANTED_META_DIR);
    std::fs::create_dir_all(&meta_dir).unwrap();
    std::fs::write(
        meta_dir.join(PLANTED_META_FILE),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <component type=\"desktop-application\">\n\
               <id>org.yardtest.sample</id>\n\
               <metadata_license>CC0-1.0</metadata_license>\n\
               <project_license>MIT</project_license>\n\
               <summary>{PLANTED_META_SUMMARY}</summary>\n\
               <description><p>Sample.</p></description>\n\
             </component>\n"
        ),
    )
    .unwrap();

    let with_linux_name = "planted_linux_cfg_101.toml";
    let with_linux_path = write_config(
        dir.path(),
        with_linux_name,
        &format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"org.yardtest.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n\
             \n\
             [release.linux]\n\
             comment = \"{PLANTED_COMMENT}\"\n\
             categories = [\"Utility\", \"TextEditor\"]\n\
             metainfo = \"{PLANTED_META_REL}\"\n"
        ),
    );

    let without_linux_name = "planted_plain_cfg_102.toml";
    let without_linux_path = write_config(
        dir.path(),
        without_linux_name,
        &format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"org.yardtest.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n"
        ),
    );

    let bad_cat_name = "planted_bad_cat_cfg_103.toml";
    let bad_cat_path = write_config(
        dir.path(),
        bad_cat_name,
        &format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"org.yardtest.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n\
             \n\
             [release.linux]\n\
             categories = [\"{PLANTED_BAD_CATEGORY}\"]\n"
        ),
    );

    let bad_meta_name = "planted_bad_meta_cfg_104.toml";
    let bad_meta_path = write_config(
        dir.path(),
        bad_meta_name,
        &format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"org.yardtest.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n\
             \n\
             [release.linux]\n\
             metainfo = \"{PLANTED_MISSING_META}\"\n"
        ),
    );

    let bad_comment_name = "planted_bad_comment_cfg_105.toml";
    let bad_comment_path = write_config(
        dir.path(),
        bad_comment_name,
        &format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"org.yardtest.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n\
             \n\
             [release.linux]\n\
             comment = \"{PLANTED_BAD_COMMENT_TOKEN}\\nsecond line\"\n"
        ),
    );

    let trace = Trace::default();
    let (with_linux, without_linux, bad_cat_err, bad_meta_err, bad_comment_err) =
        tracing::subscriber::with_default(trace.clone(), || {
            let with_linux = yard_build_config::read(&with_linux_path);
            let without_linux = yard_build_config::read(&without_linux_path);
            let bad_cat = yard_build_config::read(&bad_cat_path).unwrap_err();
            let bad_meta = yard_build_config::read(&bad_meta_path).unwrap_err();
            let bad_comment = yard_build_config::read(&bad_comment_path).unwrap_err();
            (with_linux, without_linux, bad_cat, bad_meta, bad_comment)
        });

    let parsed_with = with_linux.unwrap();
    assert_eq!(parsed_with.linux.comment.as_deref(), Some(PLANTED_COMMENT));
    assert_eq!(parsed_with.linux.categories, ["Utility", "TextEditor"]);
    assert!(parsed_with.linux.metainfo.is_some());

    let parsed_without = without_linux.unwrap();
    assert_eq!(
        parsed_without.linux,
        yard_build_config::LinuxRelease::default()
    );

    assert!(bad_cat_err.contains("`release.linux.categories`"));
    assert!(bad_meta_err.contains("`release.linux.metainfo`"));
    assert!(bad_comment_err.contains("`release.linux.comment`"));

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

    // Valid config with `[release.linux]` logs presence (comment, metainfo) and
    // count (categories = 2) at DEBUG.
    let with_lines = lines_in(&group_for(&with_linux_path));
    let has_debug_field = |lines: &[(tracing::Level, &[(String, FieldValue)])],
                           needle: &str,
                           pred: &dyn Fn(&FieldValue) -> bool| {
        lines.iter().any(|(level, fields)| {
            *level == tracing::Level::DEBUG
                && fields
                    .iter()
                    .any(|(key, value)| key.to_ascii_lowercase().contains(needle) && pred(value))
        })
    };
    assert!(
        has_debug_field(&with_lines, "comment", &|v| matches!(
            v,
            FieldValue::Bool(true)
        )),
        "valid config with [release.linux].comment should log comment presence as true at DEBUG: {with_lines:?}"
    );
    assert!(
        has_debug_field(&with_lines, "metainfo", &|v| matches!(
            v,
            FieldValue::Bool(true)
        )),
        "valid config with [release.linux].metainfo should log metainfo presence as true at DEBUG: {with_lines:?}"
    );
    assert!(
        has_debug_field(&with_lines, "categories", &|v| matches!(
            v,
            FieldValue::U64(2) | FieldValue::I64(2)
        )),
        "valid config with 2 categories should log categories count = 2 at DEBUG: {with_lines:?}"
    );

    // Valid config without `[release.linux]` must not report comment/metainfo as
    // present or categories >= 1.
    let without_lines = lines_in(&group_for(&without_linux_path));
    assert!(
        !has_debug_field(&without_lines, "comment", &|v| matches!(
            v,
            FieldValue::Bool(true) | FieldValue::U64(1..) | FieldValue::I64(1..)
        )),
        "plain config must not log comment as present: {without_lines:?}"
    );
    assert!(
        !has_debug_field(&without_lines, "metainfo", &|v| matches!(
            v,
            FieldValue::Bool(true) | FieldValue::U64(1..) | FieldValue::I64(1..)
        )),
        "plain config must not log metainfo as present: {without_lines:?}"
    );
    assert!(
        !has_debug_field(&without_lines, "categories", &|v| matches!(
            v,
            FieldValue::Bool(true) | FieldValue::U64(1..) | FieldValue::I64(1..)
        )),
        "plain config must not log non-zero categories: {without_lines:?}"
    );

    // Refused configs log an INFO line naming the field.
    for (path, expected_field) in [
        (&bad_cat_path, "`release.linux.categories`"),
        (&bad_meta_path, "`release.linux.metainfo`"),
        (&bad_comment_path, "`release.linux.comment`"),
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

    // Never leak planted comment, metainfo path/content, or bad values anywhere.
    let planted_values = [
        PLANTED_COMMENT,
        PLANTED_COMMENT_TOKEN,
        PLANTED_META_DIR,
        PLANTED_META_FILE,
        PLANTED_META_REL,
        PLANTED_META_SUMMARY,
        PLANTED_BAD_CATEGORY,
        PLANTED_MISSING_META,
        PLANTED_BAD_COMMENT_TOKEN,
    ];
    let allowed_config_paths = [
        with_linux_path.display().to_string(),
        without_linux_path.display().to_string(),
        bad_cat_path.display().to_string(),
        bad_meta_path.display().to_string(),
        bad_comment_path.display().to_string(),
    ];
    let dir_root = dir.path().display().to_string();
    let file_markers = [
        with_linux_name,
        without_linux_name,
        bad_cat_name,
        bad_meta_name,
        bad_comment_name,
    ];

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
                        && !text.contains(".xml")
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
                let mut scrubbed = text.clone();
                for allowed in &allowed_config_paths {
                    scrubbed = scrubbed.replace(allowed, "");
                }
                assert!(
                    !scrubbed.contains('/')
                        && !scrubbed.contains('\\')
                        && !scrubbed.contains(".toml")
                        && !scrubbed.contains(".xml")
                        && !scrubbed.contains(".png")
                        && !scrubbed.contains(&dir_root)
                        && !scrubbed.contains(PLANTED_ICON_NAME),
                    "span field leaked disallowed path in {key:?}={text:?}: {record:?}"
                );
            }
        }
    }
}
