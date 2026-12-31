#![cfg(feature = "dev")]
//! Contract tests for Windows debug symbols surviving packaging (YARD #200,
//! 0b-2):
//! - finds the PDB in Cargo's `compiler-artifact` message for the binary (the
//!   entry of `filenames` ending in `.pdb`), ignoring PDBs from other targets;
//! - publishes `<out>/<Name>-<version>-windows-<arch>-symbols/<pdb-file-name>`
//!   keeping the exact file name the linker recorded (never renamed);
//! - MSIX uses `x86_64` for `<arch>`, Inno+zip uses the same arch as the zip;
//! - keeps every `.pdb` out of the Inno payload/script, the zip, and the MSIX
//!   layout directory;
//! - publishes the symbols folder atomically with the installer and zip (or
//!   the `.msix`), putting back a previous symbols folder on failure;
//! - succeeds with no symbols folder when Cargo reports no PDB.

#[allow(dead_code)]
mod support;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use support::{FakeRunner, tempdir, under_test};
use xtask::{
    Captured, Interrupt, MsixProfile, Runner, WindowsArgs, WindowsFormat, WindowsHost,
    WindowsSecrets, bundle_windows, bundle_windows_msix,
};

fn inno_host(temp: &Path) -> WindowsHost {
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

fn msix_host(temp: &Path) -> WindowsHost {
    let sdk = temp.join("sdk");
    std::fs::create_dir_all(&sdk).unwrap();
    std::fs::write(sdk.join("MakeAppx.exe"), b"").unwrap();
    let root = temp.join("Windows");
    std::fs::create_dir_all(root.join("System32")).unwrap();
    std::fs::write(root.join("System32/certutil.exe"), b"").unwrap();
    WindowsHost {
        system: "windows".into(),
        path: Some(sdk.into_os_string()),
        program_files_x86: None,
        system_root: Some(root.into_os_string()),
        xtask: None,
    }
}

fn write_msix_config(folder: &Path, name: &str, version: &str) -> PathBuf {
    std::fs::create_dir_all(folder).unwrap();
    let image = image::RgbaImage::from_pixel(512, 512, image::Rgba([40, 120, 200, 255]));
    image
        .save_with_format(folder.join("icon.png"), image::ImageFormat::Png)
        .unwrap();
    let path = folder.join("product.toml");
    std::fs::write(
        &path,
        format!(
            "name = {name:?}\n\
             version = {version:?}\n\
             identifier = \"test.yard.syms\"\n\
             url_scheme = \"yardsyms\"\n\
             icon = \"icon.png\"\n\
             \n[release.windows.msix]\n\
             identity_name = \"Test.Yard.Symbols\"\n\
             publisher = \"CN=YardTestSymbols\"\n\
             publisher_display_name = \"Yard Test\"\n"
        ),
    )
    .unwrap();
    path
}

fn sorted<const N: usize>(mut names: [String; N]) -> [String; N] {
    names.sort();
    names
}

fn entries(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn walk_files(root: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        if !dir.is_dir() {
            return;
        }
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(base, &path, out);
            } else {
                out.push(
                    path.strip_prefix(base)
                        .unwrap()
                        .display()
                        .to_string()
                        .replace('\\', "/"),
                );
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

fn plant_pdb(dir: &Path, file_name: &str, bytes: &[u8]) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(file_name);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn inno_args(config: &Path, out: &Path) -> WindowsArgs {
    WindowsArgs {
        config: Some(config.to_owned()),
        out: Some(out.to_owned()),
        ..WindowsArgs::default()
    }
}

fn msix_args(config: &Path, out: &Path) -> WindowsArgs {
    WindowsArgs {
        format: WindowsFormat::Msix,
        msix_profile: Some(MsixProfile::Store),
        arch: Some("x64".into()),
        config: Some(config.to_owned()),
        out: Some(out.to_owned()),
        ..WindowsArgs::default()
    }
}

fn previous_inno(out: &Path, arch: &str, pdb_name: &str) -> (PathBuf, PathBuf, PathBuf) {
    std::fs::create_dir_all(out).unwrap();
    let setup = out.join(format!("Lab-0.1.0-{arch}-setup.exe"));
    let zip = out.join(format!("Lab-0.1.0-windows-{arch}.zip"));
    let symbols = out.join(format!("Lab-0.1.0-windows-{arch}-symbols"));
    std::fs::write(&setup, b"old-setup").unwrap();
    std::fs::write(&zip, b"old-zip").unwrap();
    std::fs::create_dir_all(&symbols).unwrap();
    std::fs::write(symbols.join(pdb_name), b"old-pdb").unwrap();
    (setup, zip, symbols)
}

#[test]
fn inno_publishes_pdb_under_its_original_name_and_excludes_it_from_payload_and_zip() {
    let arch = std::env::consts::ARCH;
    let temp = tempdir();
    let out = temp.path().join("out");
    let pdb = plant_pdb(&temp.path().join("release"), "yard.pdb", b"the yard pdb");
    let mut runner = FakeRunner::new(temp.path());
    runner.pdb = Some(pdb);

    let payload_files = Arc::new(Mutex::new(Vec::<String>::new()));
    let iss_text = Arc::new(Mutex::new(String::new()));
    let zip_input_files = Arc::new(Mutex::new(Vec::<String>::new()));
    let capture_payload = payload_files.clone();
    let capture_iss = iss_text.clone();
    let capture_zip = zip_input_files.clone();
    runner.on_command = Some(Box::new(move |command| {
        if command.program == "ISCC" && command.args.first().map(String::as_str) == Some("/Q") {
            let script = Path::new(command.args.last().unwrap());
            *capture_iss.lock().unwrap() = std::fs::read_to_string(script).unwrap();
            *capture_payload.lock().unwrap() =
                walk_files(&script.parent().unwrap().join("payload"));
        } else if command.program == "tar"
            && let Some(idx) = command.args.iter().position(|arg| arg == "-C")
        {
            *capture_zip.lock().unwrap() = walk_files(Path::new(&command.args[idx + 1]));
        }
    }));

    // `spaced` names the product "Lab Notes Pro", while the linker PDB is `yard.pdb`.
    let bundled = bundle_windows(
        &inno_args(&under_test("spaced"), &out),
        &inno_host(temp.path()),
        &WindowsSecrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();

    let symbols_dir = out.join(format!("Lab Notes Pro-0.2.0-windows-{arch}-symbols"));
    assert_eq!(
        entries(&out),
        sorted([
            format!("Lab Notes Pro-0.2.0-{arch}-setup.exe"),
            format!("Lab Notes Pro-0.2.0-windows-{arch}-symbols"),
            format!("Lab Notes Pro-0.2.0-windows-{arch}.zip"),
        ]),
        "symbols folder must be published alongside setup and zip"
    );
    assert_eq!(
        entries(&symbols_dir),
        ["yard.pdb"],
        "PDB must keep its original linker filename, never renamed to the product name"
    );
    assert_eq!(
        std::fs::read(symbols_dir.join("yard.pdb")).unwrap(),
        b"the yard pdb"
    );
    assert!(bundled.installer.0.is_file());
    assert!(bundled.zip.0.is_file());
    assert_eq!(bundled.symbols, Some(symbols_dir.clone()));

    let payload = payload_files.lock().unwrap();
    assert!(
        !payload.is_empty()
            && payload
                .iter()
                .all(|f| !f.to_ascii_lowercase().ends_with(".pdb")),
        "Inno payload must contain no .pdb: {payload:?}"
    );
    let iss = iss_text.lock().unwrap();
    assert!(
        !iss.to_ascii_lowercase().contains(".pdb"),
        "Inno script must not reference any .pdb:\n{iss}"
    );
    let zip_files = zip_input_files.lock().unwrap();
    assert!(
        !zip_files.is_empty()
            && zip_files
                .iter()
                .all(|f| !f.to_ascii_lowercase().ends_with(".pdb")),
        "portable zip input must contain no .pdb: {zip_files:?}"
    );
}

#[test]
fn inno_ignores_pdb_from_lib_artifact_and_uses_bin_artifact_pdb() {
    struct LibPdbRunner {
        inner: FakeRunner,
        lib_pdb: PathBuf,
        bin_pdb: PathBuf,
    }
    impl Runner for LibPdbRunner {
        fn run(&mut self, command: &mut Command) -> Result<(), String> {
            self.inner.run(command)
        }
        fn report(&mut self, command: &mut Command) -> Result<(bool, Vec<u8>), String> {
            self.inner.report(command)
        }
        fn input(&mut self, command: &mut Command, input: &[u8]) -> Result<Vec<u8>, String> {
            self.inner.input(command, input)
        }
        fn capture(&mut self, command: &mut Command) -> Result<Captured, String> {
            self.inner.capture(command)
        }
        fn output(&mut self, command: &mut Command) -> Result<Vec<u8>, String> {
            let bytes = self.inner.output(command)?;
            if command.get_args().next().is_some_and(|a| a == "build") {
                let rewritten: Vec<String> = String::from_utf8_lossy(&bytes)
                    .lines()
                    .map(|line| {
                        let mut value: serde_json::Value = serde_json::from_str(line).unwrap();
                        if value["reason"] == "compiler-artifact" {
                            let kinds = value["target"]["kind"].as_array();
                            if kinds.is_some_and(|k| k.iter().any(|x| x == "lib")) {
                                value["filenames"] = serde_json::json!([self.lib_pdb]);
                            } else if kinds.is_some_and(|k| k.iter().any(|x| x == "bin")) {
                                let exe = value["executable"].as_str().unwrap().to_owned();
                                value["filenames"] = serde_json::json!([exe, self.bin_pdb]);
                            }
                        }
                        value.to_string()
                    })
                    .collect();
                return Ok(format!("{}\n", rewritten.join("\n")).into_bytes());
            }
            Ok(bytes)
        }
    }

    let arch = std::env::consts::ARCH;
    let temp = tempdir();
    let out = temp.path().join("out");
    let lib_pdb = plant_pdb(&temp.path().join("deps"), "wrong_lib.pdb", b"lib decoy");
    let bin_pdb = plant_pdb(&temp.path().join("bin"), "yard.pdb", b"real bin pdb");
    let mut runner = LibPdbRunner {
        inner: FakeRunner::new(temp.path()),
        lib_pdb,
        bin_pdb,
    };

    bundle_windows(
        &inno_args(&under_test("plain"), &out),
        &inno_host(temp.path()),
        &WindowsSecrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();

    let symbols_dir = out.join(format!("Lab-0.1.0-windows-{arch}-symbols"));
    assert!(
        symbols_dir.is_dir(),
        "expected symbols folder {} to be published",
        symbols_dir.display()
    );
    assert_eq!(
        entries(&symbols_dir),
        ["yard.pdb"],
        "must pick the binary target's PDB, ignoring lib artifacts"
    );
    assert_eq!(
        std::fs::read(symbols_dir.join("yard.pdb")).unwrap(),
        b"real bin pdb"
    );
}

#[test]
fn inno_without_pdb_succeeds_and_publishes_no_symbols_folder() {
    let arch = std::env::consts::ARCH;
    let temp = tempdir();
    let out = temp.path().join("out");
    let mut runner = FakeRunner::new(temp.path());
    assert!(runner.pdb.is_none());

    let bundled = bundle_windows(
        &inno_args(&under_test("plain"), &out),
        &inno_host(temp.path()),
        &WindowsSecrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();

    assert_eq!(bundled.symbols, None);
    assert_eq!(
        entries(&out),
        sorted([
            format!("Lab-0.1.0-{arch}-setup.exe"),
            format!("Lab-0.1.0-windows-{arch}.zip"),
        ]),
        "no symbols folder when Cargo reports no PDB"
    );
}

#[test]
fn inno_failure_in_installer_or_publish_restores_previous_symbols_folder() {
    let arch = std::env::consts::ARCH;
    // 1. Failure during ISCC leaves previous installer, zip, and symbols folder untouched.
    {
        let temp = tempdir();
        let out = temp.path().join("out");
        let (setup, zip, symbols) = previous_inno(&out, arch, "old.pdb");
        let pdb = plant_pdb(&temp.path().join("release"), "yard.pdb", b"new-pdb");
        let mut runner = FakeRunner::new(temp.path());
        runner.pdb = Some(pdb);
        runner.fail = Some("ISCC");

        let failure = bundle_windows(
            &inno_args(&under_test("plain"), &out),
            &inno_host(temp.path()),
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(failure.step, "installer");
        assert_eq!(std::fs::read(&setup).unwrap(), b"old-setup");
        assert_eq!(std::fs::read(&zip).unwrap(), b"old-zip");
        assert_eq!(entries(&symbols), ["old.pdb"]);
        assert_eq!(std::fs::read(symbols.join("old.pdb")).unwrap(), b"old-pdb");
    }

    // 2. Failure during publish (staged zip deleted after hashing) restores all three.
    {
        let temp = tempdir();
        let out = temp.path().join("out");
        let (setup, zip, symbols) = previous_inno(&out, arch, "old.pdb");
        let pdb = plant_pdb(&temp.path().join("release"), "yard.pdb", b"new-pdb");
        let mut runner = FakeRunner::new(temp.path());
        runner.pdb = Some(pdb);
        runner.on_command = Some(Box::new(|command| {
            if command.program == "certutil" && command.args[1].ends_with("release.zip") {
                std::fs::remove_file(&command.args[1]).unwrap();
            }
        }));

        let failure = bundle_windows(
            &inno_args(&under_test("plain"), &out),
            &inno_host(temp.path()),
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(failure.step, "zip");
        assert_eq!(std::fs::read(&setup).unwrap(), b"old-setup");
        assert_eq!(std::fs::read(&zip).unwrap(), b"old-zip");
        assert_eq!(entries(&symbols), ["old.pdb"]);
        assert_eq!(std::fs::read(symbols.join("old.pdb")).unwrap(), b"old-pdb");
        assert_eq!(entries(&out).len(), 3, "staging folder must be removed");
    }
}

#[test]
fn msix_publishes_x86_64_symbols_folder_and_excludes_pdb_from_msix_layout() {
    let temp = tempdir();
    let cfg = write_msix_config(&temp.path().join("cfg"), "Lab Notes Pro", "1.2.0");
    let out = temp.path().join("out");
    let pdb = plant_pdb(&temp.path().join("x64"), "yard.pdb", b"the msix pdb");
    let mut runner = FakeRunner::new(temp.path());
    runner.pdb = Some(pdb);

    let layout_files = Arc::new(Mutex::new(Vec::<String>::new()));
    let capture = layout_files.clone();
    runner.on_command = Some(Box::new(move |command| {
        if command.program.eq_ignore_ascii_case("makeappx")
            && let Some(idx) = command
                .args
                .iter()
                .position(|a| a.eq_ignore_ascii_case("/d"))
        {
            *capture.lock().unwrap() = walk_files(Path::new(&command.args[idx + 1]));
        }
    }));

    let bundled = bundle_windows_msix(
        &msix_args(&cfg, &out),
        &msix_host(temp.path()),
        &WindowsSecrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();

    let symbols_dir = out.join("Lab Notes Pro-1.2.0-windows-x86_64-symbols");
    assert_eq!(
        entries(&out),
        [
            "Lab Notes Pro-1.2.0-windows-x86_64-symbols",
            "Lab Notes Pro-1.2.0-x64.msix",
        ],
        "MSIX must publish <Name>-<version>-windows-x86_64-symbols alongside the .msix"
    );
    assert_eq!(entries(&symbols_dir), ["yard.pdb"]);
    assert_eq!(
        std::fs::read(symbols_dir.join("yard.pdb")).unwrap(),
        b"the msix pdb"
    );
    assert!(bundled.msix.0.is_file());
    assert_eq!(bundled.symbols, Some(symbols_dir.clone()));

    let layout = layout_files.lock().unwrap();
    assert!(
        !layout.is_empty()
            && layout
                .iter()
                .all(|f| !f.to_ascii_lowercase().ends_with(".pdb")),
        "MSIX layout must contain no .pdb: {layout:?}"
    );
}

#[test]
fn msix_without_pdb_succeeds_and_publishes_no_symbols_folder() {
    let temp = tempdir();
    let cfg = write_msix_config(&temp.path().join("cfg"), "Lab", "1.0.0");
    let out = temp.path().join("out");
    let mut runner = FakeRunner::new(temp.path());
    assert!(runner.pdb.is_none());

    let bundled = bundle_windows_msix(
        &msix_args(&cfg, &out),
        &msix_host(temp.path()),
        &WindowsSecrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();

    assert_eq!(bundled.symbols, None);
    assert_eq!(entries(&out), ["Lab-1.0.0-x64.msix"]);
}

#[test]
fn msix_failure_in_pack_or_publish_restores_previous_symbols_folder() {
    // 1. Failure in MakeAppx leaves previous .msix and symbols folder untouched.
    {
        let temp = tempdir();
        let cfg = write_msix_config(&temp.path().join("cfg"), "Lab", "1.0.0");
        let out = temp.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        let msix = out.join("Lab-1.0.0-x64.msix");
        let symbols = out.join("Lab-1.0.0-windows-x86_64-symbols");
        std::fs::write(&msix, b"old-msix").unwrap();
        std::fs::create_dir_all(&symbols).unwrap();
        std::fs::write(symbols.join("old.pdb"), b"old-pdb").unwrap();

        let pdb = plant_pdb(&temp.path().join("x64"), "yard.pdb", b"new-pdb");
        let mut runner = FakeRunner::new(temp.path());
        runner.pdb = Some(pdb);
        runner.fail = Some("MakeAppx");

        let failure = bundle_windows_msix(
            &msix_args(&cfg, &out),
            &msix_host(temp.path()),
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(failure.step, "pack");
        assert_eq!(std::fs::read(&msix).unwrap(), b"old-msix");
        assert_eq!(entries(&symbols), ["old.pdb"]);
        assert_eq!(std::fs::read(symbols.join("old.pdb")).unwrap(), b"old-pdb");
    }

    // 2. Failure at publish (directory blocking .msix target) keeps previous symbols folder.
    {
        let temp = tempdir();
        let cfg = write_msix_config(&temp.path().join("cfg"), "Lab", "1.0.0");
        let out = temp.path().join("out");
        let msix_dir = out.join("Lab-1.0.0-x64.msix");
        let symbols = out.join("Lab-1.0.0-windows-x86_64-symbols");
        std::fs::create_dir_all(&msix_dir).unwrap();
        std::fs::write(msix_dir.join("kept"), b"kept").unwrap();
        std::fs::create_dir_all(&symbols).unwrap();
        std::fs::write(symbols.join("old.pdb"), b"old-pdb").unwrap();

        let pdb = plant_pdb(&temp.path().join("x64"), "yard.pdb", b"new-pdb");
        let mut runner = FakeRunner::new(temp.path());
        runner.pdb = Some(pdb);

        let failure = bundle_windows_msix(
            &msix_args(&cfg, &out),
            &msix_host(temp.path()),
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(failure.step, "publish");
        assert_eq!(std::fs::read(msix_dir.join("kept")).unwrap(), b"kept");
        assert_eq!(entries(&symbols), ["old.pdb"]);
        assert_eq!(std::fs::read(symbols.join("old.pdb")).unwrap(), b"old-pdb");
    }
}

#[test]
fn inno_without_pdb_removes_stale_symbols_folder_and_restores_on_failure() {
    let arch = std::env::consts::ARCH;
    // 1. Successful no-PDB rebuild removes stale symbols folder.
    {
        let temp = tempdir();
        let out = temp.path().join("out");
        let (_, _, stale) = previous_inno(&out, arch, "stale.pdb");
        let mut runner = FakeRunner::new(temp.path());
        assert!(runner.pdb.is_none());

        let bundled = bundle_windows(
            &inno_args(&under_test("plain"), &out),
            &inno_host(temp.path()),
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap();
        assert_eq!(bundled.symbols, None);
        assert!(!stale.exists(), "stale symbols folder must be removed");
        assert_eq!(
            entries(&out),
            sorted([
                format!("Lab-0.1.0-{arch}-setup.exe"),
                format!("Lab-0.1.0-windows-{arch}.zip"),
            ])
        );
    }

    // 2. Publish failure after removing stale folder puts it back.
    {
        let temp = tempdir();
        let out = temp.path().join("out");
        let (setup, zip, stale) = previous_inno(&out, arch, "stale.pdb");
        let mut runner = FakeRunner::new(temp.path());
        runner.on_command = Some(Box::new(|command| {
            if command.program == "certutil" && command.args[1].ends_with("release.zip") {
                std::fs::remove_file(&command.args[1]).unwrap();
            }
        }));

        let failure = bundle_windows(
            &inno_args(&under_test("plain"), &out),
            &inno_host(temp.path()),
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(failure.step, "zip");
        assert_eq!(std::fs::read(&setup).unwrap(), b"old-setup");
        assert_eq!(std::fs::read(&zip).unwrap(), b"old-zip");
        assert_eq!(entries(&stale), ["stale.pdb"]);
        assert_eq!(std::fs::read(stale.join("stale.pdb")).unwrap(), b"old-pdb");
        assert_eq!(entries(&out).len(), 3, "staging folder must be removed");
    }

    // 3. Non-directory file at symbols path is left untouched.
    {
        let temp = tempdir();
        let out = temp.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        let file_at_symbols = out.join(format!("Lab-0.1.0-windows-{arch}-symbols"));
        std::fs::write(&file_at_symbols, b"keep me").unwrap();
        let mut runner = FakeRunner::new(temp.path());

        let result = bundle_windows(
            &inno_args(&under_test("plain"), &out),
            &inno_host(temp.path()),
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut runner,
        );
        if let Ok(bundled) = result {
            assert_eq!(bundled.symbols, None);
        }
        assert!(file_at_symbols.is_file());
        assert_eq!(std::fs::read(&file_at_symbols).unwrap(), b"keep me");
    }
}

#[test]
fn msix_without_pdb_removes_stale_symbols_folder_and_restores_on_failure() {
    // 1. Successful no-PDB rebuild removes stale symbols folder.
    {
        let temp = tempdir();
        let cfg = write_msix_config(&temp.path().join("cfg"), "Lab", "1.0.0");
        let out = temp.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        let stale = out.join("Lab-1.0.0-windows-x86_64-symbols");
        std::fs::create_dir_all(&stale).unwrap();
        std::fs::write(stale.join("stale.pdb"), b"old-pdb").unwrap();
        let mut runner = FakeRunner::new(temp.path());
        assert!(runner.pdb.is_none());

        let bundled = bundle_windows_msix(
            &msix_args(&cfg, &out),
            &msix_host(temp.path()),
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap();
        assert_eq!(bundled.symbols, None);
        assert!(!stale.exists(), "stale MSIX symbols folder must be removed");
        assert_eq!(entries(&out), ["Lab-1.0.0-x64.msix"]);
    }

    // 2. Publish failure puts stale symbols folder back.
    {
        let temp = tempdir();
        let cfg = write_msix_config(&temp.path().join("cfg"), "Lab", "1.0.0");
        let out = temp.path().join("out");
        let msix_dir = out.join("Lab-1.0.0-x64.msix");
        let stale = out.join("Lab-1.0.0-windows-x86_64-symbols");
        std::fs::create_dir_all(&msix_dir).unwrap();
        std::fs::write(msix_dir.join("kept"), b"kept").unwrap();
        std::fs::create_dir_all(&stale).unwrap();
        std::fs::write(stale.join("stale.pdb"), b"old-pdb").unwrap();
        let mut runner = FakeRunner::new(temp.path());

        let failure = bundle_windows_msix(
            &msix_args(&cfg, &out),
            &msix_host(temp.path()),
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(failure.step, "publish");
        assert_eq!(std::fs::read(msix_dir.join("kept")).unwrap(), b"kept");
        assert_eq!(entries(&stale), ["stale.pdb"]);
        assert_eq!(std::fs::read(stale.join("stale.pdb")).unwrap(), b"old-pdb");
    }

    // 3. Non-directory file at symbols path is left untouched.
    {
        let temp = tempdir();
        let cfg = write_msix_config(&temp.path().join("cfg"), "Lab", "1.0.0");
        let out = temp.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        let file_at_symbols = out.join("Lab-1.0.0-windows-x86_64-symbols");
        std::fs::write(&file_at_symbols, b"keep me").unwrap();
        let mut runner = FakeRunner::new(temp.path());

        let result = bundle_windows_msix(
            &msix_args(&cfg, &out),
            &msix_host(temp.path()),
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut runner,
        );
        if let Ok(bundled) = result {
            assert_eq!(bundled.symbols, None);
        }
        assert!(file_at_symbols.is_file());
        assert_eq!(std::fs::read(&file_at_symbols).unwrap(), b"keep me");
    }
}

#[test]
fn inno_and_msix_match_uppercase_pdb_extension() {
    // Inno+zip
    {
        let arch = std::env::consts::ARCH;
        let temp = tempdir();
        let out = temp.path().join("out");
        let pdb = plant_pdb(&temp.path().join("release"), "YARD.PDB", b"upper inno pdb");
        let mut runner = FakeRunner::new(temp.path());
        runner.pdb = Some(pdb);

        let bundled = bundle_windows(
            &inno_args(&under_test("plain"), &out),
            &inno_host(temp.path()),
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap();
        let symbols_dir = out.join(format!("Lab-0.1.0-windows-{arch}-symbols"));
        assert_eq!(bundled.symbols, Some(symbols_dir.clone()));
        assert_eq!(entries(&symbols_dir), ["YARD.PDB"]);
        assert_eq!(
            std::fs::read(symbols_dir.join("YARD.PDB")).unwrap(),
            b"upper inno pdb"
        );
    }

    // MSIX
    {
        let temp = tempdir();
        let cfg = write_msix_config(&temp.path().join("cfg"), "Lab", "1.0.0");
        let out = temp.path().join("out");
        let pdb = plant_pdb(&temp.path().join("x64"), "YARD.PDB", b"upper msix pdb");
        let mut runner = FakeRunner::new(temp.path());
        runner.pdb = Some(pdb);

        let bundled = bundle_windows_msix(
            &msix_args(&cfg, &out),
            &msix_host(temp.path()),
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap();
        let symbols_dir = out.join("Lab-1.0.0-windows-x86_64-symbols");
        assert_eq!(bundled.symbols, Some(symbols_dir.clone()));
        assert_eq!(entries(&symbols_dir), ["YARD.PDB"]);
        assert_eq!(
            std::fs::read(symbols_dir.join("YARD.PDB")).unwrap(),
            b"upper msix pdb"
        );
    }
}
