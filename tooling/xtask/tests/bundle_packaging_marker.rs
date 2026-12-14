#![cfg(feature = "dev")]
//! Acceptance tests for `windows-msix` part C (YARD #38): the build marker
//! passed by `xtask` bundlers to `cargo build`.
//!
//! Seams verified here:
//! - `xtask::bundle_windows_msix` (`MsixProfile::Store` and `MsixProfile::Sideload`)
//!   passes `PRODUCT_PACKAGING=msix` in the environment of its `cargo build` command
//!   (and NOT to `cargo test -p yard --test stages`).
//! - Non-MSIX bundlers (`xtask::bundle_windows` for Inno Setup + ZIP,
//!   `xtask::bundle_macos` single-arch and `--universal`, and `xtask::bundle_linux`)
//!   do NOT pass `PRODUCT_PACKAGING` in their `cargo build` environments.
//! - `xtask::preview_msix` (`--manifest-only`) runs no `cargo build` at all.

#[allow(dead_code)]
mod support;

use std::path::{Path, PathBuf};

use support::{FakeRunner, Recorded, base64, tempdir, under_test};
use xtask::{
    Interrupt, LinuxArgs, MacosArgs, MsixProfile, Secrets, WindowsArgs, WindowsFormat, WindowsHost,
    WindowsSecrets, bundle_linux, bundle_macos, bundle_windows, bundle_windows_msix, preview_msix,
};

const MSIX_X64_TARGET: &str = "x86_64-pc-windows-msvc";
const PLANTED_CERT: &[u8] = b"test msix pfx bytes";

fn env<'a>(command: &'a Recorded, key: &str) -> Option<Option<&'a str>> {
    command
        .envs
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_deref())
}

fn cargo_builds(runner: &FakeRunner) -> Vec<&Recorded> {
    runner
        .commands
        .iter()
        .filter(|cmd| {
            cmd.program.eq_ignore_ascii_case("cargo")
                && cmd.args.first().map(String::as_str) == Some("build")
        })
        .collect()
}

fn cargo_stage_checks(runner: &FakeRunner) -> Vec<&Recorded> {
    runner
        .commands
        .iter()
        .filter(|cmd| {
            cmd.program.eq_ignore_ascii_case("cargo")
                && cmd.args.first().map(String::as_str) == Some("test")
        })
        .collect()
}

fn write_msix_config(folder: &Path) -> PathBuf {
    std::fs::create_dir_all(folder).unwrap();
    let image = image::RgbaImage::from_pixel(512, 512, image::Rgba([40, 120, 200, 255]));
    image
        .save_with_format(folder.join("icon.png"), image::ImageFormat::Png)
        .unwrap();
    let path = folder.join("product.toml");
    std::fs::write(
        &path,
        "name = \"Lab\"\n\
         version = \"1.0.0\"\n\
         identifier = \"test.yard.msixmarker\"\n\
         url_scheme = \"yardmarker\"\n\
         icon = \"icon.png\"\n\
         update_url = \"https://releases.example.com/latest.json\"\n\
         \n[release.windows.msix]\n\
         identity_name = \"Test.Yard.Marker\"\n\
         publisher = \"CN=Test Publisher, O=Test Org, C=US\"\n\
         publisher_display_name = \"Test Publisher\"\n",
    )
    .unwrap();
    path
}

fn msix_host(temp: &Path) -> WindowsHost {
    let sdk = temp.join("sdk");
    std::fs::create_dir_all(&sdk).unwrap();
    std::fs::write(sdk.join("MakeAppx.exe"), b"").unwrap();
    std::fs::write(sdk.join("signtool.exe"), b"").unwrap();
    let root = temp.join("Windows");
    let powershell = root.join("System32/WindowsPowerShell/v1.0");
    std::fs::create_dir_all(&powershell).unwrap();
    std::fs::write(powershell.join("powershell.exe"), b"").unwrap();
    std::fs::write(root.join("System32/certutil.exe"), b"").unwrap();
    WindowsHost {
        system: "windows".into(),
        path: Some(sdk.into_os_string()),
        program_files_x86: None,
        system_root: Some(root.into_os_string()),
        xtask: None,
    }
}

fn inno_host(temp: &Path) -> WindowsHost {
    let inno = temp.join("inno");
    std::fs::create_dir_all(&inno).unwrap();
    std::fs::write(inno.join("ISCC.exe"), b"").unwrap();
    let root = temp.join("Windows");
    std::fs::create_dir_all(root.join("System32")).unwrap();
    std::fs::write(root.join("System32/tar.exe"), b"").unwrap();
    std::fs::write(root.join("System32/certutil.exe"), b"").unwrap();
    WindowsHost {
        system: "windows".into(),
        path: Some(inno.into_os_string()),
        program_files_x86: None,
        system_root: Some(root.into_os_string()),
        xtask: None,
    }
}

fn plant_x64_binary(runner: &FakeRunner) {
    let dir = runner.target_dir.join(MSIX_X64_TARGET).join("release");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("yard.exe"), b"x64-msix-exe").unwrap();
}

#[test]
fn msix_store_and_sideload_builds_pass_product_packaging_msix_to_cargo_build() {
    for profile in [MsixProfile::Store, MsixProfile::Sideload] {
        let temp = tempdir();
        let config = write_msix_config(&temp.path().join("cfg"));
        let out = temp.path().join("out");
        let host = msix_host(temp.path());
        let mut runner = FakeRunner::new(temp.path());
        plant_x64_binary(&runner);
        let secrets = if profile == MsixProfile::Sideload {
            WindowsSecrets {
                certificate: Some(base64(PLANTED_CERT)),
                certificate_password: Some("test-pass".into()),
            }
        } else {
            WindowsSecrets::default()
        };

        let bundled = bundle_windows_msix(
            &WindowsArgs {
                format: WindowsFormat::Msix,
                msix_profile: Some(profile),
                manifest_only: false,
                arch: Some("x64".into()),
                config: Some(config),
                out: Some(out),
                ..WindowsArgs::default()
            },
            &host,
            &secrets,
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_or_else(|e| panic!("{profile:?}: MSIX bundle should succeed: {e}"));
        assert!(bundled.msix.0.is_file());

        let builds = cargo_builds(&runner);
        assert_eq!(builds.len(), 1, "{profile:?}: expected one cargo build");
        assert_eq!(
            env(builds[0], "PRODUCT_PACKAGING"),
            Some(Some("msix")),
            "{profile:?}: MSIX cargo build must pass PRODUCT_PACKAGING=msix: {:?}",
            builds[0].envs
        );

        let stages = cargo_stage_checks(&runner);
        assert_eq!(stages.len(), 1, "{profile:?}: expected one stage check");
        assert!(
            matches!(env(stages[0], "PRODUCT_PACKAGING"), None | Some(None)),
            "{profile:?}: stage check must not set PRODUCT_PACKAGING: {:?}",
            stages[0].envs
        );
    }
}

#[test]
fn windows_inno_and_zip_build_does_not_pass_product_packaging() {
    let temp = tempdir();
    let config = write_msix_config(&temp.path().join("cfg"));
    let out = temp.path().join("out");
    let host = inno_host(temp.path());
    let mut runner = FakeRunner::new(temp.path());

    let bundled = bundle_windows(
        &WindowsArgs {
            config: Some(config),
            out: Some(out),
            ..WindowsArgs::default()
        },
        &host,
        &WindowsSecrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .expect("Inno + ZIP bundle should succeed");
    assert!(bundled.installer.0.is_file());
    assert!(bundled.zip.0.is_file());

    let builds = cargo_builds(&runner);
    assert_eq!(builds.len(), 1, "Inno + ZIP runs one cargo build");
    assert!(
        matches!(env(builds[0], "PRODUCT_PACKAGING"), None | Some(None)),
        "Inno + ZIP build must not set PRODUCT_PACKAGING: {:?}",
        builds[0].envs
    );
}

#[test]
fn macos_single_and_universal_builds_do_not_pass_product_packaging() {
    for universal in [false, true] {
        let temp = tempdir();
        let config = under_test("plain");
        let out = temp.path().join("out");
        let mut runner = FakeRunner::new(temp.path());

        bundle_macos(
            &MacosArgs {
                config: Some(config),
                out: Some(out),
                zip: true,
                universal,
                ..MacosArgs::default()
            },
            &Secrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_or_else(|e| panic!("macOS bundle (universal={universal}) should succeed: {e}"));

        let builds = cargo_builds(&runner);
        let expected_builds = if universal { 2 } else { 1 };
        assert_eq!(
            builds.len(),
            expected_builds,
            "macOS bundle (universal={universal}) build count"
        );
        for build in builds {
            assert!(
                matches!(env(build, "PRODUCT_PACKAGING"), None | Some(None)),
                "macOS build (universal={universal}) must not set PRODUCT_PACKAGING: {:?}",
                build.envs
            );
        }
    }
}

#[test]
fn linux_build_does_not_pass_product_packaging() {
    let temp = tempdir();
    let config = under_test("plain");
    let out = temp.path().join("out");
    let mut runner = FakeRunner::new(temp.path());

    bundle_linux(
        &LinuxArgs {
            config: Some(config),
            out: Some(out),
            ..LinuxArgs::default()
        },
        "linux",
        &Interrupt::default(),
        &mut runner,
    )
    .expect("Linux bundle should succeed");

    let builds = cargo_builds(&runner);
    assert_eq!(builds.len(), 1, "Linux runs one cargo build");
    assert!(
        matches!(env(builds[0], "PRODUCT_PACKAGING"), None | Some(None)),
        "Linux build must not set PRODUCT_PACKAGING: {:?}",
        builds[0].envs
    );
}

#[test]
fn msix_manifest_preview_runs_no_cargo_build() {
    let temp = tempdir();
    let config = write_msix_config(&temp.path().join("cfg"));
    let out = temp.path().join("out");
    let mut runner = FakeRunner::new(temp.path());

    preview_msix(
        &WindowsArgs {
            format: WindowsFormat::Msix,
            msix_profile: Some(MsixProfile::Store),
            manifest_only: true,
            arch: Some("x64".into()),
            config: Some(config),
            out: Some(out),
            ..WindowsArgs::default()
        },
        &WindowsHost {
            system: "macos".into(),
            ..WindowsHost::default()
        },
        &Interrupt::default(),
        &mut runner,
    )
    .expect("manifest-only preview should succeed");

    assert!(
        cargo_builds(&runner).is_empty(),
        "manifest-only preview must not run cargo build"
    );
}
