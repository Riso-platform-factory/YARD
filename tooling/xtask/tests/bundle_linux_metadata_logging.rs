#![cfg(feature = "dev")]
//! Logging contract for `linux-flatpak` part A (YARD #39) in `bundle_linux`:
//! - inside `bundle-linux`, logs a `DEBUG` metadata step carrying the category
//!   count (`categories`) and presence of `comment` and `metainfo` (for both
//!   full and minimal configs);
//! - no `WARN` or `ERROR` on successful runs;
//! - a mismatched-metainfo refusal logs an `INFO` `"refused: ..."` line and
//!   never an `ERROR`;
//! - no planted comment text, metainfo path, or metainfo XML content appears
//!   in any span or event;
//! - existing Linux bundle traces that log paths (such as `binary`,
//!   `destination`, `archive`) are cleaned up: no span or event line of a
//!   Linux bundle run carries a path other than the product config's own.
//!
//! Seams required by this test:
//! - `yard_build_config::LinuxRelease` and `yard_build_config::BuildConfig::linux`
//! - Inside `bundle-linux`, a `DEBUG` event whose message mentions `"metadata"`
//!   with structured fields for `categories` (integer count), `comment` (bool),
//!   and `metainfo` (bool).
//!
//! This test captures `tracing` output and starts `yard_log`, which installs a
//! process-wide `log` logger, so it is alone in its file and no other test in
//! this binary reaches the same log lines.

#[allow(dead_code)]
mod support;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use support::{FakeRunner, tempdir, under_test};
use tracing::Level;
use xtask::{Interrupt, LinuxArgs, bundle_linux};

const PLANTED_COMMENT: &str = "PLANTED_LINUX_COMMENT_8341 private notes workspace";
const PLANTED_COMMENT_TOKEN: &str = "PLANTED_LINUX_COMMENT_8341";
const PLANTED_REFUSED_COMMENT: &str = "PLANTED_REFUSED_COMMENT_2048";
const PLANTED_META_DIR: &str = "planted_meta_dir_5512";
const PLANTED_META_FILE: &str = "planted_metainfo_9024.metainfo.xml";
const PLANTED_META_REL: &str = "planted_meta_dir_5512/planted_metainfo_9024.metainfo.xml";
const PLANTED_MISMATCH_FILE: &str = "planted_mismatch_meta_6173.metainfo.xml";
const PLANTED_META_SUMMARY: &str = "PLANTED_META_SUMMARY_3319";
const PLANTED_META_DESC: &str = "PLANTED_META_DESC_7742";
const PLANTED_META_DEV: &str = "PLANTED_META_DEV_5104";
const PLANTED_META_URL_TOKEN: &str = "PLANTED_META_URL_6288";
const PLANTED_WRONG_ID_TOKEN: &str = "PLANTED_WRONG_ID_4092";
const PLANTED_ICON_NAME: &str = "planted_linux_icon_4821.png";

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
    unsafe { std::env::set_var("XTASK_LINUX_META_LOG_LIFECYCLE", "off") };
    yard_log::start(yard_product::Product::new(
        "xtask-linux-meta-log",
        "0.1.0",
        "dev.yard.xtask-linux-meta-log",
    ));
}

fn capture_run(
    args: &LinuxArgs,
    runner: &mut FakeRunner,
) -> (Result<xtask::LinuxBundled, xtask::Failure>, Vec<Record>) {
    let trace = Trace::default();
    let result = tracing::subscriber::with_default(trace.clone(), || {
        bundle_linux(args, "linux", &Interrupt::default(), runner)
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

fn message_of(fields: &[(String, FieldValue)]) -> String {
    fields
        .iter()
        .find(|(k, _)| k == "message")
        .map(|(_, v)| v.as_text())
        .unwrap_or_default()
}

fn write_config(dir: &Path, filename: &str, extra: &str) -> PathBuf {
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
             identifier = \"org.yardtest.lab\"\n\
             url_scheme = \"yardlab\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n\
             {extra}"
        ),
    )
    .unwrap();
    path
}

fn assert_metadata_step(
    label: &str,
    records: &[Record],
    group_id: &tracing::span::Id,
    expected_categories: u64,
    expected_comment: bool,
    expected_metainfo: bool,
) {
    let direct_debug_lines: Vec<&[(String, FieldValue)]> = records
        .iter()
        .filter_map(|record| match record {
            Record::Line {
                group,
                level: Level::DEBUG,
                fields,
            } if group.as_ref() == Some(group_id) => Some(fields.as_slice()),
            _ => None,
        })
        .collect();

    let found = direct_debug_lines.iter().any(|fields| {
        let msg = message_of(fields).to_ascii_lowercase();
        let has_metadata_msg = msg.contains("metadata");
        let categories_ok = fields.iter().any(|(k, v)| {
            k.to_ascii_lowercase().contains("categories")
                && match *v {
                    FieldValue::U64(n) => n == expected_categories,
                    FieldValue::I64(n) => n >= 0 && n as u64 == expected_categories,
                    _ => false,
                }
        });
        let comment_ok = fields.iter().any(|(k, v)| {
            k.to_ascii_lowercase().contains("comment") && *v == FieldValue::Bool(expected_comment)
        });
        let metainfo_ok = fields.iter().any(|(k, v)| {
            k.to_ascii_lowercase().contains("metainfo") && *v == FieldValue::Bool(expected_metainfo)
        });
        has_metadata_msg && categories_ok && comment_ok && metainfo_ok
    });

    assert!(
        found,
        "{label}: expected a DEBUG metadata step inside bundle-linux with \
         categories={expected_categories}, comment={expected_comment}, \
         metainfo={expected_metainfo}; saw: {direct_debug_lines:?}"
    );
}

fn assert_no_leaked_paths_or_content(
    label: &str,
    records: &[Record],
    allowed_config_path: &str,
    disallowed_markers: &[&str],
    strict_extensions: bool,
) {
    assert!(
        records
            .iter()
            .all(|record| !matches!(record, Record::Line { group: None, .. })),
        "{label}: every line must be inside a group: {records:?}"
    );

    let content_markers = [
        PLANTED_COMMENT,
        PLANTED_COMMENT_TOKEN,
        PLANTED_REFUSED_COMMENT,
        PLANTED_META_DIR,
        PLANTED_META_FILE,
        PLANTED_META_REL,
        PLANTED_MISMATCH_FILE,
        PLANTED_META_SUMMARY,
        PLANTED_META_DESC,
        PLANTED_META_DEV,
        PLANTED_META_URL_TOKEN,
        PLANTED_WRONG_ID_TOKEN,
        "<component",
        "<summary",
        "<description",
        "<launchable",
        "<releases",
        "<content_rating",
    ];

    for record in records {
        let (kind, fields) = match record {
            Record::Group { fields, .. } => ("span", fields.as_slice()),
            Record::Line { fields, .. } => ("event", fields.as_slice()),
        };
        for (key, value) in fields {
            let text = value.as_text();
            for marker in content_markers {
                assert!(
                    !key.contains(marker) && !text.contains(marker),
                    "{label}: {kind} leaked planted/metainfo token {marker:?} in {key:?}={text:?}: {record:?}"
                );
            }

            // In both rendered span fields and events, the only path allowed
            // is the product config's own path. (`log.file` is the Rust source
            // location attached by `tracing_log` when bridging `log` records.)
            let scrubbed = text.replace(allowed_config_path, "");
            if key != "log.file" {
                assert!(
                    !scrubbed.contains('/')
                        && !scrubbed.contains('\\')
                        && !scrubbed.contains(".toml")
                        && !scrubbed.contains(".png")
                        && !scrubbed.contains(".tar.gz")
                        && !scrubbed.contains(".bundle-")
                        && !scrubbed.contains("yard-binary"),
                    "{label}: {kind} leaked disallowed path in {key:?}={text:?} \
                     (allowed only {allowed_config_path:?}): {record:?}"
                );
                if strict_extensions {
                    assert!(
                        !scrubbed.contains(".xml") && !scrubbed.contains(".app"),
                        "{label}: {kind} leaked path/artifact name in {key:?}={text:?}: {record:?}"
                    );
                }
            }
            for marker in disallowed_markers {
                assert!(
                    !key.contains(marker) && !scrubbed.contains(marker),
                    "{label}: {kind} leaked path marker {marker:?} in {key:?}={text:?}: {record:?}"
                );
            }
        }
    }
}

#[test]
fn bundle_linux_logs_metadata_counts_and_presence_and_emits_no_other_paths_or_content() {
    start_logs();
    let temp = tempdir();

    const CFG_FULL_MARKER: &str = "planted_linux_full_cfg_9181.toml";
    const CFG_MINIMAL_MARKER: &str = "planted_linux_min_cfg_9182.toml";
    const CFG_MISMATCH_MARKER: &str = "planted_linux_mismatch_cfg_9183.toml";
    const OUT_FULL_MARKER: &str = "planted_linux_out_full_4409";
    const OUT_MINIMAL_MARKER: &str = "planted_linux_out_min_4410";
    const OUT_MISMATCH_MARKER: &str = "planted_linux_out_mismatch_4411";
    const OUT_FAIL_MARKER: &str = "planted_linux_out_fail_4412";

    let meta_dir = temp.path().join(PLANTED_META_DIR);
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
               <description><p>{PLANTED_META_DESC}</p></description>\n\
               <url type=\"homepage\">https://yardtest.org/{PLANTED_META_URL_TOKEN}</url>\n\
               <developer id=\"org.yardtest\"><name>{PLANTED_META_DEV}</name></developer>\n\
               <content_rating type=\"oars-1.1\"/>\n\
             </component>\n"
        ),
    )
    .unwrap();

    std::fs::write(
        temp.path().join(PLANTED_MISMATCH_FILE),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <component type=\"desktop-application\">\n\
               <id>org.other.{PLANTED_WRONG_ID_TOKEN}</id>\n\
               <metadata_license>CC0-1.0</metadata_license>\n\
               <project_license>MIT</project_license>\n\
               <summary>{PLANTED_META_SUMMARY}</summary>\n\
               <description><p>{PLANTED_META_DESC}</p></description>\n\
             </component>\n"
        ),
    )
    .unwrap();

    let cfg_full = write_config(
        temp.path(),
        CFG_FULL_MARKER,
        &format!(
            "[release.linux]\n\
             comment = \"{PLANTED_COMMENT}\"\n\
             categories = [\"Utility\", \"TextEditor\"]\n\
             metainfo = \"{PLANTED_META_REL}\"\n"
        ),
    );
    let cfg_minimal = write_config(temp.path(), CFG_MINIMAL_MARKER, "");
    let cfg_mismatch = write_config(
        temp.path(),
        CFG_MISMATCH_MARKER,
        &format!(
            "[release.linux]\n\
             comment = \"{PLANTED_REFUSED_COMMENT}\"\n\
             categories = [\"Development\"]\n\
             metainfo = \"{PLANTED_MISMATCH_FILE}\"\n"
        ),
    );

    let temp_root_str = temp.path().display().to_string();
    let disallowed_markers = [
        PLANTED_ICON_NAME,
        OUT_FULL_MARKER,
        OUT_MINIMAL_MARKER,
        OUT_MISMATCH_MARKER,
        OUT_FAIL_MARKER,
        temp_root_str.as_str(),
    ];

    // 1. Full Linux bundle run (comment + 2 categories + metainfo).
    let full_args = LinuxArgs {
        config: Some(cfg_full.clone()),
        out: Some(temp.path().join(OUT_FULL_MARKER)),
        ..LinuxArgs::default()
    };
    let (result, records) = capture_run(&full_args, &mut FakeRunner::new(temp.path()));
    result.expect("full Linux bundle run should succeed");
    let (group_id, _) = bundle_linux_group(&records);
    let parents = span_parents(&records);
    assert!(
        !records.iter().any(|record| matches!(
            record,
            Record::Line {
                group,
                level: Level::WARN | Level::ERROR,
                ..
            } if in_subtree(&parents, group.as_ref(), &group_id)
        )),
        "full run must not log WARN or ERROR: {records:?}"
    );
    assert_metadata_step("full", &records, &group_id, 2, true, true);
    assert_no_leaked_paths_or_content(
        "full",
        &records,
        &cfg_full.display().to_string(),
        &disallowed_markers,
        true,
    );

    // 2. Minimal Linux bundle run (no [release.linux] fields).
    let minimal_args = LinuxArgs {
        config: Some(cfg_minimal.clone()),
        out: Some(temp.path().join(OUT_MINIMAL_MARKER)),
        ..LinuxArgs::default()
    };
    let (result, records) = capture_run(&minimal_args, &mut FakeRunner::new(temp.path()));
    result.expect("minimal Linux bundle run should succeed");
    let (group_id, _) = bundle_linux_group(&records);
    let parents = span_parents(&records);
    assert!(
        !records.iter().any(|record| matches!(
            record,
            Record::Line {
                group,
                level: Level::WARN | Level::ERROR,
                ..
            } if in_subtree(&parents, group.as_ref(), &group_id)
        )),
        "minimal run must not log WARN or ERROR: {records:?}"
    );
    assert_metadata_step("minimal", &records, &group_id, 0, false, false);
    assert_no_leaked_paths_or_content(
        "minimal",
        &records,
        &cfg_minimal.display().to_string(),
        &disallowed_markers,
        true,
    );

    // 3. Refused run with mismatched metainfo id: INFO refusal, never ERROR,
    //    no leaked comment, metainfo path, or XML content.
    let mismatch_args = LinuxArgs {
        config: Some(cfg_mismatch.clone()),
        out: Some(temp.path().join(OUT_MISMATCH_MARKER)),
        ..LinuxArgs::default()
    };
    let (result, records) = capture_run(&mismatch_args, &mut FakeRunner::new(temp.path()));
    let err = result.expect_err("mismatched metainfo must be refused");
    assert!(err.is_refusal(), "expected refusal: {err:?}");
    let (group_id, _) = bundle_linux_group(&records);
    assert!(
        !records.iter().any(|record| matches!(
            record,
            Record::Line {
                level: Level::ERROR,
                ..
            }
        )),
        "mismatched metainfo refusal must never log ERROR: {records:?}"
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
        "mismatched metainfo refusal must log INFO `refused: ...`: {records:?}"
    );
    assert_no_leaked_paths_or_content(
        "mismatch-refusal",
        &records,
        &cfg_mismatch.display().to_string(),
        &disallowed_markers,
        false,
    );

    // 4. Failed tar run: ERROR logged inside bundle-linux, no paths leaked.
    let fail_args = LinuxArgs {
        config: Some(cfg_full.clone()),
        out: Some(temp.path().join(OUT_FAIL_MARKER)),
        ..LinuxArgs::default()
    };
    let mut failing_runner = FakeRunner::new(temp.path());
    failing_runner.fail = Some("tar");
    let (result, records) = capture_run(&fail_args, &mut failing_runner);
    assert!(result.is_err(), "failing tar must fail the run");
    let (group_id, _) = bundle_linux_group(&records);
    assert!(
        records.iter().any(|record| matches!(
            record,
            Record::Line {
                group,
                level: Level::ERROR,
                ..
            } if group.as_ref() == Some(&group_id)
        )),
        "failed tar run must log ERROR inside bundle-linux: {records:?}"
    );
    assert_no_leaked_paths_or_content(
        "tar-failure",
        &records,
        &cfg_full.display().to_string(),
        &disallowed_markers,
        false,
    );
}
