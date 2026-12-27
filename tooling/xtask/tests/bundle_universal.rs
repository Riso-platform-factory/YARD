#![cfg(feature = "dev")]
//! `cargo xtask bundle macos` builds a universal macOS binary when `--universal`
//! or `[release.macos] universal = true` asks: it checks `rustup target list
//! --installed`, runs the stages check once, builds `aarch64-apple-darwin` and
//! `x86_64-apple-darwin`, joins them with `lipo -create`, verifies the slices
//! with `lipo -archs`, and then runs the existing bundle, signing, and `--zip`
//! steps. Without either setting, it runs today's single-architecture commands.

#[allow(dead_code)]
mod support;

use clap::Parser;
use std::path::{Path, PathBuf};
use support::{FakeRunner, Plist, Recorded, config_in, parse_plist, tempdir, under_test};
use xtask::{Interrupt, MacosArgs, Secrets, bundle_macos};

#[derive(Parser)]
struct Cli {
    #[command(flatten)]
    macos: MacosArgs,
}

fn options(config: &Path, out: &Path) -> MacosArgs {
    MacosArgs {
        config: Some(config.to_owned()),
        out: Some(out.to_owned()),
        ..MacosArgs::default()
    }
}

fn universal_config(folder: &Path, universal: bool) -> PathBuf {
    let path = config_in(folder, "Lab", "0.1.0", "test.yard.lab", "yardlab");
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str(&format!("\n[release.macos]\nuniversal = {universal}\n"));
    std::fs::write(&path, text).unwrap();
    path.canonicalize().unwrap()
}

fn plist_of(app: &Path) -> Plist {
    parse_plist(&std::fs::read_to_string(app.join("Contents/Info.plist")).unwrap())
}

fn entries(out: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(out)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1].as_str())
}

fn secrets_removed() -> [(String, Option<String>); 7] {
    [
        "APPLE_NOTARIZATION_ISSUER_ID",
        "APPLE_NOTARIZATION_KEY",
        "APPLE_NOTARIZATION_KEY_ID",
        "MACOS_CERTIFICATE",
        "MACOS_CERTIFICATE_PASSWORD",
        "WINDOWS_CERTIFICATE",
        "WINDOWS_CERTIFICATE_PASSWORD",
    ]
    .map(|name| (name.to_owned(), None))
}

fn expected_build_envs(config: &Path) -> Vec<(String, Option<String>)> {
    let mut envs = [
        secrets_removed().as_slice(),
        &[(
            "PRODUCT_CONFIG".to_owned(),
            Some(config.display().to_string()),
        )],
    ]
    .concat();
    envs.sort();
    envs
}

fn assert_target_build(
    command: &Recorded,
    package: &str,
    binary: &str,
    config: &Path,
    dev: bool,
    triple: &str,
) {
    assert_eq!(command.program, "cargo");
    assert_eq!(command.dir.as_deref(), Some(xtask::repository().as_path()));
    assert_eq!(
        flag_value(&command.args, "--target"),
        Some(triple),
        "expected --target {triple}: {:?}",
        command.args
    );
    let mut without_target = Vec::new();
    let mut index = 0;
    while index < command.args.len() {
        if command.args[index] == "--target" && index + 1 < command.args.len() {
            index += 2;
        } else {
            without_target.push(command.args[index].as_str());
            index += 1;
        }
    }
    let mut expected = vec!["build", "--release", "-p", package, "--bin", binary];
    if !dev {
        expected.push("--no-default-features");
    }
    expected.push("--message-format=json-render-diagnostics");
    assert_eq!(
        without_target, expected,
        "cargo build args for {triple} (dev={dev}): {:?}",
        command.args
    );
    assert_eq!(
        command.envs,
        expected_build_envs(config),
        "cargo build env for {triple}"
    );
}

fn assert_universal_commands(
    runner: &FakeRunner,
    package: &str,
    binary: &str,
    config: &Path,
    dev: bool,
    tail: &[&str],
) {
    let codesigns = if dev {
        ["codesign"; 3].as_slice()
    } else {
        ["codesign"; 2].as_slice()
    };
    let expected_programs = [
        ["cargo", "rustup", "cargo", "cargo", "cargo", "lipo", "lipo"].as_slice(),
        &["sips"; 10],
        &["iconutil", "plutil", "dsymutil"],
        codesigns,
        tail,
    ]
    .concat();
    assert_eq!(
        runner.programs(),
        expected_programs,
        "universal commands in order: {:?}",
        runner.commands
    );

    let metadata = &runner.commands[0];
    assert_eq!(
        metadata.args,
        ["metadata", "--no-deps", "--format-version", "1"]
    );
    assert_eq!(metadata.dir.as_deref(), Some(xtask::repository().as_path()));

    let rustup = &runner.commands[1];
    assert_eq!(rustup.args, ["target", "list", "--installed"]);

    let stages = &runner.commands[2];
    assert_eq!(stages.args, ["test", "-p", "yard", "--test", "stages"]);
    assert_eq!(stages.dir.as_deref(), Some(xtask::repository().as_path()));
    assert_eq!(
        stages.envs,
        [
            secrets_removed().as_slice(),
            &[("YARD_PROMOTE".to_owned(), None)]
        ]
        .concat()
    );
    let stages_runs = runner
        .commands
        .iter()
        .filter(|c| c.program == "cargo" && c.args.first().map(String::as_str) == Some("test"))
        .count();
    assert_eq!(stages_runs, 1, "stages check must run once");

    assert_target_build(
        &runner.commands[3],
        package,
        binary,
        config,
        dev,
        "aarch64-apple-darwin",
    );
    assert_target_build(
        &runner.commands[4],
        package,
        binary,
        config,
        dev,
        "x86_64-apple-darwin",
    );

    let arm64_exe = runner
        .target_dir
        .join("aarch64-apple-darwin/release")
        .join(binary)
        .display()
        .to_string();
    let x86_64_exe = runner
        .target_dir
        .join("x86_64-apple-darwin/release")
        .join(binary)
        .display()
        .to_string();

    let lipo_create = &runner.commands[5];
    assert_eq!(lipo_create.args.len(), 5, "{:?}", lipo_create.args);
    let joined_path = lipo_create.args[4].as_str();
    assert!(!joined_path.is_empty());
    assert_ne!(joined_path, arm64_exe);
    assert_ne!(joined_path, x86_64_exe);
    assert!(
        !Path::new(joined_path).starts_with(&runner.target_dir),
        "lipo -output must lie outside the fake Cargo target folder {:?}: {joined_path}",
        runner.target_dir
    );
    assert_eq!(
        lipo_create.args,
        ["-create", &arm64_exe, &x86_64_exe, "-output", joined_path],
        "lipo -create joins arm64 then x86_64 into -output <path>"
    );

    let lipo_archs = &runner.commands[6];
    assert_eq!(
        lipo_archs.args,
        ["-archs", joined_path],
        "lipo -archs checks the joined binary"
    );

    assert_eq!(runner.commands[18].args[0], "-lint");
    let dsymutil = &runner.commands[19];
    assert_eq!(dsymutil.program, "dsymutil");
    assert_eq!(
        dsymutil.args[0], joined_path,
        "dsymutil must run on the joined lipo output"
    );
    assert_eq!(dsymutil.args[1], "-o");
    assert!(
        dsymutil.args[2].ends_with(".app.dSYM"),
        "dsymutil must write <staging>/<Name>.app.dSYM: {:?}",
        dsymutil.args
    );
    let verify_index = 20 + codesigns.len() - 1;
    assert_eq!(
        runner.commands[verify_index].args[..3],
        ["--verify", "--deep", "--strict"]
    );
}

#[test]
fn macos_args_universal_defaults_to_false_and_parses_flag() {
    assert!(!MacosArgs::default().universal);
    assert!(!Cli::try_parse_from(["xtask"]).unwrap().macos.universal);
    assert!(
        Cli::try_parse_from(["xtask", "--universal"])
            .unwrap()
            .macos
            .universal
    );
}

#[test]
fn universal_flag_builds_both_targets_joins_checks_archs_and_bundles() {
    for archs in ["x86_64 arm64\n", "arm64 x86_64\n"] {
        let temp = tempdir();
        let out = temp.path().join("out");
        let config = under_test("plain");
        let mut runner = FakeRunner::new(temp.path());
        runner.lipo_archs = archs.into();

        let bundled = bundle_macos(
            &MacosArgs {
                universal: true,
                ..options(&config, &out)
            },
            &Secrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap();

        let app = out.join("Lab.app");
        assert_eq!(bundled.app, app);
        assert_eq!(bundled.zip, None);
        assert_eq!(bundled.dmg, None);
        assert_eq!(entries(&out), ["Lab.app", "Lab.app.dSYM"]);
        assert_eq!(
            std::fs::read(app.join("Contents/MacOS/Lab")).unwrap(),
            b"the universal binary",
            "archs={archs:?}: the joined universal binary is copied into the bundle"
        );
        assert_universal_commands(&runner, "yard", "yard", &config, false, &[]);
    }
}

#[test]
fn universal_dev_bundle_keeps_dev_features_env_wrapper_and_signing() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let config = under_test("plain");
    let mut runner = FakeRunner::new(temp.path());

    let bundled = bundle_macos(
        &MacosArgs {
            universal: true,
            dev: true,
            env: vec!["YARD_HOME=/tmp/a b".into(), "_X1=1 & <2>".into()],
            ..options(&config, &out)
        },
        &Secrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();

    assert_universal_commands(&runner, "yard", "yard", &config, true, &[]);

    let macos = bundled.app.join("Contents/MacOS");
    assert_eq!(entries(&macos), ["Lab", "Lab-bin"]);
    assert_eq!(
        std::fs::read_to_string(macos.join("Lab")).unwrap(),
        xtask::WRAPPER
    );
    assert_eq!(
        std::fs::read(macos.join("Lab-bin")).unwrap(),
        b"the universal binary"
    );
    let plist = plist_of(&bundled.app);
    assert_eq!(
        plist.get("LSEnvironment"),
        Some(&Plist::Dict(vec![
            ("YARD_HOME".into(), Plist::string("/tmp/a b")),
            ("_X1".into(), Plist::string("1 & <2>")),
        ]))
    );
}

#[test]
fn universal_in_product_config_without_flag_runs_the_same_commands_and_flag_overrides_false() {
    // `universal = true` in product.toml, without `--universal`.
    let temp = tempdir();
    let cfg_dir = temp.path().join("cfg");
    std::fs::create_dir(&cfg_dir).unwrap();
    let config = universal_config(&cfg_dir, true);
    let out = temp.path().join("out");
    let mut runner = FakeRunner::new(temp.path());

    let bundled = bundle_macos(
        &options(&config, &out),
        &Secrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();

    assert_eq!(
        std::fs::read(bundled.app.join("Contents/MacOS/Lab")).unwrap(),
        b"the universal binary"
    );
    assert_universal_commands(&runner, "yard", "yard", &config, false, &[]);

    // `universal = false` in product.toml, overridden by `--universal`.
    let temp = tempdir();
    let cfg_dir = temp.path().join("cfg");
    std::fs::create_dir(&cfg_dir).unwrap();
    let config = universal_config(&cfg_dir, false);
    let out = temp.path().join("out");
    let mut runner = FakeRunner::new(temp.path());

    let bundled = bundle_macos(
        &MacosArgs {
            universal: true,
            ..options(&config, &out)
        },
        &Secrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();

    assert_eq!(
        std::fs::read(bundled.app.join("Contents/MacOS/Lab")).unwrap(),
        b"the universal binary"
    );
    assert_universal_commands(&runner, "yard", "yard", &config, false, &[]);
}

#[test]
fn without_universal_flag_or_config_runs_todays_commands_only() {
    let temp = tempdir();
    let cfg_dir = temp.path().join("cfg");
    std::fs::create_dir(&cfg_dir).unwrap();
    let explicit_false = universal_config(&cfg_dir, false);

    for config in [under_test("plain"), explicit_false] {
        let run_temp = tempdir();
        let out = run_temp.path().join("out");
        let mut runner = FakeRunner::new(run_temp.path());

        let bundled = bundle_macos(
            &options(&config, &out),
            &Secrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap();

        assert_eq!(
            runner.programs(),
            [
                ["cargo"; 3].as_slice(),
                &["sips"; 10],
                &["iconutil", "plutil", "dsymutil", "codesign", "codesign"]
            ]
            .concat(),
            "no rustup or lipo without universal: {:?}",
            runner.commands
        );
        assert!(
            runner.commands.iter().all(|command| {
                command.program != "rustup"
                    && command.program != "lipo"
                    && !command
                        .args
                        .iter()
                        .any(|arg| arg == "--target" || arg.starts_with("--target="))
            }),
            "no --target, lipo, or rustup without universal: {:?}",
            runner.commands
        );
        assert_eq!(
            runner.commands[2].args,
            [
                "build",
                "--release",
                "-p",
                "yard",
                "--bin",
                "yard",
                "--no-default-features",
                "--message-format=json-render-diagnostics",
            ]
        );
        assert_eq!(
            std::fs::read(bundled.app.join("Contents/MacOS/Lab")).unwrap(),
            b"the yard binary"
        );
    }
}

#[test]
fn missing_target_stops_before_stages_or_build_naming_target_and_rustup_add() {
    for (installed, missing) in [
        (vec!["aarch64-apple-darwin"], "x86_64-apple-darwin"),
        (vec!["x86_64-apple-darwin"], "aarch64-apple-darwin"),
    ] {
        let temp = tempdir();
        let out = temp.path().join("out");
        let mut runner = FakeRunner::new(temp.path());
        runner.installed_targets = installed;

        let failure = bundle_macos(
            &MacosArgs {
                universal: true,
                ..options(&under_test("plain"), &out)
            },
            &Secrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();

        assert!(!failure.is_refusal(), "{failure}");
        assert!(
            failure.reason.contains(missing),
            "missing target {missing} must be named: {failure}"
        );
        assert!(
            failure.reason.contains("rustup target add"),
            "error must name `rustup target add`: {failure}"
        );
        assert_eq!(
            runner.programs(),
            ["cargo", "rustup"],
            "missing {missing} must stop before stages or any cargo build: {:?}",
            runner.commands
        );
        assert_eq!(
            runner.commands[0].args,
            ["metadata", "--no-deps", "--format-version", "1"]
        );
        assert_eq!(runner.commands[1].args, ["target", "list", "--installed"]);
        assert!(!out.exists(), "no output folder created on missing target");
    }
}

#[test]
fn lipo_archs_reporting_wrong_architectures_fails_the_bundle() {
    for wrong in ["arm64\n", "x86_64\n", "x86_64 arm64 arm64e\n", "\n"] {
        let temp = tempdir();
        let out = temp.path().join("out");
        let previous = out.join("Lab.app");
        std::fs::create_dir_all(&previous).unwrap();
        std::fs::write(previous.join("old"), b"old").unwrap();

        let mut runner = FakeRunner::new(temp.path());
        runner.lipo_archs = wrong.into();

        let failure = bundle_macos(
            &MacosArgs {
                universal: true,
                ..options(&under_test("plain"), &out)
            },
            &Secrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();

        assert!(!failure.is_refusal(), "wrong={wrong:?}: {failure}");
        assert_eq!(
            runner.programs(),
            ["cargo", "rustup", "cargo", "cargo", "cargo", "lipo", "lipo"],
            "wrong={wrong:?}: stops at lipo -archs before signing or publishing"
        );
        assert_eq!(std::fs::read(previous.join("old")).unwrap(), b"old");
        assert_eq!(entries(&out), ["Lab.app"]);
    }
}

#[test]
fn lipo_create_failing_fails_the_bundle() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let previous = out.join("Lab.app");
    std::fs::create_dir_all(&previous).unwrap();
    std::fs::write(previous.join("old"), b"old").unwrap();

    let mut runner = FakeRunner::new(temp.path());
    runner.fail = Some("lipo -create");

    let failure = bundle_macos(
        &MacosArgs {
            universal: true,
            ..options(&under_test("plain"), &out)
        },
        &Secrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap_err();

    assert!(!failure.is_refusal(), "{failure}");
    assert!(
        failure.reason.contains("lipo exited with exit status: 1"),
        "{failure}"
    );
    assert_eq!(
        runner.programs(),
        ["cargo", "rustup", "cargo", "cargo", "cargo", "lipo"],
        "stops at lipo -create before lipo -archs or signing"
    );
    assert_eq!(std::fs::read(previous.join("old")).unwrap(), b"old");
    assert_eq!(entries(&out), ["Lab.app"]);
}

#[test]
fn universal_with_zip_packages_and_hashes_after_the_join() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let config = under_test("spaced");
    let mut runner = FakeRunner::new(temp.path());

    let bundled = bundle_macos(
        &MacosArgs {
            universal: true,
            zip: true,
            ..options(&config, &out)
        },
        &Secrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();

    assert_universal_commands(
        &runner,
        "yard",
        "yard",
        &config,
        false,
        &["ditto", "shasum"],
    );

    let archive = out.join("Lab Notes Pro-0.2.0.zip");
    assert_eq!(bundled.app, out.join("Lab Notes Pro.app"));
    assert_eq!(bundled.zip, Some((archive, support::DIGEST.to_owned())));
    assert_eq!(
        entries(&out),
        [
            "Lab Notes Pro-0.2.0.zip",
            "Lab Notes Pro.app",
            "Lab Notes Pro.app.dSYM"
        ]
    );
    assert_eq!(
        std::fs::read(bundled.app.join("Contents/MacOS/Lab Notes Pro")).unwrap(),
        b"the universal binary"
    );

    let ditto = &runner.commands[22];
    assert_eq!(ditto.args[..3], ["-c", "-k", "--keepParent"]);
    let staged = Path::new(&ditto.args[4]);
    assert_eq!(
        ditto.args[3],
        staged
            .with_file_name("Lab Notes Pro.app")
            .display()
            .to_string()
    );
    let shasum = &runner.commands[23];
    assert_eq!(shasum.args, ["-a", "256", ditto.args[4].as_str()]);
}

#[test]
fn unconventional_artifact_paths_are_passed_to_lipo_and_staged_outside_target_folder() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let config = under_test("plain");
    let mut runner = FakeRunner::new(temp.path());

    let odd_a = temp.path().join("odd-a/arm64-slice");
    let odd_b = runner.target_dir.join("odd-b/nested/x86_64-slice");
    runner
        .target_binaries
        .insert("aarch64-apple-darwin".into(), odd_a.clone());
    runner
        .target_binaries
        .insert("x86_64-apple-darwin".into(), odd_b.clone());

    let canon_target = runner.target_dir.canonicalize().unwrap();
    let seen_canon_parent = std::sync::Arc::new(std::sync::Mutex::new(None));
    let capture_parent = seen_canon_parent.clone();
    runner.on_command = Some(Box::new(move |command| {
        if command.program == "lipo" && command.args.first().map(String::as_str) == Some("-create")
        {
            let output = Path::new(&command.args[4]);
            *capture_parent.lock().unwrap() =
                Some(output.parent().unwrap().canonicalize().unwrap());
        }
    }));

    let bundled = bundle_macos(
        &MacosArgs {
            universal: true,
            ..options(&config, &out)
        },
        &Secrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();

    let odd_a_str = odd_a.display().to_string();
    let odd_b_str = odd_b.display().to_string();
    let lipo_create = &runner.commands[5];
    assert_eq!(lipo_create.program, "lipo");
    assert_eq!(lipo_create.args.len(), 5, "{:?}", lipo_create.args);
    let joined_path = lipo_create.args[4].as_str();
    assert_eq!(
        lipo_create.args,
        ["-create", &odd_a_str, &odd_b_str, "-output", joined_path],
        "lipo -create must receive the exact unconventional artifact paths Cargo reported"
    );
    assert!(
        !Path::new(joined_path).starts_with(&runner.target_dir),
        "lipo -output must lie outside fake Cargo target folder {:?}: {joined_path}",
        runner.target_dir
    );
    let canon_parent = seen_canon_parent
        .lock()
        .unwrap()
        .clone()
        .expect("lipo -create ran");
    assert!(
        !canon_parent.starts_with(&canon_target),
        "canonical lipo -output parent {canon_parent:?} must lie outside fake Cargo target folder {canon_target:?}"
    );
    assert_eq!(runner.commands[6].program, "lipo");
    assert_eq!(runner.commands[6].args, ["-archs", joined_path]);
    assert_eq!(entries(&out), ["Lab.app", "Lab.app.dSYM"]);
    assert_eq!(
        std::fs::read(bundled.app.join("Contents/MacOS/Lab")).unwrap(),
        b"the universal binary"
    );
}

#[test]
fn tmpdir_inside_fake_cargo_target_folder_still_stages_lipo_output_outside_it() {
    if let Ok(target_dir) = std::env::var("XTASK_UNIVERSAL_TMPDIR_TARGET") {
        let target_dir = PathBuf::from(target_dir);
        let root = target_dir.parent().unwrap();
        let out = root.join("out");
        let config = under_test("plain");
        let mut runner = FakeRunner::new(root);
        assert_eq!(runner.target_dir, target_dir);
        assert!(
            std::env::temp_dir().starts_with(&runner.target_dir),
            "TMPDIR must place std::env::temp_dir() inside fake Cargo target folder: \
             temp_dir={:?}, target_dir={:?}",
            std::env::temp_dir(),
            runner.target_dir
        );

        let canon_target = runner.target_dir.canonicalize().unwrap();
        runner.on_command = Some(Box::new(move |command| {
            if command.program == "lipo"
                && command.args.first().map(String::as_str) == Some("-create")
            {
                let output = Path::new(&command.args[4]);
                assert!(
                    !output.starts_with(&canon_target),
                    "lipo -output must lie outside fake Cargo target folder even when TMPDIR \
                     is inside it: output={output:?}, target_dir={canon_target:?}"
                );
                let canon_parent = output.parent().unwrap().canonicalize().unwrap();
                assert!(
                    !canon_parent.starts_with(&canon_target),
                    "canonical lipo -output parent must lie outside fake Cargo target folder: \
                     parent={canon_parent:?}, target_dir={canon_target:?}"
                );
            }
        }));

        let bundled = bundle_macos(
            &MacosArgs {
                universal: true,
                ..options(&config, &out)
            },
            &Secrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap();

        let lipo_create = &runner.commands[5];
        assert_eq!(lipo_create.program, "lipo");
        assert_eq!(lipo_create.args[0], "-create");
        let joined = Path::new(&lipo_create.args[4]);
        assert!(
            !joined.starts_with(&runner.target_dir),
            "lipo -output must lie outside fake Cargo target folder: joined={joined:?}, target_dir={:?}",
            runner.target_dir
        );
        assert_eq!(entries(&out), ["Lab.app", "Lab.app.dSYM"]);
        assert_eq!(
            std::fs::read(bundled.app.join("Contents/MacOS/Lab")).unwrap(),
            b"the universal binary"
        );
        return;
    }

    let temp = tempdir();
    let target_dir = temp.path().join("target");
    let tmpdir = target_dir.join("tmp");
    std::fs::create_dir_all(&tmpdir).unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "tmpdir_inside_fake_cargo_target_folder_still_stages_lipo_output_outside_it",
            "--nocapture",
        ])
        .env("TMPDIR", &tmpdir)
        .env("TEMP", &tmpdir)
        .env("TMP", &tmpdir)
        .env("XTASK_UNIVERSAL_TMPDIR_TARGET", &target_dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "child test with TMPDIR inside fake Cargo target folder failed ({}):\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

#[cfg(unix)]
#[test]
fn universal_with_dmg_packages_the_joined_app_and_hashes_after_the_join() {
    let temp = tempdir();
    let cfg_dir = temp.path().join("cfg");
    std::fs::create_dir(&cfg_dir).unwrap();
    let config = config_in(&cfg_dir, "Lab", "0.1.0", "test.yard.dmg", "yarddmg");
    let text = std::fs::read_to_string(&config).unwrap() + "[release.macos]\ndmg = true\n";
    std::fs::write(&config, text).unwrap();
    let config = config.canonicalize().unwrap();
    let out = temp.path().join("out");
    let mut runner = FakeRunner::new(temp.path());

    let dmg_source_exe = std::sync::Arc::new(std::sync::Mutex::new(None));
    let capture_exe = dmg_source_exe.clone();
    runner.on_command = Some(Box::new(move |command| {
        if command.program == "ditto" && command.args.len() == 2 {
            let source_app = Path::new(&command.args[0]);
            *capture_exe.lock().unwrap() =
                Some(std::fs::read(source_app.join("Contents/MacOS/Lab")).unwrap());
        }
        if command.program == "hdiutil" {
            let staging = Path::new(&command.args[4]);
            assert_eq!(
                std::fs::read_link(staging.join("Applications")).unwrap(),
                Path::new("/Applications")
            );
        }
    }));

    let bundled = bundle_macos(
        &MacosArgs {
            universal: true,
            ..options(&config, &out)
        },
        &Secrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();

    assert_universal_commands(
        &runner,
        "yard",
        "yard",
        &config,
        false,
        &["ditto", "hdiutil", "shasum"],
    );

    let image = out.join("Lab-0.1.0.dmg");
    assert_eq!(bundled.app, out.join("Lab.app"));
    assert_eq!(bundled.zip, None);
    assert_eq!(
        bundled.dmg,
        Some((image.clone(), support::DIGEST.to_owned()))
    );
    assert!(image.is_file());
    assert_eq!(entries(&out), ["Lab-0.1.0.dmg", "Lab.app", "Lab.app.dSYM"]);
    assert_eq!(
        std::fs::read(bundled.app.join("Contents/MacOS/Lab")).unwrap(),
        b"the universal binary"
    );
    assert_eq!(
        dmg_source_exe.lock().unwrap().as_deref(),
        Some(b"the universal binary".as_slice()),
        "the staged app copied into the disk image holds the joined universal binary"
    );

    let codesigns: Vec<&Recorded> = runner
        .commands
        .iter()
        .filter(|command| command.program == "codesign" && command.args[0] == "--force")
        .collect();
    assert_eq!(codesigns.len(), 1);
    assert_eq!(codesigns[0].args[..4], ["--force", "--deep", "--sign", "-"]);

    let ditto = &runner.commands[22];
    let hdiutil = &runner.commands[23];
    let shasum = &runner.commands[24];
    assert_eq!(
        hdiutil.args[..4],
        ["create", "-volname", "Lab", "-srcfolder"]
    );
    assert_eq!(hdiutil.args[5..8], ["-ov", "-format", "UDZO"]);
    let staging = PathBuf::from(&hdiutil.args[4]);
    assert_eq!(
        ditto.args,
        [
            staging.with_file_name("Lab.app").display().to_string(),
            staging.join("Lab.app").display().to_string(),
        ],
        "the staged app is copied into the image's folder"
    );
    assert!(!staging.exists(), "the staging folder is removed");
    assert_eq!(shasum.args, ["-a", "256", hdiutil.args[8].as_str()]);
    assert!(
        runner
            .commands
            .iter()
            .all(|command| command.program != "security" && command.program != "xcrun")
    );
}

#[test]
fn interrupt_after_lipo_create_runs_no_lipo_archs_signing_or_packaging() {
    let temp = tempdir();
    let cfg_dir = temp.path().join("cfg");
    std::fs::create_dir(&cfg_dir).unwrap();
    let config = config_in(&cfg_dir, "Lab", "0.1.0", "test.yard.int", "yardint");
    let text = std::fs::read_to_string(&config).unwrap() + "[release.macos]\ndmg = true\n";
    std::fs::write(&config, text).unwrap();
    let config = config.canonicalize().unwrap();
    let out = temp.path().join("out");

    let interrupt = Interrupt::default();
    let signal = interrupt.clone();
    let mut runner = FakeRunner::new(temp.path());
    runner.on_command = Some(Box::new(move |command| {
        if command.program == "lipo" && command.args.first().map(String::as_str) == Some("-create")
        {
            signal.set();
        }
    }));

    let failure = bundle_macos(
        &MacosArgs {
            universal: true,
            zip: true,
            ..options(&config, &out)
        },
        &Secrets::default(),
        &interrupt,
        &mut runner,
    )
    .unwrap_err();

    assert_eq!(
        (failure.step, failure.reason.as_str()),
        ("lipo", "interrupted")
    );
    assert_eq!(interrupt.exit_code(), 130);
    assert_eq!(
        runner.programs(),
        ["cargo", "rustup", "cargo", "cargo", "cargo", "lipo"],
        "interrupt after lipo -create runs no lipo -archs, signing, or packaging: {:?}",
        runner.commands
    );
    assert_eq!(runner.commands[5].args[0], "-create");
    assert!(!out.exists(), "no output folder created on interrupt");
}
