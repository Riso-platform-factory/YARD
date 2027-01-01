#![cfg(feature = "dev")]
//! `bundle_windows` runs inside the group `bundle-windows{config, dev, format}`: a
//! `debug` line per step, the signing steps included, a refusal at `info` and
//! never an `ERROR`, a failed step at `error`, and never a secret.

#[allow(dead_code)]
mod support;

use support::{FakeRunner, base64, tempdir, under_test};

/// The fake `.pfx` and its password, which no log line may hold.
const CERTIFICATE: &[u8] = b"pfx bytes hunter2";
const PASSWORD: &str = "password hunter2";
use support::capture::Record;
use tracing::Level;
use xtask::{Interrupt, WindowsArgs, WindowsHost, WindowsSecrets, bundle_windows};

fn host(temp: &std::path::Path, system: &str) -> WindowsHost {
    let inno = temp.join("inno");
    std::fs::create_dir_all(&inno).unwrap();
    std::fs::write(inno.join("ISCC.exe"), b"").unwrap();
    let root = temp.join("Windows");
    std::fs::create_dir_all(root.join("System32")).unwrap();
    for tool in ["tar.exe", "certutil.exe"] {
        std::fs::write(root.join("System32").join(tool), b"").unwrap();
    }
    let powershell = root.join("System32/WindowsPowerShell/v1.0");
    std::fs::create_dir_all(&powershell).unwrap();
    std::fs::write(powershell.join("powershell.exe"), b"").unwrap();
    std::fs::write(inno.join("signtool.exe"), b"").unwrap();
    WindowsHost {
        system: system.into(),
        path: Some(inno.into_os_string()),
        program_files_x86: None,
        system_root: Some(root.into_os_string()),
        xtask: Some(temp.join("xtask.exe")),
    }
}

fn runner_with_pdb(temp: &std::path::Path) -> FakeRunner {
    let mut runner = FakeRunner::new(temp);
    let release = runner.target_dir.join("release");
    std::fs::create_dir_all(&release).unwrap();
    let pdb = release.join("yard.pdb");
    std::fs::write(&pdb, b"pdb bytes").unwrap();
    runner.pdb = Some(pdb);
    runner
}

#[test]
fn bundling_runs_inside_the_bundle_windows_group() {
    let temp = tempdir();
    let config = under_test("plain");
    let options = WindowsArgs {
        config: Some(config.clone()),
        out: Some(temp.path().join("out")),
        ..WindowsArgs::default()
    };
    let refused = WindowsArgs {
        env: vec!["YARD_HOME=C:\\temp".into()],
        ..options.clone()
    };
    let dev = WindowsArgs {
        config: Some(under_test("other")),
        dev: true,
        ..options.clone()
    };
    let signed = WindowsArgs {
        config: Some(under_test("signed")),
        ..options.clone()
    };
    let windows = host(temp.path(), "windows");
    let secrets = WindowsSecrets {
        certificate: Some(base64(CERTIFICATE)),
        certificate_password: Some(PASSWORD.into()),
    };
    let ((), records) = support::capture::capture(|| {
        let interrupt = Interrupt::default();
        bundle_windows(
            &options,
            &windows,
            &WindowsSecrets::default(),
            &interrupt,
            &mut runner_with_pdb(temp.path()),
        )
        .unwrap();
        bundle_windows(
            &refused,
            &windows,
            &WindowsSecrets::default(),
            &interrupt,
            &mut runner_with_pdb(temp.path()),
        )
        .unwrap_err();
        let mut failing = runner_with_pdb(temp.path());
        failing.fail = Some("ISCC");
        bundle_windows(
            &options,
            &windows,
            &WindowsSecrets::default(),
            &interrupt,
            &mut failing,
        )
        .unwrap_err();
        bundle_windows(
            &dev,
            &windows,
            &WindowsSecrets::default(),
            &interrupt,
            &mut runner_with_pdb(temp.path()),
        )
        .unwrap();
        bundle_windows(
            &options,
            &host(temp.path(), "macos"),
            &WindowsSecrets::default(),
            &interrupt,
            &mut runner_with_pdb(temp.path()),
        )
        .unwrap_err();
        bundle_windows(
            &signed,
            &windows,
            &secrets,
            &interrupt,
            &mut runner_with_pdb(temp.path()),
        )
        .unwrap();
        let mut wrong_password = runner_with_pdb(temp.path());
        wrong_password.fail_containing = Some("X509Certificate2Collection");
        bundle_windows(&signed, &windows, &secrets, &interrupt, &mut wrong_password).unwrap_err();
        // The sign helper run without what `bundle windows` gives it.
        xtask::sign_windows_file(
            &temp.path().join("setup.exe"),
            &|_| None,
            &mut FakeRunner::new(temp.path()),
        )
        .unwrap_err();
    });

    let groups: Vec<(tracing::span::Id, Vec<(String, String)>)> = records
        .iter()
        .filter_map(|record| match record {
            Record::Group {
                id, name, fields, ..
            } if *name == "bundle-windows" => Some((id.clone(), fields.clone())),
            _ => None,
        })
        .collect();
    let field = |key: &str, value: &str| (key.to_owned(), value.to_owned());
    let plain = config.display().to_string();
    let other = under_test("other").display().to_string();
    let signed = under_test("signed").display().to_string();
    assert_eq!(
        groups
            .iter()
            .map(|(_, fields)| fields.clone())
            .collect::<Vec<_>>(),
        [
            vec![
                field("config", &plain),
                field("dev", "false"),
                field("format", "inno"),
            ],
            vec![
                field("config", &plain),
                field("dev", "false"),
                field("format", "inno"),
            ],
            vec![
                field("config", &plain),
                field("dev", "false"),
                field("format", "inno"),
            ],
            vec![
                field("config", &other),
                field("dev", "true"),
                field("format", "inno"),
            ],
            vec![
                field("config", &plain),
                field("dev", "false"),
                field("format", "inno"),
            ],
            vec![
                field("config", &signed),
                field("dev", "false"),
                field("format", "inno"),
            ],
            vec![
                field("config", &signed),
                field("dev", "false"),
                field("format", "inno"),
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

    for run in [0, 3, 5] {
        let bundled = lines_in(&groups[run].0);
        let steps: Vec<&str> = bundled
            .iter()
            .filter(|(level, _)| *level == Level::DEBUG)
            .map(|(_, message)| message.as_str())
            .collect();
        for step in [
            "arguments",
            "config",
            "tools",
            "inno setup",
            "stages",
            "build",
            "built",
            "icon",
            "bundle",
            "installer",
            "zip",
            "publish",
            "zipped",
        ] {
            assert!(
                steps.contains(&step),
                "a debug line for {step}: {bundled:?}"
            );
        }
        let others: Vec<&(Level, String)> = bundled
            .iter()
            .filter(|(level, _)| *level != Level::DEBUG)
            .collect();
        assert!(
            others.is_empty(),
            "a run that succeeds logs only steps, and no warning: {bundled:?}"
        );
        let signing = [
            "secrets",
            "certificate",
            "certificate file written",
            "signing certificate read",
            "sign-app",
            "signature checked",
            "sign-installer",
            "certificate file removed",
        ];
        for step in signing {
            assert_eq!(
                steps.contains(&step),
                run == 5 || step == "secrets",
                "{step} in run {run}: {bundled:?}"
            );
        }
    }

    let signed_run = lines_in(&groups[5].0);
    let at = |message: &str| {
        signed_run
            .iter()
            .position(|(_, line)| line == message)
            .unwrap_or_else(|| panic!("{message}: {signed_run:?}"))
    };
    assert!(
        at("certificate file removed") < at("publish"),
        "the .pfx is gone before publishing: {signed_run:?}"
    );

    let import_failure = lines_in(&groups[6].0);
    assert_eq!(
        import_failure
            .iter()
            .filter(|(level, _)| *level == Level::ERROR)
            .map(|(_, message)| message.as_str())
            .collect::<Vec<_>>(),
        [
            "failed at certificate: could not read WINDOWS_CERTIFICATE with WINDOWS_CERTIFICATE_PASSWORD: System.Security.Cryptography.CryptographicException"
        ],
        "a bad certificate or password is an ERROR that names no secret: {import_failure:?}"
    );

    let helper: Vec<tracing::span::Id> = records
        .iter()
        .filter_map(|record| match record {
            Record::Group { id, name, .. } if *name == "sign-windows-file" => Some(id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(helper.len(), 1, "one helper group");
    assert_eq!(
        lines_in(&helper[0]),
        [(
            Level::INFO,
            "refused: XTASK_SIGN_THUMBPRINT is not set: sign-windows-file runs only from bundle windows"
                .to_owned()
        )],
        "a helper without its context is an expected refusal, never an ERROR"
    );

    let values = support::capture::text(&records)
        .lines()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    for secret in [
        PASSWORD.to_owned(),
        base64(CERTIFICATE),
        "hunter2".to_owned(),
    ] {
        assert!(
            !values.iter().any(|value| value.contains(&secret)),
            "no secret is logged: {values:?}"
        );
    }

    let refusal = lines_in(&groups[1].0);
    assert!(
        refusal.iter().any(|(level, message)| *level == Level::INFO
            && message
                == "refused: --env: a Windows review bundle cannot carry environment values, since a shortcut and a URL command cannot set them"),
        "a refusal is an info line with the reason: {refusal:?}"
    );
    assert!(
        !refusal.iter().any(|(level, _)| *level == Level::ERROR),
        "a refusal is never an ERROR: {refusal:?}"
    );

    let failure = lines_in(&groups[2].0);
    assert!(
        failure.iter().any(|(level, message)| *level == Level::ERROR
            && message == "failed at installer: ISCC exited with exit status: 1; Inno Setup printed why above"),
        "a failed step is an ERROR with the reason: {failure:?}"
    );

    let other_system = lines_in(&groups[4].0);
    assert_eq!(
        other_system,
        [
            (Level::DEBUG, "arguments".to_owned()),
            (
                Level::INFO,
                "refused: bundle windows runs only on Windows, and this system is macos".to_owned()
            ),
        ],
        "another system is refused at the start"
    );
}
