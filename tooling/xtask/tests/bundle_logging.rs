#![cfg(all(feature = "dev", target_os = "macos"))]
//! `bundle_macos` runs inside the group `bundle-macos{config, dev, zip}`: a
//! `debug` line per step, a refusal at `info` and never an `ERROR`, and a
//! failed step at `error`.
//!
//! Uses the shared trace and diagnostic capture.

#[allow(dead_code)]
mod support;

use support::{FakeRunner, base64, signed_config, tempdir, under_test};
use tracing::Level;
use xtask::{MacosArgs, bundle_macos};

/// A group that opened, or a line logged inside one.
#[derive(Debug)]
enum Record {
    Group {
        id: tracing::span::Id,
        name: String,
        fields: Vec<(String, String)>,
    },
    Line {
        group: Option<tracing::span::Id>,
        level: tracing::Level,
        message: String,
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
                message: l.message.clone(),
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
                message: r.message.clone(),
                fields: vec![("message".into(), r.message)],
            },
        )
    }));
    records.sort_by_key(|(order, _)| *order);
    records.into_iter().map(|(_, record)| record).collect()
}

#[test]
fn bundling_runs_inside_the_bundle_macos_group() {
    yard_log_capture::capture_logs(|trace| {
        let temp = tempdir();
        let config = under_test("plain");
        let out = temp.path().join("out");
        let options = MacosArgs {
            config: Some(config.clone()),
            out: Some(out.clone()),
            ..MacosArgs::default()
        };
        let refused = MacosArgs {
            env: vec!["YARD_HOME=/tmp".into()],
            zip: true,
            ..options.clone()
        };
        let signed_folder = temp.path().join("signed");
        std::fs::create_dir(&signed_folder).unwrap();
        let signed_config = signed_config(&signed_folder, true, true);
        let signed = MacosArgs {
            config: Some(signed_config.clone()),
            out: Some(temp.path().join("signed-out")),
            ..MacosArgs::default()
        };
        let secrets = xtask::Secrets {
            certificate: Some(base64(b"certificate hunter2")),
            certificate_password: Some("password hunter2".into()),
            notarization_key: Some(base64(b"key hunter2")),
            notarization_key_id: Some("KEYID".into()),
            notarization_issuer_id: Some("ISSUER".into()),
        };
        let dsym_result = {
            bundle_macos(
                &options,
                &xtask::Secrets::default(),
                &xtask::Interrupt::default(),
                &mut FakeRunner::new(temp.path()),
            )
            .unwrap();
            bundle_macos(
                &refused,
                &xtask::Secrets::default(),
                &xtask::Interrupt::default(),
                &mut FakeRunner::new(temp.path()),
            )
            .unwrap_err();
            let mut failing = FakeRunner::new(temp.path());
            failing.fail = Some("codesign");
            bundle_macos(
                &options,
                &xtask::Secrets::default(),
                &xtask::Interrupt::default(),
                &mut failing,
            )
            .unwrap_err();
            bundle_macos(
                &signed,
                &secrets,
                &xtask::Interrupt::default(),
                &mut FakeRunner::new(temp.path()),
            )
            .unwrap();
            let mut stuck = FakeRunner::new(temp.path());
            stuck.fail = Some("security delete-keychain");
            bundle_macos(&signed, &secrets, &xtask::Interrupt::default(), &mut stuck).unwrap_err();
            let mut dsym_failing = FakeRunner::new(temp.path());
            dsym_failing.fail = Some("dsymutil");
            bundle_macos(
                &options,
                &xtask::Secrets::default(),
                &xtask::Interrupt::default(),
                &mut dsym_failing,
            )
        };
        let records = records(trace);

        let preparations: Vec<_> = records
            .iter()
            .filter_map(|record| match record {
                Record::Group { id, name, .. } if *name == "bundle-macos-prepare" => Some(id),
                _ => None,
            })
            .collect();
        assert_eq!(preparations.len(), 6);
        let groups: Vec<(tracing::span::Id, Vec<(String, String)>)> = records
            .iter()
            .filter_map(|record| match record {
                Record::Group { id, name, fields } if *name == "bundle-macos" => {
                    Some((id.clone(), fields.clone()))
                }
                _ => None,
            })
            .collect();
        let field = |key: &str, value: &str| (key.to_owned(), value.to_owned());
        let config = config.display().to_string();
        let signed_config = signed_config.display().to_string();
        assert_eq!(
            groups
                .iter()
                .map(|(_, fields)| fields.clone())
                .collect::<Vec<_>>(),
            [
                vec![
                    field("config", &config),
                    field("dev", "false"),
                    field("universal", "false"),
                    field("zip", "false"),
                ],
                vec![
                    field("config", &config),
                    field("dev", "false"),
                    field("universal", "false"),
                    field("zip", "false"),
                ],
                vec![
                    field("config", &signed_config),
                    field("dev", "false"),
                    field("universal", "false"),
                    field("zip", "false"),
                ],
                vec![
                    field("config", &signed_config),
                    field("dev", "false"),
                    field("universal", "false"),
                    field("zip", "false"),
                ],
                vec![
                    field("config", &config),
                    field("dev", "false"),
                    field("universal", "false"),
                    field("zip", "false"),
                ],
            ],
            "one bundle group per prepared run, with its fields"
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

        let prepared = lines_in(preparations[0]);
        for step in ["arguments", "config"] {
            assert!(
                prepared
                    .iter()
                    .any(|(level, message)| *level == Level::DEBUG && message == step),
                "a debug line for {step} during preparation: {prepared:?}"
            );
        }

        let bundled = lines_in(&groups[0].0);
        let debug_steps: Vec<&str> = bundled
            .iter()
            .filter(|(level, _)| *level == Level::DEBUG)
            .map(|(_, message)| message.as_str())
            .collect();
        for step in ["stages", "build", "icon", "bundle", "dsym", "sign"] {
            assert!(
                debug_steps.contains(&step),
                "a debug line for {step}: {bundled:?}"
            );
        }
        let expected_dsym = out.join("Lab.app.dSYM").display().to_string();
        let dsym_event = records.iter().find_map(|record| match record {
            Record::Line {
                group,
                level,
                message,
                fields,
            } if group.as_ref() == Some(&groups[0].0)
                && *level == Level::DEBUG
                && message == "debug symbols" =>
            {
                Some(fields.as_slice())
            }
            _ => None,
        });
        assert!(
            dsym_event.is_some_and(|fields| fields
                .iter()
                .any(|(key, value)| key != "message" && value == &expected_dsym)),
            "bundle-macos must log a debug `debug symbols` event with published path {expected_dsym:?}: {bundled:?}"
        );
        assert!(
            bundled.iter().all(|(level, _)| *level == Level::DEBUG),
            "a run that succeeds logs only steps: {bundled:?}"
        );

        let refusal = lines_in(preparations[1]);
        assert!(
            refusal.iter().any(|(level, message)| *level == Level::INFO
                && message == "refused: --env requires --dev"),
            "a refusal is an info line with the reason: {refusal:?}"
        );
        assert!(
            !refusal.iter().any(|(level, _)| *level == Level::ERROR),
            "a refusal is never an ERROR: {refusal:?}"
        );

        let failure = lines_in(&groups[1].0);
        assert!(
            failure.iter().any(|(level, message)| *level == Level::ERROR
                && message == "failed at sign: codesign exited with exit status: 1"),
            "a failed step is an ERROR with the reason: {failure:?}"
        );

        let signed = lines_in(&groups[2].0);
        let messages: Vec<&str> = signed
            .iter()
            .filter(|(level, _)| *level == Level::DEBUG)
            .map(|(_, message)| message.as_str())
            .collect();
        for step in [
            "keychain",
            "sign",
            "notarize",
            "staple",
            "dmg",
            "keychain deleted",
        ] {
            assert!(
                messages.contains(&step),
                "a debug line for {step}: {signed:?}"
            );
        }
        assert!(
            signed.iter().all(|(level, _)| *level == Level::DEBUG),
            "a signed run that succeeds logs only steps: {signed:?}"
        );

        let stuck = lines_in(&groups[3].0);
        assert!(
            stuck.iter().any(|(level, message)| *level == Level::ERROR
                && message.starts_with("could not delete the keychain ")),
            "a failed clean-up is an ERROR: {stuck:?}"
        );

        let dsym_failure = lines_in(&groups[4].0);
        assert!(
            dsym_result.is_err(),
            "a failing dsymutil must fail the bundle run: {dsym_result:?}"
        );
        assert!(
            dsym_failure
                .iter()
                .any(|(level, message)| *level == Level::ERROR
                    && message == "failed at dsym: dsymutil exited with exit status: 1"),
            "a failed dsymutil step is an ERROR with the reason: {dsym_failure:?}"
        );

        let text = format!(
            "{:?} {:?} {:?}",
            trace.groups(),
            trace.lines(),
            trace.records()
        );
        for secret in [
            "hunter2".to_owned(),
            base64(b"certificate hunter2"),
            base64(b"key hunter2"),
        ] {
            assert!(
                !text.contains(&secret),
                "a secret in the trace: {secret}: {}",
                text.lines()
                    .filter(|line| line.contains(&secret))
                    .collect::<Vec<_>>()
                    .join("\n")
            );
        }
    });
}
