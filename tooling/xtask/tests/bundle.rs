#![cfg(feature = "dev")]
//! `bundle macos` lays out `<name>.app` from each config under test, with
//! the commands it would run recorded instead of run: the bundle's paths and
//! `Info.plist` equal the config, a review bundle runs `dev`, and what breaks
//! a rule is refused before anything runs.

#[allow(dead_code)]
mod support;

use std::path::Path;
use support::{FakeRunner, Plist, config_in, parse_plist, tempdir, under_test};
use xtask::{MacosArgs, bundle_macos};

fn options(config: &Path, out: &Path) -> MacosArgs {
    MacosArgs {
        config: Some(config.to_owned()),
        out: Some(out.to_owned()),
        ..MacosArgs::default()
    }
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

#[test]
fn each_config_lays_out_its_bundle() {
    for (folder, name, version, identifier, scheme) in [
        ("plain", "Lab", "0.1.0", "test.yard.lab", "yardlab"),
        (
            "spaced",
            "Lab Notes Pro",
            "0.2.0",
            "test.yard.labnotes",
            "yardlabnotes",
        ),
        (
            "other",
            "Other Lab",
            "1.0.0",
            "test.yard.other",
            "yardother",
        ),
    ] {
        let temp = tempdir();
        let out = temp.path().join("out");
        let config = under_test(folder);
        let mut runner = FakeRunner::new(temp.path());
        let bundled = bundle_macos(
            &options(&config, &out),
            &xtask::Secrets::default(),
            &xtask::Interrupt::default(),
            &mut runner,
        )
        .unwrap();

        let app = out.join(format!("{name}.app"));
        assert_eq!(bundled.app, app);
        assert_eq!(bundled.zip, None);
        assert_eq!(bundled.dmg, None);
        assert_eq!(
            entries(&out),
            [format!("{name}.app"), format!("{name}.app.dSYM")],
            "{folder}: only the bundle and its dSYM stay"
        );
        assert_eq!(
            std::fs::read(app.join("Contents/MacOS").join(name)).unwrap(),
            b"the yard binary",
            "{folder}: the executable is the reported binary"
        );
        assert_eq!(entries(&app.join("Contents/MacOS")), [name]);
        let resources = app.join("Contents/Resources");
        let notice = support::vscode_notice_in(&resources)
            .expect("Contents/Resources contains the original VS Code MIT notice");
        let fonts_notice = support::fonts_notice_in(&resources)
            .expect("Contents/Resources contains the fonts NOTICE with the Lilex entry");
        let lilex_ofl = support::lilex_ofl_in(&resources)
            .expect("Contents/Resources contains the Lilex OFL licence");
        let lucide_notice = support::lucide_notice_in(&resources)
            .expect("Contents/Resources contains Lucide-NOTICE");
        let mut resource_files = vec![
            format!("{name}.icns"),
            notice,
            fonts_notice,
            lilex_ofl,
            lucide_notice,
        ];
        resource_files.sort();
        assert_eq!(entries(&resources), resource_files);

        let plist = plist_of(&app);
        let expected = Plist::Dict(vec![
            ("CFBundleName".into(), Plist::string(name)),
            ("CFBundleDisplayName".into(), Plist::string(name)),
            ("CFBundleIdentifier".into(), Plist::string(identifier)),
            ("CFBundleShortVersionString".into(), Plist::string(version)),
            ("CFBundleVersion".into(), Plist::string(version)),
            ("CFBundleExecutable".into(), Plist::string(name)),
            (
                "CFBundleIconFile".into(),
                Plist::string(&format!("{name}.icns")),
            ),
            ("CFBundlePackageType".into(), Plist::string("APPL")),
            (
                "CFBundleURLTypes".into(),
                Plist::Array(vec![Plist::Dict(vec![
                    ("CFBundleURLName".into(), Plist::string(identifier)),
                    (
                        "CFBundleURLSchemes".into(),
                        Plist::Array(vec![Plist::string(scheme)]),
                    ),
                ])]),
            ),
            ("LSMinimumSystemVersion".into(), Plist::string("12.0")),
            ("NSHighResolutionCapable".into(), Plist::Bool(true)),
        ]);
        assert_eq!(plist, expected, "{folder}: Info.plist");
        if folder == "plain" {
            let expected = include_str!("configs/no_file_types/Info.plist").replace("\r\n", "\n");
            assert_eq!(
                std::fs::read(app.join("Contents/Info.plist")).unwrap(),
                expected.as_bytes()
            );
        }

        let programs = runner.programs();
        assert_eq!(
            programs,
            [
                ["cargo"; 3].as_slice(),
                &["sips"; 10],
                &["iconutil", "plutil", "dsymutil", "codesign", "codesign"]
            ]
            .concat(),
            "{folder}: the commands in order"
        );
        let metadata = &runner.commands[0];
        assert_eq!(
            metadata.args,
            ["metadata", "--no-deps", "--format-version", "1"]
        );
        assert_eq!(metadata.dir.as_deref(), Some(xtask::repository().as_path()));
        let stages = &runner.commands[1];
        assert_eq!(stages.args, ["test", "-p", "yard", "--test", "stages"]);
        // `get_envs` lists the variables sorted by name.
        let secrets_removed = || {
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
        };
        assert_eq!(
            stages.envs,
            [
                secrets_removed().as_slice(),
                &[("YARD_PROMOTE".to_owned(), None)]
            ]
            .concat(),
            "{folder}: no secret reaches cargo"
        );
        assert_eq!(stages.dir.as_deref(), Some(xtask::repository().as_path()));
        let build = &runner.commands[2];
        assert_eq!(
            build.args,
            [
                "build",
                "--release",
                "-p",
                "yard",
                "--bin",
                "yard",
                "--no-default-features",
                "--message-format=json-render-diagnostics"
            ]
        );
        let mut expected = [
            secrets_removed().as_slice(),
            &[(
                "PRODUCT_CONFIG".to_owned(),
                Some(config.display().to_string()),
            )],
        ]
        .concat();
        expected.sort();
        assert_eq!(build.envs, expected, "{folder}: no secret reaches cargo");
        assert_eq!(build.dir.as_deref(), Some(xtask::repository().as_path()));
        let icon = config.with_file_name("icon.png").display().to_string();
        let sizes: Vec<(String, String)> = runner.commands[3..13]
            .iter()
            .map(|sips| {
                assert_eq!(sips.args[0], "-z");
                assert_eq!(sips.args[1], sips.args[2]);
                assert_eq!(sips.args[3], icon);
                assert_eq!(sips.args[4], "--out");
                let file = Path::new(&sips.args[5]).file_name().unwrap();
                (sips.args[1].clone(), file.to_string_lossy().into_owned())
            })
            .collect();
        let expected_sizes: Vec<(String, String)> = [16, 32, 128, 256, 512]
            .into_iter()
            .flat_map(|size| {
                [
                    (size.to_string(), format!("icon_{size}x{size}.png")),
                    ((size * 2).to_string(), format!("icon_{size}x{size}@2x.png")),
                ]
            })
            .collect();
        assert_eq!(sizes, expected_sizes, "{folder}: the icon sizes");
        assert_eq!(runner.commands[14].args[0], "-lint");
        assert_eq!(
            runner.commands[15].args[0],
            runner.binary.display().to_string(),
            "{folder}: dsymutil runs on the reported binary"
        );
        assert_eq!(runner.commands[15].args[1], "-o");
        assert!(
            Path::new(&runner.commands[15].args[2]).ends_with(format!("{name}.app.dSYM")),
            "{folder}: dsymutil writes <staging>/<Name>.app.dSYM: {:?}",
            runner.commands[15].args
        );
        assert_eq!(
            runner.commands[16].args[..4],
            ["--force", "--deep", "--sign", "-"]
        );
        assert_eq!(
            runner.commands[17].args[..3],
            ["--verify", "--deep", "--strict"]
        );
    }
}

#[test]
fn a_dev_bundle_wraps_the_binary_to_run_dev_with_its_environment() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let mut runner = FakeRunner::new(temp.path());
    let options = MacosArgs {
        dev: true,
        env: vec!["YARD_HOME=/tmp/a b".into(), "_X1=1 & <2>".into()],
        ..options(&under_test("plain"), &out)
    };
    let bundled = bundle_macos(
        &options,
        &xtask::Secrets::default(),
        &xtask::Interrupt::default(),
        &mut runner,
    )
    .unwrap();

    let macos = bundled.app.join("Contents/MacOS");
    assert_eq!(entries(&macos), ["Lab", "Lab-bin"]);
    assert_eq!(
        std::fs::read_to_string(macos.join("Lab")).unwrap(),
        xtask::WRAPPER
    );
    assert_eq!(xtask::WRAPPER, "#!/bin/sh\nexec \"$0-bin\" dev \"$@\"\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(macos.join("Lab"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0o111, "the wrapper is executable");
    }
    assert_eq!(
        std::fs::read(macos.join("Lab-bin")).unwrap(),
        b"the yard binary"
    );

    let plist = plist_of(&bundled.app);
    assert_eq!(plist.keys().last(), Some(&"LSEnvironment"));
    assert_eq!(
        plist.get("LSEnvironment"),
        Some(&Plist::Dict(vec![
            ("YARD_HOME".into(), Plist::string("/tmp/a b")),
            ("_X1".into(), Plist::string("1 & <2>")),
        ]))
    );
    let build = &runner.commands[2];
    assert!(
        !build.args.iter().any(|arg| arg == "--no-default-features"),
        "a review bundle builds with dev: {:?}",
        build.args
    );
    assert_eq!(
        support::lucide_notice_in(&bundled.app.join("Contents/Resources")).as_deref(),
        Some("Lucide-NOTICE"),
        "macOS dev bundle Contents/Resources contains Lucide-NOTICE"
    );
}

#[test]
fn a_dev_bundle_ships_the_lucide_notice_byte_identical_to_the_source() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let mut runner = FakeRunner::new(temp.path());
    let options = MacosArgs {
        dev: true,
        ..options(&under_test("plain"), &out)
    };
    let bundled = bundle_macos(
        &options,
        &xtask::Secrets::default(),
        &xtask::Interrupt::default(),
        &mut runner,
    )
    .unwrap();

    let resources = bundled.app.join("Contents/Resources");
    let source = xtask::repository().join("crates/yard_ui/assets/lucide/NOTICE");
    let expected = std::fs::read(&source).expect("source Lucide NOTICE exists");
    let bundled_notice = resources.join("Lucide-NOTICE");
    assert_eq!(
        std::fs::read(&bundled_notice).expect("Contents/Resources/Lucide-NOTICE exists"),
        expected,
        "macOS dev bundle must carry Contents/Resources/Lucide-NOTICE byte-identical to {}",
        source.display()
    );
    assert_eq!(
        support::lucide_notice_in(&resources).as_deref(),
        Some("Lucide-NOTICE"),
        "Contents/Resources contains Lucide-NOTICE"
    );
}

#[test]
fn a_dev_bundle_must_differ_from_the_production_product() {
    for (name, identifier, scheme, key) in [
        ("YARD", "test.yard.devname", "yarddevname", "name"),
        ("Yard Dev", "VN.RisoTech.Yard", "yarddevid", "identifier"),
        ("Yard Dev", "test.yard.devscheme", "yard", "url_scheme"),
    ] {
        let temp = tempdir();
        let config = config_in(temp.path(), name, "0.1.0", identifier, scheme);
        let mut runner = FakeRunner::new(temp.path());
        let options = MacosArgs {
            dev: true,
            ..options(&config, &temp.path().join("out"))
        };
        let failure = bundle_macos(
            &options,
            &xtask::Secrets::default(),
            &xtask::Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(failure.step, "config");
        assert_eq!(
            failure.reason,
            format!(
                "{}: --dev requires a `{key}` different from the production product's",
                config.display()
            )
        );
        support::assert_only_metadata(&runner);
        assert!(!temp.path().join("out").exists());
    }
}

#[test]
fn env_needs_dev_and_a_shell_style_key() {
    let temp = tempdir();
    let config = under_test("plain");
    let out = temp.path().join("out");
    for (dev, env, reason) in [
        (false, "YARD_HOME=/tmp", "--env requires --dev".to_owned()),
        (
            true,
            "1KEY=value",
            "--env \"1KEY=value\" requires KEY=VALUE with a shell-style KEY".to_owned(),
        ),
        (
            true,
            "NOVALUE",
            "--env \"NOVALUE\" requires KEY=VALUE with a shell-style KEY".to_owned(),
        ),
    ] {
        let mut runner = FakeRunner::new(temp.path());
        let options = MacosArgs {
            dev,
            env: vec![env.into()],
            ..options(&config, &out)
        };
        let failure = bundle_macos(
            &options,
            &xtask::Secrets::default(),
            &xtask::Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!((failure.step, failure.reason), ("arguments", reason));
        assert!(runner.commands.is_empty());
    }
}

#[test]
fn a_bad_config_is_refused_with_the_config_readers_message() {
    let configs = xtask::repository().join("crates/yard_build_config/tests/configs");
    let mut bad = 0;
    for entry in std::fs::read_dir(configs).unwrap() {
        let folder = entry.unwrap().path();
        if !folder
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("bad-")
        {
            continue;
        }
        bad += 1;
        let config = folder.join("product.toml").canonicalize().unwrap();
        let temp = tempdir();
        let mut runner = FakeRunner::new(temp.path());
        let failure = bundle_macos(
            &options(&config, &temp.path().join("out")),
            &xtask::Secrets::default(),
            &xtask::Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(failure.step, "config");
        assert_eq!(
            failure.reason,
            yard_build_config::read(&config).unwrap_err().to_string()
        );
        support::assert_only_metadata(&runner);
    }
    assert!(bad >= 1, "the bad configs are found");
}

#[test]
fn names_are_single_path_components() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let slashed_name = config_in(
        temp.path(),
        "Lab/Notes",
        "0.1.0",
        "test.yard.slash",
        "yardslash",
    );
    let failure = bundle_macos(
        &options(&slashed_name, &out),
        &xtask::Secrets::default(),
        &xtask::Interrupt::default(),
        &mut FakeRunner::new(temp.path()),
    )
    .unwrap_err();
    assert_eq!(failure.step, "config");
    assert_eq!(
        failure.reason,
        format!(
            "{}: name must be a single path component",
            slashed_name.display()
        )
    );

    let temp = tempdir();
    let out = temp.path().join("out");
    let slashed_version = config_in(temp.path(), "Lab", "0.1/0", "test.yard.slash", "yardslash");
    for zip in [true, false] {
        let mut runner = FakeRunner::new(temp.path());
        let failure = bundle_macos(
            &MacosArgs {
                zip,
                ..options(&slashed_version, &out)
            },
            &xtask::Secrets::default(),
            &xtask::Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(failure.step, "config");
        assert_eq!(
            failure.reason,
            format!(
                "{}: version must be a single path component",
                slashed_version.display()
            )
        );
        support::assert_only_metadata(&runner);
    }
}

#[test]
fn a_zip_is_staged_hashed_and_published() {
    let temp = tempdir();
    let out = temp.path().join("out");
    std::fs::create_dir_all(out.join("Lab Notes Pro.app")).unwrap();
    std::fs::write(out.join("Lab Notes Pro.app/old"), b"old").unwrap();
    let mut runner = FakeRunner::new(temp.path());
    let options = MacosArgs {
        zip: true,
        ..options(&under_test("spaced"), &out)
    };
    let bundled = bundle_macos(
        &options,
        &xtask::Secrets::default(),
        &xtask::Interrupt::default(),
        &mut runner,
    )
    .unwrap();
    let archive = out.join("Lab Notes Pro-0.2.0.zip");
    assert_eq!(
        bundled.zip,
        Some((archive.clone(), support::DIGEST.to_owned()))
    );
    assert_eq!(
        entries(&out),
        [
            "Lab Notes Pro-0.2.0.zip",
            "Lab Notes Pro.app",
            "Lab Notes Pro.app.dSYM",
        ]
    );
    assert!(
        !out.join("Lab Notes Pro.app/old").exists(),
        "the old bundle is replaced"
    );
    let ditto = runner
        .commands
        .iter()
        .find(|command| command.program == "ditto")
        .unwrap();
    assert_eq!(ditto.args[..3], ["-c", "-k", "--keepParent"]);
    let staged = Path::new(&ditto.args[4]);
    assert_eq!(
        ditto.args[3],
        staged
            .with_file_name("Lab Notes Pro.app")
            .display()
            .to_string(),
        "the zip is made from the staged app, before anything is published"
    );
    assert_eq!(
        staged.parent().unwrap().parent(),
        Some(out.as_path()),
        "staged inside out"
    );
    let shasum = runner.commands.last().unwrap();
    assert_eq!(shasum.program, "shasum");
    assert_eq!(shasum.args, ["-a", "256", ditto.args[4].as_str()]);
}

#[test]
fn a_failed_replacement_puts_the_previous_bundle_back() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let previous = out.join("Lab.app");
    let previous_dsym = out.join("Lab.app.dSYM");
    std::fs::create_dir_all(&previous).unwrap();
    std::fs::write(previous.join("old"), b"old").unwrap();
    std::fs::create_dir_all(&previous_dsym).unwrap();
    std::fs::write(previous_dsym.join("old"), b"old-dsym").unwrap();
    let mut runner = FakeRunner::new(temp.path());
    // The staged bundle disappears after it is signed, so moving it into
    // place fails after the previous one was moved aside.
    runner.on_verify = Some(Box::new(|bundle: &Path| {
        std::fs::remove_dir_all(bundle).unwrap()
    }));
    let failure = bundle_macos(
        &options(&under_test("plain"), &out),
        &xtask::Secrets::default(),
        &xtask::Interrupt::default(),
        &mut runner,
    )
    .unwrap_err();
    assert_eq!(failure.step, "bundle");
    assert!(
        failure.reason.starts_with("could not move "),
        "{}",
        failure.reason
    );
    assert_eq!(std::fs::read(previous.join("old")).unwrap(), b"old");
    assert_eq!(
        std::fs::read(previous_dsym.join("old")).unwrap(),
        b"old-dsym"
    );
    assert_eq!(
        entries(&out),
        ["Lab.app", "Lab.app.dSYM"],
        "the temporary folder is gone"
    );
}

#[test]
fn a_failed_step_leaves_the_previous_bundle_alone() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let previous = out.join("Lab.app");
    let previous_dsym = out.join("Lab.app.dSYM");
    std::fs::create_dir_all(&previous).unwrap();
    std::fs::write(previous.join("old"), b"old").unwrap();
    std::fs::create_dir_all(&previous_dsym).unwrap();
    std::fs::write(previous_dsym.join("old"), b"old-dsym").unwrap();
    let mut runner = FakeRunner::new(temp.path());
    runner.fail = Some("codesign");
    let failure = bundle_macos(
        &options(&under_test("plain"), &out),
        &xtask::Secrets::default(),
        &xtask::Interrupt::default(),
        &mut runner,
    )
    .unwrap_err();
    assert_eq!(failure.step, "sign");
    assert_eq!(std::fs::read(previous.join("old")).unwrap(), b"old");
    assert_eq!(
        std::fs::read(previous_dsym.join("old")).unwrap(),
        b"old-dsym"
    );
    assert_eq!(entries(&out), ["Lab.app", "Lab.app.dSYM"]);
}

fn staged_bundle(runner: &FakeRunner) -> std::path::PathBuf {
    let plutil = runner
        .commands
        .iter()
        .find(|command| command.program == "plutil")
        .expect("plutil -lint ran on Contents/Info.plist");
    Path::new(&plutil.args[1])
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned()
}

fn codesign_commands(runner: &FakeRunner) -> Vec<&support::Recorded> {
    runner
        .commands
        .iter()
        .filter(|command| command.program == "codesign")
        .collect()
}

fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1].as_str())
}

fn has_identifier(args: &[String]) -> bool {
    args.iter()
        .any(|arg| arg == "--identifier" || arg.starts_with("--identifier="))
}

#[test]
fn a_dev_bundle_signs_its_binary_under_the_products_identifier() {
    for (folder, name, identifier) in [
        ("plain", "Lab", "test.yard.lab"),
        ("spaced", "Lab Notes Pro", "test.yard.labnotes"),
    ] {
        let temp = tempdir();
        let out = temp.path().join("out");
        let mut runner = FakeRunner::new(temp.path());
        let options = MacosArgs {
            dev: true,
            ..options(&under_test(folder), &out)
        };
        bundle_macos(
            &options,
            &xtask::Secrets::default(),
            &xtask::Interrupt::default(),
            &mut runner,
        )
        .unwrap();

        let staged = staged_bundle(&runner);
        let binary = staged
            .join("Contents/MacOS")
            .join(format!("{name}-bin"))
            .display()
            .to_string();
        let bundle = staged.display().to_string();
        let codesigns = codesign_commands(&runner);

        let (binary_index, binary_sign) = codesigns
            .iter()
            .enumerate()
            .find(|(_, command)| {
                !command.args.iter().any(|arg| arg == "--verify")
                    && command.args.last().map(String::as_str) == Some(binary.as_str())
            })
            .unwrap_or_else(|| {
                panic!("{folder}: expected codesign on {binary}, saw {codesigns:?}")
            });
        assert!(
            binary_sign.args.iter().any(|arg| arg == "--force"),
            "{folder}: binary codesign needs --force: {:?}",
            binary_sign.args
        );
        assert_eq!(
            flag_value(&binary_sign.args, "--identifier"),
            Some(identifier),
            "{folder}: binary codesign must carry --identifier {identifier}: {:?}",
            binary_sign.args
        );
        assert_eq!(
            flag_value(&binary_sign.args, "--sign"),
            Some("-"),
            "{folder}: binary codesign must be ad hoc (--sign -): {:?}",
            binary_sign.args
        );

        let (bundle_index, bundle_sign) = codesigns
            .iter()
            .enumerate()
            .find(|(_, command)| {
                !command.args.iter().any(|arg| arg == "--verify")
                    && command.args.last().map(String::as_str) == Some(bundle.as_str())
            })
            .unwrap_or_else(|| {
                panic!("{folder}: expected codesign on {bundle}, saw {codesigns:?}")
            });
        assert!(
            bundle_sign.args.iter().any(|arg| arg == "--force"),
            "{folder}: bundle codesign needs --force: {:?}",
            bundle_sign.args
        );
        assert!(
            !bundle_sign.args.iter().any(|arg| arg == "--deep"),
            "{folder}: bundle codesign must not pass --deep, which replaces the binary's identifier: {:?}",
            bundle_sign.args
        );
        assert_eq!(
            flag_value(&bundle_sign.args, "--sign"),
            Some("-"),
            "{folder}: bundle codesign must be ad hoc (--sign -): {:?}",
            bundle_sign.args
        );
        assert!(
            binary_index < bundle_index,
            "{folder}: binary must be signed before the bundle: {codesigns:?}"
        );

        let verify_index = codesigns.len() - 1;
        assert!(
            bundle_index < verify_index,
            "{folder}: verify must run after signing the bundle: {codesigns:?}"
        );
        assert_eq!(
            codesigns[verify_index].args,
            ["--verify", "--deep", "--strict", bundle.as_str()],
            "{folder}: codesign verify must run last"
        );
    }
}

#[test]
fn an_ad_hoc_production_bundle_signs_without_an_identifier() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let mut runner = FakeRunner::new(temp.path());
    bundle_macos(
        &options(&under_test("plain"), &out),
        &xtask::Secrets::default(),
        &xtask::Interrupt::default(),
        &mut runner,
    )
    .unwrap();

    let staged = staged_bundle(&runner);
    let bundle = staged.display().to_string();
    let codesigns = codesign_commands(&runner);
    assert!(
        codesigns
            .iter()
            .all(|command| !has_identifier(&command.args)),
        "a production ad hoc bundle passes no --identifier: {codesigns:?}"
    );
    assert_eq!(
        codesigns.len(),
        2,
        "one bundle codesign, then verify: {codesigns:?}"
    );
    assert_eq!(
        codesigns[0].args,
        ["--force", "--deep", "--sign", "-", bundle.as_str()]
    );
    assert_eq!(
        codesigns[1].args,
        ["--verify", "--deep", "--strict", bundle.as_str()]
    );
}

#[test]
fn file_types_declare_documents_and_export_only_owned_types() {
    let temp = tempdir();
    let mut runner = FakeRunner::new(temp.path());
    let bundle = bundle_macos(
        &options(&under_test("file-types"), &temp.path().join("out")),
        &xtask::Secrets::default(),
        &xtask::Interrupt::default(),
        &mut runner,
    )
    .unwrap();
    let plist = plist_of(&bundle.app);
    let strings =
        |values: &[&str]| Plist::Array(values.iter().map(|value| Plist::string(value)).collect());

    let Some(Plist::Array(documents)) = plist.get("CFBundleDocumentTypes") else {
        panic!("missing document types: {plist:#?}");
    };
    assert_eq!(documents.len(), 3);
    for (doc, name, role, rank) in [
        (&documents[0], "Lab & Notes", "Editor", "Owner"),
        (&documents[1], "Lab Text", "Viewer", "Default"),
        (&documents[2], "Lab Data", "Editor", "Alternate"),
    ] {
        assert_eq!(doc.get("CFBundleTypeName"), Some(&Plist::string(name)));
        assert_eq!(doc.get("CFBundleTypeRole"), Some(&Plist::string(role)));
        assert_eq!(doc.get("LSHandlerRank"), Some(&Plist::string(rank)));
    }
    let owner = &documents[0];
    let uti = "test.yard.lab.labnote";
    assert_eq!(owner.get("LSItemContentTypes"), Some(&strings(&[uti])));
    assert_eq!(owner.get("CFBundleTypeExtensions"), None);
    assert_eq!(owner.get("CFBundleTypeMIMETypes"), None);
    for (doc, extension, mime) in [
        (&documents[1], "lab-text", "text/x-labnote"),
        (&documents[2], "1lab+data", "application/vnd.lab+data"),
    ] {
        assert_eq!(
            doc.get("CFBundleTypeExtensions"),
            Some(&strings(&[extension]))
        );
        assert_eq!(doc.get("CFBundleTypeMIMETypes"), Some(&strings(&[mime])));
        assert_eq!(doc.get("LSItemContentTypes"), None);
    }

    let Some(Plist::Array(exports)) = plist.get("UTExportedTypeDeclarations") else {
        panic!("missing exported type: {plist:#?}");
    };
    assert_eq!(exports.len(), 1);
    let exported = &exports[0];
    assert_eq!(exported.get("UTTypeIdentifier"), Some(&Plist::string(uti)));
    assert_eq!(
        exported.get("UTTypeDescription"),
        Some(&Plist::string("Lab & Notes"))
    );
    assert_eq!(
        exported.get("UTTypeConformsTo"),
        Some(&strings(&["public.data"]))
    );
    let tags = exported.get("UTTypeTagSpecification").unwrap();
    assert_eq!(
        tags.get("public.filename-extension"),
        Some(&strings(&["labnote", "ln"]))
    );
    assert_eq!(
        tags.get("public.mime-type"),
        Some(&Plist::string("application/x-labnote"))
    );
}

#[test]
fn default_and_alternate_document_types_do_not_export_any_uti() {
    let temp = tempdir();
    let config = config_in(temp.path(), "Lab", "0.1.0", "test.yard.lab", "yardlab");
    let mut product = std::fs::read_to_string(&config).unwrap();
    product.push_str(
        r#"
[[file_types]]
name = "Lab Text"
extensions = ["labtext"]
mime_type = "text/x-lab"
[[file_types]]
name = "Lab Data"
extensions = ["labdata"]
mime_type = "application/x-lab"
rank = "alternate"
"#,
    );
    std::fs::write(&config, product).unwrap();
    let mut runner = FakeRunner::new(temp.path());
    let bundle = bundle_macos(
        &options(&config, &temp.path().join("out")),
        &xtask::Secrets::default(),
        &xtask::Interrupt::default(),
        &mut runner,
    )
    .unwrap();
    let plist = plist_of(&bundle.app);
    let Some(Plist::Array(documents)) = plist.get("CFBundleDocumentTypes") else {
        panic!("missing document types: {plist:#?}");
    };
    assert_eq!(documents.len(), 2);
    assert_eq!(
        documents[0].get("LSHandlerRank"),
        Some(&Plist::string("Default"))
    );
    assert_eq!(
        documents[1].get("LSHandlerRank"),
        Some(&Plist::string("Alternate"))
    );
    assert_eq!(plist.get("UTExportedTypeDeclarations"), None);
}

#[cfg(unix)]
fn contains_dsym(root: &Path) -> bool {
    if !root.is_dir() {
        return false;
    }
    for entry in std::fs::read_dir(root).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".dSYM") {
            return true;
        }
        let path = entry.path();
        if path.is_dir() && contains_dsym(&path) {
            return true;
        }
    }
    false
}

#[cfg(windows)]
#[test]
fn dmg_refuses_to_publish_without_the_applications_symlink() {
    let temp = tempdir();
    let config = config_in(temp.path(), "Lab", "0.3.0", "test.yard.dsym", "yarddsym");
    let text = std::fs::read_to_string(&config).unwrap() + "[release.macos]\ndmg = true\n";
    std::fs::write(&config, text).unwrap();
    let out = temp.path().join("out");
    let mut runner = FakeRunner::new(temp.path());
    let failure = bundle_macos(
        &options(&config, &out),
        &xtask::Secrets::default(),
        &xtask::Interrupt::default(),
        &mut runner,
    )
    .unwrap_err();
    assert_eq!(failure.step, "dmg");
    assert!(failure.reason.contains("symbolic links need a Unix system"));
    assert!(entries(&out).is_empty());
}

#[cfg(unix)]
#[test]
fn dsym_runs_after_plutil_before_sign_and_stays_out_of_app_zip_and_dmg() {
    let temp = tempdir();
    let cfg_dir = temp.path().join("cfg");
    std::fs::create_dir(&cfg_dir).unwrap();
    let config = config_in(&cfg_dir, "Lab Notes", "0.3.0", "test.yard.dsym", "yarddsym");
    let text = std::fs::read_to_string(&config).unwrap() + "[release.macos]\ndmg = true\n";
    std::fs::write(&config, text).unwrap();
    let out = temp.path().join("out");
    let mut runner = FakeRunner::new(temp.path());
    let saw_dsym_in_payload = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let capture = saw_dsym_in_payload.clone();
    runner.on_command = Some(Box::new(move |command| {
        if command.program == "ditto" && command.args.first().map(String::as_str) == Some("-c") {
            let src = Path::new(&command.args[3]);
            if contains_dsym(src) {
                capture
                    .lock()
                    .unwrap()
                    .push(format!("zip input {}", src.display()));
            }
        } else if command.program == "ditto" && command.args.len() == 2 {
            let src = Path::new(&command.args[0]);
            if contains_dsym(src) {
                capture
                    .lock()
                    .unwrap()
                    .push(format!("dmg ditto input {}", src.display()));
            }
        } else if command.program == "hdiutil"
            && command.args.first().map(String::as_str) == Some("create")
        {
            let src = Path::new(&command.args[4]);
            if contains_dsym(src) {
                capture
                    .lock()
                    .unwrap()
                    .push(format!("hdiutil srcfolder {}", src.display()));
            }
        }
    }));

    bundle_macos(
        &MacosArgs {
            zip: true,
            ..options(&config, &out)
        },
        &xtask::Secrets::default(),
        &xtask::Interrupt::default(),
        &mut runner,
    )
    .unwrap();

    let last_plutil = runner
        .commands
        .iter()
        .rposition(|command| command.program == "plutil")
        .expect("plutil ran");
    let dsymutil_idx = runner
        .commands
        .iter()
        .position(|command| command.program == "dsymutil")
        .expect("dsymutil must run");
    let first_codesign = runner
        .commands
        .iter()
        .position(|command| command.program == "codesign")
        .expect("codesign ran");
    assert!(
        last_plutil < dsymutil_idx && dsymutil_idx < first_codesign,
        "dsymutil must run after plutil and before codesign: {:?}",
        runner.programs()
    );

    let staged_app = staged_bundle(&runner);
    let expected_dsym_staged = staged_app.parent().unwrap().join("Lab Notes.app.dSYM");
    let dsymutil = &runner.commands[dsymutil_idx];
    assert_eq!(
        dsymutil.args,
        [
            runner.binary.display().to_string(),
            "-o".to_owned(),
            expected_dsym_staged.display().to_string(),
        ],
        "dsymutil must receive `<binary> -o <staging>/<Name>.app.dSYM`"
    );

    assert_eq!(
        entries(&out),
        [
            "Lab Notes-0.3.0.dmg",
            "Lab Notes-0.3.0.zip",
            "Lab Notes.app",
            "Lab Notes.app.dSYM",
        ]
    );
    assert!(
        out.join("Lab Notes.app.dSYM").is_dir(),
        "published dSYM must be a directory bundle"
    );
    assert!(
        !contains_dsym(&out.join("Lab Notes.app")),
        "the .app bundle must not contain any .dSYM"
    );
    assert!(
        saw_dsym_in_payload.lock().unwrap().is_empty(),
        "zip and dmg inputs must not contain any .dSYM: {:?}",
        *saw_dsym_in_payload.lock().unwrap()
    );
}

#[test]
fn dsymutil_failure_stops_at_dsym_and_publishes_nothing() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let previous = out.join("Lab.app");
    let previous_dsym = out.join("Lab.app.dSYM");
    std::fs::create_dir_all(&previous).unwrap();
    std::fs::write(previous.join("old"), b"old").unwrap();
    std::fs::create_dir_all(&previous_dsym).unwrap();
    std::fs::write(previous_dsym.join("old"), b"old-dsym").unwrap();

    let mut runner = FakeRunner::new(temp.path());
    runner.fail = Some("dsymutil");
    let failure = bundle_macos(
        &options(&under_test("plain"), &out),
        &xtask::Secrets::default(),
        &xtask::Interrupt::default(),
        &mut runner,
    )
    .unwrap_err();
    assert_eq!(failure.step, "dsym");
    assert!(!failure.is_refusal());
    assert!(
        failure.reason.contains("dsymutil"),
        "failure reason should name dsymutil: {}",
        failure.reason
    );
    assert!(
        runner.commands.iter().all(|c| c.program != "codesign"),
        "codesign must not run after dsymutil fails: {:?}",
        runner.programs()
    );
    assert_eq!(std::fs::read(previous.join("old")).unwrap(), b"old");
    assert_eq!(
        std::fs::read(previous_dsym.join("old")).unwrap(),
        b"old-dsym"
    );
    assert_eq!(entries(&out), ["Lab.app", "Lab.app.dSYM"]);
}

#[test]
fn dsymutil_exiting_zero_without_writing_dsym_fails_at_dsym() {
    struct NoopDsymRunner {
        inner: FakeRunner,
        saw_codesign: bool,
    }
    impl xtask::Runner for NoopDsymRunner {
        fn run(&mut self, command: &mut std::process::Command) -> Result<(), String> {
            let program = Path::new(command.get_program())
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if program == "dsymutil" {
                return Ok(());
            }
            if program == "codesign" {
                self.saw_codesign = true;
            }
            self.inner.run(command)
        }
        fn output(&mut self, command: &mut std::process::Command) -> Result<Vec<u8>, String> {
            self.inner.output(command)
        }
        fn report(
            &mut self,
            command: &mut std::process::Command,
        ) -> Result<(bool, Vec<u8>), String> {
            self.inner.report(command)
        }
        fn input(
            &mut self,
            command: &mut std::process::Command,
            input: &[u8],
        ) -> Result<Vec<u8>, String> {
            self.inner.input(command, input)
        }
        fn capture(
            &mut self,
            command: &mut std::process::Command,
        ) -> Result<xtask::Captured, String> {
            self.inner.capture(command)
        }
    }

    let temp = tempdir();
    let out = temp.path().join("out");
    let previous = out.join("Lab.app");
    let previous_dsym = out.join("Lab.app.dSYM");
    std::fs::create_dir_all(&previous).unwrap();
    std::fs::write(previous.join("old"), b"old").unwrap();
    std::fs::create_dir_all(&previous_dsym).unwrap();
    std::fs::write(previous_dsym.join("old"), b"old-dsym").unwrap();

    let mut runner = NoopDsymRunner {
        inner: FakeRunner::new(temp.path()),
        saw_codesign: false,
    };
    let failure = bundle_macos(
        &options(&under_test("plain"), &out),
        &xtask::Secrets::default(),
        &xtask::Interrupt::default(),
        &mut runner,
    )
    .unwrap_err();
    assert_eq!(failure.step, "dsym");
    assert!(!failure.is_refusal());
    assert!(
        !runner.saw_codesign,
        "codesign must not run when dsymutil wrote no .dSYM directory"
    );
    assert_eq!(std::fs::read(previous.join("old")).unwrap(), b"old");
    assert_eq!(
        std::fs::read(previous_dsym.join("old")).unwrap(),
        b"old-dsym"
    );
    assert_eq!(entries(&out), ["Lab.app", "Lab.app.dSYM"]);
}

#[test]
fn failure_in_zip_or_dmg_leaves_previous_app_and_dsym_alone() {
    for fail_program in ["ditto", "hdiutil"] {
        let temp = tempdir();
        let cfg_dir = temp.path().join("cfg");
        std::fs::create_dir(&cfg_dir).unwrap();
        let config = config_in(&cfg_dir, "Lab", "0.1.0", "test.yard.fail", "yardfail");
        let text = std::fs::read_to_string(&config).unwrap() + "[release.macos]\ndmg = true\n";
        std::fs::write(&config, text).unwrap();
        let out = temp.path().join("out");
        let previous = out.join("Lab.app");
        let previous_dsym = out.join("Lab.app.dSYM");
        std::fs::create_dir_all(&previous).unwrap();
        std::fs::write(previous.join("old"), b"old").unwrap();
        std::fs::create_dir_all(&previous_dsym).unwrap();
        std::fs::write(previous_dsym.join("old"), b"old-dsym").unwrap();

        let mut runner = FakeRunner::new(temp.path());
        runner.fail = Some(fail_program);
        let failure = bundle_macos(
            &MacosArgs {
                zip: true,
                ..options(&config, &out)
            },
            &xtask::Secrets::default(),
            &xtask::Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        let expected_step = if fail_program == "ditto" {
            "zip"
        } else {
            "dmg"
        };
        assert_eq!(failure.step, expected_step);
        assert_eq!(std::fs::read(previous.join("old")).unwrap(), b"old");
        assert_eq!(
            std::fs::read(previous_dsym.join("old")).unwrap(),
            b"old-dsym"
        );
        assert_eq!(entries(&out), ["Lab.app", "Lab.app.dSYM"]);
    }
}

#[test]
fn interrupt_before_dsym_stops_without_running_dsymutil_or_publishing() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let previous = out.join("Lab.app");
    let previous_dsym = out.join("Lab.app.dSYM");
    std::fs::create_dir_all(&previous).unwrap();
    std::fs::write(previous.join("old"), b"old").unwrap();
    std::fs::create_dir_all(&previous_dsym).unwrap();
    std::fs::write(previous_dsym.join("old"), b"old-dsym").unwrap();

    let interrupt = xtask::Interrupt::default();
    let signal = interrupt.clone();
    let mut runner = FakeRunner::new(temp.path());
    runner.on_command = Some(Box::new(move |command| {
        if command.program == "plutil" {
            signal.set();
        }
    }));
    let failure = bundle_macos(
        &options(&under_test("plain"), &out),
        &xtask::Secrets::default(),
        &interrupt,
        &mut runner,
    )
    .unwrap_err();
    assert_eq!(
        (failure.step, failure.reason.as_str()),
        ("dsym", "interrupted")
    );
    assert_eq!(interrupt.exit_code(), 130);
    assert!(
        runner
            .commands
            .iter()
            .all(|command| command.program != "dsymutil" && command.program != "codesign"),
        "interrupt before dsym must run neither dsymutil nor codesign: {:?}",
        runner.programs()
    );
    assert_eq!(std::fs::read(previous.join("old")).unwrap(), b"old");
    assert_eq!(
        std::fs::read(previous_dsym.join("old")).unwrap(),
        b"old-dsym"
    );
    assert_eq!(entries(&out), ["Lab.app", "Lab.app.dSYM"]);
}
