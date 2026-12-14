#![cfg(feature = "dev")]
//! Logging contract for `bundle_linux` config refusals (regression from 556f91d):
//! - when `bundle_linux` is refused at the `config` step by:
//!   (a) a bad `[permissions.macos]` value,
//!   (b) a bad `release.linux.categories`, or
//!   (c) a bad `release.linux.metainfo` template,
//!   the `bundle-linux` group logs one `INFO` line with `step=config` whose
//!   message starts with `"refused:"` and names the backticked field;
//! - no `ERROR` is logged on any refusal;
//! - no path other than the product config's own and no planted description,
//!   comment, category, or metainfo text appears in any span or event;
//! - non-config refusals (such as an invalid `--env` argument) and non-config
//!   failures (tool failures and non-tool step failures) stay sanitized.
//!
//! This test captures `tracing` output and starts `yard_log`, which installs a
//! process-wide `log` logger, so it is alone in its file and no other test in
//! this binary reaches the same log lines.

#[allow(dead_code)]
mod support;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use support::{FakeRunner, assert_only_metadata, tempdir, under_test};
use tracing::Level;
use xtask::{Failure, Interrupt, LinuxArgs, LinuxBundled, bundle_linux};

const PLANTED_PERM_DESC: &str = "PLANTED_PERM_DESC_7103";
const PLANTED_VALID_DESC: &str = "PLANTED_VALID_DESC_7104";
const PLANTED_COMMENT_PERM: &str = "PLANTED_COMMENT_PERM_7105";
const PLANTED_COMMENT_CAT: &str = "PLANTED_COMMENT_CAT_7106";
const PLANTED_COMMENT_META: &str = "PLANTED_COMMENT_META_7107";
const PLANTED_COMMENT_VALID: &str = "PLANTED_COMMENT_VALID_7108";
const PLANTED_BAD_CATEGORY: &str = "PLANTED_BAD_CATEGORY_7109";
const PLANTED_META_DIR: &str = "planted_refusal_meta_dir_7110";
const PLANTED_VALID_META_FILE: &str = "planted_valid_meta_7111.metainfo.xml";
const PLANTED_VALID_META_REL: &str =
    "planted_refusal_meta_dir_7110/planted_valid_meta_7111.metainfo.xml";
const PLANTED_BAD_META_FILE: &str = "planted_bad_meta_7112.metainfo.xml";
const PLANTED_META_SUMMARY: &str = "PLANTED_META_SUMMARY_7113";
const PLANTED_META_DESC: &str = "PLANTED_META_DESC_7114";
const PLANTED_WRONG_ID: &str = "PLANTED_WRONG_ID_7115";
const PLANTED_ICON_NAME: &str = "planted_refusal_icon_7116.png";
const PLANTED_REMOVED_ICON_NAME: &str = "planted_removed_icon_7117.png";
const PLANTED_ENV_PATH: &str = "planted_env_path_7118";
const PLANTED_ENV_SECRET: &str = "PLANTED_ENV_SECRET_7119";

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

fn start_logs() {
    // SAFETY: the only test of this binary sets it before any thread reads
    // the environment.
    unsafe { std::env::set_var("XTASK_LINUX_REFUSAL_LOG_LIFECYCLE", "off") };
    yard_log::start(yard_product::Product::new(
        "xtask-linux-refusal-log",
        "0.1.0",
        "dev.yard.xtask-linux-refusal-log",
    ));
}

fn capture_run(
    args: &LinuxArgs,
    runner: &mut FakeRunner,
) -> (Result<LinuxBundled, Failure>, Vec<Record>) {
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

fn bundle_linux_group(records: &[Record]) -> tracing::span::Id {
    let groups: Vec<_> = records
        .iter()
        .filter_map(|record| match record {
            Record::Group { id, name, .. } if *name == "bundle-linux" => Some(id.clone()),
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

fn write_config(dir: &Path, filename: &str, icon_name: &str, extra: &str) -> PathBuf {
    let icon = dir.join(icon_name);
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
             icon = \"{icon_name}\"\n\
             {extra}"
        ),
    )
    .unwrap();
    path
}

fn assert_no_leaked_paths_or_content(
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

    let content_markers = [
        PLANTED_PERM_DESC,
        PLANTED_VALID_DESC,
        PLANTED_COMMENT_PERM,
        PLANTED_COMMENT_CAT,
        PLANTED_COMMENT_META,
        PLANTED_COMMENT_VALID,
        PLANTED_BAD_CATEGORY,
        PLANTED_META_DIR,
        PLANTED_VALID_META_FILE,
        PLANTED_VALID_META_REL,
        PLANTED_BAD_META_FILE,
        PLANTED_META_SUMMARY,
        PLANTED_META_DESC,
        PLANTED_WRONG_ID,
        PLANTED_ENV_PATH,
        PLANTED_ENV_SECRET,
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
                    "{label}: {kind} leaked planted token {marker:?} in {key:?}={text:?}: {record:?}"
                );
            }

            // In both rendered span fields and events, the only path allowed is
            // the product config's own path. (`log.file` is the Rust source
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

fn assert_no_error(label: &str, records: &[Record]) {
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
}

fn check_config_refusal(
    label: &str,
    config: &Path,
    out: PathBuf,
    expected_backticked_field: &str,
    temp_root: &Path,
    disallowed_markers: &[&str],
    missing_fields: &mut Vec<String>,
) {
    let args = LinuxArgs {
        config: Some(config.to_path_buf()),
        out: Some(out),
        ..LinuxArgs::default()
    };
    let mut runner = FakeRunner::new(temp_root);
    let (result, records) = capture_run(&args, &mut runner);
    let err = result.expect_err(&format!("{label}: config refusal must fail the run"));
    assert_eq!(err.step, "config", "{label}: expected refusal at config");
    assert!(err.is_refusal(), "{label}: expected refusal: {err:?}");
    assert_only_metadata(&runner);

    let group_id = bundle_linux_group(&records);
    assert_no_error(label, &records);

    let config_info_lines: Vec<String> = records
        .iter()
        .filter_map(|record| match record {
            Record::Line {
                group,
                level: Level::INFO,
                fields,
            } if group.as_ref() == Some(&group_id)
                && field_of(fields, "step").as_deref() == Some("config") =>
            {
                Some(message_of(fields))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        config_info_lines.len(),
        1,
        "{label}: expected exactly one INFO line with step=config in bundle-linux: {records:?}"
    );
    let message = &config_info_lines[0];
    assert!(
        message.starts_with("refused:"),
        "{label}: expected INFO line with step=config to start with `refused:`, got {message:?}"
    );
    assert_no_leaked_paths_or_content(
        label,
        &records,
        &config.display().to_string(),
        disallowed_markers,
    );
    if !message.contains(expected_backticked_field) {
        missing_fields.push(format!(
            "{label}: expected INFO line with step=config to contain {expected_backticked_field}, got {message:?}"
        ));
    }
}

#[test]
fn bundle_linux_config_refusals_name_the_field_and_non_config_failures_stay_sanitized() {
    start_logs();
    let temp = tempdir();

    const CFG_PERM: &str = "planted_refusal_perm_8101.toml";
    const CFG_CAT: &str = "planted_refusal_cat_8102.toml";
    const CFG_META: &str = "planted_refusal_meta_8103.toml";
    const CFG_VALID: &str = "planted_refusal_valid_8104.toml";
    const CFG_REMOVED_ICON: &str = "planted_refusal_icon_8105.toml";
    const OUT_PERM: &str = "planted_out_perm_8201";
    const OUT_CAT: &str = "planted_out_cat_8202";
    const OUT_META: &str = "planted_out_meta_8203";
    const OUT_ENV: &str = "planted_out_env_8204";
    const OUT_TAR: &str = "planted_out_tar_8205";
    const OUT_ICON: &str = "planted_out_icon_8206";

    let meta_dir = temp.path().join(PLANTED_META_DIR);
    std::fs::create_dir_all(&meta_dir).unwrap();
    std::fs::write(
        meta_dir.join(PLANTED_VALID_META_FILE),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <component type=\"desktop-application\">\n\
               <id>org.yardtest.lab</id>\n\
               <metadata_license>CC0-1.0</metadata_license>\n\
               <project_license>MIT</project_license>\n\
               <summary>{PLANTED_META_SUMMARY}</summary>\n\
               <description><p>{PLANTED_META_DESC}</p></description>\n\
               <content_rating type=\"oars-1.1\"/>\n\
             </component>\n"
        ),
    )
    .unwrap();
    std::fs::write(
        temp.path().join(PLANTED_BAD_META_FILE),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <component type=\"desktop-application\">\n\
               <id>org.other.{PLANTED_WRONG_ID}</id>\n\
               <metadata_license>CC0-1.0</metadata_license>\n\
               <project_license>MIT</project_license>\n\
               <summary>{PLANTED_META_SUMMARY}</summary>\n\
               <description><p>{PLANTED_META_DESC}</p></description>\n\
             </component>\n"
        ),
    )
    .unwrap();

    // (a) Bad `[permissions.macos]` value (XML-invalid NUL in a planted description).
    let cfg_perm = write_config(
        temp.path(),
        CFG_PERM,
        PLANTED_ICON_NAME,
        &format!(
            "[release.linux]\n\
             comment = \"{PLANTED_COMMENT_PERM}\"\n\
             categories = [\"Utility\"]\n\
             metainfo = \"{PLANTED_VALID_META_REL}\"\n\
             \n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"{PLANTED_PERM_DESC}\\u0000\"\n"
        ),
    );

    // (b) Bad `release.linux.categories` (unregistered category name).
    let cfg_cat = write_config(
        temp.path(),
        CFG_CAT,
        PLANTED_ICON_NAME,
        &format!(
            "[release.linux]\n\
             comment = \"{PLANTED_COMMENT_CAT}\"\n\
             categories = [\"{PLANTED_BAD_CATEGORY}\"]\n\
             \n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"{PLANTED_VALID_DESC}\"\n"
        ),
    );

    // (c) Bad `release.linux.metainfo` template (contradicting component id).
    let cfg_meta = write_config(
        temp.path(),
        CFG_META,
        PLANTED_ICON_NAME,
        &format!(
            "[release.linux]\n\
             comment = \"{PLANTED_COMMENT_META}\"\n\
             categories = [\"Development\"]\n\
             metainfo = \"{PLANTED_BAD_META_FILE}\"\n\
             \n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"{PLANTED_VALID_DESC}\"\n"
        ),
    );

    // Valid config with planted comment, metainfo, and permission description
    // for verifying non-config failure sanitization.
    let valid_extra = format!(
        "[release.linux]\n\
         comment = \"{PLANTED_COMMENT_VALID}\"\n\
         categories = [\"Utility\", \"TextEditor\"]\n\
         metainfo = \"{PLANTED_VALID_META_REL}\"\n\
         \n\
         [permissions.macos.usage_descriptions]\n\
         NSCameraUsageDescription = \"{PLANTED_VALID_DESC}\"\n"
    );
    let cfg_valid = write_config(temp.path(), CFG_VALID, PLANTED_ICON_NAME, &valid_extra);
    let cfg_removed_icon = write_config(
        temp.path(),
        CFG_REMOVED_ICON,
        PLANTED_REMOVED_ICON_NAME,
        &valid_extra,
    );

    let temp_root_str = temp.path().display().to_string();
    let disallowed_markers = [
        PLANTED_ICON_NAME,
        PLANTED_REMOVED_ICON_NAME,
        OUT_PERM,
        OUT_CAT,
        OUT_META,
        OUT_ENV,
        OUT_TAR,
        OUT_ICON,
        temp_root_str.as_str(),
    ];

    // 1. Non-config refusal (invalid `--env` with planted path & secret):
    //    INFO line at step=arguments, sanitized (no env text or path), no ERROR.
    let bad_env_args = LinuxArgs {
        config: Some(cfg_valid.clone()),
        out: Some(temp.path().join(OUT_ENV)),
        dev: true,
        env: vec![format!("BAD-KEY=/{PLANTED_ENV_PATH}/{PLANTED_ENV_SECRET}")],
        ..LinuxArgs::default()
    };
    let mut runner = FakeRunner::new(temp.path());
    let (result, records) = capture_run(&bad_env_args, &mut runner);
    let err = result.expect_err("invalid --env must be refused");
    assert_eq!(err.step, "arguments");
    assert!(err.is_refusal());
    assert!(runner.commands.is_empty());
    let group_id = bundle_linux_group(&records);
    assert_no_error("bad-env-refusal", &records);
    let arg_refusals: Vec<String> = records
        .iter()
        .filter_map(|record| match record {
            Record::Line {
                group,
                level: Level::INFO,
                fields,
            } if group.as_ref() == Some(&group_id)
                && field_of(fields, "step").as_deref() == Some("arguments") =>
            {
                Some(message_of(fields))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        arg_refusals.len(),
        1,
        "bad-env-refusal: expected one INFO line with step=arguments: {records:?}"
    );
    assert!(
        arg_refusals[0].starts_with("refused:") && !arg_refusals[0].contains("BAD-KEY"),
        "bad-env-refusal: expected sanitized refusal message, got {:?}",
        arg_refusals[0]
    );
    assert_no_leaked_paths_or_content(
        "bad-env-refusal",
        &records,
        &cfg_valid.display().to_string(),
        &disallowed_markers,
    );

    // 2. Non-config tool failure (`tar` fails at archive):
    //    ERROR line keeps tool name and numeric exit status, leaks no paths or content.
    let tar_args = LinuxArgs {
        config: Some(cfg_valid.clone()),
        out: Some(temp.path().join(OUT_TAR)),
        ..LinuxArgs::default()
    };
    let mut tar_runner = FakeRunner::new(temp.path());
    tar_runner.fail = Some("tar");
    let (result, records) = capture_run(&tar_args, &mut tar_runner);
    let err = result.expect_err("failing tar must fail the run");
    assert_eq!(err.step, "archive");
    assert!(!err.is_refusal());
    let group_id = bundle_linux_group(&records);
    let tar_errors: Vec<String> = records
        .iter()
        .filter_map(|record| match record {
            Record::Line {
                group,
                level: Level::ERROR,
                fields,
            } if group.as_ref() == Some(&group_id) => Some(message_of(fields)),
            _ => None,
        })
        .collect();
    assert_eq!(
        tar_errors,
        ["failed at archive: tar exited with exit status: 1"],
        "tar-failure: expected sanitized tool exit status ERROR in bundle-linux: {records:?}"
    );
    assert_no_leaked_paths_or_content(
        "tar-failure",
        &records,
        &cfg_valid.display().to_string(),
        &disallowed_markers,
    );

    // 3. Non-config non-tool failure (icon disappears before icon step):
    //    ERROR line stays sanitized (`failed at icon`) without leaking the icon path.
    let icon_args = LinuxArgs {
        config: Some(cfg_removed_icon.clone()),
        out: Some(temp.path().join(OUT_ICON)),
        ..LinuxArgs::default()
    };
    let mut icon_runner = FakeRunner::new(temp.path());
    let icon_to_remove = temp.path().join(PLANTED_REMOVED_ICON_NAME);
    icon_runner.on_command = Some(Box::new(move |recorded| {
        if recorded.program == "cargo" && recorded.args.first().map(String::as_str) == Some("build")
        {
            let _ = std::fs::remove_file(&icon_to_remove);
        }
    }));
    let (result, records) = capture_run(&icon_args, &mut icon_runner);
    let err = result.expect_err("missing icon at icon step must fail the run");
    assert_eq!(err.step, "icon");
    assert!(!err.is_refusal());
    let group_id = bundle_linux_group(&records);
    let icon_errors: Vec<String> = records
        .iter()
        .filter_map(|record| match record {
            Record::Line {
                group,
                level: Level::ERROR,
                fields,
            } if group.as_ref() == Some(&group_id) => Some(message_of(fields)),
            _ => None,
        })
        .collect();
    assert_eq!(
        icon_errors,
        ["failed at icon"],
        "icon-failure: expected sanitized non-tool ERROR in bundle-linux: {records:?}"
    );
    assert_no_leaked_paths_or_content(
        "icon-failure",
        &records,
        &cfg_removed_icon.display().to_string(),
        &disallowed_markers,
    );

    // 4. Config refusals (a), (b), (c): each logs one INFO line with step=config
    //    starting with `refused:` and naming the backticked field, with no ERROR
    //    and no leaked path or planted text.
    let mut missing_fields = Vec::new();
    check_config_refusal(
        "permissions-macos",
        &cfg_perm,
        temp.path().join(OUT_PERM),
        "`permissions.macos.usage_descriptions.NSCameraUsageDescription`",
        temp.path(),
        &disallowed_markers,
        &mut missing_fields,
    );
    check_config_refusal(
        "linux-categories",
        &cfg_cat,
        temp.path().join(OUT_CAT),
        "`release.linux.categories`",
        temp.path(),
        &disallowed_markers,
        &mut missing_fields,
    );
    check_config_refusal(
        "linux-metainfo",
        &cfg_meta,
        temp.path().join(OUT_META),
        "`release.linux.metainfo`",
        temp.path(),
        &disallowed_markers,
        &mut missing_fields,
    );
    assert!(
        missing_fields.is_empty(),
        "config refusals must name the backticked field in bundle-linux:\n{}",
        missing_fields.join("\n")
    );
}
