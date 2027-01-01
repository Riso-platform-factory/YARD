#![cfg(feature = "dev")]
//! `bundle_linux` runs inside the group `bundle-linux{config, dev}`: a
//! `debug` line per step, a refusal at `info` and never an `ERROR`, and a
//! failed step at `error`.

#[allow(dead_code)]
mod support;

use support::capture::Record;
use support::{FakeRunner, tempdir, under_test};
use tracing::Level;
use xtask::{Interrupt, LinuxArgs, bundle_linux};

#[test]
fn bundling_runs_inside_the_bundle_linux_group() {
    let temp = tempdir();
    let config = under_test("plain");
    let options = LinuxArgs {
        config: Some(config.clone()),
        out: Some(temp.path().join("out")),
        ..LinuxArgs::default()
    };
    let refused = LinuxArgs {
        env: vec!["YARD_HOME=/tmp".into()],
        ..options.clone()
    };
    let dev = LinuxArgs {
        config: Some(under_test("other")),
        dev: true,
        ..options.clone()
    };
    let ((), records) = support::capture::capture(|| {
        let interrupt = Interrupt::default();
        bundle_linux(
            &options,
            "linux",
            &interrupt,
            &mut FakeRunner::new(temp.path()),
        )
        .unwrap();
        bundle_linux(
            &refused,
            "linux",
            &interrupt,
            &mut FakeRunner::new(temp.path()),
        )
        .unwrap_err();
        let mut failing = FakeRunner::new(temp.path());
        failing.fail = Some("tar");
        bundle_linux(&options, "linux", &interrupt, &mut failing).unwrap_err();
        bundle_linux(&dev, "linux", &interrupt, &mut FakeRunner::new(temp.path())).unwrap();
        bundle_linux(
            &options,
            "macos",
            &interrupt,
            &mut FakeRunner::new(temp.path()),
        )
        .unwrap_err();
    });

    let groups: Vec<(tracing::span::Id, Vec<(String, String)>)> = records
        .iter()
        .filter_map(|record| match record {
            Record::Group {
                id, name, fields, ..
            } if *name == "bundle-linux" => Some((id.clone(), fields.clone())),
            _ => None,
        })
        .collect();
    let field = |key: &str, value: &str| (key.to_owned(), value.to_owned());
    let plain = config.display().to_string();
    let other = under_test("other").display().to_string();
    assert_eq!(
        groups
            .iter()
            .map(|(_, fields)| fields.clone())
            .collect::<Vec<_>>(),
        [
            vec![
                field("config", &plain),
                field("dev", "false"),
                field("format", "tarball")
            ],
            vec![
                field("config", &plain),
                field("dev", "false"),
                field("format", "tarball")
            ],
            vec![
                field("config", &plain),
                field("dev", "false"),
                field("format", "tarball")
            ],
            vec![
                field("config", &other),
                field("dev", "true"),
                field("format", "tarball")
            ],
            vec![
                field("config", &plain),
                field("dev", "false"),
                field("format", "tarball")
            ],
        ],
        "one group per run, with its fields"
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

    for run in [0, 3] {
        let bundled = lines_in(&groups[run].0);
        let steps: Vec<&str> = bundled
            .iter()
            .filter(|(level, _)| *level == Level::DEBUG)
            .map(|(_, message)| message.as_str())
            .collect();
        for step in [
            "arguments",
            "config",
            "stages",
            "build",
            "built",
            "icon",
            "bundle",
            "archive",
            "publish",
            "archived",
        ] {
            assert!(
                steps.contains(&step),
                "a debug line for {step}: {bundled:?}"
            );
        }
        assert!(
            bundled.iter().all(|(level, _)| *level == Level::DEBUG),
            "a run that succeeds logs only steps: {bundled:?}"
        );
    }

    let refusal = lines_in(&groups[1].0);
    assert!(
        refusal
            .iter()
            .any(|(level, message)| *level == Level::INFO
                && message == "refused: --env requires --dev"),
        "a refusal is an info line with the reason: {refusal:?}"
    );
    assert!(
        !refusal.iter().any(|(level, _)| *level == Level::ERROR),
        "a refusal is never an ERROR: {refusal:?}"
    );

    let failure = lines_in(&groups[2].0);
    assert!(
        failure.iter().any(|(level, message)| *level == Level::ERROR
            && message == "failed at archive: tar exited with exit status: 1"),
        "a failed step is an ERROR with the reason: {failure:?}"
    );

    let other_system = lines_in(&groups[4].0);
    assert_eq!(
        other_system,
        [
            (Level::DEBUG, "arguments".to_owned()),
            (
                Level::INFO,
                "refused: bundle linux runs only on Linux, and this system is macos".to_owned()
            ),
        ],
        "another system is refused at the start"
    );
}
