#![cfg(feature = "dev")]
//! Acceptance tests for `windows-msix` part B (YARD #38): packing and signing
//! an x64 MSIX package on Windows (`MakeAppx.exe` + `signtool.exe`), tested on
//! any host with `FakeRunner` plus `#[cfg(windows)]` real-tool checks.
//!
//! Seams required by these tests:
//! - `xtask::MsixBundled` (`#[derive(Debug, Clone, PartialEq, Eq)]` with
//!   `pub msix: (PathBuf, String)` holding `<out>/<Name>-<version>-x64.msix`,
//!   where `<Name>` is `product.name` and `<version>` is `product.version`, and
//!   its 64-char lowercase SHA-256 hex digest).
//! - `xtask::bundle_windows_msix(options: &WindowsArgs, host: &WindowsHost, secrets: &WindowsSecrets, interrupt: &Interrupt, runner: &mut dyn Runner) -> Result<MsixBundled, Failure>`
//!   re-exported at the `xtask` crate root, mirroring Part A's `preview_msix`
//!   so `WindowsBundled` and all existing Inno tests stay unchanged.
//! - CLI routing in `xtask::main()`: `bundle windows --format msix` (without
//!   `--manifest-only`) invokes `bundle_windows_msix` and prints
//!   `sha256 <hex>` followed by `<out>/<Name>-<version>-x64.msix`.
//! - SDK tool lookup: `MakeAppx.exe` and `signtool.exe` searched on `PATH`,
//!   else the highest numeric version in
//!   `%ProgramFiles(x86)%\Windows Kits\10\bin\<version>\x64`, made absolute.

#[allow(dead_code)]
mod support;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use sha2::{Digest as _, Sha256};
use support::{DIGEST, FakeRunner, Recorded, THUMBPRINT, base64, tempdir, under_test};
use xtask::{
    Interrupt, MsixBundled, MsixProfile, WindowsArgs, WindowsFormat, WindowsHost, WindowsSecrets,
    bundle_windows_msix, msix_manifest, preview_msix,
};

const NS_FOUNDATION: &str = "http://schemas.microsoft.com/appx/manifest/foundation/windows10";
const NS_UAP: &str = "http://schemas.microsoft.com/appx/manifest/uap/windows10";
const MSIX_X64_TARGET: &str = "x86_64-pc-windows-msvc";

const PLANTED_CERTIFICATE: &[u8] = b"planted msix pfx bytes hunter2 8319";
const PLANTED_PASSWORD: &str = "planted-msix-pass-hunter2-9417";
const PLANTED_PUBLISHER: &str = "CN=PLANTED_MSIX_B_SUBJECT_8831, O=PLANTED_B_ORG_4419, C=US";
const PLANTED_PUB_TOKEN: &str = "PLANTED_MSIX_B_SUBJECT_8831";
const PLANTED_ORG_TOKEN: &str = "PLANTED_B_ORG_4419";
const PLANTED_DISPLAY: &str = "PLANTED_MSIX_B_DISPLAY_6120";
const PLANTED_IDENTITY: &str = "Planted.MsixPartB.5512";
const PLANTED_MAKEAPPX_RAW: &str = "RAW_MAKEAPPX_TOOL_OUTPUT_7741";
const PLANTED_SIGNTOOL_RAW: &str = "RAW_SIGNTOOL_SIGN_OUTPUT_8851";
const PLANTED_VERIFY_RAW: &str = "RAW_SIGNTOOL_VERIFY_OUTPUT_9961";

fn solid_icon(path: &Path, rgba: [u8; 4]) {
    let image = image::RgbaImage::from_pixel(512, 512, image::Rgba(rgba));
    image
        .save_with_format(path, image::ImageFormat::Png)
        .unwrap();
}

fn write_msix_config(
    folder: &Path,
    name: &str,
    version: &str,
    msix_version: Option<&str>,
    timestamp_url: Option<&str>,
    with_file_types: bool,
    icon_rgba: [u8; 4],
) -> PathBuf {
    std::fs::create_dir_all(folder).unwrap();
    solid_icon(&folder.join("icon.png"), icon_rgba);
    let file_types = if with_file_types {
        "\n[[file_types]]\n\
         name = \"Lab Notes\"\n\
         extensions = [\"labnote\", \"ln\"]\n\
         mime_type = \"application/x-labnote\"\n"
    } else {
        ""
    };
    let version_line = msix_version
        .map(|v| format!("version = {v:?}\n"))
        .unwrap_or_default();
    let signing_block = timestamp_url
        .map(|url| format!("\n[release.windows.signing]\ntimestamp_url = {url:?}\n"))
        .unwrap_or_default();
    let path = folder.join("product.toml");
    std::fs::write(
        &path,
        format!(
            "name = {name:?}\n\
             version = {version:?}\n\
             identifier = \"test.yard.msixpack\"\n\
             url_scheme = \"yardmsix\"\n\
             icon = \"icon.png\"\n\
             {file_types}\
             \n[release.windows.msix]\n\
             identity_name = \"{PLANTED_IDENTITY}\"\n\
             publisher = \"{PLANTED_PUBLISHER}\"\n\
             publisher_display_name = \"{PLANTED_DISPLAY}\"\n\
             {version_line}\
             {signing_block}"
        ),
    )
    .unwrap();
    path
}

fn secrets() -> WindowsSecrets {
    WindowsSecrets {
        certificate: Some(base64(PLANTED_CERTIFICATE)),
        certificate_password: Some(PLANTED_PASSWORD.into()),
    }
}

/// A Windows host with `MakeAppx.exe` (and optionally `signtool.exe`) on `PATH`,
/// plus `%SystemRoot%\System32\certutil.exe` and Windows PowerShell, and NO
/// `ISCC.exe` or `tar.exe` (MSIX must not require Inno Setup or `tar`).
fn msix_host(temp: &Path, with_makeappx: bool, with_signtool: bool) -> WindowsHost {
    let sdk = temp.join("sdk");
    std::fs::create_dir_all(&sdk).unwrap();
    if with_makeappx {
        std::fs::write(sdk.join("MakeAppx.exe"), b"").unwrap();
    }
    if with_signtool {
        std::fs::write(sdk.join("signtool.exe"), b"").unwrap();
    }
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

fn non_windows_host(system: &str) -> WindowsHost {
    WindowsHost {
        system: system.into(),
        path: None,
        program_files_x86: None,
        system_root: None,
        xtask: None,
    }
}

fn msix_args(config: &Path, out: &Path, profile: MsixProfile) -> WindowsArgs {
    WindowsArgs {
        format: WindowsFormat::Msix,
        msix_profile: Some(profile),
        manifest_only: false,
        arch: Some("x64".into()),
        config: Some(config.to_owned()),
        out: Some(out.to_owned()),
        ..WindowsArgs::default()
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        write!(&mut out, "{byte:02x}").unwrap();
    }
    out
}

fn expected_digest(runner: &FakeRunner, published_bytes: &[u8]) -> String {
    if runner
        .commands
        .iter()
        .any(|cmd| cmd.program.eq_ignore_ascii_case("certutil"))
    {
        DIGEST.to_owned()
    } else {
        sha256_hex(published_bytes)
    }
}

fn assert_valid_sha256_hex(digest: &str) {
    assert_eq!(digest.len(), 64, "SHA-256 hex must be 64 chars: {digest:?}");
    assert!(
        digest
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "SHA-256 hex must be lowercase hex: {digest:?}"
    );
}

fn env<'a>(command: &'a Recorded, key: &str) -> Option<Option<&'a str>> {
    command
        .envs
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_deref())
}

fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|arg| arg.eq_ignore_ascii_case(flag))
        .and_then(|idx| args.get(idx + 1))
        .map(String::as_str)
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|arg| arg.eq_ignore_ascii_case(flag))
}

fn cargo_target_arg(args: &[String]) -> Option<&str> {
    args.windows(2)
        .find(|pair| pair[0] == "--target")
        .map(|pair| pair[1].as_str())
        .or_else(|| args.iter().find_map(|arg| arg.strip_prefix("--target=")))
}

/// Plants `x64_bytes` at `<target_dir>/x86_64-pc-windows-msvc/release/yard.exe`
/// and plants distinct decoys at `runner.binary`, `<target_dir>/release/yard.exe`,
/// and `<target_dir>/aarch64-pc-windows-msvc/release/yard.exe`, so packing can
/// embed `x64_bytes` only by building for `x86_64-pc-windows-msvc` and packing
/// from that target's release folder.
fn plant_x64_target_binary(runner: &FakeRunner, x64_bytes: &[u8]) -> PathBuf {
    std::fs::write(&runner.binary, b"wrong-untargeted-host-binary").unwrap();
    let untargeted_release = runner.target_dir.join("release");
    std::fs::create_dir_all(&untargeted_release).unwrap();
    std::fs::write(
        untargeted_release.join("yard.exe"),
        b"wrong-untargeted-release-binary",
    )
    .unwrap();
    let arm64_release = runner
        .target_dir
        .join("aarch64-pc-windows-msvc")
        .join("release");
    std::fs::create_dir_all(&arm64_release).unwrap();
    std::fs::write(arm64_release.join("yard.exe"), b"wrong-arm64-binary").unwrap();

    let x64_release = runner.target_dir.join(MSIX_X64_TARGET).join("release");
    std::fs::create_dir_all(&x64_release).unwrap();
    let x64_exe = x64_release.join("yard.exe");
    std::fs::write(&x64_exe, x64_bytes).unwrap();
    x64_exe
}

/// Serializes tests in this binary that create `xtask-signing-*` folders in
/// `std::env::temp_dir()` with tests that snapshot those folders to verify
/// cleanup.
fn lock_signing_temp() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn dir_snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        if !dir.exists() {
            return;
        }
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .unwrap()
                    .display()
                    .to_string()
                    .replace('\\', "/");
                out.push((rel, std::fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn assert_no_staging_left_in(out: &Path) {
    if !out.is_dir() {
        return;
    }
    for name in entries(out) {
        assert!(
            !name.starts_with(".bundle-"),
            "staging directory left behind in --out: {name}"
        );
    }
}

fn assert_no_cargo_build(runner: &FakeRunner) {
    assert!(
        !runner.commands.iter().any(|cmd| {
            cmd.program.eq_ignore_ascii_case("cargo")
                && cmd.args.first().map(String::as_str) == Some("build")
        }),
        "expected no `cargo build` invocation: {:?}",
        runner.commands
    );
    assert!(
        !runner
            .commands
            .iter()
            .any(|cmd| cmd.program.eq_ignore_ascii_case("makeappx")
                || cmd.program.eq_ignore_ascii_case("signtool")),
        "expected no MakeAppx or signtool invocation: {:?}",
        runner.commands
    );
}

fn signing_folders_in_temp() -> BTreeSet<PathBuf> {
    std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            path.file_name()?
                .to_string_lossy()
                .starts_with("xtask-signing-")
                .then_some(path)
        })
        .collect()
}

fn child_ns<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    ns: &str,
    local: &str,
) -> Option<roxmltree::Node<'a, 'input>> {
    node.children().find(|child| {
        child.is_element()
            && child.tag_name().namespace() == Some(ns)
            && child.tag_name().name() == local
    })
}

fn resolve_manifest_asset(root: &Path, rel: &str) -> PathBuf {
    rel.split(['\\', '/'])
        .fold(root.to_path_buf(), |acc, part| {
            assert!(
                !part.is_empty() && part != "." && part != "..",
                "logo path must be clean and relative: {rel:?}"
            );
            acc.join(part)
        })
}

fn assert_png_size_and_color(path: &Path, expected_size: (u32, u32), expected_rgba: [u8; 4]) {
    let bytes = std::fs::read(path)
        .unwrap_or_else(|err| panic!("expected logo PNG at {}: {err}", path.display()));
    let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .unwrap_or_else(|err| panic!("invalid PNG at {}: {err}", path.display()))
        .to_rgba8();
    assert_eq!(image.dimensions(), expected_size, "{}", path.display());
    assert_eq!(image.get_pixel(0, 0).0, expected_rgba, "{}", path.display());
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn push_png_chunk(buf: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    buf.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = buf.len();
    buf.extend_from_slice(kind);
    buf.extend_from_slice(data);
    let checksum = crc32(&buf[start..]);
    buf.extend_from_slice(&checksum.to_be_bytes());
}

/// Valid 512x512 PNG header (passes config check) with undecodable IDAT payload.
fn undecodable_512_png() -> Vec<u8> {
    let mut png = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&512u32.to_be_bytes());
    ihdr.extend_from_slice(&512u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    push_png_chunk(&mut png, b"IHDR", &ihdr);
    push_png_chunk(&mut png, b"IDAT", &[0xFF, 0xFF, 0xFF, 0xFF]);
    push_png_chunk(&mut png, b"IEND", &[]);
    png
}

/// Checks MakeAppx arguments: `pack /d <staging>/msix /p <staging>/<Name>-<version>-x64.msix /o`
/// and NEVER `/nv`. Returns `(layout_dir, staged_msix)`.
fn assert_makeappx_pack_args(
    cmd: &Recorded,
    out: &Path,
    expected_msix_filename: &str,
) -> (PathBuf, PathBuf) {
    assert_eq!(
        cmd.args.first().map(String::as_str),
        Some("pack"),
        "MakeAppx must run `pack`: {:?}",
        cmd.args
    );
    assert_eq!(
        cmd.args.len(),
        6,
        "MakeAppx pack must pass exactly `pack /d <dir> /p <file> /o`: {:?}",
        cmd.args
    );
    assert!(
        has_flag(&cmd.args, "/o"),
        "MakeAppx pack must pass `/o`: {:?}",
        cmd.args
    );
    for arg in &cmd.args {
        assert!(
            !arg.eq_ignore_ascii_case("/nv") && !arg.eq_ignore_ascii_case("-nv"),
            "MakeAppx must never disable validation with /nv: {:?}",
            cmd.args
        );
    }
    let layout = PathBuf::from(
        flag_value(&cmd.args, "/d")
            .unwrap_or_else(|| panic!("MakeAppx pack needs /d <folder>: {:?}", cmd.args)),
    );
    let staged_msix = PathBuf::from(
        flag_value(&cmd.args, "/p")
            .unwrap_or_else(|| panic!("MakeAppx pack needs /p <file>.msix: {:?}", cmd.args)),
    );
    assert_eq!(
        layout.file_name().and_then(|n| n.to_str()),
        Some("msix"),
        "layout folder must be `<staging>/msix`: {}",
        layout.display()
    );
    let staging = layout.parent().expect("layout must have staging parent");
    assert_eq!(
        staged_msix.parent(),
        Some(staging),
        "packed .msix must live directly under <staging>: {}",
        staged_msix.display()
    );
    assert_eq!(
        staged_msix.file_name().and_then(|n| n.to_str()),
        Some(expected_msix_filename),
        "packed .msix filename mismatch: {}",
        staged_msix.display()
    );
    assert_eq!(
        staging.parent(),
        Some(out),
        "staging must live under --out for atomic publish: {}",
        staging.display()
    );
    (layout, staged_msix)
}

/// Checks `signtool sign` arguments (flag order agnostic) and returns `<pfx>`.
fn assert_signtool_sign_args(
    cmd: &Recorded,
    expected_msix: &Path,
    expected_password: &str,
    expected_timestamp_url: Option<&str>,
) -> PathBuf {
    assert_eq!(
        cmd.args.first().map(String::as_str),
        Some("sign"),
        "signtool must run `sign`: {:?}",
        cmd.args
    );
    assert_eq!(
        cmd.args.last().map(Path::new),
        Some(expected_msix),
        "signtool sign must target staged .msix: {:?}",
        cmd.args
    );
    assert!(
        flag_value(&cmd.args, "/fd").is_some_and(|v| v.eq_ignore_ascii_case("SHA256")),
        "signtool sign must pass `/fd SHA256`: {:?}",
        cmd.args
    );
    assert_eq!(
        flag_value(&cmd.args, "/p"),
        Some(expected_password),
        "signtool sign must pass `/p <password>`: {:?}",
        cmd.args
    );
    let pfx = PathBuf::from(
        flag_value(&cmd.args, "/f")
            .unwrap_or_else(|| panic!("signtool sign must pass `/f <pfx>`: {:?}", cmd.args)),
    );
    match expected_timestamp_url {
        Some(url) => {
            assert_eq!(
                flag_value(&cmd.args, "/tr"),
                Some(url),
                "signtool sign must pass `/tr <url>` when configured: {:?}",
                cmd.args
            );
            assert!(
                flag_value(&cmd.args, "/td").is_some_and(|v| v.eq_ignore_ascii_case("SHA256")),
                "signtool sign must pass `/td SHA256` when timestamping: {:?}",
                cmd.args
            );
            assert_eq!(
                cmd.args.len(),
                12,
                "signtool sign with timestamp must pass exact flags: {:?}",
                cmd.args
            );
        }
        None => {
            assert!(
                !has_flag(&cmd.args, "/tr") && !has_flag(&cmd.args, "/td"),
                "signtool sign must omit `/tr` and `/td` when no timestamp URL is configured: {:?}",
                cmd.args
            );
            assert_eq!(
                cmd.args.len(),
                8,
                "signtool sign without timestamp must pass exact flags: {:?}",
                cmd.args
            );
        }
    }
    pfx
}

/// Checks `signtool verify /pa <msix>` arguments and ensures no secrets leak.
fn assert_signtool_verify_args(cmd: &Recorded, expected_msix: &Path, pfx: &Path, password: &str) {
    assert_eq!(
        cmd.args.first().map(String::as_str),
        Some("verify"),
        "signtool verify must run `verify`: {:?}",
        cmd.args
    );
    assert!(
        has_flag(&cmd.args, "/pa"),
        "signtool verify must pass `/pa`: {:?}",
        cmd.args
    );
    assert_eq!(
        cmd.args.last().map(Path::new),
        Some(expected_msix),
        "signtool verify must target staged .msix: {:?}",
        cmd.args
    );
    for arg in &cmd.args {
        assert!(!arg.contains(password), "verify leaked password: {arg:?}");
        assert!(
            !arg.contains(pfx.to_str().unwrap()),
            "verify leaked PFX path: {arg:?}"
        );
    }
}

/// Asserts that `failure.reason` contains no secret, PFX path, thumbprint,
/// publisher subject, or raw tool output token.
fn assert_error_redacted(label: &str, reason: &str, pfx: Option<&Path>) {
    let encoded_cert = base64(PLANTED_CERTIFICATE);
    let mut forbidden: Vec<String> = vec![
        PLANTED_PASSWORD.into(),
        "hunter2".into(),
        encoded_cert,
        THUMBPRINT.into(),
        THUMBPRINT.to_ascii_lowercase(),
        PLANTED_PUBLISHER.into(),
        PLANTED_PUB_TOKEN.into(),
        PLANTED_ORG_TOKEN.into(),
        PLANTED_DISPLAY.into(),
        PLANTED_IDENTITY.into(),
        PLANTED_MAKEAPPX_RAW.into(),
        PLANTED_SIGNTOOL_RAW.into(),
        PLANTED_VERIFY_RAW.into(),
        "xtask-signing-".into(),
        "certificate.pfx".into(),
    ];
    if let Some(pfx) = pfx {
        forbidden.push(pfx.display().to_string());
        if let Some(parent) = pfx.parent() {
            forbidden.push(parent.display().to_string());
        }
    }
    for token in &forbidden {
        assert!(
            !reason.contains(token.as_str()),
            "{label}: error leaked {token:?} in {reason:?}"
        );
    }
}

#[derive(Debug, Default, Clone)]
struct LayoutSnapshot {
    manifest: String,
    exe_bytes: Vec<u8>,
    exe_name: String,
    logo_50_bytes: Vec<u8>,
    logo_150_bytes: Vec<u8>,
    logo_44_bytes: Vec<u8>,
}

fn watch_msix_layout(
    runner: &mut FakeRunner,
    expected_exe_name: &str,
) -> Arc<Mutex<Option<LayoutSnapshot>>> {
    let captured = Arc::new(Mutex::new(None));
    let seen = captured.clone();
    let exe_name = expected_exe_name.to_owned();
    runner.on_command = Some(Box::new(move |cmd| {
        if cmd.program.eq_ignore_ascii_case("makeappx")
            && cmd.args.first().map(String::as_str) == Some("pack")
            && let Some(dir) = flag_value(&cmd.args, "/d")
        {
            let layout = Path::new(dir);
            let manifest = std::fs::read_to_string(layout.join("AppxManifest.xml"))
                .expect("AppxManifest.xml must exist in layout before MakeAppx runs");
            let exe_path = layout.join(&exe_name);
            let exe_bytes = std::fs::read(&exe_path).unwrap_or_else(|e| {
                panic!(
                    "packed executable {} must exist in layout before MakeAppx runs: {e}",
                    exe_path.display()
                )
            });
            let doc = roxmltree::Document::parse(&manifest)
                .expect("staged AppxManifest.xml must be well-formed XML");
            let root = doc.root_element();
            let props = child_ns(root, NS_FOUNDATION, "Properties").unwrap();
            let logo_50 = child_ns(props, NS_FOUNDATION, "Logo")
                .and_then(|n| n.text())
                .unwrap();
            let app = child_ns(
                child_ns(root, NS_FOUNDATION, "Applications").unwrap(),
                NS_FOUNDATION,
                "Application",
            )
            .unwrap();
            let visual = child_ns(app, NS_UAP, "VisualElements").unwrap();
            let logo_150 = visual.attribute("Square150x150Logo").unwrap();
            let logo_44 = visual.attribute("Square44x44Logo").unwrap();

            assert!(
                layout.join("Assets").is_dir(),
                "Assets directory must exist in layout before MakeAppx runs"
            );
            *seen.lock().unwrap() = Some(LayoutSnapshot {
                manifest: manifest.clone(),
                exe_bytes,
                exe_name: exe_name.clone(),
                logo_50_bytes: std::fs::read(resolve_manifest_asset(layout, logo_50)).unwrap(),
                logo_150_bytes: std::fs::read(resolve_manifest_asset(layout, logo_150)).unwrap(),
                logo_44_bytes: std::fs::read(resolve_manifest_asset(layout, logo_44)).unwrap(),
            });
        }
    }));
    captured
}

#[test]
fn msix_store_builds_lays_out_packs_and_publishes_without_signing() {
    for (folder_name, name, version, icon_rgba) in [
        ("plain", "Lab", "1.0.0", [180, 40, 60, 255]),
        ("spaced", "Lab Notes Pro", "1.2.0", [30, 120, 210, 255]),
        ("special", "Lab & Co", "2.1.3", [45, 160, 90, 255]),
    ] {
        let temp = tempdir();
        let cfg_dir = temp.path().join(format!("cfg-{folder_name}"));
        let config = write_msix_config(&cfg_dir, name, version, None, None, true, icon_rgba);
        let out = temp.path().join(format!("out-{folder_name}"));
        let preview_out = temp.path().join(format!("preview-{folder_name}"));

        // Generate preview first so we can verify layout matches preview exactly.
        let mut preview_runner = FakeRunner::new(temp.path());
        let preview = preview_msix(
            &WindowsArgs {
                manifest_only: true,
                ..msix_args(&config, &preview_out, MsixProfile::Store)
            },
            &non_windows_host("macos"),
            &Interrupt::default(),
            &mut preview_runner,
        )
        .expect("preview should succeed");
        let preview_manifest = std::fs::read_to_string(&preview.manifest).unwrap();

        // Store build needs MakeAppx.exe only: no signtool, no ISCC, no tar, no secrets.
        let host = msix_host(temp.path(), true, false);
        let mut runner = FakeRunner::new(temp.path());
        let custom_binary = format!("x64-binary-for-{folder_name}").into_bytes();
        let expected_x64_exe = plant_x64_target_binary(&runner, &custom_binary);
        let custom_msix = format!("packed-msix-{folder_name}").into_bytes();
        runner.msix_bytes = custom_msix.clone();

        let expected_exe_name = format!("{name}.exe");
        let layout = watch_msix_layout(&mut runner, &expected_exe_name);

        let bundled = bundle_windows_msix(
            &msix_args(&config, &out, MsixProfile::Store),
            &host,
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_or_else(|e| panic!("{folder_name}: store MSIX build should succeed: {e}"));

        let expected_msix_name = format!("{name}-{version}-x64.msix");
        let expected_path = out.join(&expected_msix_name);
        let expected_sha = expected_digest(&runner, &custom_msix);
        assert_valid_sha256_hex(&bundled.msix.1);
        assert_eq!(
            bundled,
            MsixBundled {
                msix: (expected_path.clone(), expected_sha),
                symbols: None,
            }
        );
        assert_eq!(std::fs::read(&expected_path).unwrap(), custom_msix);
        assert_eq!(
            entries(&out),
            vec![expected_msix_name.clone()],
            "{folder_name}: only the published .msix remains in --out"
        );
        assert_no_staging_left_in(&out);

        // `cargo build --release --target x86_64-pc-windows-msvc` ran exactly once.
        let builds: Vec<&Recorded> = runner
            .commands
            .iter()
            .filter(|cmd| {
                cmd.program.eq_ignore_ascii_case("cargo")
                    && cmd.args.first().map(String::as_str) == Some("build")
            })
            .collect();
        assert_eq!(builds.len(), 1, "{folder_name}: expected one cargo build");
        let build = builds[0];
        assert!(build.args.iter().any(|a| a == "--release"), "{build:?}");
        assert!(
            build.args.iter().any(|a| a == "--no-default-features"),
            "{build:?}"
        );
        assert_eq!(
            cargo_target_arg(&build.args),
            Some(MSIX_X64_TARGET),
            "{folder_name}: cargo build must pass `--target {MSIX_X64_TARGET}`: {build:?}"
        );
        assert!(
            build
                .args
                .iter()
                .any(|a| a == "--message-format=json-render-diagnostics"),
            "{build:?}"
        );
        assert_eq!(
            env(build, "PRODUCT_CONFIG"),
            Some(Some(config.to_str().unwrap())),
            "cargo build must receive PRODUCT_CONFIG"
        );
        assert_eq!(
            env(build, "WINDOWS_CERTIFICATE"),
            Some(None),
            "cargo build must strip WINDOWS_CERTIFICATE"
        );
        assert_eq!(
            env(build, "WINDOWS_CERTIFICATE_PASSWORD"),
            Some(None),
            "cargo build must strip WINDOWS_CERTIFICATE_PASSWORD"
        );

        // MakeAppx ran once after build, with validation on (no /nv), and no signtool ran.
        let build_idx = runner
            .commands
            .iter()
            .position(|cmd| {
                cmd.program.eq_ignore_ascii_case("cargo")
                    && cmd.args.first().map(String::as_str) == Some("build")
            })
            .unwrap();
        let makeappx_cmds: Vec<(usize, &Recorded)> = runner
            .commands
            .iter()
            .enumerate()
            .filter(|(_, cmd)| cmd.program.eq_ignore_ascii_case("makeappx"))
            .collect();
        assert_eq!(
            makeappx_cmds.len(),
            1,
            "{folder_name}: expected one MakeAppx pack"
        );
        let (pack_idx, pack_cmd) = makeappx_cmds[0];
        assert!(build_idx < pack_idx, "build must precede MakeAppx pack");
        assert_eq!(
            pack_cmd.path,
            temp.path().join("sdk/MakeAppx.exe"),
            "MakeAppx must be invoked by full path"
        );
        assert_makeappx_pack_args(pack_cmd, &out, &expected_msix_name);
        assert!(
            !runner
                .commands
                .iter()
                .any(|cmd| cmd.program.eq_ignore_ascii_case("signtool")),
            "{folder_name}: store profile must never invoke signtool"
        );

        // Verify staged layout: executable comes from target/x86_64-pc-windows-msvc/release/,
        // manifest and logos match preview, Executable == <Name>.exe.
        let staged = layout
            .lock()
            .unwrap()
            .clone()
            .expect("MakeAppx must have seen staged layout");
        assert_eq!(
            staged.exe_bytes,
            custom_binary,
            "{folder_name}: packed exe must come from {}",
            expected_x64_exe.display()
        );
        let product = yard_build_config::read(&config).unwrap();
        let expected_manifest = msix_manifest(&product, MsixProfile::Store).unwrap();
        assert_eq!(staged.manifest, expected_manifest);
        assert_eq!(staged.manifest, preview_manifest);

        let doc = roxmltree::Document::parse(&staged.manifest).unwrap();
        let app = child_ns(
            child_ns(doc.root_element(), NS_FOUNDATION, "Applications").unwrap(),
            NS_FOUNDATION,
            "Application",
        )
        .unwrap();
        assert_eq!(
            app.attribute("Executable"),
            Some(staged.exe_name.as_str()),
            "{folder_name}: manifest Executable must equal packed <Name>.exe"
        );

        // Verify logos match preview sizes and bytes.
        let check_png = |bytes: &[u8], expected_size: (u32, u32)| {
            let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
                .unwrap()
                .to_rgba8();
            assert_eq!(img.dimensions(), expected_size);
            assert_eq!(img.get_pixel(0, 0).0, icon_rgba);
        };
        check_png(&staged.logo_50_bytes, (50, 50));
        check_png(&staged.logo_150_bytes, (150, 150));
        check_png(&staged.logo_44_bytes, (44, 44));
        assert_png_size_and_color(&preview.assets.join("icon-50.png"), (50, 50), icon_rgba);
        assert_eq!(
            staged.logo_50_bytes,
            std::fs::read(preview.assets.join("icon-50.png")).unwrap()
        );
        assert_eq!(
            staged.logo_150_bytes,
            std::fs::read(preview.assets.join("icon-150.png")).unwrap()
        );
        assert_eq!(
            staged.logo_44_bytes,
            std::fs::read(preview.assets.join("icon-44.png")).unwrap()
        );
    }
}

#[test]
fn msix_store_does_not_sign_even_when_signing_config_and_secrets_are_present() {
    let _signing_guard = lock_signing_temp();
    let temp = tempdir();
    let config = write_msix_config(
        &temp.path().join("cfg"),
        "Lab",
        "1.0.0",
        None,
        Some("http://timestamp.digicert.com"),
        false,
        [80, 90, 200, 255],
    );
    let out = temp.path().join("out");
    let before_folders = signing_folders_in_temp();
    let mut runner = FakeRunner::new(temp.path());

    let bundled = bundle_windows_msix(
        &msix_args(&config, &out, MsixProfile::Store),
        &msix_host(temp.path(), true, true),
        &secrets(),
        &Interrupt::default(),
        &mut runner,
    )
    .expect("store MSIX should succeed without signing");

    assert!(bundled.msix.0.is_file());
    assert!(
        !runner
            .commands
            .iter()
            .any(|cmd| cmd.program.eq_ignore_ascii_case("signtool")),
        "store profile must not sign even when signing config and secrets are set"
    );
    assert_eq!(
        signing_folders_in_temp(),
        before_folders,
        "store profile must not leave any PFX folder behind"
    );
}

#[test]
fn msix_sideload_packs_signs_without_timestamp_verifies_and_cleans_pfx() {
    let _signing_guard = lock_signing_temp();
    let temp = tempdir();
    // Sideload allows 0.x versions (0.1.0 -> 0.1.0.0) and requires no [release.windows.signing] table.
    let config = write_msix_config(
        &temp.path().join("cfg"),
        "Lab",
        "0.1.0",
        None,
        None,
        true,
        [100, 180, 60, 255],
    );
    let out = temp.path().join("out");
    let host = msix_host(temp.path(), true, true);
    let mut runner = FakeRunner::new(temp.path());
    let sideload_binary = b"x64-sideload-binary";
    let expected_x64_exe = plant_x64_target_binary(&runner, sideload_binary);

    let pfx_observed = Arc::new(Mutex::new(None::<(PathBuf, Vec<u8>, u32)>));
    let seen_pfx = pfx_observed.clone();
    let exe_observed = Arc::new(Mutex::new(None::<Vec<u8>>));
    let seen_exe = exe_observed.clone();
    runner.on_command = Some(Box::new(move |cmd| {
        if cmd.program.eq_ignore_ascii_case("makeappx")
            && cmd.args.first().map(String::as_str) == Some("pack")
            && let Some(dir) = flag_value(&cmd.args, "/d")
        {
            let bytes = std::fs::read(Path::new(dir).join("Lab.exe"))
                .expect("packed Lab.exe must exist in layout before MakeAppx runs");
            *seen_exe.lock().unwrap() = Some(bytes);
        }
        if cmd.program.eq_ignore_ascii_case("signtool")
            && cmd.args.first().map(String::as_str) == Some("sign")
            && let Some(pfx_str) = flag_value(&cmd.args, "/f")
        {
            let pfx_path = PathBuf::from(pfx_str);
            let bytes = std::fs::read(&pfx_path).expect("PFX file must exist during signtool sign");
            #[cfg(unix)]
            let mode = {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::metadata(pfx_path.parent().unwrap())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777
            };
            #[cfg(not(unix))]
            let mode = 0o700;
            *seen_pfx.lock().unwrap() = Some((pfx_path, bytes, mode));
        }
    }));

    let bundled = bundle_windows_msix(
        &msix_args(&config, &out, MsixProfile::Sideload),
        &host,
        &secrets(),
        &Interrupt::default(),
        &mut runner,
    )
    .expect("sideload MSIX without timestamp URL should succeed");

    let expected_name = "Lab-0.1.0-x64.msix";
    assert_eq!(bundled.msix.0, out.join(expected_name));
    assert_valid_sha256_hex(&bundled.msix.1);
    assert_eq!(bundled.msix.1, expected_digest(&runner, &runner.msix_bytes));
    assert_eq!(std::fs::read(&bundled.msix.0).unwrap(), runner.msix_bytes);
    assert_no_staging_left_in(&out);

    let pack_idx = runner
        .commands
        .iter()
        .position(|c| c.program.eq_ignore_ascii_case("makeappx"))
        .expect("MakeAppx pack must run");
    let sign_idx = runner
        .commands
        .iter()
        .position(|c| {
            c.program.eq_ignore_ascii_case("signtool")
                && c.args.first().map(String::as_str) == Some("sign")
        })
        .expect("signtool sign must run");
    let verify_idx = runner
        .commands
        .iter()
        .position(|c| {
            c.program.eq_ignore_ascii_case("signtool")
                && c.args.first().map(String::as_str) == Some("verify")
        })
        .expect("signtool verify must run");
    assert!(
        pack_idx < sign_idx && sign_idx < verify_idx,
        "expected pack < sign < verify, got ({pack_idx}, {sign_idx}, {verify_idx}): {:?}",
        runner.programs()
    );

    let (_, staged_msix) =
        assert_makeappx_pack_args(&runner.commands[pack_idx], &out, expected_name);
    let sign_cmd = &runner.commands[sign_idx];
    assert_eq!(sign_cmd.path, temp.path().join("sdk/signtool.exe"));
    let pfx_path = assert_signtool_sign_args(sign_cmd, &staged_msix, PLANTED_PASSWORD, None);

    let verify_cmd = &runner.commands[verify_idx];
    assert_eq!(verify_cmd.path, temp.path().join("sdk/signtool.exe"));
    assert_signtool_verify_args(verify_cmd, &staged_msix, &pfx_path, PLANTED_PASSWORD);

    // PFX file checks: decoded secret, private temp folder, never under --out, removed after run.
    let (observed_path, observed_bytes, _mode) = pfx_observed
        .lock()
        .unwrap()
        .clone()
        .expect("PFX must be written before signtool sign");
    assert_eq!(observed_path, pfx_path);
    assert_eq!(observed_bytes, PLANTED_CERTIFICATE);
    let pfx_folder = pfx_path.parent().unwrap();
    assert_eq!(pfx_folder.parent(), Some(std::env::temp_dir().as_path()));
    assert!(
        !pfx_path.starts_with(&out),
        "PFX must never live under --out"
    );
    #[cfg(unix)]
    assert_eq!(_mode, 0o700, "PFX folder must be private (0700)");
    assert!(!pfx_folder.exists(), "PFX folder must be removed after run");

    // `signtool` must run via Runner::capture so raw output never leaks unredacted.
    assert!(
        runner
            .captured
            .iter()
            .any(|p| p.eq_ignore_ascii_case("signtool")),
        "signtool must run through Runner::capture: {:?}",
        runner.captured
    );

    // Sideload must also build explicitly for x86_64-pc-windows-msvc and pack from that folder.
    let build = runner
        .commands
        .iter()
        .find(|cmd| {
            cmd.program.eq_ignore_ascii_case("cargo")
                && cmd.args.first().map(String::as_str) == Some("build")
        })
        .expect("cargo build must run");
    assert_eq!(
        cargo_target_arg(&build.args),
        Some(MSIX_X64_TARGET),
        "sideload cargo build must pass `--target {MSIX_X64_TARGET}`: {build:?}"
    );
    assert_eq!(
        exe_observed.lock().unwrap().as_deref(),
        Some(sideload_binary.as_slice()),
        "sideload packed exe must come from {}",
        expected_x64_exe.display()
    );
}

#[test]
fn msix_sideload_with_timestamp_url_passes_tr_and_td_sha256() {
    let _signing_guard = lock_signing_temp();
    let temp = tempdir();
    let timestamp_url = "http://timestamp.example.test/rfc3161";
    let config = write_msix_config(
        &temp.path().join("cfg"),
        "Lab",
        "1.0.0",
        Some("1.0.0.7"),
        Some(timestamp_url),
        false,
        [20, 140, 160, 255],
    );
    let out = temp.path().join("out");
    let mut runner = FakeRunner::new(temp.path());

    let bundled = bundle_windows_msix(
        &msix_args(&config, &out, MsixProfile::Sideload),
        &msix_host(temp.path(), true, true),
        &secrets(),
        &Interrupt::default(),
        &mut runner,
    )
    .expect("sideload MSIX with timestamp URL should succeed");

    assert_eq!(bundled.msix.0, out.join("Lab-1.0.0-x64.msix"));

    let pack_cmd = runner
        .commands
        .iter()
        .find(|c| c.program.eq_ignore_ascii_case("makeappx"))
        .unwrap();
    let (_, staged_msix) = assert_makeappx_pack_args(pack_cmd, &out, "Lab-1.0.0-x64.msix");

    let sign_cmd = runner
        .commands
        .iter()
        .find(|c| {
            c.program.eq_ignore_ascii_case("signtool")
                && c.args.first().map(String::as_str) == Some("sign")
        })
        .unwrap();
    let pfx_path = assert_signtool_sign_args(
        sign_cmd,
        &staged_msix,
        PLANTED_PASSWORD,
        Some(timestamp_url),
    );
    assert!(!pfx_path.parent().unwrap().exists());

    let verify_cmd = runner
        .commands
        .iter()
        .find(|c| {
            c.program.eq_ignore_ascii_case("signtool")
                && c.args.first().map(String::as_str) == Some("verify")
        })
        .unwrap();
    assert_signtool_verify_args(verify_cmd, &staged_msix, &pfx_path, PLANTED_PASSWORD);
}

#[test]
fn msix_tools_discovery_path_precedence_windows_kits_highest_version_and_absolute() {
    let _signing_guard = lock_signing_temp();
    // 1. Highest numeric version in Windows Kits when not on PATH.
    {
        let temp = tempdir();
        let config = write_msix_config(
            &temp.path().join("cfg"),
            "Lab",
            "1.0.0",
            None,
            None,
            false,
            [90, 90, 90, 255],
        );
        let kits = temp.path().join("Program Files (x86)/Windows Kits/10/bin");
        for version in [
            "10.0.19041.0",
            "10.0.22621.0",
            "10.0.9200.0",
            "not-a-version",
        ] {
            let x64 = kits.join(version).join("x64");
            std::fs::create_dir_all(&x64).unwrap();
            std::fs::write(x64.join("MakeAppx.exe"), b"").unwrap();
            std::fs::write(x64.join("signtool.exe"), b"").unwrap();
        }
        let mut host = msix_host(temp.path(), false, false);
        host.program_files_x86 = Some(temp.path().join("Program Files (x86)").into_os_string());
        let mut runner = FakeRunner::new(temp.path());

        bundle_windows_msix(
            &msix_args(&config, &temp.path().join("out"), MsixProfile::Sideload),
            &host,
            &secrets(),
            &Interrupt::default(),
            &mut runner,
        )
        .expect("should find MakeAppx.exe and signtool.exe in highest Windows Kit");

        let pack_cmd = runner
            .commands
            .iter()
            .find(|c| c.program.eq_ignore_ascii_case("makeappx"))
            .unwrap();
        let sign_cmd = runner
            .commands
            .iter()
            .find(|c| {
                c.program.eq_ignore_ascii_case("signtool")
                    && c.args.first().map(String::as_str) == Some("sign")
            })
            .unwrap();
        assert_eq!(pack_cmd.path, kits.join("10.0.22621.0/x64/MakeAppx.exe"));
        assert_eq!(sign_cmd.path, kits.join("10.0.22621.0/x64/signtool.exe"));
    }

    // 2. PATH takes precedence over Windows Kits.
    {
        let temp = tempdir();
        let config = write_msix_config(
            &temp.path().join("cfg"),
            "Lab",
            "1.0.0",
            None,
            None,
            false,
            [90, 90, 90, 255],
        );
        let kits_x64 = temp
            .path()
            .join("Program Files (x86)/Windows Kits/10/bin/10.0.26100.0/x64");
        std::fs::create_dir_all(&kits_x64).unwrap();
        std::fs::write(kits_x64.join("MakeAppx.exe"), b"").unwrap();
        std::fs::write(kits_x64.join("signtool.exe"), b"").unwrap();

        let mut host = msix_host(temp.path(), true, true);
        host.program_files_x86 = Some(temp.path().join("Program Files (x86)").into_os_string());
        let mut runner = FakeRunner::new(temp.path());

        bundle_windows_msix(
            &msix_args(&config, &temp.path().join("out"), MsixProfile::Sideload),
            &host,
            &secrets(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap();

        let pack_cmd = runner
            .commands
            .iter()
            .find(|c| c.program.eq_ignore_ascii_case("makeappx"))
            .unwrap();
        let sign_cmd = runner
            .commands
            .iter()
            .find(|c| {
                c.program.eq_ignore_ascii_case("signtool")
                    && c.args.first().map(String::as_str) == Some("sign")
            })
            .unwrap();
        assert_eq!(pack_cmd.path, temp.path().join("sdk/MakeAppx.exe"));
        assert_eq!(sign_cmd.path, temp.path().join("sdk/signtool.exe"));
    }

    // 3. Relative PATH entries are made absolute.
    {
        let temp = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("msix-sdk-relative-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        std::fs::create_dir_all(&temp).unwrap();
        let mut host = msix_host(&temp, true, true);
        let sdk = temp.join("sdk");
        let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
        let target = sdk.canonicalize().unwrap();
        let cwd_parts: Vec<_> = cwd.components().collect();
        let target_parts: Vec<_> = target.components().collect();
        if cwd_parts.first() == target_parts.first() {
            let common = cwd_parts
                .iter()
                .zip(&target_parts)
                .take_while(|(a, b)| a == b)
                .count();
            let mut rel: PathBuf =
                std::iter::repeat_n(Path::new(".."), cwd_parts.len() - common).collect();
            for part in &target_parts[common..] {
                rel.push(part);
            }
            host.path = Some(rel.into_os_string());
            let config = write_msix_config(
                &temp.join("cfg"),
                "Lab",
                "1.0.0",
                None,
                None,
                false,
                [90, 90, 90, 255],
            );
            let mut runner = FakeRunner::new(&temp);
            let result = bundle_windows_msix(
                &msix_args(&config, &temp.join("out"), MsixProfile::Sideload),
                &host,
                &secrets(),
                &Interrupt::default(),
                &mut runner,
            );
            let pack_path = runner
                .commands
                .iter()
                .find(|c| c.program.eq_ignore_ascii_case("makeappx"))
                .map(|c| c.path.clone());
            let sign_path = runner
                .commands
                .iter()
                .find(|c| c.program.eq_ignore_ascii_case("signtool"))
                .map(|c| c.path.clone());
            let _ = std::fs::remove_dir_all(&temp);
            result.unwrap();
            assert!(pack_path.unwrap().is_absolute());
            assert!(sign_path.unwrap().is_absolute());
        } else {
            let _ = std::fs::remove_dir_all(&temp);
        }
    }
}

#[test]
fn msix_refusals_stop_before_building_and_leave_out_untouched() {
    let _signing_guard = lock_signing_temp();
    let temp = tempdir();
    let valid_cfg = write_msix_config(
        &temp.path().join("cfg-valid"),
        "Lab",
        "1.0.0",
        None,
        None,
        false,
        [120, 40, 200, 255],
    );
    let zero_major_cfg = write_msix_config(
        &temp.path().join("cfg-zero-major"),
        "Lab",
        "0.1.0",
        None,
        None,
        false,
        [120, 40, 200, 255],
    );
    let bad_rev_cfg = write_msix_config(
        &temp.path().join("cfg-bad-rev"),
        "Lab",
        "1.0.0",
        Some("1.2.3.1"),
        None,
        false,
        [120, 40, 200, 255],
    );
    let bad_ts_cfg = write_msix_config(
        &temp.path().join("cfg-bad-ts"),
        "Lab",
        "1.0.0",
        None,
        Some("http://ts.example/a\"b"),
        false,
        [120, 40, 200, 255],
    );
    let plain_cfg = under_test("plain");

    let existing_out = temp.path().join("existing-out");
    std::fs::create_dir_all(&existing_out).unwrap();
    std::fs::write(existing_out.join("keep.txt"), b"untouched").unwrap();
    std::fs::write(existing_out.join("Lab-1.0.0-x64.msix"), b"previous-msix").unwrap();
    let before = dir_snapshot(&existing_out);

    let full_host = msix_host(temp.path(), true, true);
    let no_makeappx_host = msix_host(&temp.path().join("h-nomake"), false, true);
    let no_signtool_host = msix_host(&temp.path().join("h-nosign"), true, false);

    type RefusalCase<'a> = (
        &'a str,
        WindowsArgs,
        WindowsHost,
        WindowsSecrets,
        &'a str,
        Option<&'a str>,
    );
    let cases: Vec<RefusalCase<'_>> = vec![
        // Non-Windows hosts refused before building.
        (
            "macos host store",
            msix_args(&valid_cfg, &existing_out, MsixProfile::Store),
            non_windows_host("macos"),
            WindowsSecrets::default(),
            "arguments",
            None,
        ),
        (
            "linux host sideload",
            msix_args(&valid_cfg, &existing_out, MsixProfile::Sideload),
            non_windows_host("linux"),
            secrets(),
            "arguments",
            None,
        ),
        // Invalid CLI arguments refused before building.
        (
            "format inno passed to bundle_windows_msix",
            WindowsArgs {
                format: WindowsFormat::Inno,
                ..msix_args(&valid_cfg, &existing_out, MsixProfile::Store)
            },
            full_host.clone(),
            WindowsSecrets::default(),
            "arguments",
            None,
        ),
        (
            "manifest_only passed to bundle_windows_msix",
            WindowsArgs {
                manifest_only: true,
                ..msix_args(&valid_cfg, &existing_out, MsixProfile::Store)
            },
            full_host.clone(),
            WindowsSecrets::default(),
            "arguments",
            Some("preview"),
        ),
        (
            "--dev refused for MSIX",
            WindowsArgs {
                dev: true,
                ..msix_args(&valid_cfg, &existing_out, MsixProfile::Store)
            },
            full_host.clone(),
            WindowsSecrets::default(),
            "arguments",
            None,
        ),
        (
            "--env refused for MSIX",
            WindowsArgs {
                env: vec!["YARD_HOME=C:\\temp".into()],
                ..msix_args(&valid_cfg, &existing_out, MsixProfile::Store)
            },
            full_host.clone(),
            WindowsSecrets::default(),
            "arguments",
            None,
        ),
        (
            "missing --msix-profile",
            WindowsArgs {
                msix_profile: None,
                ..msix_args(&valid_cfg, &existing_out, MsixProfile::Store)
            },
            full_host.clone(),
            WindowsSecrets::default(),
            "arguments",
            None,
        ),
        (
            "missing --arch",
            WindowsArgs {
                arch: None,
                ..msix_args(&valid_cfg, &existing_out, MsixProfile::Store)
            },
            full_host.clone(),
            WindowsSecrets::default(),
            "arguments",
            None,
        ),
        (
            "--arch arm64 refused",
            WindowsArgs {
                arch: Some("arm64".into()),
                ..msix_args(&valid_cfg, &existing_out, MsixProfile::Store)
            },
            full_host.clone(),
            WindowsSecrets::default(),
            "arguments",
            None,
        ),
        // Missing SDK tools refused before building.
        (
            "missing MakeAppx.exe for store",
            msix_args(&valid_cfg, &existing_out, MsixProfile::Store),
            no_makeappx_host.clone(),
            WindowsSecrets::default(),
            "tools",
            Some("makeappx"),
        ),
        (
            "missing MakeAppx.exe for sideload",
            msix_args(&valid_cfg, &existing_out, MsixProfile::Sideload),
            no_makeappx_host,
            secrets(),
            "tools",
            Some("makeappx"),
        ),
        (
            "missing signtool.exe for sideload",
            msix_args(&valid_cfg, &existing_out, MsixProfile::Sideload),
            no_signtool_host,
            secrets(),
            "tools",
            Some("signtool"),
        ),
        // Missing / invalid signing secrets refused before building for sideload.
        (
            "sideload missing both secrets",
            msix_args(&valid_cfg, &existing_out, MsixProfile::Sideload),
            full_host.clone(),
            WindowsSecrets::default(),
            "secrets",
            Some("WINDOWS_CERTIFICATE"),
        ),
        (
            "sideload missing WINDOWS_CERTIFICATE",
            msix_args(&valid_cfg, &existing_out, MsixProfile::Sideload),
            full_host.clone(),
            WindowsSecrets {
                certificate: None,
                ..secrets()
            },
            "secrets",
            Some("WINDOWS_CERTIFICATE"),
        ),
        (
            "sideload missing WINDOWS_CERTIFICATE_PASSWORD",
            msix_args(&valid_cfg, &existing_out, MsixProfile::Sideload),
            full_host.clone(),
            WindowsSecrets {
                certificate_password: None,
                ..secrets()
            },
            "secrets",
            Some("WINDOWS_CERTIFICATE_PASSWORD"),
        ),
        (
            "sideload empty WINDOWS_CERTIFICATE_PASSWORD",
            msix_args(&valid_cfg, &existing_out, MsixProfile::Sideload),
            full_host.clone(),
            WindowsSecrets {
                certificate_password: Some(String::new()),
                ..secrets()
            },
            "secrets",
            Some("WINDOWS_CERTIFICATE_PASSWORD"),
        ),
        (
            "sideload invalid base64 WINDOWS_CERTIFICATE",
            msix_args(&valid_cfg, &existing_out, MsixProfile::Sideload),
            full_host.clone(),
            WindowsSecrets {
                certificate: Some("not valid base64 hunter2!".into()),
                ..secrets()
            },
            "secrets",
            Some("WINDOWS_CERTIFICATE"),
        ),
        // Invalid config refused before building.
        (
            "missing [release.windows.msix]",
            msix_args(&plain_cfg, &existing_out, MsixProfile::Store),
            full_host.clone(),
            WindowsSecrets::default(),
            "config",
            None,
        ),
        (
            "store zero major version",
            msix_args(&zero_major_cfg, &existing_out, MsixProfile::Store),
            full_host.clone(),
            WindowsSecrets::default(),
            "config",
            None,
        ),
        (
            "store non-zero revision",
            msix_args(&bad_rev_cfg, &existing_out, MsixProfile::Store),
            full_host.clone(),
            WindowsSecrets::default(),
            "config",
            None,
        ),
        (
            "timestamp_url with double quote on sideload",
            msix_args(&bad_ts_cfg, &existing_out, MsixProfile::Sideload),
            full_host.clone(),
            secrets(),
            "config",
            None,
        ),
    ];

    for (label, args, host, sec, expected_step, expected_hint) in cases {
        let mut runner = FakeRunner::new(temp.path());
        let Err(err) = bundle_windows_msix(&args, &host, &sec, &Interrupt::default(), &mut runner)
        else {
            panic!("{label} must be refused");
        };
        assert!(err.is_refusal(), "{label} must be a refusal: {err:?}");
        assert_eq!(err.step, expected_step, "{label}: {err:?}");
        if let Some(hint) = expected_hint {
            assert!(
                err.reason
                    .to_ascii_lowercase()
                    .contains(&hint.to_ascii_lowercase()),
                "{label}: expected {hint:?} in error: {err}"
            );
        }
        assert_error_redacted(label, &err.reason, None);
        assert_no_cargo_build(&runner);
        if expected_step == "arguments" {
            assert!(
                runner.commands.is_empty(),
                "{label}: argument refusal must run zero commands: {:?}",
                runner.commands
            );
        }
        assert_eq!(
            dir_snapshot(&existing_out),
            before,
            "{label}: refusal must leave --out untouched"
        );
    }

    // Absent --out is never created on refusal.
    let absent_out = temp.path().join("never-created");
    let mut runner = FakeRunner::new(temp.path());
    let _ = bundle_windows_msix(
        &msix_args(&valid_cfg, &absent_out, MsixProfile::Store),
        &non_windows_host("macos"),
        &WindowsSecrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap_err();
    assert!(!absent_out.exists(), "--out must not be created on refusal");
}

fn toml_basic_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if (c as u32) < 0x20 || matches!(c, '\u{FFFE}' | '\u{FFFF}') => {
                out.push_str(&format!("\\u{:04X}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[test]
fn msix_refusal_bad_msix_field_names_field_without_leaking_values() {
    let temp = tempdir();
    let existing_out = temp.path().join("existing-out");
    std::fs::create_dir_all(&existing_out).unwrap();
    std::fs::write(existing_out.join("keep.txt"), b"untouched").unwrap();
    let before = dir_snapshot(&existing_out);
    let host = msix_host(temp.path(), true, true);

    let bad_identity = "bad_name_7101";
    let bad_publisher = format!("not-a-dn-{PLANTED_PUB_TOKEN}");

    let cases: &[(&str, &str, &str, &str, &str)] = &[
        (
            "bad identity_name",
            bad_identity,
            PLANTED_PUBLISHER,
            "release.windows.msix.identity_name",
            bad_identity,
        ),
        (
            "reserved device identity_name",
            "CON.App",
            PLANTED_PUBLISHER,
            "release.windows.msix.identity_name",
            "CON.App",
        ),
        (
            "bad publisher",
            PLANTED_IDENTITY,
            &bad_publisher,
            "release.windows.msix.publisher",
            "not-a-dn",
        ),
    ];

    for (idx, (label, identity_name, publisher, expected_field, forbidden_value)) in
        cases.iter().enumerate()
    {
        let cfg_dir = temp.path().join(format!("cfg-bad-msix-{idx}"));
        std::fs::create_dir_all(&cfg_dir).unwrap();
        solid_icon(&cfg_dir.join("icon.png"), [120, 40, 200, 255]);
        let config = cfg_dir.join("product.toml");
        std::fs::write(
            &config,
            format!(
                "name = \"Lab\"\n\
                 version = \"1.0.0\"\n\
                 identifier = \"test.yard.msixpack\"\n\
                 url_scheme = \"yardmsix\"\n\
                 icon = \"icon.png\"\n\
                 \n\
                 [release.windows.msix]\n\
                 identity_name = {}\n\
                 publisher = {}\n\
                 publisher_display_name = {}\n",
                toml_basic_string(identity_name),
                toml_basic_string(publisher),
                toml_basic_string(PLANTED_DISPLAY),
            ),
        )
        .unwrap();

        for profile in [MsixProfile::Store, MsixProfile::Sideload] {
            let mut preview_runner = FakeRunner::new(temp.path());
            let preview_err = preview_msix(
                &WindowsArgs {
                    manifest_only: true,
                    ..msix_args(&config, &existing_out, profile)
                },
                &non_windows_host("macos"),
                &Interrupt::default(),
                &mut preview_runner,
            )
            .expect_err("preview_msix must refuse bad [release.windows.msix] field");
            assert!(
                preview_err.reason.contains(expected_field),
                "{label} ({profile:?}): preview_msix should name {expected_field:?}: {preview_err}"
            );

            let absent_out = temp
                .path()
                .join(format!("absent-bad-msix-{idx}-{profile:?}"));
            for out_dir in [&existing_out, &absent_out] {
                let mut runner = FakeRunner::new(temp.path());
                let Err(err) = bundle_windows_msix(
                    &msix_args(&config, out_dir, profile),
                    &host,
                    &secrets(),
                    &Interrupt::default(),
                    &mut runner,
                ) else {
                    panic!("{label} ({profile:?}) must be refused");
                };
                assert!(err.is_refusal(), "{label} ({profile:?}): {err:?}");
                assert_eq!(err.step, "config", "{label} ({profile:?}): {err:?}");
                assert!(
                    err.reason.contains(expected_field),
                    "{label} ({profile:?}): refusal must name {expected_field:?}: {err}"
                );
                assert_error_redacted(label, &err.reason, None);
                assert!(
                    !err.reason.contains(forbidden_value),
                    "{label} ({profile:?}): refusal leaked bad value {forbidden_value:?}: {err}"
                );
                assert!(
                    !err.reason.contains(out_dir.to_str().unwrap()),
                    "{label} ({profile:?}): refusal leaked --out path: {err}"
                );
                assert_no_cargo_build(&runner);
            }
            assert_eq!(
                dir_snapshot(&existing_out),
                before,
                "{label} ({profile:?}): refusal must leave --out untouched"
            );
            assert!(
                !absent_out.exists(),
                "{label} ({profile:?}): refusal must not create --out"
            );
        }
    }
}

#[test]
fn msix_refusal_store_zero_major_version_names_field_without_leaking_values() {
    let temp = tempdir();
    let existing_out = temp.path().join("existing-out");
    std::fs::create_dir_all(&existing_out).unwrap();
    std::fs::write(existing_out.join("keep.txt"), b"untouched").unwrap();
    let before = dir_snapshot(&existing_out);
    let host = msix_host(temp.path(), true, true);

    let cases: &[(&str, &str, Option<&str>, &str)] = &[
        ("product version 0.1.0", "0.1.0", None, "0.1.0"),
        (
            "msix.version override 0.2.0.0",
            "1.0.0",
            Some("0.2.0.0"),
            "0.2.0.0",
        ),
    ];

    for (idx, (label, product_version, msix_version, forbidden_version)) in cases.iter().enumerate()
    {
        let config = write_msix_config(
            &temp.path().join(format!("cfg-zero-major-{idx}")),
            "Lab",
            product_version,
            *msix_version,
            None,
            false,
            [120, 40, 200, 255],
        );

        let product = yard_build_config::read(&config).unwrap();
        let manifest_err = msix_manifest(&product, MsixProfile::Store)
            .expect_err("msix_manifest must refuse Store major 0");
        assert!(
            manifest_err.contains("release.windows.msix.version"),
            "{label}: msix_manifest should name `release.windows.msix.version`: {manifest_err}"
        );

        let mut preview_runner = FakeRunner::new(temp.path());
        let preview_err = preview_msix(
            &WindowsArgs {
                manifest_only: true,
                ..msix_args(&config, &existing_out, MsixProfile::Store)
            },
            &non_windows_host("macos"),
            &Interrupt::default(),
            &mut preview_runner,
        )
        .expect_err("preview_msix must refuse Store major 0");
        assert!(
            preview_err.reason.contains("release.windows.msix.version"),
            "{label}: preview_msix should name `release.windows.msix.version`: {preview_err}"
        );

        let absent_out = temp.path().join(format!("absent-zero-major-{idx}"));
        for out_dir in [&existing_out, &absent_out] {
            let mut runner = FakeRunner::new(temp.path());
            let Err(err) = bundle_windows_msix(
                &msix_args(&config, out_dir, MsixProfile::Store),
                &host,
                &secrets(),
                &Interrupt::default(),
                &mut runner,
            ) else {
                panic!("{label} must be refused for Store");
            };
            assert!(err.is_refusal(), "{label}: {err:?}");
            assert_eq!(err.step, "config", "{label}: {err:?}");
            assert!(
                err.reason.contains("release.windows.msix.version"),
                "{label}: refusal must name `release.windows.msix.version`: {err}"
            );
            assert_error_redacted(label, &err.reason, None);
            assert!(
                !err.reason.contains(forbidden_version),
                "{label}: refusal leaked version value {forbidden_version:?}: {err}"
            );
            assert!(
                !err.reason.contains(out_dir.to_str().unwrap()),
                "{label}: refusal leaked --out path: {err}"
            );
            assert_no_cargo_build(&runner);
        }
        assert_eq!(
            dir_snapshot(&existing_out),
            before,
            "{label}: refusal must leave --out untouched"
        );
        assert!(
            !absent_out.exists(),
            "{label}: refusal must not create --out"
        );
    }
}

#[test]
fn msix_refusal_xml_invalid_file_type_name_names_field_without_leaking_values() {
    let temp = tempdir();
    let existing_out = temp.path().join("existing-out");
    std::fs::create_dir_all(&existing_out).unwrap();
    std::fs::write(existing_out.join("keep.txt"), b"untouched").unwrap();
    let before = dir_snapshot(&existing_out);
    let host = msix_host(temp.path(), true, true);

    let cases: &[(&str, String, String, &str, &str)] = &[
        (
            "file_types[0].name U+FFFE",
            "Doc\u{FFFE}PLANTED_BAD_FT_7301".into(),
            "Lab Notes".into(),
            "file_types[0].name",
            "PLANTED_BAD_FT_7301",
        ),
        (
            "file_types[1].name U+FFFF",
            "Lab Notes".into(),
            "Notes\u{FFFF}PLANTED_BAD_FT_7302".into(),
            "file_types[1].name",
            "PLANTED_BAD_FT_7302",
        ),
    ];

    for (idx, (label, ft0_name, ft1_name, expected_field, forbidden_token)) in
        cases.iter().enumerate()
    {
        let cfg_dir = temp.path().join(format!("cfg-xml-ft-{idx}"));
        std::fs::create_dir_all(&cfg_dir).unwrap();
        solid_icon(&cfg_dir.join("icon.png"), [120, 40, 200, 255]);
        let config = cfg_dir.join("product.toml");
        std::fs::write(
            &config,
            format!(
                "name = \"Lab\"\n\
                 version = \"1.0.0\"\n\
                 identifier = \"test.yard.msixpack\"\n\
                 url_scheme = \"yardmsix\"\n\
                 icon = \"icon.png\"\n\
                 \n\
                 [[file_types]]\n\
                 name = {}\n\
                 extensions = [\"labnote\"]\n\
                 mime_type = \"application/x-labnote\"\n\
                 \n\
                 [[file_types]]\n\
                 name = {}\n\
                 extensions = [\"ln\"]\n\
                 mime_type = \"text/x-labnote\"\n\
                 \n\
                 [release.windows.msix]\n\
                 identity_name = \"{PLANTED_IDENTITY}\"\n\
                 publisher = \"{PLANTED_PUBLISHER}\"\n\
                 publisher_display_name = \"{PLANTED_DISPLAY}\"\n",
                toml_basic_string(ft0_name),
                toml_basic_string(ft1_name),
            ),
        )
        .unwrap();

        let product = yard_build_config::read(&config)
            .expect("U+FFFE/U+FFFF passes config reader and must be refused by msix_manifest");

        for profile in [MsixProfile::Store, MsixProfile::Sideload] {
            let manifest_err = msix_manifest(&product, profile)
                .expect_err("msix_manifest must refuse XML-invalid file type name");
            assert!(
                manifest_err.contains(expected_field),
                "{label} ({profile:?}): msix_manifest should name {expected_field:?}: {manifest_err}"
            );

            let mut preview_runner = FakeRunner::new(temp.path());
            let preview_err = preview_msix(
                &WindowsArgs {
                    manifest_only: true,
                    ..msix_args(&config, &existing_out, profile)
                },
                &non_windows_host("macos"),
                &Interrupt::default(),
                &mut preview_runner,
            )
            .expect_err("preview_msix must refuse XML-invalid file type name");
            assert!(
                preview_err.reason.contains(expected_field),
                "{label} ({profile:?}): preview_msix should name {expected_field:?}: {preview_err}"
            );

            let absent_out = temp.path().join(format!("absent-xml-ft-{idx}-{profile:?}"));
            for out_dir in [&existing_out, &absent_out] {
                let mut runner = FakeRunner::new(temp.path());
                let Err(err) = bundle_windows_msix(
                    &msix_args(&config, out_dir, profile),
                    &host,
                    &secrets(),
                    &Interrupt::default(),
                    &mut runner,
                ) else {
                    panic!("{label} ({profile:?}) must be refused");
                };
                assert!(err.is_refusal(), "{label} ({profile:?}): {err:?}");
                assert_eq!(err.step, "config", "{label} ({profile:?}): {err:?}");
                assert!(
                    err.reason.contains(expected_field),
                    "{label} ({profile:?}): refusal must name {expected_field:?}: {err}"
                );
                assert_error_redacted(label, &err.reason, None);
                assert!(
                    !err.reason.contains(forbidden_token),
                    "{label} ({profile:?}): refusal leaked file type name value {forbidden_token:?}: {err}"
                );
                assert!(
                    !err.reason.contains(out_dir.to_str().unwrap()),
                    "{label} ({profile:?}): refusal leaked --out path: {err}"
                );
                assert_no_cargo_build(&runner);
            }
            assert_eq!(
                dir_snapshot(&existing_out),
                before,
                "{label} ({profile:?}): refusal must leave --out untouched"
            );
            assert!(
                !absent_out.exists(),
                "{label} ({profile:?}): refusal must not create --out"
            );
        }
    }
}

#[test]
fn msix_replaces_existing_package_atomically() {
    let temp = tempdir();
    let config = write_msix_config(
        &temp.path().join("cfg"),
        "Lab",
        "1.0.0",
        None,
        None,
        false,
        [10, 100, 200, 255],
    );
    let out = temp.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("Lab-1.0.0-x64.msix"), b"old-msix-package").unwrap();
    std::fs::write(out.join("keep.txt"), b"unrelated").unwrap();

    let mut runner = FakeRunner::new(temp.path());
    runner.msix_bytes = b"brand-new-msix-package".to_vec();

    let bundled = bundle_windows_msix(
        &msix_args(&config, &out, MsixProfile::Store),
        &msix_host(temp.path(), true, false),
        &WindowsSecrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .expect("replacing existing MSIX should succeed");

    assert_eq!(
        std::fs::read(&bundled.msix.0).unwrap(),
        b"brand-new-msix-package"
    );
    assert_eq!(std::fs::read(out.join("keep.txt")).unwrap(), b"unrelated");
    assert_eq!(entries(&out), vec!["Lab-1.0.0-x64.msix", "keep.txt"]);
    assert_no_staging_left_in(&out);
}

#[test]
fn msix_failures_leave_out_untouched_clean_staging_and_pfx_and_redact_errors() {
    let _signing_guard = lock_signing_temp();
    enum Case {
        CargoBuildFails,
        MakeAppxFails,
        MakeAppxNoFile,
        SigntoolSignFails,
        SigntoolVerifyFails,
        TargetIsDirectory,
        UndecodableIcon,
    }

    for (label, case) in [
        ("cargo build fails", Case::CargoBuildFails),
        ("MakeAppx exits non-zero", Case::MakeAppxFails),
        ("MakeAppx writes no file", Case::MakeAppxNoFile),
        ("signtool sign exits non-zero", Case::SigntoolSignFails),
        ("signtool verify exits non-zero", Case::SigntoolVerifyFails),
        ("publish target is a directory", Case::TargetIsDirectory),
        ("undecodable icon PNG", Case::UndecodableIcon),
    ] {
        let temp = tempdir();
        let cfg_dir = temp.path().join("cfg");
        let config = write_msix_config(
            &cfg_dir,
            "Lab",
            "1.0.0",
            None,
            Some("http://timestamp.example.test/rfc3161"),
            false,
            [200, 50, 50, 255],
        );
        if matches!(case, Case::UndecodableIcon) {
            std::fs::write(cfg_dir.join("icon.png"), undecodable_512_png()).unwrap();
        }

        let out = temp.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("keep.txt"), b"keep-me").unwrap();
        if matches!(case, Case::TargetIsDirectory) {
            let dir = out.join("Lab-1.0.0-x64.msix");
            std::fs::create_dir_all(dir.join("nested")).unwrap();
            std::fs::write(dir.join("nested/precious"), b"do-not-delete").unwrap();
        } else {
            std::fs::write(out.join("Lab-1.0.0-x64.msix"), b"previous-msix").unwrap();
        }
        let before = dir_snapshot(&out);
        let before_pfx_folders = signing_folders_in_temp();

        let mut runner = FakeRunner::new(temp.path());
        runner.makeappx_output = format!(
            "MakeAppx error {PLANTED_MAKEAPPX_RAW} {PLANTED_PUBLISHER} {PLANTED_PASSWORD}\r\n"
        );
        runner.signtool_output = format!(
            "SignTool error {PLANTED_SIGNTOOL_RAW} {PLANTED_PASSWORD} {THUMBPRINT} {PLANTED_PUBLISHER}\r\n"
        );
        runner.signtool_verify_output = Some(format!(
            "Verify error {PLANTED_VERIFY_RAW} {THUMBPRINT} {PLANTED_PUBLISHER}\r\n"
        ));

        let observed_pfx = Arc::new(Mutex::new(None::<PathBuf>));
        let seen_pfx = observed_pfx.clone();
        runner.on_command = Some(Box::new(move |cmd| {
            if cmd.program.eq_ignore_ascii_case("signtool")
                && cmd.args.first().map(String::as_str) == Some("sign")
                && let Some(pfx_str) = flag_value(&cmd.args, "/f")
            {
                *seen_pfx.lock().unwrap() = Some(PathBuf::from(pfx_str));
            }
        }));

        match case {
            Case::CargoBuildFails => runner.fail = Some("cargo build"),
            Case::MakeAppxFails => runner.fail = Some("MakeAppx"),
            Case::MakeAppxNoFile => runner.makeappx_writes_file = false,
            Case::SigntoolSignFails => runner.fail = Some("signtool sign"),
            Case::SigntoolVerifyFails => runner.fail = Some("signtool verify"),
            Case::TargetIsDirectory | Case::UndecodableIcon => {}
        }

        let err = bundle_windows_msix(
            &msix_args(&config, &out, MsixProfile::Sideload),
            &msix_host(temp.path(), true, true),
            &secrets(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_err();

        assert!(
            !err.is_refusal(),
            "{label}: expected real failure, not refusal: {err:?}"
        );
        assert_eq!(
            dir_snapshot(&out),
            before,
            "{label}: --out must remain byte-for-byte unchanged on failure"
        );
        assert_no_staging_left_in(&out);

        let pfx = observed_pfx.lock().unwrap().clone();
        if let Some(ref pfx_path) = pfx {
            assert!(
                !pfx_path.parent().unwrap().exists(),
                "{label}: PFX folder must be cleaned up on failure"
            );
        }
        assert_eq!(
            signing_folders_in_temp(),
            before_pfx_folders,
            "{label}: no new xtask-signing-* folder may remain in temp dir"
        );
        assert_error_redacted(label, &err.reason, pfx.as_deref());
    }
}

#[test]
fn msix_interrupt_stops_cleanly_and_cleans_staging_and_pfx() {
    let _signing_guard = lock_signing_temp();
    for stop_at in ["MakeAppx", "signtool"] {
        let temp = tempdir();
        let config = write_msix_config(
            &temp.path().join("cfg"),
            "Lab",
            "1.0.0",
            None,
            None,
            false,
            [30, 30, 200, 255],
        );
        let out = temp.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("Lab-1.0.0-x64.msix"), b"previous-msix").unwrap();
        let before = dir_snapshot(&out);
        let before_pfx_folders = signing_folders_in_temp();

        let interrupt = Interrupt::default();
        let signal = interrupt.clone();
        let observed_pfx = Arc::new(Mutex::new(None::<PathBuf>));
        let seen_pfx = observed_pfx.clone();
        let mut runner = FakeRunner::new(temp.path());
        runner.on_command = Some(Box::new(move |cmd| {
            if cmd.program.eq_ignore_ascii_case("signtool")
                && cmd.args.first().map(String::as_str) == Some("sign")
                && let Some(pfx_str) = flag_value(&cmd.args, "/f")
            {
                *seen_pfx.lock().unwrap() = Some(PathBuf::from(pfx_str));
            }
            if cmd.program.eq_ignore_ascii_case(stop_at) {
                signal.set();
            }
        }));

        let err = bundle_windows_msix(
            &msix_args(&config, &out, MsixProfile::Sideload),
            &msix_host(temp.path(), true, true),
            &secrets(),
            &interrupt,
            &mut runner,
        )
        .unwrap_err();

        assert_eq!(err.reason, "interrupted", "stop_at={stop_at}: {err:?}");
        assert_eq!(
            dir_snapshot(&out),
            before,
            "stop_at={stop_at}: --out must stay untouched"
        );
        assert_no_staging_left_in(&out);
        if let Some(pfx) = observed_pfx.lock().unwrap().as_ref() {
            assert!(
                !pfx.parent().unwrap().exists(),
                "stop_at={stop_at}: PFX folder must be cleaned up"
            );
        }
        assert_eq!(signing_folders_in_temp(), before_pfx_folders);
        if stop_at == "MakeAppx" {
            assert!(
                !runner
                    .commands
                    .iter()
                    .any(|c| c.program.eq_ignore_ascii_case("signtool")),
                "interrupt during MakeAppx must stop before signtool"
            );
        } else {
            assert!(
                !runner.commands.iter().any(|c| {
                    c.program.eq_ignore_ascii_case("signtool")
                        && c.args.first().map(String::as_str) == Some("verify")
                }),
                "interrupt during signtool sign must stop before signtool verify"
            );
        }
    }
}

#[test]
fn msix_secrets_and_publisher_never_leak_into_other_command_args_or_env() {
    let _signing_guard = lock_signing_temp();
    let temp = tempdir();
    let config = write_msix_config(
        &temp.path().join("cfg"),
        "Lab",
        "1.0.0",
        None,
        Some("http://timestamp.example.test/rfc3161"),
        false,
        [150, 60, 150, 255],
    );
    let out = temp.path().join("out");
    let mut runner = FakeRunner::new(temp.path());

    bundle_windows_msix(
        &msix_args(&config, &out, MsixProfile::Sideload),
        &msix_host(temp.path(), true, true),
        &secrets(),
        &Interrupt::default(),
        &mut runner,
    )
    .expect("sideload build should succeed");

    let sign_cmd = runner
        .commands
        .iter()
        .find(|c| {
            c.program.eq_ignore_ascii_case("signtool")
                && c.args.first().map(String::as_str) == Some("sign")
        })
        .unwrap();
    let pfx_str = flag_value(&sign_cmd.args, "/f").unwrap().to_owned();
    let encoded = base64(PLANTED_CERTIFICATE);

    for cmd in &runner.commands {
        let is_signtool_sign = cmd.program.eq_ignore_ascii_case("signtool")
            && cmd.args.first().map(String::as_str) == Some("sign");
        let is_pfx_reader = cmd.program.eq_ignore_ascii_case("powershell")
            && env(cmd, "XTASK_SIGN_PFX").is_some_and(|v| v.is_some());

        // Raw certificate secrets are always stripped from every child environment.
        for secret_var in ["WINDOWS_CERTIFICATE", "WINDOWS_CERTIFICATE_PASSWORD"] {
            assert_eq!(
                env(cmd, secret_var),
                Some(None),
                "{secret_var} must be removed from {cmd:?}"
            );
        }
        // Helper variables stay removed except for PowerShell reading the PFX (if used).
        for helper_var in xtask::HELPER_VARIABLES {
            if is_pfx_reader
                && matches!(
                    helper_var,
                    "XTASK_SIGN_PFX" | "XTASK_SIGN_PASSWORD" | "XTASK_SIGN_USAGE"
                )
            {
                continue;
            }
            assert_eq!(
                env(cmd, helper_var),
                Some(None),
                "{helper_var} must be removed from {cmd:?}"
            );
        }

        // Check every argument.
        for arg in &cmd.args {
            assert!(
                !arg.contains(&encoded),
                "base64 certificate leaked into args of {cmd:?}"
            );
            assert!(
                !arg.contains(PLANTED_PUB_TOKEN)
                    && !arg.contains(PLANTED_ORG_TOKEN)
                    && !arg.contains(PLANTED_PUBLISHER),
                "publisher subject leaked into args of {cmd:?}"
            );
            assert!(
                !arg.contains(THUMBPRINT) && !arg.contains(&THUMBPRINT.to_ascii_lowercase()),
                "thumbprint leaked into args of {cmd:?}"
            );
            if !is_signtool_sign {
                assert!(
                    !arg.contains(PLANTED_PASSWORD) && !arg.contains("hunter2"),
                    "password leaked into args of {cmd:?}"
                );
                assert!(
                    !arg.contains(&pfx_str)
                        && !arg.contains("xtask-signing-")
                        && !arg.contains("certificate.pfx"),
                    "PFX path leaked into args of {cmd:?}"
                );
            }
        }
    }
}

#[cfg(not(windows))]
#[test]
fn cli_refuses_full_msix_build_on_non_windows_host() {
    let temp = tempdir();
    let config = write_msix_config(
        &temp.path().join("cfg"),
        "Lab",
        "1.0.0",
        None,
        None,
        false,
        [200, 80, 40, 255],
    );
    let target = temp.path().join("target");

    for profile in ["store", "sideload"] {
        let out = temp.path().join(format!("out-{profile}"));
        let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
            .args([
                "bundle",
                "windows",
                "--format",
                "msix",
                "--msix-profile",
                profile,
                "--arch",
                "x64",
                "--config",
            ])
            .arg(&config)
            .arg("--out")
            .arg(&out)
            .env("XTASK_LIFECYCLE", "off")
            .env("CARGO_TARGET_DIR", &target)
            .output()
            .expect("xtask binary should run");

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success(),
            "full MSIX CLI build ({profile}) must be refused on non-Windows:\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
        assert!(
            !stdout.to_ascii_lowercase().contains("sha256"),
            "refused MSIX CLI build must not print sha256: {stdout}"
        );
        assert!(
            !out.exists(),
            "refused MSIX CLI build must not create --out"
        );
    }
}

#[cfg(windows)]
mod real_windows_tools {
    use super::*;
    use std::io::Read as _;

    fn find_sdk_tool(name: &str) -> Option<PathBuf> {
        if let Some(path) = std::env::var_os("PATH")
            && let Some(found) = std::env::split_paths(&path)
                .map(|dir| dir.join(name))
                .find(|p| p.is_file())
        {
            return Some(found);
        }
        let pf = std::env::var_os("ProgramFiles(x86)")?;
        let kits = Path::new(&pf).join("Windows Kits").join("10").join("bin");
        let mut versions: Vec<(Vec<u32>, PathBuf)> = std::fs::read_dir(kits)
            .ok()?
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let version = entry
                    .file_name()
                    .into_string()
                    .ok()?
                    .split('.')
                    .map(|p| p.parse::<u32>().ok())
                    .collect::<Option<Vec<u32>>>()?;
                let tool = entry.path().join("x64").join(name);
                tool.is_file().then_some((version, tool))
            })
            .collect();
        versions.sort();
        versions.pop().map(|(_, tool)| tool)
    }

    /// Fakes `cargo` (pointing at a real compiled PE `.exe`) and delegates
    /// `MakeAppx.exe`, `signtool.exe`, `certutil.exe`, and `powershell.exe` to
    /// `xtask::SystemRunner`.
    struct RealSdkRunner {
        fake_cargo: FakeRunner,
        system: xtask::SystemRunner,
    }

    impl RealSdkRunner {
        fn new(folder: &Path, pe_exe: &Path) -> Self {
            let mut fake_cargo = FakeRunner::new(folder);
            fake_cargo.binary = pe_exe.to_path_buf();
            let x64_release = fake_cargo.target_dir.join(MSIX_X64_TARGET).join("release");
            std::fs::create_dir_all(&x64_release).unwrap();
            std::fs::copy(pe_exe, x64_release.join("yard.exe")).unwrap();
            Self {
                fake_cargo,
                system: xtask::SystemRunner {
                    interrupt: Interrupt::default(),
                },
            }
        }

        fn is_cargo(command: &Command) -> bool {
            let name = Path::new(command.get_program())
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            name.eq_ignore_ascii_case("cargo") || name.eq_ignore_ascii_case("cargo.exe")
        }
    }

    impl xtask::Runner for RealSdkRunner {
        fn run(&mut self, command: &mut Command) -> Result<(), String> {
            if Self::is_cargo(command) {
                self.fake_cargo.run(command)
            } else {
                self.system.run(command)
            }
        }
        fn output(&mut self, command: &mut Command) -> Result<Vec<u8>, String> {
            if Self::is_cargo(command) {
                self.fake_cargo.output(command)
            } else {
                self.system.output(command)
            }
        }
        fn report(&mut self, command: &mut Command) -> Result<(bool, Vec<u8>), String> {
            if Self::is_cargo(command) {
                self.fake_cargo.report(command)
            } else {
                self.system.report(command)
            }
        }
        fn input(&mut self, command: &mut Command, input: &[u8]) -> Result<Vec<u8>, String> {
            if Self::is_cargo(command) {
                self.fake_cargo.input(command, input)
            } else {
                self.system.input(command, input)
            }
        }
        fn capture(&mut self, command: &mut Command) -> Result<xtask::Captured, String> {
            if Self::is_cargo(command) {
                self.fake_cargo.capture(command)
            } else {
                self.system.capture(command)
            }
        }
    }

    #[test]
    fn windows_real_makeappx_packs_validated_msix_and_verifies_contents() {
        if find_sdk_tool("MakeAppx.exe").is_none() {
            eprintln!("MakeAppx.exe not found; skipping real MakeAppx test");
            return;
        }
        let temp = tempdir();
        let config = write_msix_config(
            &temp.path().join("cfg"),
            "Lab",
            "1.0.0",
            None,
            None,
            true,
            [60, 140, 220, 255],
        );
        let out = temp.path().join("out");
        let mut runner = RealSdkRunner::new(temp.path(), Path::new(env!("CARGO_BIN_EXE_xtask")));

        let bundled = bundle_windows_msix(
            &msix_args(&config, &out, MsixProfile::Store),
            &WindowsHost::from_env(),
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .expect("real MakeAppx pack with validation should succeed");

        assert_eq!(bundled.msix.0, out.join("Lab-1.0.0-x64.msix"));
        let bytes = std::fs::read(&bundled.msix.0).unwrap();
        assert_eq!(bundled.msix.1, sha256_hex(&bytes));
        assert_no_staging_left_in(&out);

        let file = std::fs::File::open(&bundled.msix.0).unwrap();
        let mut archive = zip::ZipArchive::new(file).expect("MSIX must be a valid ZIP package");
        let mut names: BTreeSet<String> = BTreeSet::new();
        for index in 0..archive.len() {
            let entry = archive.by_index(index).unwrap();
            names.insert(entry.name().expect("MSIX entry name").replace('\\', "/"));
        }
        for required in [
            "AppxManifest.xml",
            "Lab.exe",
            "Assets/icon-50.png",
            "Assets/icon-150.png",
            "Assets/icon-44.png",
        ] {
            assert!(
                names.contains(required),
                "real MSIX archive missing {required}: {names:?}"
            );
        }
        let mut manifest_xml = String::new();
        archive
            .by_name("AppxManifest.xml")
            .unwrap()
            .read_to_string(&mut manifest_xml)
            .unwrap();
        let doc = roxmltree::Document::parse(&manifest_xml).unwrap();
        let app = child_ns(
            child_ns(doc.root_element(), NS_FOUNDATION, "Applications").unwrap(),
            NS_FOUNDATION,
            "Application",
        )
        .unwrap();
        assert_eq!(app.attribute("Executable"), Some("Lab.exe"));
    }

    #[test]
    fn windows_real_signtool_rejects_mismatched_publisher_and_cleans_up() {
        let _signing_guard = lock_signing_temp();
        if find_sdk_tool("MakeAppx.exe").is_none() || find_sdk_tool("signtool.exe").is_none() {
            eprintln!("MakeAppx.exe or signtool.exe not found; skipping real signtool test");
            return;
        }
        let temp = tempdir();
        let pfx = temp.path().join("mismatch.pfx");
        let password = "msix-real-test-pass-hunter2";
        let output = Command::new("powershell.exe")
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                r"$ErrorActionPreference = 'Stop'; $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=YARD MSIX Cert Subject' -CertStoreLocation Cert:\CurrentUser\My; $pw = ConvertTo-SecureString -String $env:XTASK_TEST_PW -AsPlainText -Force; Export-PfxCertificate -Cert $cert -FilePath $env:XTASK_TEST_PFX -Password $pw | Out-Null; Remove-Item -Path ('Cert:\CurrentUser\My\' + $cert.Thumbprint) -DeleteKey",
            ])
            .env_remove("PSModulePath")
            .env("XTASK_TEST_PW", password)
            .env("XTASK_TEST_PFX", &pfx)
            .output()
            .expect("powershell should run");
        if !output.status.success() {
            eprintln!(
                "could not create throwaway certificate; skipping real signtool test: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        // Manifest publisher intentionally differs from `CN=YARD MSIX Cert Subject`.
        let config = write_msix_config(
            &temp.path().join("cfg"),
            "Lab",
            "1.0.0",
            None,
            None,
            false,
            [60, 140, 220, 255],
        );
        let out = temp.path().join("out");
        let before_folders = signing_folders_in_temp();
        let pfx_bytes = std::fs::read(&pfx).unwrap();
        let mut runner = RealSdkRunner::new(temp.path(), Path::new(env!("CARGO_BIN_EXE_xtask")));

        let err = bundle_windows_msix(
            &msix_args(&config, &out, MsixProfile::Sideload),
            &WindowsHost::from_env(),
            &WindowsSecrets {
                certificate: Some(base64(&pfx_bytes)),
                certificate_password: Some(password.into()),
            },
            &Interrupt::default(),
            &mut runner,
        )
        .expect_err("signtool must reject MSIX whose Publisher != certificate Subject");

        assert!(!err.is_refusal(), "{err:?}");
        assert!(!err.reason.contains(password), "password leaked: {err}");
        assert!(
            !err.reason.contains(PLANTED_PUB_TOKEN),
            "publisher leaked: {err}"
        );
        assert!(
            !out.join("Lab-1.0.0-x64.msix").exists(),
            "failed signing must not publish .msix"
        );
        assert_no_staging_left_in(&out);
        assert_eq!(
            signing_folders_in_temp(),
            before_folders,
            "PFX folder must be removed on real signtool failure"
        );
    }

    #[test]
    #[ignore = "builds yard in release and runs MakeAppx on Windows"]
    fn windows_cli_msix_store_prints_sha256_and_path() {
        if find_sdk_tool("MakeAppx.exe").is_none() {
            eprintln!("MakeAppx.exe not found; skipping real MSIX CLI test");
            return;
        }
        let temp = tempdir();
        let config = write_msix_config(
            &temp.path().join("cfg"),
            "Lab",
            "1.0.0",
            None,
            None,
            true,
            [100, 120, 200, 255],
        );
        let out = temp.path().join("out");
        let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
            .args([
                "bundle",
                "windows",
                "--format",
                "msix",
                "--msix-profile",
                "store",
                "--arch",
                "x64",
                "--config",
            ])
            .arg(&config)
            .arg("--out")
            .arg(&out)
            .current_dir(xtask::repository())
            .output()
            .expect("xtask binary should run");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "CLI MSIX store build should succeed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
        let msix_path = out.join("Lab-1.0.0-x64.msix");
        assert!(msix_path.is_file(), "{}", msix_path.display());
        let expected_sha = sha256_hex(&std::fs::read(&msix_path).unwrap());
        let lines: Vec<&str> = stdout.lines().collect();
        let digest = lines
            .iter()
            .find_map(|line| line.strip_prefix("sha256 "))
            .unwrap_or_else(|| panic!("CLI stdout must print `sha256 <hex>`: {stdout}"));
        assert_eq!(digest, expected_sha);
        assert!(
            lines.contains(&msix_path.to_str().unwrap()),
            "CLI stdout must print published .msix path: {stdout}"
        );
    }
}
