#![cfg(feature = "dev")]
//! `update` runs inside the group `yard-update{remote, ref}` (with credentials
//! stripped from `remote`): a `debug` line per step (`checked`, `fetched`,
//! `base`, `branched`, `merged`, `manifest`, `lock`, `verified`) in order on
//! success, `refused: <reason>` at `INFO` with no `ERROR` on a refusal, a
//! `WARN` naming the conflicting path on a conflict, and an `ERROR` in the
//! diagnostic log on a failed check.

#[allow(dead_code)]
mod support;

use std::collections::BTreeMap;
use std::process::Command;

use support::capture::Record;
use support::update::{UpdateFixture, UpdateRunner, git_commit_all, write_file};
use tracing::Level;
use xtask::{UpdateArgs, Updated, update};

fn step_matches(message: &str, step: &str) -> bool {
    message == step
        || message.starts_with(&format!("{step}:"))
        || message.starts_with(&format!("{step} "))
}

#[test]
fn update_runs_inside_the_yard_update_group() {
    const CAPTURE_STDERR: &str = "XTASK_TEST_CAPTURE_UPDATE_STDERR";
    if std::env::var_os(CAPTURE_STDERR).is_none() {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "update_runs_inside_the_yard_update_group",
                "--nocapture",
            ])
            .env(CAPTURE_STDERR, "1")
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "{}\n{stderr}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert_eq!(
            stderr
                .matches("Fetching main from https://127.0.0.1:9/x.git")
                .count(),
            3
        );
        assert!(
            !stderr.contains("user:se") && !stderr.contains("secret"),
            "{stderr}"
        );
        return;
    }

    // 1. Successful update fixture.
    let ok_fixture = UpdateFixture::standard();
    let ok_args = UpdateArgs {
        reference: "main".into(),
        remote: Some(ok_fixture.yard_remote()),
        base: None,
        resume: false,
    };

    // 2. Refusal fixture (dirty working tree, refused before any fetch) with a
    //    credentialed remote URL.
    let refused_fixture = UpdateFixture::standard();
    write_file(&refused_fixture.dev.join("docs/x.md"), "dirty tree\n");
    let refused_args = UpdateArgs {
        reference: "main".into(),
        remote: Some("https://user:secret@example.invalid/yard.git".into()),
        base: None,
        resume: false,
    };

    // 3. Conflict fixture (both sides edit docs/x.md).
    let mut conflict_fixture = UpdateFixture::at_base();
    write_file(
        &conflict_fixture.dev.join("docs/x.md"),
        "# YARD Docs\n\nLine one from developer.\nLine two.\nLine three.\n",
    );
    git_commit_all(&conflict_fixture.dev, "developer edits docs/x.md");
    write_file(
        &conflict_fixture.yard.join("docs/x.md"),
        "# YARD Docs\n\nLine one from YARD.\nLine two.\nLine three.\n",
    );
    conflict_fixture.advance_yard_standard();
    let conflict_args = UpdateArgs {
        reference: "main".into(),
        remote: Some(conflict_fixture.yard_remote()),
        base: None,
        resume: false,
    };

    // 4. Failed check fixture.
    let failed_fixture = UpdateFixture::standard();
    let failed_args = UpdateArgs {
        reference: "main".into(),
        remote: Some(failed_fixture.yard_remote()),
        base: None,
        resume: false,
    };

    let malformed_remotes = [
        "https://user:se/cret@127.0.0.1:9/x.git",
        "https://user:se#cret@127.0.0.1:9/x.git",
        "https://user:se?cret@127.0.0.1:9/x.git",
    ];
    let malformed_fixture = UpdateFixture::standard();

    let ((ok_result, refusal, conflict_result, failed_check, fetch_failures), records) =
        support::capture::capture(|| {
            let ok = update(&ok_fixture.dev, &ok_args, &mut UpdateRunner::new()).unwrap();
            let refusal = update(
                &refused_fixture.dev,
                &refused_args,
                &mut UpdateRunner::new(),
            )
            .unwrap_err();
            let conflict = update(
                &conflict_fixture.dev,
                &conflict_args,
                &mut UpdateRunner::new(),
            )
            .unwrap();
            let failed = update(
                &failed_fixture.dev,
                &failed_args,
                &mut UpdateRunner::failing_check(),
            )
            .unwrap_err();
            let fetch_failures = malformed_remotes.map(|remote| {
                let args = UpdateArgs {
                    remote: Some(remote.into()),
                    ..UpdateArgs::default()
                };
                update(&malformed_fixture.dev, &args, &mut UpdateRunner::new()).unwrap_err()
            });
            (ok, refusal, conflict, failed, fetch_failures)
        });

    assert!(matches!(ok_result, Updated::Done { .. }));
    assert!(refusal.is_refusal());
    assert!(matches!(conflict_result, Updated::Conflicts { .. }));
    assert_eq!(failed_check.step, "verify");
    assert!(!failed_check.is_refusal());

    let groups: Vec<(tracing::span::Id, Vec<(String, String)>)> = records
        .iter()
        .filter_map(|record| match record {
            Record::Group {
                id, name, fields, ..
            } if *name == "yard-update" => Some((id.clone(), fields.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        groups.len(),
        7,
        "expected one yard-update group per run: {records:?}"
    );

    let field_map = |fields: &[(String, String)]| -> BTreeMap<String, String> {
        fields.iter().cloned().collect()
    };

    // Check span fields on the success run and the credentialed refusal run.
    let ok_fields = field_map(&groups[0].1);
    assert_eq!(
        ok_fields.get("remote").map(String::as_str),
        Some(ok_fixture.yard_remote().as_str()),
        "success group remote field: {ok_fields:?}"
    );
    assert_eq!(
        ok_fields.get("ref").map(String::as_str),
        Some("main"),
        "success group ref field: {ok_fields:?}"
    );

    let refused_fields = field_map(&groups[1].1);
    let refused_remote = refused_fields
        .get("remote")
        .unwrap_or_else(|| panic!("refusal group missing remote field: {refused_fields:?}"));
    assert!(
        refused_remote.contains("example.invalid/yard.git"),
        "remote field should keep the host and path: {refused_remote:?}"
    );
    assert!(
        !refused_remote.contains("secret") && !refused_remote.contains("user:"),
        "remote field must strip credentials: {refused_remote:?}"
    );
    assert_eq!(
        refused_fields.get("ref").map(String::as_str),
        Some("main"),
        "refusal group ref field: {refused_fields:?}"
    );

    let safe_remote = "https://127.0.0.1:9/x.git";
    for (failure, (_, fields)) in fetch_failures.iter().zip(&groups[4..]) {
        assert_eq!(failure.step, "fetch");
        assert_eq!(
            field_map(fields).get("remote").map(String::as_str),
            Some(safe_remote)
        );
        assert!(failure.reason.contains(safe_remote), "{failure}");
        assert!(!failure.reason.contains("user:se"), "{failure}");
    }

    type CapturedLine = (Level, String, Vec<(String, String)>);
    let lines_in = |id: &tracing::span::Id| -> Vec<CapturedLine> {
        records
            .iter()
            .filter_map(|record| match record {
                Record::Line {
                    group,
                    level,
                    message,
                    fields,
                    ..
                } if group.as_ref() == Some(id) => Some((*level, message.clone(), fields.clone())),
                _ => None,
            })
            .collect()
    };

    // 1. Success run: all 8 debug steps in order, no ERROR.
    let ok_lines = lines_in(&groups[0].0);
    let debug_messages: Vec<&str> = ok_lines
        .iter()
        .filter(|(level, _, _)| *level == Level::DEBUG)
        .map(|(_, message, _)| message.as_str())
        .collect();
    let expected_steps = [
        "checked", "fetched", "base", "branched", "merged", "manifest", "lock", "verified",
    ];
    let mut cursor = 0;
    for step in expected_steps {
        let found = debug_messages[cursor..]
            .iter()
            .position(|message| step_matches(message, step))
            .unwrap_or_else(|| {
                panic!(
                    "expected DEBUG step `{step}` in order among {debug_messages:?} (all lines: {ok_lines:?})"
                )
            });
        cursor += found + 1;
    }
    assert!(
        !ok_lines.iter().any(|(level, _, _)| *level == Level::ERROR),
        "a successful run must not log an ERROR: {ok_lines:?}"
    );

    // 2. Refusal run: `refused:` at INFO inside the group, no ERROR.
    let refusal_lines = lines_in(&groups[1].0);
    assert!(
        refusal_lines
            .iter()
            .any(|(level, message, _)| *level == Level::INFO && message.starts_with("refused:")),
        "expected INFO `refused: ...` inside yard-update group: {refusal_lines:?}"
    );
    assert!(
        !refusal_lines
            .iter()
            .any(|(level, _, _)| *level == Level::ERROR),
        "a refusal must never log an ERROR: {refusal_lines:?}"
    );

    // 3. Conflict run: WARN naming the conflicting path, no ERROR.
    let conflict_lines = lines_in(&groups[2].0);
    assert!(
        conflict_lines.iter().any(|(level, message, fields)| {
            *level == Level::WARN
                && (message.contains("docs/x.md")
                    || fields.iter().any(|(_, value)| value.contains("docs/x.md")))
        }),
        "expected WARN naming docs/x.md inside yard-update group: {conflict_lines:?}"
    );
    assert!(
        !conflict_lines
            .iter()
            .any(|(level, _, _)| *level == Level::ERROR),
        "a conflict must not log an ERROR: {conflict_lines:?}"
    );

    // 4. Failed check run: ERROR in the diagnostic log inside the group.
    let failed_lines = lines_in(&groups[3].0);
    assert!(
        failed_lines
            .iter()
            .any(|(level, _, _)| *level == Level::ERROR),
        "a failed check must log an ERROR: {failed_lines:?}"
    );

    // Credentials must never appear anywhere in captured spans or events.
    let text = support::capture::text(&records);
    assert!(
        !text.contains("secret") && !text.contains("user:se"),
        "credentials leaked into captured output:\n{}",
        text.lines()
            .filter(|line| line.contains("secret") || line.contains("user:se"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}
