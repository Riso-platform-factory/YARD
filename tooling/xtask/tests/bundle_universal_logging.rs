#![cfg(feature = "dev")]
//! Universal macOS bundling prepares arguments, Cargo metadata, and the product
//! config inside `bundle-macos-prepare` (with `build-config-read{file}` as its
//! child and each step logged when it begins), then opens `bundle-macos` with
//! the effective `universal` from `--universal` or `[release.macos]`, runs each
//! target compilation inside `build{target}` logging `built` at `debug`, joins
//! both slices inside `lipo{archs}` logging `joined` at `debug`, and logs any
//! failure as an `ERROR` with a fixed reason.
//!
//! This test captures `tracing` output and starts `yard_log`, which installs a
//! process-wide `log` logger, so it is alone in its file and no other test in
//! this binary reaches the same log lines.

#[allow(dead_code)]
mod support;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use support::{FakeRunner, config_in, tempdir, under_test};
use tracing::Level;
use xtask::{Interrupt, MacosArgs, Secrets, bundle_macos};

/// A group that opened or closed, a line logged inside one, or a runner command.
#[derive(Debug, Clone)]
enum Record {
    Group {
        id: tracing::span::Id,
        parent: Option<tracing::span::Id>,
        name: &'static str,
        fields: Vec<(String, String)>,
    },
    Exit {
        id: tracing::span::Id,
    },
    Line {
        group: Option<tracing::span::Id>,
        level: Level,
        message: String,
        fields: Vec<(String, String)>,
    },
    Command {
        group: Option<tracing::span::Id>,
        program: String,
        first_arg: String,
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
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let debug = format!("{value:?}");
        let value = debug
            .strip_prefix('"')
            .and_then(|inner| inner.strip_suffix('"'))
            .unwrap_or(debug.as_str());
        self.0.push((field.name().into(), value.into()));
    }
}

/// The groups that opened (with their opening fields, matching `yard_log`'s
/// lifecycle trace), their exits, the lines logged, and the commands run, in
/// chronological order.
#[derive(Clone, Default)]
struct Trace {
    records: Arc<Mutex<Vec<Record>>>,
    open: Arc<Mutex<Vec<tracing::span::Id>>>,
    next_id: Arc<AtomicU64>,
    text: Arc<Mutex<String>>,
}
impl tracing::Subscriber for Trace {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        for (key, value) in &fields.0 {
            self.text
                .lock()
                .unwrap()
                .push_str(&format!("{key}={value}\n"));
        }
        let parent = self.open.lock().unwrap().last().cloned();
        let id = tracing::span::Id::from_u64(self.next_id.fetch_add(1, Ordering::Relaxed) + 1);
        self.records.lock().unwrap().push(Record::Group {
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
        for (key, value) in &fields.0 {
            self.text
                .lock()
                .unwrap()
                .push_str(&format!("{key}={value}\n"));
        }
        let message = fields
            .0
            .iter()
            .find(|(name, _)| name.as_str() == "message")
            .map(|(_, value)| value.clone())
            .unwrap_or_default();
        let group = self.open.lock().unwrap().last().cloned();
        self.records.lock().unwrap().push(Record::Line {
            group,
            level: *event.metadata().level(),
            message,
            fields: fields.0,
        });
    }
    fn enter(&self, id: &tracing::span::Id) {
        self.open.lock().unwrap().push(id.clone());
    }
    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(self.open.lock().unwrap().pop().as_ref(), Some(id));
        self.records
            .lock()
            .unwrap()
            .push(Record::Exit { id: id.clone() });
    }
}

fn start_logs() {
    // SAFETY: the only test of this binary sets it before any thread reads
    // the environment.
    unsafe { std::env::set_var("XTASK_TEST_LIFECYCLE", "off") };
    yard_log::start(yard_product::Product::new(
        "xtask-test",
        "0.1.0",
        "dev.yard.xtask-test",
    ));
}

fn traced_runner(folder: &Path, trace: &Trace) -> FakeRunner {
    let mut runner = FakeRunner::new(folder);
    let trace = trace.clone();
    runner.on_command = Some(Box::new(move |recorded| {
        let group = trace.open.lock().unwrap().last().cloned();
        let first_arg = recorded.args.first().cloned().unwrap_or_default();
        trace.records.lock().unwrap().push(Record::Command {
            group,
            program: recorded.program.clone(),
            first_arg,
        });
    }));
    runner
}

fn universal_config(folder: &Path) -> PathBuf {
    let path = config_in(folder, "Lab", "0.1.0", "test.yard.lab", "yardlab");
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str("\n[release.macos]\nuniversal = true\n");
    std::fs::write(&path, text).unwrap();
    path.canonicalize().unwrap()
}

fn field_of<'a>(fields: &'a [(String, String)], key: &str) -> Option<&'a str> {
    fields
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

fn is_within<'a>(
    records: &'a [Record],
    mut current: Option<&'a tracing::span::Id>,
    root: &tracing::span::Id,
) -> bool {
    while let Some(id) = current {
        if id == root {
            return true;
        }
        current = records.iter().find_map(|record| match record {
            Record::Group {
                id: candidate,
                parent,
                ..
            } if candidate == id => parent.as_ref(),
            _ => None,
        });
    }
    false
}

type ChildGroup<'a> = (usize, &'a tracing::span::Id, &'a [(String, String)]);

fn child_groups<'a>(
    records: &'a [Record],
    root: &tracing::span::Id,
    target_name: &str,
) -> Vec<ChildGroup<'a>> {
    records
        .iter()
        .enumerate()
        .filter_map(|(index, record)| match record {
            Record::Group {
                id,
                parent,
                name,
                fields,
            } if *name == target_name && is_within(records, parent.as_ref(), root) => {
                Some((index, id, fields.as_slice()))
            }
            _ => None,
        })
        .collect()
}

fn lines_in(records: &[Record], group_id: &tracing::span::Id) -> Vec<(Level, String)> {
    records
        .iter()
        .filter_map(|record| match record {
            Record::Line {
                group,
                level,
                message,
                ..
            } if group.as_ref() == Some(group_id) => Some((*level, message.clone())),
            _ => None,
        })
        .collect()
}

fn lines_under(records: &[Record], root: &tracing::span::Id) -> Vec<(Level, String)> {
    records
        .iter()
        .filter_map(|record| match record {
            Record::Line {
                group,
                level,
                message,
                ..
            } if is_within(records, group.as_ref(), root) => Some((*level, message.clone())),
            _ => None,
        })
        .collect()
}

fn last_exit_of(records: &[Record], target: &tracing::span::Id) -> usize {
    records
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, record)| match record {
            Record::Exit { id } if id == target => Some(index),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected exit for group {target:?}"))
}

fn assert_universal_build_and_lipo_groups(records: &[Record], macos_id: &tracing::span::Id) {
    let builds = child_groups(records, macos_id, "build");
    assert_eq!(
        builds.len(),
        2,
        "expected two `build{{target}}` groups inside bundle-macos: {records:?}"
    );
    assert_eq!(
        field_of(builds[0].2, "target"),
        Some("aarch64-apple-darwin"),
        "first build group target: {:?}",
        builds[0].2
    );
    assert_eq!(
        field_of(builds[1].2, "target"),
        Some("x86_64-apple-darwin"),
        "second build group target: {:?}",
        builds[1].2
    );
    for (triple, (_, build_id, _)) in [
        ("aarch64-apple-darwin", builds[0]),
        ("x86_64-apple-darwin", builds[1]),
    ] {
        let build_lines = lines_in(records, build_id);
        assert!(
            build_lines
                .iter()
                .any(|(level, message)| *level == Level::DEBUG && message == "built"),
            "build{{target={triple}}} must log debug `built`: {build_lines:?}"
        );
    }

    let lipos = child_groups(records, macos_id, "lipo");
    assert_eq!(
        lipos.len(),
        1,
        "expected one `lipo{{archs}}` group inside bundle-macos: {records:?}"
    );
    assert!(
        builds[1].0 < lipos[0].0,
        "`lipo{{archs}}` must open after both `build{{target}}` groups"
    );
    let archs = field_of(lipos[0].2, "archs")
        .unwrap_or_else(|| panic!("expected `archs` field on `lipo` group: {:?}", lipos[0].2));
    let mut arch_tokens: Vec<&str> = archs
        .split([' ', ','])
        .filter(|token| !token.is_empty())
        .collect();
    arch_tokens.sort_unstable();
    assert_eq!(
        arch_tokens,
        ["arm64", "x86_64"],
        "`lipo{{archs}}` must name arm64 and x86_64: {archs:?}"
    );
    let lipo_lines = lines_in(records, lipos[0].1);
    assert!(
        lipo_lines
            .iter()
            .any(|(level, message)| *level == Level::DEBUG && message == "joined"),
        "`lipo{{archs}}` must log debug `joined`: {lipo_lines:?}"
    );
}

fn assert_prepare_before_bundle_macos(
    records: &[Record],
    run: usize,
    prepare_open_idx: usize,
    prepare_id: &tracing::span::Id,
    macos_open_idx: usize,
    macos_id: &tracing::span::Id,
    expected_config: &str,
) {
    let prepare_exit_idx = last_exit_of(records, prepare_id);
    assert!(
        prepare_open_idx < prepare_exit_idx && prepare_exit_idx < macos_open_idx,
        "run {run}: `bundle-macos-prepare` must open and finish before `bundle-macos` opens \
         (prepare_open={prepare_open_idx}, prepare_exit={prepare_exit_idx}, macos_open={macos_open_idx})"
    );

    let direct_step = |step_name: &str| -> (usize, &[(String, String)]) {
        let matches: Vec<(usize, &[(String, String)])> = records
            .iter()
            .enumerate()
            .filter_map(|(index, record)| match record {
                Record::Line {
                    group,
                    level,
                    message,
                    fields,
                } if group.as_ref() == Some(prepare_id)
                    && *level == Level::DEBUG
                    && message == step_name =>
                {
                    Some((index, fields.as_slice()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            matches.len(),
            1,
            "run {run}: expected one debug `{step_name}` event directly in `bundle-macos-prepare`: {:?}",
            lines_in(records, prepare_id)
        );
        matches[0]
    };

    let (arguments_idx, _) = direct_step("arguments");
    let (package_idx, package_fields) = direct_step("package");
    assert_eq!(field_of(package_fields, "package"), Some("yard"));
    assert_eq!(field_of(package_fields, "binary"), Some("yard"));
    assert_eq!(field_of(package_fields, "config"), Some(expected_config));
    let (config_idx, _) = direct_step("config");

    let metadata_cmds: Vec<(usize, Option<&tracing::span::Id>)> = records
        [prepare_open_idx..=prepare_exit_idx]
        .iter()
        .enumerate()
        .filter_map(|(offset, record)| match record {
            Record::Command {
                group,
                program,
                first_arg,
            } if program == "cargo" && first_arg == "metadata" => {
                Some((prepare_open_idx + offset, group.as_ref()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        metadata_cmds.len(),
        1,
        "run {run}: expected `cargo metadata` to run inside `bundle-macos-prepare`: {records:?}"
    );
    let (metadata_cmd_idx, metadata_group) = metadata_cmds[0];
    assert!(
        is_within(records, metadata_group, prepare_id),
        "run {run}: `cargo metadata` must run while `bundle-macos-prepare` is open"
    );

    let config_reads: Vec<_> = records
        .iter()
        .enumerate()
        .filter_map(|(index, record)| match record {
            Record::Group {
                id,
                parent,
                name,
                fields,
            } if *name == "build-config-read"
                && is_within(records, parent.as_ref(), prepare_id) =>
            {
                Some((index, id, parent.as_ref(), fields.as_slice()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        config_reads.len(),
        1,
        "run {run}: expected one `build-config-read{{file}}` child inside `bundle-macos-prepare`: {records:?}"
    );
    let (config_read_open_idx, config_read_id, config_read_parent, config_read_fields) =
        config_reads[0];
    assert_eq!(
        config_read_parent,
        Some(prepare_id),
        "run {run}: `build-config-read` must be a direct child of `bundle-macos-prepare`"
    );
    assert_eq!(
        field_of(config_read_fields, "file"),
        Some(expected_config),
        "run {run}: `build-config-read` must carry `file={expected_config}`: {config_read_fields:?}"
    );
    let config_read_exit_idx = last_exit_of(records, config_read_id);

    assert!(
        prepare_open_idx < arguments_idx && arguments_idx < metadata_cmd_idx,
        "run {run}: `arguments` step event must come before `cargo metadata` runs \
         (arguments={arguments_idx}, cargo_metadata={metadata_cmd_idx})"
    );
    if let Some(metadata_step_idx) =
        records
            .iter()
            .enumerate()
            .find_map(|(index, record)| match record {
                Record::Line {
                    group,
                    level,
                    message,
                    ..
                } if group.as_ref() == Some(prepare_id)
                    && *level == Level::DEBUG
                    && message == "metadata" =>
                {
                    Some(index)
                }
                _ => None,
            })
    {
        assert!(
            arguments_idx < metadata_step_idx && metadata_step_idx < metadata_cmd_idx,
            "run {run}: `metadata` step event must come before `cargo metadata` runs \
             (metadata={metadata_step_idx}, cargo_metadata={metadata_cmd_idx})"
        );
    }
    assert!(
        metadata_cmd_idx < package_idx && package_idx < config_idx,
        "run {run}: `package` step event must come after `cargo metadata` and before `config` \
         (cargo_metadata={metadata_cmd_idx}, package={package_idx}, config={config_idx})"
    );
    assert!(
        config_idx < config_read_open_idx && config_read_exit_idx < prepare_exit_idx,
        "run {run}: `config` step event must come when config reading begins, before \
         `build-config-read{{file}}` opens (config={config_idx}, read_open={config_read_open_idx})"
    );

    let prepare_lines = lines_under(records, prepare_id);
    assert!(
        prepare_lines
            .iter()
            .all(|(level, _)| *level == Level::DEBUG),
        "run {run}: successful preparation logs only debug lines: {prepare_lines:?}"
    );

    let macos_direct_lines = lines_in(records, macos_id);
    for prep_step in ["arguments", "package", "config"] {
        assert!(
            !macos_direct_lines
                .iter()
                .any(|(_, message)| message == prep_step),
            "run {run}: `{prep_step}` ran in `bundle-macos-prepare` and must not be re-logged \
             afterwards inside `bundle-macos`: {macos_direct_lines:?}"
        );
    }
}

#[test]
fn universal_bundling_logs_groups_steps_and_fixed_failure_reasons() {
    start_logs();
    let temp = tempdir();
    let config = under_test("plain");
    let cfg_dir = temp.path().join("cfg-universal");
    std::fs::create_dir(&cfg_dir).unwrap();
    let toml_universal = universal_config(&cfg_dir);
    let base = MacosArgs {
        config: Some(config.clone()),
        out: Some(temp.path().join("out")),
        ..MacosArgs::default()
    };

    let trace = Trace::default();
    let (missing_a, missing_b, lipo_fail, wrong_archs_a, wrong_archs_b) =
        tracing::subscriber::with_default(trace.clone(), || {
            // 0: universal success via `--universal` flag
            bundle_macos(
                &MacosArgs {
                    universal: true,
                    out: Some(temp.path().join("u-ok")),
                    ..base.clone()
                },
                &Secrets::default(),
                &Interrupt::default(),
                &mut traced_runner(temp.path(), &trace),
            )
            .unwrap();

            // 1: non-universal success
            bundle_macos(
                &MacosArgs {
                    universal: false,
                    out: Some(temp.path().join("host-ok")),
                    ..base.clone()
                },
                &Secrets::default(),
                &Interrupt::default(),
                &mut traced_runner(temp.path(), &trace),
            )
            .unwrap();

            // 2: universal = true in product TOML, with no `--universal` flag
            bundle_macos(
                &MacosArgs {
                    config: Some(toml_universal.clone()),
                    universal: false,
                    out: Some(temp.path().join("toml-u-ok")),
                    ..MacosArgs::default()
                },
                &Secrets::default(),
                &Interrupt::default(),
                &mut traced_runner(temp.path(), &trace),
            )
            .unwrap();

            // 3 & 4: missing target failures with different rustup stdout
            let mut runner_missing_a = traced_runner(temp.path(), &trace);
            runner_missing_a.installed_targets = vec!["aarch64-apple-darwin"];
            let missing_a = bundle_macos(
                &MacosArgs {
                    universal: true,
                    out: Some(temp.path().join("missing-a")),
                    ..base.clone()
                },
                &Secrets::default(),
                &Interrupt::default(),
                &mut runner_missing_a,
            )
            .unwrap_err();

            let mut runner_missing_b = traced_runner(temp.path(), &trace);
            runner_missing_b.installed_targets =
                vec!["aarch64-apple-darwin", "unexpected-rustup-line"];
            let missing_b = bundle_macos(
                &MacosArgs {
                    universal: true,
                    out: Some(temp.path().join("missing-b")),
                    ..base.clone()
                },
                &Secrets::default(),
                &Interrupt::default(),
                &mut runner_missing_b,
            )
            .unwrap_err();

            // 5: lipo -create failure
            let mut runner_lipo_fail = traced_runner(temp.path(), &trace);
            runner_lipo_fail.fail = Some("lipo -create");
            let lipo_fail = bundle_macos(
                &MacosArgs {
                    universal: true,
                    out: Some(temp.path().join("lipo-fail")),
                    ..base.clone()
                },
                &Secrets::default(),
                &Interrupt::default(),
                &mut runner_lipo_fail,
            )
            .unwrap_err();

            // 6 & 7: wrong lipo -archs outputs with different raw stdout
            let mut runner_wrong_a = traced_runner(temp.path(), &trace);
            runner_wrong_a.lipo_archs = "arm64\n".into();
            let wrong_archs_a = bundle_macos(
                &MacosArgs {
                    universal: true,
                    out: Some(temp.path().join("wrong-a")),
                    ..base.clone()
                },
                &Secrets::default(),
                &Interrupt::default(),
                &mut runner_wrong_a,
            )
            .unwrap_err();

            let mut runner_wrong_b = traced_runner(temp.path(), &trace);
            runner_wrong_b.lipo_archs = "unexpected-lipo-output\n".into();
            let wrong_archs_b = bundle_macos(
                &MacosArgs {
                    universal: true,
                    out: Some(temp.path().join("wrong-b")),
                    ..base.clone()
                },
                &Secrets::default(),
                &Interrupt::default(),
                &mut runner_wrong_b,
            )
            .unwrap_err();

            (
                missing_a,
                missing_b,
                lipo_fail,
                wrong_archs_a,
                wrong_archs_b,
            )
        });

    let records = trace.records.lock().unwrap();
    let macos_groups: Vec<_> = records
        .iter()
        .enumerate()
        .filter_map(|(index, record)| match record {
            Record::Group {
                id,
                parent,
                name,
                fields,
            } if *name == "bundle-macos" => {
                Some((index, id.clone(), parent.clone(), fields.clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        macos_groups.len(),
        8,
        "eight bundle-macos runs: {macos_groups:?}"
    );
    for (run, (_, _, parent, _)) in macos_groups.iter().enumerate() {
        assert_eq!(
            *parent, None,
            "run {run}: `bundle-macos` must be a top-level group, not nested in prepare"
        );
    }

    // `bundle-macos` carries the effective `universal` from flag or config.
    assert_eq!(
        field_of(&macos_groups[0].3, "universal"),
        Some("true"),
        "universal=true from --universal flag: {:?}",
        macos_groups[0].3
    );
    assert_eq!(
        field_of(&macos_groups[1].3, "universal"),
        Some("false"),
        "universal=false without flag or config: {:?}",
        macos_groups[1].3
    );
    assert_eq!(
        field_of(&macos_groups[2].3, "universal"),
        Some("true"),
        "universal=true from product TOML without --universal flag: {:?}",
        macos_groups[2].3
    );
    for (run, (_, _, _, fields)) in macos_groups.iter().enumerate().skip(3) {
        assert_eq!(
            field_of(fields, "universal"),
            Some("true"),
            "run {run} has universal=true: {fields:?}"
        );
    }

    // Runs 0 and 2: `build{target}` twice with `built`, then `lipo{archs}` with `joined`.
    for run in [0, 2] {
        assert_universal_build_and_lipo_groups(&records, &macos_groups[run].1);
        let ok_lines = lines_under(&records, &macos_groups[run].1);
        assert!(
            ok_lines.iter().all(|(level, _)| *level == Level::DEBUG),
            "run {run}: a successful universal run logs only debug lines: {ok_lines:?}"
        );
    }

    // Run 1: non-universal opens no `lipo` group.
    assert!(
        child_groups(&records, &macos_groups[1].1, "lipo").is_empty(),
        "a non-universal run opens no `lipo` group"
    );

    // Runs 3..=7: every failure is an ERROR with a fixed reason, never a refusal.
    let error_lines = |run: usize| -> Vec<String> {
        let all = lines_under(&records, &macos_groups[run].1);
        assert!(
            !all.iter()
                .any(|(_, message)| message.starts_with("refused:")),
            "run {run} is a failure, not a refusal: {all:?}"
        );
        let errors: Vec<String> = all
            .into_iter()
            .filter(|(level, _)| *level == Level::ERROR)
            .map(|(_, message)| message)
            .collect();
        assert_eq!(errors.len(), 1, "run {run} must log one ERROR: {errors:?}");
        errors
    };

    let err_missing_a = error_lines(3);
    let err_missing_b = error_lines(4);
    assert_eq!(
        missing_a, missing_b,
        "missing-target failure has a fixed reason"
    );
    assert_eq!(
        err_missing_a, err_missing_b,
        "missing-target ERROR has a fixed reason"
    );
    assert_eq!(
        err_missing_a[0],
        format!("failed at {}: {}", missing_a.step, missing_a.reason)
    );
    assert!(err_missing_a[0].contains("x86_64-apple-darwin"));
    assert!(err_missing_a[0].contains("rustup target add"));

    let err_lipo_fail = error_lines(5);
    assert_eq!(
        err_lipo_fail[0],
        format!("failed at {}: {}", lipo_fail.step, lipo_fail.reason)
    );
    assert!(err_lipo_fail[0].contains("lipo exited with exit status: 1"));

    let err_wrong_a = error_lines(6);
    let err_wrong_b = error_lines(7);
    assert_eq!(
        wrong_archs_a, wrong_archs_b,
        "wrong-architectures failure has a fixed reason"
    );
    assert_eq!(
        err_wrong_a, err_wrong_b,
        "wrong-architectures ERROR has a fixed reason"
    );
    assert_eq!(
        err_wrong_a[0],
        format!("failed at {}: {}", wrong_archs_a.step, wrong_archs_a.reason)
    );

    let text = trace.text.lock().unwrap();
    for raw_stdout in ["unexpected-rustup-line", "unexpected-lipo-output"] {
        assert!(
            !text.contains(raw_stdout),
            "raw tool stdout {raw_stdout:?} must not be echoed into the trace:\n{text}"
        );
    }
    drop(text);

    // Every run prepares inside `bundle-macos-prepare` (with `build-config-read{file}`
    // as its child and step events logged when each step begins), before `bundle-macos` opens.
    let prepare_groups: Vec<(usize, tracing::span::Id, Option<tracing::span::Id>)> = records
        .iter()
        .enumerate()
        .filter_map(|(index, record)| match record {
            Record::Group {
                id, parent, name, ..
            } if *name == "bundle-macos-prepare" => Some((index, id.clone(), parent.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        prepare_groups.len(),
        8,
        "expected one `bundle-macos-prepare` group before each `bundle-macos` run: {prepare_groups:?}"
    );
    let plain_str = config.display().to_string();
    let toml_universal_str = toml_universal.display().to_string();
    for run in 0..8 {
        let (prepare_open_idx, ref prepare_id, ref prepare_parent) = prepare_groups[run];
        assert_eq!(
            *prepare_parent, None,
            "run {run}: `bundle-macos-prepare` must be a top-level group"
        );
        let expected_config = if run == 2 {
            toml_universal_str.as_str()
        } else {
            plain_str.as_str()
        };
        assert_prepare_before_bundle_macos(
            &records,
            run,
            prepare_open_idx,
            prepare_id,
            macos_groups[run].0,
            &macos_groups[run].1,
            expected_config,
        );
    }
}
