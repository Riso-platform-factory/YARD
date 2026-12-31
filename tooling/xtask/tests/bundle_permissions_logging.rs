#![cfg(feature = "dev")]
//! Logging contract for `os-permissions` part B (YARD #37) in the macOS bundler:
//! - inside `bundle-macos`, the `permissions` debug event logs only the three
//!   integer counts (`descriptions`, `localizations`, `entitlements`) matching
//!   the fixture, with no string field carrying text;
//! - across all captured records of a bundle run, no path appears other than
//!   the product config's own and the paths the bundler already logged without
//!   `[permissions.macos]`;
//! - no line of the config file (including planted comments and description
//!   values) appears in any logged line or span field;
//! - a refused permissions fixture logs at `info` and never at `ERROR`.
//!
//! This test captures `tracing` output and starts `yard_log`, which installs a
//! process-wide `log` logger, so it is alone in its file and no other test in
//! this binary reaches the same log lines.

#[allow(dead_code)]
mod support;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use support::{FakeRunner, tempdir, under_test};
use tracing::Level;
use xtask::{Bundled, Failure, Interrupt, MacosArgs, Secrets, bundle_macos};

const IDENTITY: &str = "Developer ID Application: YARD Test (YARDTEST01)";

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

fn start_logs() {
    // SAFETY: the only test of this binary sets it before any thread reads
    // the environment.
    unsafe { std::env::set_var("XTASK_PERMS_LOG_LIFECYCLE", "off") };
    yard_log::start(yard_product::Product::new(
        "xtask-perms-log",
        "0.1.0",
        "dev.yard.xtask-perms-log",
    ));
}

fn write_config(folder: &Path, filename: &str, extra: &str) -> (PathBuf, String) {
    let icon = folder.join("icon.png");
    if !icon.exists() {
        std::fs::copy(under_test("plain").with_file_name("icon.png"), &icon).unwrap();
    }
    let path = folder.join(filename);
    let mut text = String::from(
        "name = \"Lab\"\n\
         version = \"0.1.0\"\n\
         identifier = \"test.yard.lab\"\n\
         url_scheme = \"yardlab\"\n\
         icon = \"icon.png\"\n",
    );
    text.push_str(extra);
    std::fs::write(&path, &text).unwrap();
    (path, text)
}

fn options(config: &Path, out: &Path) -> MacosArgs {
    MacosArgs {
        config: Some(config.to_owned()),
        out: Some(out.to_owned()),
        ..MacosArgs::default()
    }
}

fn capture_bundle(
    temp_root: &Path,
    config: &Path,
    out: &Path,
) -> (Result<Bundled, Failure>, Vec<Record>) {
    let trace = Trace::default();
    let result = tracing::subscriber::with_default(trace.clone(), || {
        bundle_macos(
            &options(config, out),
            &Secrets::default(),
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

fn span_maps(
    records: &[Record],
) -> (
    HashMap<tracing::span::Id, Option<tracing::span::Id>>,
    HashMap<tracing::span::Id, &'static str>,
) {
    let mut parents = HashMap::new();
    let mut names = HashMap::new();
    for record in records {
        if let Record::Group {
            id, parent, name, ..
        } = record
        {
            parents.insert(id.clone(), parent.clone());
            names.insert(id.clone(), *name);
        }
    }
    (parents, names)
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
        current = parents.get(id).and_then(Option::as_ref);
    }
    false
}

fn one_group(records: &[Record], wanted: &str) -> tracing::span::Id {
    let matches: Vec<_> = records
        .iter()
        .filter_map(|record| match record {
            Record::Group { id, name, .. } if *name == wanted => Some(id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "expected exactly one `{wanted}` group: {records:?}"
    );
    matches.into_iter().next().unwrap()
}

/// Asserts that `bundle-macos` logs exactly one `permissions` debug event,
/// carrying only the integer counts `descriptions`, `localizations`,
/// `entitlements`, and the static `"permissions"` message, with no string field.
fn assert_permissions_event(
    records: &[Record],
    descriptions: u64,
    localizations: u64,
    entitlements: u64,
) {
    let (parents, _) = span_maps(records);
    let bundle_group = one_group(records, "bundle-macos");
    let events: Vec<_> = records
        .iter()
        .filter_map(|record| match record {
            Record::Line {
                group,
                level,
                fields,
            } if in_subtree(&parents, group.as_ref(), &bundle_group)
                && fields.iter().any(|(k, v)| {
                    (k == "message" && v.as_text() == "permissions")
                        || k == "descriptions"
                        || k == "localizations"
                        || k == "entitlements"
                }) =>
            {
                Some((group.as_ref(), *level, fields))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        events.len(),
        1,
        "expected exactly one permissions event inside `bundle-macos`: {events:?}"
    );
    let (group, level, fields) = events[0];
    assert_eq!(
        group,
        Some(&bundle_group),
        "permissions event must be logged directly inside `bundle-macos`"
    );
    assert_eq!(level, Level::DEBUG, "permissions event must log at DEBUG");
    assert!(
        fields
            .iter()
            .all(|(_, value)| !matches!(value, FieldValue::Str(_))),
        "permissions event must carry no string field: {fields:?}"
    );
    let mut actual: Vec<(&str, &FieldValue)> =
        fields.iter().map(|(k, v)| (k.as_str(), v)).collect();
    actual.sort_by_key(|(k, _)| *k);
    let expected = [
        ("descriptions", FieldValue::U64(descriptions)),
        ("entitlements", FieldValue::U64(entitlements)),
        ("localizations", FieldValue::U64(localizations)),
        ("message", FieldValue::Debug("permissions".into())),
    ];
    let expected_refs: Vec<(&str, &FieldValue)> = expected.iter().map(|(k, v)| (*k, v)).collect();
    assert_eq!(
        actual, expected_refs,
        "permissions event fields must be only descriptions, localizations, entitlements counts and static message"
    );
}

fn looks_like_path(value: &str) -> bool {
    value.contains('/')
        || value.contains('\\')
        || value.contains(".toml")
        || value.contains(".plist")
        || value.contains(".strings")
        || value.contains(".lproj")
        || value.contains(".app")
        || value.contains(".png")
        || value.contains(".icns")
}

/// Extracts every path-like value from all spans and events in a run, with the
/// run's own product config path normalized to `<CONFIG>` and output folder to
/// `<OUT>`.
fn normalized_paths(
    records: &[Record],
    config: &Path,
    out: &Path,
) -> BTreeSet<(String, String, String)> {
    let (_, names) = span_maps(records);
    let config_str = config.display().to_string();
    let out_str = out.display().to_string();
    let mut found = BTreeSet::new();
    for record in records {
        let (context, fields) = match record {
            Record::Group { name, fields, .. } => (format!("group:{name}"), fields),
            Record::Line { group, fields, .. } => {
                let group_name = group
                    .as_ref()
                    .and_then(|id| names.get(id))
                    .copied()
                    .unwrap_or("<none>");
                let message = fields
                    .iter()
                    .find(|(k, _)| k == "message")
                    .map(|(_, v)| v.as_text())
                    .unwrap_or_default();
                (format!("line:{group_name}:{message}"), fields)
            }
        };
        for (key, value) in fields {
            let text = value.as_text();
            if looks_like_path(&text) {
                let normalized = text
                    .replace(&config_str, "<CONFIG>")
                    .replace(&out_str, "<OUT>")
                    .replace(std::path::MAIN_SEPARATOR, "/");
                found.insert((context.clone(), key.clone(), normalized));
            }
        }
    }
    found
}

fn assert_no_config_lines_or_markers(
    records: &[Record],
    config_text: &str,
    extra_markers: &[&str],
) {
    let lines: Vec<&str> = config_text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    for record in records {
        let fields = match record {
            Record::Group { fields, .. } => fields,
            Record::Line { fields, .. } => fields,
        };
        for (key, value) in fields {
            let text = value.as_text();
            for line in &lines {
                assert!(
                    !key.contains(line) && !text.contains(line),
                    "log leaked config line {line:?} in {key:?}={text:?}: {record:?}"
                );
            }
            for marker in extra_markers {
                assert!(
                    !key.contains(marker) && !text.contains(marker),
                    "log leaked planted text {marker:?} in {key:?}={text:?}: {record:?}"
                );
            }
        }
    }
}

fn assert_no_error_lines(records: &[Record]) {
    assert!(
        !records.iter().any(|record| matches!(
            record,
            Record::Line {
                level: Level::ERROR,
                ..
            }
        )),
        "neither valid bundles nor a config refusal should log at ERROR: {records:?}"
    );
}

#[test]
fn macos_bundle_logs_permission_counts_and_never_leaks_descriptions() {
    start_logs();
    let temp = tempdir();

    const PLANTED_BASE_CAM: &str = "PLANTED_BASE_CAM_8412";
    const PLANTED_BASE_MIC: &str = "PLANTED_BASE_MIC_3905";
    const PLANTED_BASE_CONTACTS: &str = "PLANTED_BASE_CONTACTS_6174";
    const PLANTED_LOC_VI: &str = "PLANTED_LOC_VI_2589";
    const PLANTED_LOC_EN_GB: &str = "PLANTED_LOC_ENGB_7341";
    const PLANTED_SIGNED_CAM: &str = "PLANTED_SIGNED_CAM_5190";
    const PLANTED_SIGNED_MIC: &str = "PLANTED_SIGNED_MIC_4823";
    const PLANTED_SIGNED_VI: &str = "PLANTED_SIGNED_VI_9601";
    const PLANTED_REFUSED: &str = "PLANTED_REFUSED_DESC_7731";
    const PLANTED_COMMENT_ADHOC: &str = "PLANTED_COMMENT_ADHOC_4192";
    const PLANTED_PERMS_COMMENT_ADHOC: &str = "PLANTED_PERMS_COMMENT_ADHOC_8831";
    const PLANTED_COMMENT_SIGNED: &str = "PLANTED_COMMENT_SIGNED_5207";
    const PLANTED_PERMS_COMMENT_SIGNED: &str = "PLANTED_PERMS_COMMENT_SIGNED_6614";

    // Baseline 1 (ad hoc, no `[permissions.macos]`).
    let (plain_adhoc_config, _) = write_config(temp.path(), "plain-adhoc.toml", "");
    let plain_adhoc_out = temp.path().join("out-plain-adhoc");

    // Run 1 (ad hoc): 3 descriptions, 2 localizations, 1 entitlement.
    let (adhoc_config, adhoc_text) = write_config(
        temp.path(),
        "adhoc.toml",
        &format!(
            "# {PLANTED_COMMENT_ADHOC}: private packaging note\n\
             \n\
             [permissions.macos]\n\
             # {PLANTED_PERMS_COMMENT_ADHOC}\n\
             development_region = \"en\"\n\
             resource_access = [\"camera\"]\n\
             \n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"{PLANTED_BASE_CAM}\"\n\
             NSMicrophoneUsageDescription = \"{PLANTED_BASE_MIC}\"\n\
             NSContactsUsageDescription = \"{PLANTED_BASE_CONTACTS}\"\n\
             \n\
             [permissions.macos.localizations.vi]\n\
             NSCameraUsageDescription = \"{PLANTED_LOC_VI}\"\n\
             \n\
             [permissions.macos.localizations.\"en-GB\"]\n\
             NSCameraUsageDescription = \"{PLANTED_LOC_EN_GB}\"\n"
        ),
    );
    let adhoc_out = temp.path().join("out-adhoc");

    // Baseline 2 (Developer ID, no `[permissions.macos]`).
    let (plain_signed_config, _) = write_config(
        temp.path(),
        "plain-signed.toml",
        &format!(
            "\n[release.macos.signing]\n\
             identity = \"{IDENTITY}\"\n\
             notarize = false\n"
        ),
    );
    let plain_signed_out = temp.path().join("out-plain-signed");

    // Run 2 (Developer ID): 2 descriptions, 1 localization, 2 entitlements.
    let (signed_config, signed_text) = write_config(
        temp.path(),
        "signed.toml",
        &format!(
            "# {PLANTED_COMMENT_SIGNED}: private signed note\n\
             \n\
             [release.macos.signing]\n\
             identity = \"{IDENTITY}\"\n\
             notarize = false\n\
             \n\
             [permissions.macos]\n\
             # {PLANTED_PERMS_COMMENT_SIGNED}\n\
             development_region = \"en\"\n\
             resource_access = [\"camera\", \"audio_input\"]\n\
             \n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"{PLANTED_SIGNED_CAM}\"\n\
             NSMicrophoneUsageDescription = \"{PLANTED_SIGNED_MIC}\"\n\
             \n\
             [permissions.macos.localizations.vi]\n\
             NSCameraUsageDescription = \"{PLANTED_SIGNED_VI}\"\n"
        ),
    );
    let signed_out = temp.path().join("out-signed");

    // Run 3 (refused): XML-invalid control char inside a planted description.
    let (refused_config, _) = write_config(
        temp.path(),
        "refused.toml",
        &format!(
            "\n[permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"{PLANTED_REFUSED}\\u0000\"\n"
        ),
    );
    let refused_out = temp.path().join("out-refused");

    let (plain_adhoc_res, plain_adhoc_records) =
        capture_bundle(temp.path(), &plain_adhoc_config, &plain_adhoc_out);
    plain_adhoc_res.unwrap();

    let (adhoc_res, adhoc_records) = capture_bundle(temp.path(), &adhoc_config, &adhoc_out);
    adhoc_res.unwrap();

    let (plain_signed_res, plain_signed_records) =
        capture_bundle(temp.path(), &plain_signed_config, &plain_signed_out);
    plain_signed_res.unwrap();

    let (signed_res, signed_records) = capture_bundle(temp.path(), &signed_config, &signed_out);
    signed_res.unwrap();

    let (refused_res, refused_records) = capture_bundle(temp.path(), &refused_config, &refused_out);
    let refused_err = refused_res.unwrap_err();

    assert_eq!(refused_err.step, "config");
    assert!(refused_err.is_refusal());
    assert!(
        !refused_err.reason.contains(PLANTED_REFUSED),
        "refusal reason must not leak description text: {}",
        refused_err.reason
    );

    // 1. Exact permission counts event inside `bundle-macos` for every valid run.
    assert_permissions_event(&plain_adhoc_records, 0, 0, 0);
    assert_permissions_event(&adhoc_records, 3, 2, 1);
    assert_permissions_event(&plain_signed_records, 0, 0, 0);
    assert_permissions_event(&signed_records, 2, 1, 2);

    // 2. Across all captured spans and lines of each bundle run, no path appears
    //    other than the product config's own and the paths the bundler already
    //    logged without `[permissions.macos]`.
    let plain_adhoc_paths =
        normalized_paths(&plain_adhoc_records, &plain_adhoc_config, &plain_adhoc_out);
    let adhoc_paths = normalized_paths(&adhoc_records, &adhoc_config, &adhoc_out);
    assert!(
        plain_adhoc_paths.iter().any(|(_, _, v)| v == "<CONFIG>")
            && plain_adhoc_paths
                .iter()
                .any(|(_, _, v)| v == "<OUT>/Lab.app"),
        "baseline ad hoc run should capture expected bundler paths: {plain_adhoc_paths:?}"
    );
    assert_eq!(
        adhoc_paths, plain_adhoc_paths,
        "ad hoc bundle with permissions logged paths beyond the no-permissions baseline"
    );

    let plain_signed_paths = normalized_paths(
        &plain_signed_records,
        &plain_signed_config,
        &plain_signed_out,
    );
    let signed_paths = normalized_paths(&signed_records, &signed_config, &signed_out);
    assert!(
        plain_signed_paths.iter().any(|(_, _, v)| v == "<CONFIG>")
            && plain_signed_paths
                .iter()
                .any(|(_, _, v)| v == "<OUT>/Lab.app"),
        "baseline signed run should capture expected bundler paths: {plain_signed_paths:?}"
    );
    assert_eq!(
        signed_paths, plain_signed_paths,
        "Developer ID bundle with permissions logged paths beyond the no-permissions baseline"
    );

    for (label, records) in [("adhoc", &adhoc_records), ("signed", &signed_records)] {
        for record in records {
            let fields = match record {
                Record::Group { fields, .. } => fields,
                Record::Line { fields, .. } => fields,
            };
            for (key, value) in fields {
                let text = value.as_text();
                for forbidden in [
                    "InfoPlist.strings",
                    "Info.plist",
                    ".lproj",
                    "entitlements.plist",
                    ".bundle-macos",
                ] {
                    assert!(
                        !key.contains(forbidden) && !text.contains(forbidden),
                        "{label} run logged forbidden bundle/staging path token {forbidden:?} in {key:?}={text:?}: {record:?}"
                    );
                }
            }
        }
    }

    // 3. Refused config logs at INFO inside bundle-macos-prepare and never ERROR anywhere.
    let (refused_parents, _) = span_maps(&refused_records);
    let refused_prepare = one_group(&refused_records, "bundle-macos-prepare");
    assert!(
        refused_records.iter().any(|record| matches!(
            record,
            Record::Line {
                group,
                level: Level::INFO,
                ..
            } if in_subtree(&refused_parents, group.as_ref(), &refused_prepare)
        )),
        "expected an INFO refusal line inside bundle-macos-prepare"
    );
    for records in [
        &plain_adhoc_records,
        &adhoc_records,
        &plain_signed_records,
        &signed_records,
        &refused_records,
    ] {
        assert_no_error_lines(records);
    }

    // 4. No line of the config file and no planted text/comment appears in any
    //    span field or event line.
    assert_no_config_lines_or_markers(
        &adhoc_records,
        &adhoc_text,
        &[
            PLANTED_BASE_CAM,
            PLANTED_BASE_MIC,
            PLANTED_BASE_CONTACTS,
            PLANTED_LOC_VI,
            PLANTED_LOC_EN_GB,
            PLANTED_COMMENT_ADHOC,
            PLANTED_PERMS_COMMENT_ADHOC,
        ],
    );
    assert_no_config_lines_or_markers(
        &signed_records,
        &signed_text,
        &[
            PLANTED_SIGNED_CAM,
            PLANTED_SIGNED_MIC,
            PLANTED_SIGNED_VI,
            PLANTED_COMMENT_SIGNED,
            PLANTED_PERMS_COMMENT_SIGNED,
        ],
    );
    assert_no_config_lines_or_markers(&refused_records, "", &[PLANTED_REFUSED]);
}
