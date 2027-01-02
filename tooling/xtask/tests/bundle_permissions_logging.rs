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
//! Uses the shared trace and diagnostic capture.

#[allow(dead_code)]
mod support;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use support::{FakeRunner, tempdir, under_test};
use tracing::Level;
use xtask::{Bundled, Failure, Interrupt, MacosArgs, Secrets, bundle_macos};

const IDENTITY: &str = "Developer ID Application: YARD Test (YARDTEST01)";

#[derive(Debug)]
enum Record {
    Group {
        id: tracing::span::Id,
        parent: Option<tracing::span::Id>,
        name: String,
        fields: Vec<(String, String)>,
    },
    Line {
        group: Option<tracing::span::Id>,
        level: Level,
        fields: Vec<(String, String)>,
    },
}

yard_log_capture::install_before_main!();

fn records(trace: &yard_log_capture::Trace) -> Vec<Record> {
    let mut records: Vec<_> = trace
        .groups()
        .into_iter()
        .map(|g| {
            (
                g.order,
                Record::Group {
                    id: tracing::span::Id::from_u64(g.id),
                    parent: g.parent.map(tracing::span::Id::from_u64),
                    name: g.name.clone(),
                    fields: g.fields.into_iter().collect(),
                },
            )
        })
        .collect();
    records.extend(trace.lines().into_iter().map(|l| {
        (
            l.order,
            Record::Line {
                group: l.group.map(tracing::span::Id::from_u64),
                level: l.level,
                fields: {
                    let mut fields = l.fields;
                    fields.insert("message".into(), l.message);
                    fields.into_iter().collect()
                },
            },
        )
    }));
    records.extend(trace.records().into_iter().map(|r| {
        (
            r.order,
            Record::Line {
                group: r.group.map(tracing::span::Id::from_u64),
                level: match r.level {
                    log::Level::Error => Level::ERROR,
                    log::Level::Warn => Level::WARN,
                    log::Level::Info => Level::INFO,
                    log::Level::Debug => Level::DEBUG,
                    log::Level::Trace => Level::TRACE,
                },
                fields: vec![("message".into(), r.message), ("target".into(), r.target)],
            },
        )
    }));
    records.sort_by_key(|(order, _)| *order);
    records.into_iter().map(|(_, record)| record).collect()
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
    yard_log_capture::capture_logs(|trace| {
        let result = {
            bundle_macos(
                &options(config, out),
                &Secrets::default(),
                &Interrupt::default(),
                &mut FakeRunner::new(temp_root),
            )
        };
        (result, records(trace))
    })
}

fn span_maps(
    records: &[Record],
) -> (
    HashMap<tracing::span::Id, Option<tracing::span::Id>>,
    HashMap<tracing::span::Id, String>,
) {
    let mut parents = HashMap::new();
    let mut names = HashMap::new();
    for record in records {
        if let Record::Group {
            id, parent, name, ..
        } = record
        {
            parents.insert(id.clone(), parent.clone());
            names.insert(id.clone(), name.clone());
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
/// `entitlements`, and the static `"permissions"` message.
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
                    (k == "message" && v.clone() == "permissions")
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
    assert_eq!(
        fields.len(),
        4,
        "only permission counts and message: {fields:?}"
    );
    let actual: std::collections::BTreeMap<_, _> = fields
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    assert_eq!(actual["message"], "permissions");
    for (key, expected) in [
        ("descriptions", descriptions),
        ("entitlements", entitlements),
        ("localizations", localizations),
    ] {
        assert_eq!(
            actual[key].parse::<u64>().expect("permission count"),
            expected
        );
    }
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
                    .map(String::as_str)
                    .unwrap_or("<none>");
                let message = fields
                    .iter()
                    .find(|(k, _)| k == "message")
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default();
                (format!("line:{group_name}:{message}"), fields)
            }
        };
        let mut inspected_fields = fields.to_vec();
        if let Record::Group { name, .. } = record {
            inspected_fields.push(("group".into(), name.clone()));
        }
        for (key, value) in &inspected_fields {
            let text = value.clone();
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
        let mut inspected_fields = fields.to_vec();
        if let Record::Group { name, .. } = record {
            inspected_fields.push(("group".into(), name.clone()));
        }
        for (key, value) in &inspected_fields {
            let text = value.clone();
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
            let mut inspected_fields = fields.to_vec();
            if let Record::Group { name, .. } = record {
                inspected_fields.push(("group".into(), name.clone()));
            }
            for (key, value) in &inspected_fields {
                let text = value.clone();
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
