#![cfg(feature = "dev")]
//! `new_app` runs inside the group `new-app{name, identifier}`: a `debug` line
//! per step (`checked`, `written`, `renamed`, `workspace`, `lock`) in order on
//! success, and `refused: <reason>` at `INFO` with no `ERROR` on a refusal.

#[allow(dead_code)]
mod support;

use std::fs;
use support::capture::Record;
use support::{TempDir, tempdir};
use tracing::Level;
use xtask::{NewAppArgs, new_app};

fn workspace() -> TempDir {
    let temp = tempdir();
    let root = temp.path();
    fs::write(
        root.join("Cargo.toml"),
        support::new_app_manifest("[workspace]\nresolver = \"3\"\nmembers = [\"app/*\", \"crates/*\"]\ndefault-members = [\"app/yard\"]\n"),
    )
    .unwrap();
    let yard = root.join("app/yard");
    fs::create_dir_all(&yard).unwrap();
    fs::write(
        yard.join("Cargo.toml"),
        "[package]\nname = \"yard\"\nversion = \"0.1.0\"\nedition.workspace = true\n",
    )
    .unwrap();
    let real_yard = xtask::repository().join("app/yard");
    fs::copy(real_yard.join("product.toml"), yard.join("product.toml")).unwrap();
    fs::copy(real_yard.join("icon.png"), yard.join("icon.png")).unwrap();
    let yard_ui = root.join("crates/yard_ui");
    fs::create_dir_all(&yard_ui).unwrap();
    fs::write(
        yard_ui.join("Cargo.toml"),
        "[package]\nname = \"yard_ui\"\nversion = \"0.1.0\"\nedition.workspace = true\n",
    )
    .unwrap();
    support::new_app_workspace_targets(root);
    temp
}

#[test]
fn new_app_runs_inside_the_new_app_group() {
    let ok_workspace = workspace();
    let bad_workspace = workspace();
    let ok_args = NewAppArgs {
        name: "North Star".into(),
        identifier: "com.acme.northstar".into(),
        ..NewAppArgs::default()
    };
    let bad_args = NewAppArgs {
        name: "North Star".into(),
        identifier: "not-an-identifier".into(),
        ..NewAppArgs::default()
    };

    let (refusal, records) = support::capture::capture(|| {
        new_app(ok_workspace.path(), &ok_args).unwrap();
        new_app(bad_workspace.path(), &bad_args).unwrap_err()
    });

    let groups: Vec<(tracing::span::Id, Vec<(String, String)>)> = records
        .iter()
        .filter_map(|record| match record {
            Record::Group {
                id, name, fields, ..
            } if *name == "new-app" => Some((id.clone(), fields.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        groups.len(),
        2,
        "expected one new-app group per run: {records:?}"
    );

    let field_map = |fields: &[(String, String)]| -> std::collections::BTreeMap<String, String> {
        fields.iter().cloned().collect()
    };
    let field = |key: &str, value: &str| (key.to_owned(), value.to_owned());
    assert_eq!(groups[0].1.len(), 2, "success group field count");
    assert_eq!(
        field_map(&groups[0].1),
        std::collections::BTreeMap::from([
            field("name", "North Star"),
            field("identifier", "com.acme.northstar"),
        ]),
        "success group fields"
    );
    assert_eq!(groups[1].1.len(), 2, "refusal group field count");
    assert_eq!(
        field_map(&groups[1].1),
        std::collections::BTreeMap::from([
            field("name", "North Star"),
            field("identifier", "not-an-identifier"),
        ]),
        "refusal group fields"
    );

    let lines_in = |id: &tracing::span::Id| -> Vec<(Level, String)> {
        records
            .iter()
            .filter_map(|record| match record {
                Record::Line {
                    group,
                    level,
                    message,
                    ..
                } if group.as_ref() == Some(id) => Some((*level, message.clone())),
                _ => None,
            })
            .collect()
    };

    // Success run: five debug steps in order, no ERROR.
    let ok_lines = lines_in(&groups[0].0);
    let debug_messages: Vec<&str> = ok_lines
        .iter()
        .filter(|(level, _)| *level == Level::DEBUG)
        .map(|(_, message)| message.as_str())
        .collect();
    let expected_steps = ["checked", "written", "renamed", "workspace", "lock"];
    let mut cursor = 0;
    for step in expected_steps {
        let found = debug_messages[cursor..]
            .iter()
            .position(|message| *message == step)
            .unwrap_or_else(|| {
                panic!(
                    "expected DEBUG step `{step}` in order among {debug_messages:?} (all lines: {ok_lines:?})"
                )
            });
        cursor += found + 1;
    }

    // Refusal run: `refused: <reason>` at INFO inside the group, no ERROR anywhere.
    let refusal_lines = lines_in(&groups[1].0);
    let expected_refusal = format!("refused: {}", refusal.reason);
    assert!(
        refusal_lines
            .iter()
            .any(|(level, message)| *level == Level::INFO && *message == expected_refusal),
        "expected INFO `{expected_refusal}` inside new-app group: {refusal_lines:?}"
    );
    assert!(
        !records.iter().any(|record| matches!(
            record,
            Record::Line {
                level: Level::ERROR,
                ..
            }
        )),
        "neither a success nor a refusal may log an ERROR: {records:?}"
    );
}
