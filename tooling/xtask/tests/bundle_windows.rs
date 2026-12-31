#![cfg(feature = "dev")]
//! `bundle windows` lays out the installer's files and the zip from each
//! config under test, on any system, with the commands it would run recorded
//! instead of run, and a fake Inno Setup compiler: the staged files, every
//! line of the `.iss` against the config, the mutex the app creates, the
//! registry keys, a review bundle that runs `dev`, and the icon's sizes; and
//! what breaks a rule is refused before anything runs.

#[allow(dead_code)]
mod support;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use support::{DIGEST, FakeRunner, config_in, tempdir, under_test};
use xtask::{
    Failure, Interrupt, WindowsArgs, WindowsBundled, WindowsHost, WindowsSecrets, bundle_windows,
};

fn options(config: &Path, out: &Path) -> WindowsArgs {
    WindowsArgs {
        config: Some(config.to_owned()),
        out: Some(out.to_owned()),
        ..WindowsArgs::default()
    }
}

/// A Windows host whose `PATH` is a folder of `temp` holding a fake
/// `ISCC.exe`, and whose `%SystemRoot%` is a folder of `temp` holding fake
/// `System32\tar.exe` and `System32\certutil.exe`.
fn host(temp: &Path) -> WindowsHost {
    let inno = temp.join("inno");
    std::fs::create_dir_all(&inno).unwrap();
    std::fs::write(inno.join("ISCC.exe"), b"").unwrap();
    let root = temp.join("Windows");
    std::fs::create_dir_all(root.join("System32")).unwrap();
    for tool in ["tar.exe", "certutil.exe"] {
        std::fs::write(root.join("System32").join(tool), b"").unwrap();
    }
    WindowsHost {
        system: "windows".into(),
        path: Some(inno.into_os_string()),
        program_files_x86: None,
        system_root: Some(root.into_os_string()),
        xtask: None,
    }
}

/// The fake tools of [`host`].
fn tool(temp: &Path, name: &str) -> PathBuf {
    match name {
        "ISCC" => temp.join("inno").join("ISCC.exe"),
        name => temp.join("Windows/System32").join(format!("{name}.exe")),
    }
}

fn bundle(
    options: &WindowsArgs,
    temp: &Path,
    runner: &mut FakeRunner,
) -> Result<WindowsBundled, Failure> {
    bundle_windows(
        options,
        &host(temp),
        &WindowsSecrets::default(),
        &Interrupt::default(),
        runner,
    )
}

fn entries(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Every file below `folder`, relative to it, with `/` between the parts.
fn files(folder: &Path) -> Vec<String> {
    fn walk(root: &Path, folder: &Path, files: &mut Vec<String>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, files);
            } else {
                files.push(
                    path.strip_prefix(root)
                        .unwrap()
                        .display()
                        .to_string()
                        .replace('\\', "/"),
                );
            }
        }
    }
    let mut files = Vec::new();
    walk(folder, folder, &mut files);
    files.sort();
    files
}

/// What the staging folder held when Inno Setup was run.
#[derive(Debug, Default, Clone)]
struct Staged {
    script: PathBuf,
    files: Vec<String>,
    iss: String,
    ico: Vec<u8>,
    exe: Vec<u8>,
    notice: Option<String>,
    fonts_notice: Option<String>,
    lilex_ofl: Option<String>,
    lucide_notice: Option<String>,
}

/// Keeps what the staging folder holds as `ISCC` starts.
fn watch_staging(runner: &mut FakeRunner, name: &str) -> Arc<Mutex<Staged>> {
    let staged = Arc::new(Mutex::new(Staged::default()));
    let seen = staged.clone();
    let name = name.to_owned();
    runner.on_command = Some(Box::new(move |command| {
        if command.program == "ISCC" && command.args[0] == "/Q" {
            let script = PathBuf::from(command.args.last().unwrap());
            let folder = script.parent().unwrap();
            let payload_app = folder.join("payload").join(&name);
            *seen.lock().unwrap() = Staged {
                files: files(folder),
                notice: support::vscode_notice_in(&payload_app),
                fonts_notice: support::fonts_notice_in(&payload_app),
                lilex_ofl: support::lilex_ofl_in(&payload_app),
                lucide_notice: support::lucide_notice_in(&payload_app),
                iss: std::fs::read_to_string(&script).unwrap(),
                ico: std::fs::read(folder.join(format!("{name}.ico"))).unwrap(),
                exe: std::fs::read(payload_app.join(format!("{name}.exe"))).unwrap(),
                script,
            };
        }
    }));
    staged
}

/// The sizes of an ICO's frames, read from its directory.
fn ico_sizes(ico: &[u8]) -> Vec<(u32, u32)> {
    assert_eq!(&ico[..4], [0, 0, 1, 0], "an icon file");
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    (0..count)
        .map(|index| {
            let entry = &ico[6 + index * 16..];
            let side = |byte: u8| if byte == 0 { 256 } else { byte as u32 };
            (side(entry[0]), side(entry[1]))
        })
        .collect()
}

/// The `.iss` lines a config gives, with or without `--dev`.
fn expected_lines(
    name: &str,
    version: &str,
    identifier: &str,
    scheme: &str,
    dev: bool,
) -> Vec<String> {
    let arch = std::env::consts::ARCH;
    let (parameters, run_parameters, argument) = if dev {
        ("; Parameters: \"dev\"", "Parameters: \"dev\"; ", "dev ")
    } else {
        ("", "", "")
    };
    let mut lines = vec![
        "#if VER < EncodeVer(6,3,0)".to_owned(),
        "#pragma error \"bundle windows needs Inno Setup 6.3 or later, and this is Inno Setup \" + DecodeVer(VER)".to_owned(),
        "#endif".to_owned(),
        "[Setup]".to_owned(),
        format!("AppId={identifier}"),
        format!("AppName={name}"),
        format!("AppVersion={version}"),
        format!("AppVerName={name} {version}"),
        format!("DefaultDirName={{localappdata}}\\Programs\\{name}"),
        format!("DefaultGroupName={name}"),
        "DisableProgramGroupPage=yes".to_owned(),
        "PrivilegesRequired=lowest".to_owned(),
        "OutputDir=.".to_owned(),
        format!("OutputBaseFilename={name}-{version}-{arch}-setup"),
        format!("SetupIconFile={name}.ico"),
        format!("UninstallDisplayIcon={{app}}\\{name}.exe"),
        format!("AppMutex={identifier}-instance"),
        "CloseApplications=yes".to_owned(),
        "Compression=lzma2".to_owned(),
        "SolidCompression=yes".to_owned(),
        "WizardStyle=modern".to_owned(),
        "[Files]".to_owned(),
        format!(
            "Source: \"payload\\{name}\\{name}.exe\"; DestDir: \"{{app}}\"; Flags: ignoreversion"
        ),
        "[Icons]".to_owned(),
        format!(
            "Name: \"{{userprograms}}\\{name}\"; Filename: \"{{app}}\\{name}.exe\"; AppUserModelID: \"{identifier}\"{parameters}"
        ),
        "[Registry]".to_owned(),
        format!(
            "Root: HKCU; Subkey: \"Software\\Classes\\{scheme}\"; ValueType: none; Flags: uninsdeletekeyifempty"
        ),
        format!(
            "Root: HKCU; Subkey: \"Software\\Classes\\{scheme}\"; ValueType: string; ValueName: \"\"; ValueData: \"URL:{name}\"; Flags: uninsdeletevalue"
        ),
        format!(
            "Root: HKCU; Subkey: \"Software\\Classes\\{scheme}\"; ValueType: string; ValueName: \"URL Protocol\"; ValueData: \"\"; Flags: uninsdeletevalue"
        ),
        format!(
            "Root: HKCU; Subkey: \"Software\\Classes\\{scheme}\\DefaultIcon\"; ValueType: none; Flags: uninsdeletekeyifempty"
        ),
        format!(
            "Root: HKCU; Subkey: \"Software\\Classes\\{scheme}\\DefaultIcon\"; ValueType: string; ValueName: \"\"; ValueData: \"\"\"{{app}}\\{name}.exe\"\",0\"; Flags: uninsdeletevalue"
        ),
        format!(
            "Root: HKCU; Subkey: \"Software\\Classes\\{scheme}\\shell\"; ValueType: none; Flags: uninsdeletekeyifempty"
        ),
        format!(
            "Root: HKCU; Subkey: \"Software\\Classes\\{scheme}\\shell\\open\"; ValueType: none; Flags: uninsdeletekeyifempty"
        ),
        format!(
            "Root: HKCU; Subkey: \"Software\\Classes\\{scheme}\\shell\\open\\command\"; ValueType: none; Flags: uninsdeletekeyifempty"
        ),
        format!(
            "Root: HKCU; Subkey: \"Software\\Classes\\{scheme}\\shell\\open\\command\"; ValueType: string; ValueName: \"\"; ValueData: \"\"\"{{app}}\\{name}.exe\"\" {argument}\"\"%1\"\"\"; Flags: uninsdeletevalue"
        ),
        format!(
            "Root: HKCU; Subkey: \"Software\\Microsoft\\Windows\\CurrentVersion\\Run\"; ValueType: none; ValueName: \"{identifier}\"; Flags: dontcreatekey uninsdeletevalue"
        ),
        "[Run]".to_owned(),
        format!(
            "Filename: \"{{app}}\\{name}.exe\"; {run_parameters}Description: \"Launch {name}\"; Flags: nowait postinstall skipifsilent"
        ),
    ];
    let architecture = match arch {
        "x86_64" => Some("x64compatible"),
        "aarch64" => Some("arm64"),
        _ => None,
    };
    if let Some(architecture) = architecture {
        lines.push(format!("ArchitecturesAllowed={architecture}"));
        lines.push(format!("ArchitecturesInstallIn64BitMode={architecture}"));
    }
    lines
}

/// The lines of an `.iss` that are neither comments nor empty, sorted.
fn settings(iss: &str) -> Vec<String> {
    let mut lines: Vec<String> = iss
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with(';'))
        .map(str::to_owned)
        .collect();
    lines.sort();
    lines
}

fn sorted(mut lines: Vec<String>) -> Vec<String> {
    lines.sort();
    lines
}

#[test]
fn each_config_lays_out_its_installer_and_zip() {
    let arch = std::env::consts::ARCH;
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
        let staged = watch_staging(&mut runner, name);
        let bundled = bundle(&options(&config, &out), temp.path(), &mut runner).unwrap();

        let setup = format!("{name}-{version}-{arch}-setup.exe");
        let zip = format!("{name}-{version}-windows-{arch}.zip");
        assert_eq!(
            bundled,
            WindowsBundled {
                installer: (out.join(&setup), DIGEST.to_owned()),
                zip: (out.join(&zip), DIGEST.to_owned()),
                symbols: None,
            }
        );
        assert_eq!(
            entries(&out),
            sorted(vec![setup.clone(), zip.clone()]),
            "{folder}: only the installer and the zip stay"
        );
        assert_eq!(std::fs::read(out.join(&setup)).unwrap(), b"setup");

        let staged = staged.lock().unwrap().clone();
        let notice = staged
            .notice
            .as_ref()
            .expect("the Windows payload contains the original VS Code MIT notice");
        let fonts_notice = staged
            .fonts_notice
            .as_ref()
            .expect("the Windows payload contains the fonts NOTICE with the Lilex entry");
        let lilex_ofl = staged
            .lilex_ofl
            .as_ref()
            .expect("the Windows payload contains the Lilex OFL licence");
        let lucide_notice = staged
            .lucide_notice
            .as_ref()
            .expect("the Windows payload contains Lucide-NOTICE");
        let mut script_without_notices = staged.iss.clone();
        for (label, file) in [
            ("VS Code notice", notice),
            ("fonts NOTICE", fonts_notice),
            ("Lilex OFL licence", lilex_ofl),
            ("Lucide NOTICE", lucide_notice),
        ] {
            let source_prefix = format!("Source: \"payload\\{name}\\{file}\"");
            let entry = staged
                .iss
                .lines()
                .find(|line| line.starts_with(&source_prefix))
                .unwrap_or_else(|| {
                    panic!("Inno Setup must install the {label} ({file}) from the staged payload")
                });
            assert!(entry.contains("DestDir: \"{app}\""), "{entry}");
            script_without_notices = script_without_notices.replace(&format!("{entry}\n"), "");
        }
        if folder == "plain" {
            let expected = include_str!("configs/no_file_types/Lab.iss")
                .replace("\r\n", "\n")
                .replace(
                    "Lab-0.1.0-aarch64-setup",
                    &format!("Lab-0.1.0-{arch}-setup"),
                );
            let expected = match arch {
                "aarch64" => expected,
                "x86_64" => expected.replace("=arm64", "=x64compatible"),
                _ => expected.replace(
                    "ArchitecturesAllowed=arm64\nArchitecturesInstallIn64BitMode=arm64\n",
                    "",
                ),
            };
            assert_eq!(script_without_notices.as_bytes(), expected.as_bytes());
        }

        assert_eq!(
            staged.files,
            sorted(vec![
                format!("{name}.ico"),
                format!("{name}.iss"),
                format!("payload/{name}/{name}.exe"),
                format!("payload/{name}/{notice}"),
                format!("payload/{name}/{fonts_notice}"),
                format!("payload/{name}/{lilex_ofl}"),
                format!("payload/{name}/{lucide_notice}"),
            ]),
            "{folder}: the staged files"
        );
        assert_eq!(
            staged.exe, b"the yard binary",
            "{folder}: the app is the reported binary"
        );
        assert_eq!(
            settings(&script_without_notices),
            sorted(expected_lines(name, version, identifier, scheme, false)),
            "{folder}: every line of the .iss:\n{}",
            staged.iss
        );
        assert!(
            staged
                .iss
                .lines()
                .any(|line| line == format!("AppMutex={}", yard_product::instance_name(identifier))),
            "{folder}: the installer names the app's mutex"
        );
        assert_eq!(
            ico_sizes(&staged.ico),
            [16, 24, 32, 48, 64, 256].map(|size| (size, size)),
            "{folder}: the installer's icon"
        );

        assert_eq!(
            runner.programs(),
            [
                "cargo", "cargo", "cargo", "ISCC", "certutil", "tar", "certutil"
            ],
            "{folder}: the commands in order"
        );
        for (index, name) in [(3, "ISCC"), (4, "certutil"), (5, "tar"), (6, "certutil")] {
            assert_eq!(
                runner.commands[index].path,
                tool(temp.path(), name),
                "{folder}: {name} by its full path"
            );
        }
        let metadata = &runner.commands[0];
        assert_eq!(
            metadata.args,
            ["metadata", "--no-deps", "--format-version", "1"]
        );
        let stages = &runner.commands[1];
        assert_eq!(stages.args, ["test", "-p", "yard", "--test", "stages"]);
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
        let set: Vec<(&str, &str)> = build
            .envs
            .iter()
            .filter_map(|(key, value)| Some((key.as_str(), value.as_deref()?)))
            .collect();
        assert_eq!(set, [("PRODUCT_CONFIG", config.to_str().unwrap())]);
        assert!(
            build
                .envs
                .iter()
                .any(|(key, value)| key == "WINDOWS_CERTIFICATE" && value.is_none()),
            "{folder}: no secret reaches cargo"
        );

        let iscc = &runner.commands[3];
        let staging = staged.script.parent().unwrap();
        assert_eq!(
            iscc.args,
            ["/Q".to_owned(), staged.script.display().to_string()]
        );
        assert_eq!(staged.script, staging.join(format!("{name}.iss")));
        assert_eq!(
            staging.parent(),
            Some(out.as_path()),
            "{folder}: staged inside out"
        );
        assert_eq!(
            runner.commands[4].args,
            [
                "-hashfile".to_owned(),
                staging.join(&setup).display().to_string(),
                "SHA256".to_owned()
            ]
        );
        let tar = &runner.commands[5];
        assert_eq!(
            tar.args,
            [
                "-a".to_owned(),
                "-c".to_owned(),
                "-f".to_owned(),
                staging.join("release.zip").display().to_string(),
                "-C".to_owned(),
                staging.join("payload").display().to_string(),
                name.to_owned(),
            ],
            "{folder}: the zip holds <Name>/<Name>.exe"
        );
    }
}

#[test]
fn a_dev_bundle_runs_dev_from_its_shortcut_and_its_url_command() {
    let temp = tempdir();
    let mut runner = FakeRunner::new(temp.path());
    let staged = watch_staging(&mut runner, "Other Lab");
    let options = WindowsArgs {
        dev: true,
        ..options(&under_test("other"), &temp.path().join("out"))
    };
    bundle(&options, temp.path(), &mut runner).unwrap();
    let staged = staged.lock().unwrap();
    let notice = staged
        .notice
        .as_ref()
        .expect("the Windows dev payload contains the original VS Code MIT notice");
    let fonts_notice = staged
        .fonts_notice
        .as_ref()
        .expect("the Windows dev payload contains the fonts NOTICE with the Lilex entry");
    let lilex_ofl = staged
        .lilex_ofl
        .as_ref()
        .expect("the Windows dev payload contains the Lilex OFL licence");
    let lucide_notice = staged
        .lucide_notice
        .as_ref()
        .expect("the Windows dev payload contains Lucide-NOTICE");
    let mut expected = expected_lines("Other Lab", "1.0.0", "test.yard.other", "yardother", true);
    for file in [notice, fonts_notice, lilex_ofl, lucide_notice] {
        expected.push(format!(
            "Source: \"payload\\Other Lab\\{file}\"; DestDir: \"{{app}}\"; Flags: ignoreversion"
        ));
    }
    let iss = &staged.iss;
    assert_eq!(settings(iss), sorted(expected), "{iss}");
    assert!(
        !runner.commands[2]
            .args
            .iter()
            .any(|arg| arg == "--no-default-features"),
        "a review bundle builds with dev"
    );
}

#[test]
fn names_that_staging_uses_itself_do_not_collide() {
    for name in ["release.zip", "previous-0", "payload", "unpublished-0"] {
        let temp = tempdir();
        let config = config_in(
            temp.path(),
            name,
            "0.1.0",
            "test.yard.collide",
            "yardcollide",
        );
        let out = temp.path().join("out");
        let mut runner = FakeRunner::new(temp.path());
        let bundled = bundle(&options(&config, &out), temp.path(), &mut runner).unwrap();
        assert!(bundled.installer.0.is_file(), "{name}");
        assert!(bundled.zip.0.is_file(), "{name}");
        assert_eq!(
            entries(&out).len(),
            2,
            "{name}: the temporary folder is gone"
        );
    }
}

#[test]
fn certutil_digests_in_spaced_pairs_are_read() {
    let temp = tempdir();
    let mut runner = FakeRunner::new(temp.path());
    runner.certutil_spaced = true;
    let bundled = bundle(
        &options(&under_test("plain"), &temp.path().join("out")),
        temp.path(),
        &mut runner,
    )
    .unwrap();
    assert_eq!(bundled.installer.1, DIGEST);
    assert_eq!(bundled.zip.1, DIGEST);
}

#[test]
fn inno_setup_is_found_in_program_files_when_not_on_path() {
    let temp = tempdir();
    let program_files = temp.path().join("Program Files (x86)");
    let inno = program_files.join("Inno Setup 6");
    std::fs::create_dir_all(&inno).unwrap();
    std::fs::write(inno.join("ISCC.exe"), b"").unwrap();
    let host = WindowsHost {
        system: "windows".into(),
        path: Some(temp.path().join("empty").into_os_string()),
        program_files_x86: Some(program_files.into_os_string()),
        ..host(temp.path())
    };
    let mut runner = FakeRunner::new(temp.path());
    bundle_windows(
        &options(&under_test("plain"), &temp.path().join("out")),
        &host,
        &WindowsSecrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();
    assert_eq!(runner.commands[3].path, inno.join("ISCC.exe"));
}

#[test]
fn inno_setup_on_path_comes_first() {
    let temp = tempdir();
    let program_files = temp.path().join("Program Files (x86)");
    let inno = program_files.join("Inno Setup 6");
    std::fs::create_dir_all(&inno).unwrap();
    std::fs::write(inno.join("ISCC.exe"), b"").unwrap();
    let host = WindowsHost {
        program_files_x86: Some(program_files.into_os_string()),
        ..host(temp.path())
    };
    let mut runner = FakeRunner::new(temp.path());
    bundle_windows(
        &options(&under_test("plain"), &temp.path().join("out")),
        &host,
        &WindowsSecrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();
    assert_eq!(runner.commands[3].path, tool(temp.path(), "ISCC"));
}

#[test]
fn the_script_refuses_an_inno_setup_older_than_6_3() {
    let temp = tempdir();
    let mut runner = FakeRunner::new(temp.path());
    let staged = watch_staging(&mut runner, "Lab");
    bundle(
        &options(&under_test("plain"), &temp.path().join("out")),
        temp.path(),
        &mut runner,
    )
    .unwrap();
    let iss = staged.lock().unwrap().iss.clone();
    let check: Vec<&str> = iss
        .lines()
        .skip_while(|line| !line.starts_with('#'))
        .take(3)
        .collect();
    assert_eq!(
        check,
        [
            "#if VER < EncodeVer(6,3,0)",
            "#pragma error \"bundle windows needs Inno Setup 6.3 or later, and this is Inno Setup \" + DecodeVer(VER)",
            "#endif",
        ],
        "checked by the preprocessor before any section:\n{iss}"
    );
    assert!(
        iss.find("#endif").unwrap() < iss.find("[Setup]").unwrap(),
        "{iss}"
    );
}

#[test]
fn a_failed_inno_setup_points_to_its_message() {
    let temp = tempdir();
    let mut runner = FakeRunner::new(temp.path());
    runner.fail = Some("ISCC");
    let failure = bundle(
        &options(&under_test("plain"), &temp.path().join("out")),
        temp.path(),
        &mut runner,
    )
    .unwrap_err();
    assert_eq!(failure.step, "installer");
    assert_eq!(
        failure.reason,
        "ISCC exited with exit status: 1; Inno Setup printed why above"
    );
    assert!(!failure.is_refusal());
}

#[test]
fn windows_own_tools_are_required() {
    for (missing, unset) in [("tar.exe", false), ("certutil.exe", false), ("", true)] {
        let temp = tempdir();
        let mut host = host(temp.path());
        let system32 = temp.path().join("Windows").join("System32");
        if unset {
            host.system_root = None;
        } else {
            std::fs::remove_file(system32.join(missing)).unwrap();
        }
        let mut runner = FakeRunner::new(temp.path());
        let failure = bundle_windows(
            &options(&under_test("plain"), &temp.path().join("out")),
            &host,
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(failure.step, "tools");
        assert_eq!(
            failure.reason,
            if unset {
                "%SystemRoot% is not set, so tar.exe cannot be found".to_owned()
            } else {
                format!(
                    "Windows' {missing} was not found at {}",
                    system32.join(missing).display()
                )
            }
        );
        support::assert_only_metadata(&runner);
    }
}

#[test]
fn no_inno_setup_is_refused_before_building() {
    let temp = tempdir();
    let host = WindowsHost {
        system: "windows".into(),
        path: Some(temp.path().join("empty").into_os_string()),
        program_files_x86: Some(temp.path().join("nowhere").into_os_string()),
        system_root: None,
        xtask: None,
    };
    let mut runner = FakeRunner::new(temp.path());
    let out = temp.path().join("out");
    let failure = bundle_windows(
        &options(&under_test("plain"), &out),
        &host,
        &WindowsSecrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap_err();
    assert_eq!(failure.step, "tools");
    assert_eq!(
        failure.reason,
        "Inno Setup's compiler was not found: ISCC.exe is neither on PATH nor in %ProgramFiles(x86)%\\Inno Setup 6"
    );
    assert!(failure.is_refusal());
    support::assert_only_metadata(&runner);
    assert!(!out.exists());
}

#[cfg(not(windows))]
#[test]
fn another_system_is_refused_at_the_start() {
    let temp = tempdir();
    let mut runner = FakeRunner::new(temp.path());
    let out = temp.path().join("out");
    let failure = bundle_windows(
        &options(&under_test("plain"), &out),
        &WindowsHost::from_env(),
        &WindowsSecrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap_err();
    assert_eq!(failure.step, "arguments");
    assert_eq!(
        failure.reason,
        format!(
            "bundle windows runs only on Windows, and this system is {}",
            std::env::consts::OS
        )
    );
    assert!(failure.is_refusal());
    assert!(runner.commands.is_empty(), "nothing ran");
    assert!(!out.exists());
}

#[test]
fn env_is_refused_with_or_without_dev() {
    let temp = tempdir();
    let out = temp.path().join("out");
    for dev in [false, true] {
        let mut runner = FakeRunner::new(temp.path());
        let options = WindowsArgs {
            dev,
            env: vec!["YARD_HOME=C:\\temp".into()],
            ..options(&under_test("other"), &out)
        };
        let failure = bundle(&options, temp.path(), &mut runner).unwrap_err();
        assert_eq!(
            (failure.step, failure.reason.as_str()),
            (
                "arguments",
                "--env: a Windows review bundle cannot carry environment values, since a shortcut and a URL command cannot set them"
            )
        );
        assert!(failure.is_refusal());
        assert!(runner.commands.is_empty());
        assert!(!out.exists());
    }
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
        let options = WindowsArgs {
            dev: true,
            ..options(&config, &temp.path().join("out"))
        };
        let failure = bundle(&options, temp.path(), &mut runner).unwrap_err();
        assert_eq!(failure.step, "config", "{name}");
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
        let failure = bundle(
            &options(&config, &temp.path().join("out")),
            temp.path(),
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
fn the_name_and_the_version_must_be_windows_file_names() {
    for (name, version, key) in [
        ("Lab: Notes", "0.1.0", "name"),
        ("Lab\\Notes", "0.1.0", "name"),
        ("Lab?", "0.1.0", "name"),
        ("Lab.", "0.1.0", "name"),
        ("Lab ", "0.1.0", "name"),
        (" Lab", "0.1.0", "name"),
        ("con", "0.1.0", "name"),
        ("COM1.notes", "0.1.0", "name"),
        ("COM¹", "0.1.0", "name"),
        ("COM².txt", "0.1.0", "name"),
        ("lpt³.txt", "0.1.0", "name"),
        ("LPT9", "0.1.0", "name"),
        ("CON .txt", "0.1.0", "name"),
        ("nul .x", "0.1.0", "name"),
        ("COM1 .a", "0.1.0", "name"),
        ("Lab", "0.1/0", "version"),
        ("Lab", "0.1*", "version"),
    ] {
        let temp = tempdir();
        let config = config_in(temp.path(), name, version, "test.yard.lab", "yardlab");
        let mut runner = FakeRunner::new(temp.path());
        let failure = bundle(
            &options(&config, &temp.path().join("out")),
            temp.path(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(failure.step, "config", "{name:?} {version:?}");
        assert_eq!(
            failure.reason,
            format!(
                "{}: `{key}` must be a Windows file name: none of < > : \" / \\ | ? * or a control character, no space at either end, no dot at the end, and not a device name such as CON or COM1",
                config.display()
            )
        );
        support::assert_only_metadata(&runner);
    }
}

/// Bundles a config with this name and version, and returns the refusal
/// and the runner that recorded the commands.
fn refused(name: &str, version: &str) -> (PathBuf, Failure, FakeRunner) {
    let temp = tempdir();
    let config = config_in(temp.path(), name, version, "test.yard.lab", "yardlab");
    let mut runner = FakeRunner::new(temp.path());
    let failure = bundle(
        &options(&config, &temp.path().join("out")),
        temp.path(),
        &mut runner,
    )
    .unwrap_err();
    (config, failure, runner)
}

#[test]
fn braces_are_refused_in_the_name_and_the_version() {
    for (name, version, key) in [
        ("Lab {#1}", "0.1.0", "name"),
        ("Lab }", "0.1.0", "name"),
        ("Lab", "0.1.0-{#x}", "version"),
    ] {
        let (config, failure, runner) = refused(name, version);
        assert_eq!(failure.step, "config");
        assert_eq!(
            failure.reason,
            format!(
                "{}: `{key}` must not hold `{{` or `}}` on Windows: Inno Setup's preprocessor and constants would read them",
                config.display()
            )
        );
        support::assert_only_metadata(&runner);
    }
}

#[test]
fn a_name_starting_with_at_or_dash_is_refused() {
    for name in ["@Lab", "-Lab", "--Lab"] {
        let (config, failure, runner) = refused(name, "0.1.0");
        assert_eq!(failure.step, "config");
        assert_eq!(
            failure.reason,
            format!(
                "{}: `name` must not start with `@` or `-` on Windows: tar would read it as an option or an archive to include",
                config.display()
            )
        );
        support::assert_only_metadata(&runner);
    }
}

#[test]
fn a_file_name_longer_than_windows_allows_is_refused() {
    let arch = std::env::consts::ARCH;
    // The symbols folder, `<Name>-0.1.0-windows-<arch>-symbols`, is the longest.
    let suffix = format!("-0.1.0-windows-{arch}-symbols").len();
    let fits = "a".repeat(255 - suffix);
    let temp = tempdir();
    let config = config_in(temp.path(), &fits, "0.1.0", "test.yard.lab", "yardlab");
    bundle(
        &options(&config, &temp.path().join("out")),
        temp.path(),
        &mut FakeRunner::new(temp.path()),
    )
    .unwrap();

    // Counted in UTF-16 units: one `𝄞` is two.
    for name in [format!("{fits}a"), format!("{}𝄞", &fits[1..])] {
        let (config, failure, runner) = refused(&name, "0.1.0");
        assert_eq!(failure.step, "config");
        assert_eq!(
            failure.reason,
            format!(
                "{}: `name` and `version` make the file name {:?}, longer than Windows' 255 characters",
                config.display(),
                format!("{name}-0.1.0-windows-{arch}-symbols")
            )
        );
        support::assert_only_metadata(&runner);
    }
}

#[test]
fn the_identifier_must_fit_app_id() {
    let temp = tempdir();
    let identifier = format!("test.{}", "a".repeat(123));
    assert_eq!(identifier.len(), 128);
    let config = config_in(temp.path(), "Lab", "0.1.0", &identifier, "yardlab");
    let mut runner = FakeRunner::new(temp.path());
    let failure = bundle(
        &options(&config, &temp.path().join("out")),
        temp.path(),
        &mut runner,
    )
    .unwrap_err();
    assert_eq!(failure.step, "config");
    assert_eq!(
        failure.reason,
        format!(
            "{}: `identifier` is the installer's AppId, which Inno Setup limits to 127 characters",
            config.display()
        )
    );
    support::assert_only_metadata(&runner);
}

/// `<out>` holding a previous installer and zip of `plain`, each `old`.
fn previous_package(out: &Path) -> (PathBuf, PathBuf) {
    let arch = std::env::consts::ARCH;
    std::fs::create_dir_all(out).unwrap();
    let setup = out.join(format!("Lab-0.1.0-{arch}-setup.exe"));
    let zip = out.join(format!("Lab-0.1.0-windows-{arch}.zip"));
    std::fs::write(&setup, b"old").unwrap();
    std::fs::write(&zip, b"old").unwrap();
    (setup, zip)
}

#[test]
fn a_new_package_replaces_the_previous_one() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let (setup, zip) = previous_package(&out);
    bundle(
        &options(&under_test("plain"), &out),
        temp.path(),
        &mut FakeRunner::new(temp.path()),
    )
    .unwrap();
    assert_eq!(std::fs::read(&setup).unwrap(), b"setup");
    assert_eq!(std::fs::read(&zip).unwrap(), b"made");
    assert_eq!(entries(&out).len(), 2, "the temporary folder is gone");
}

#[test]
fn a_failed_publish_puts_the_previous_package_back() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let (setup, zip) = previous_package(&out);
    let mut runner = FakeRunner::new(temp.path());
    // The staged zip disappears once it is hashed, so publishing it fails
    // after the new installer was published.
    runner.on_command = Some(Box::new(|command| {
        if command.program == "certutil" && command.args[1].ends_with("release.zip") {
            std::fs::remove_file(&command.args[1]).unwrap();
        }
    }));
    let failure = bundle(
        &options(&under_test("plain"), &out),
        temp.path(),
        &mut runner,
    )
    .unwrap_err();
    assert_eq!(failure.step, "zip");
    assert!(
        failure.reason.starts_with("could not move "),
        "{}",
        failure.reason
    );
    assert_eq!(std::fs::read(&setup).unwrap(), b"old");
    assert_eq!(std::fs::read(&zip).unwrap(), b"old");
    assert_eq!(entries(&out).len(), 2, "the temporary folder is gone");
}

#[test]
fn a_failed_installer_leaves_the_previous_package_alone() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let (setup, zip) = previous_package(&out);
    let mut runner = FakeRunner::new(temp.path());
    runner.fail = Some("ISCC /Q");
    let failure = bundle(
        &options(&under_test("plain"), &out),
        temp.path(),
        &mut runner,
    )
    .unwrap_err();
    assert_eq!(failure.step, "installer");
    assert!(!failure.is_refusal());
    assert_eq!(std::fs::read(&setup).unwrap(), b"old");
    assert_eq!(std::fs::read(&zip).unwrap(), b"old");
    assert_eq!(entries(&out).len(), 2);
}

#[test]
fn a_directory_where_an_output_goes_is_refused_and_kept() {
    let arch = std::env::consts::ARCH;
    for (output, step) in [
        (format!("Lab-0.1.0-{arch}-setup.exe"), "installer"),
        (format!("Lab-0.1.0-windows-{arch}.zip"), "zip"),
    ] {
        let temp = tempdir();
        let out = temp.path().join("out");
        let (setup, zip) = previous_package(&out);
        let directory = out.join(&output);
        std::fs::remove_file(&directory).unwrap();
        std::fs::create_dir_all(directory.join("inside")).unwrap();
        std::fs::write(directory.join("inside/kept"), b"kept").unwrap();
        let failure = bundle(
            &options(&under_test("plain"), &out),
            temp.path(),
            &mut FakeRunner::new(temp.path()),
        )
        .unwrap_err();
        assert_eq!(failure.step, step, "{output}");
        assert_eq!(
            failure.reason,
            format!(
                "{} exists and is not a file; move it away first",
                directory.display()
            )
        );
        assert_eq!(
            std::fs::read(directory.join("inside/kept")).unwrap(),
            b"kept",
            "{output}: the directory is kept"
        );
        for file in [setup.clone(), zip.clone()] {
            if file != directory {
                assert_eq!(
                    std::fs::read(&file).unwrap(),
                    b"old",
                    "nothing was published"
                );
            }
        }
        assert_eq!(entries(&out).len(), 2, "the temporary folder is gone");
    }
}

#[cfg(unix)]
#[test]
fn a_link_to_a_directory_where_an_output_goes_is_refused() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let (_, zip) = previous_package(&out);
    let elsewhere = temp.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("kept"), b"kept").unwrap();
    std::fs::remove_file(&zip).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &zip).unwrap();
    let failure = bundle(
        &options(&under_test("plain"), &out),
        temp.path(),
        &mut FakeRunner::new(temp.path()),
    )
    .unwrap_err();
    assert_eq!(failure.step, "zip");
    assert!(zip.symlink_metadata().unwrap().file_type().is_symlink());
    assert_eq!(std::fs::read(elsewhere.join("kept")).unwrap(), b"kept");
}

#[test]
fn document_progids_offer_open_with_without_changing_the_default() {
    for dev in [false, true] {
        let temp = tempdir();
        let mut runner = FakeRunner::new(temp.path());
        let staged = watch_staging(&mut runner, "Lab");
        let options = WindowsArgs {
            dev,
            ..options(&under_test("file-types"), &temp.path().join("out"))
        };
        bundle(&options, temp.path(), &mut runner).unwrap();
        let staged = staged.lock().unwrap();
        let iss = staged.iss.replace("\r\n", "\n");
        let setup = iss
            .split_once("[Setup]\n")
            .unwrap()
            .1
            .split("\n[")
            .next()
            .unwrap();
        assert!(
            setup.lines().any(|line| line == "ChangesAssociations=yes"),
            "{setup}"
        );
        let registry = iss
            .split_once("[Registry]\n")
            .unwrap()
            .1
            .split("\n[")
            .next()
            .unwrap();
        let rows = |key: &str| -> Vec<&str> {
            let subkey = format!("Subkey: \"Software\\Classes\\{key}\"");
            registry
                .lines()
                .filter(|line| line.contains(&subkey))
                .collect()
        };
        let check = |key: &str, fields: &[&str]| {
            assert!(
                rows(key).iter().any(|line| {
                    line.starts_with("Root: HKCU;")
                        && fields.iter().all(|field| line.contains(field))
                }),
                "no matching row for {key}: {fields:?}\n{registry}"
            );
        };
        let dev = if dev { "dev " } else { "" };
        let command = format!(r#"ValueData: """{{app}}\Lab.exe"" {dev}""%1""""#);
        for (extension, name) in [
            ("labnote", "Lab & Notes"),
            ("ln", "Lab & Notes"),
            ("lab-text", "Lab Text"),
            ("1lab+data", "Lab Data"),
        ] {
            let progid = format!("test.yard.lab.{extension}");
            check(
                &progid,
                &[
                    "ValueType: string",
                    "ValueName: \"\"",
                    &format!("ValueData: \"{name}\""),
                ],
            );
            assert!(
                rows(&progid).iter().any(|line| line
                    .split("; ")
                    .find_map(|part| part.strip_prefix("Flags: "))
                    .is_some_and(|flags| flags
                        .split_whitespace()
                        .any(|flag| flag == "uninsdeletekey"))),
                "expected recursive cleanup for {progid}: {registry}"
            );
            check(
                &format!("{progid}\\DefaultIcon"),
                &[
                    "ValueType: string",
                    "ValueName: \"\"",
                    r#"ValueData: """{app}\Lab.exe"",0""#,
                ],
            );
            check(
                &format!("{progid}\\shell\\open\\command"),
                &["ValueType: string", "ValueName: \"\"", &command],
            );
            let dot = format!(".{extension}");
            let open_with = format!("{dot}\\OpenWithProgids");
            for key in [&dot, &open_with] {
                check(key, &["uninsdeletekeyifempty"]);
            }
            check(
                &open_with,
                &[
                    "ValueType: string",
                    &format!("ValueName: \"{progid}\""),
                    "ValueData: \"\"",
                    "uninsdeletevalue",
                ],
            );
            assert!(
                rows(&dot).iter().all(|line| {
                    line.starts_with("Root: HKCU;")
                        && line.contains("ValueType: none")
                        && !line.contains("ValueData:")
                        && !line.split_whitespace().any(|word| word == "uninsdeletekey")
                }),
                "the installer must not overwrite the default for {dot}: {registry}"
            );
        }
    }
}

#[test]
fn document_names_escape_double_quotes_in_the_registry_value() {
    let temp = tempdir();
    let config = config_in(temp.path(), "Lab", "0.1.0", "test.yard.lab", "yardlab");
    let mut product = std::fs::read_to_string(&config).unwrap();
    product.push_str(
        r#"
[[file_types]]
name = 'Lab "Notes"'
extensions = ["labnote"]
mime_type = "application/x-lab"
"#,
    );
    std::fs::write(&config, product).unwrap();
    let mut runner = FakeRunner::new(temp.path());
    let staged = watch_staging(&mut runner, "Lab");
    bundle(
        &options(&config, &temp.path().join("out")),
        temp.path(),
        &mut runner,
    )
    .unwrap();
    let staged = staged.lock().unwrap();
    assert!(
        staged.iss.lines().any(|line| {
            line.starts_with(r#"Root: HKCU; Subkey: "Software\Classes\test.yard.lab.labnote";"#)
                && line.contains(r#"ValueName: ""; ValueData: "Lab ""Notes""""#)
        }),
        "{}",
        staged.iss
    );
}
