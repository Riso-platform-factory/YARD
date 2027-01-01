#![cfg(feature = "dev")]
//! Logging contract for Windows debug symbols (YARD #200, 0b-2):
//! - when Cargo reports no PDB, both Inno+zip and MSIX succeed, publish no
//!   symbols folder, and log exactly one `WARN` saying no debug symbols were
//!   published;
//! - when Cargo reports a PDB, neither logs such a `WARN`.

#[allow(dead_code)]
mod support;

use std::path::{Path, PathBuf};
use support::capture::{Record, capture};
use support::{FakeRunner, tempdir, under_test};
use tracing::Level;
use xtask::{
    Interrupt, MsixProfile, WindowsArgs, WindowsFormat, WindowsHost, WindowsSecrets,
    bundle_windows, bundle_windows_msix,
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
         identifier = \"test.yard.symslog\"\n\
         url_scheme = \"yardsymslog\"\n\
         icon = \"icon.png\"\n\
         \n[release.windows.msix]\n\
         identity_name = \"Test.Yard.SymbolsLog\"\n\
         publisher = \"CN=YardTestSymbolsLog\"\n\
         publisher_display_name = \"Yard Test\"\n",
    )
    .unwrap();
    path
}

fn symbol_warnings(events: &[Record]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|event| match event {
            Record::Line {
                level: Level::WARN,
                message,
                ..
            } => Some(message.as_str()),
            _ => None,
        })
        .filter(|msg| {
            let lower = msg.to_ascii_lowercase();
            lower.contains("debug symbols") || lower.contains("pdb")
        })
        .collect()
}

#[test]
fn missing_pdb_logs_one_warn_and_present_pdb_logs_none() {
    let temp = tempdir();
    let pdb = temp.path().join("yard.pdb");
    std::fs::write(&pdb, b"pdb bytes").unwrap();
    let msix_cfg = write_msix_config(&temp.path().join("msix-cfg"));

    // 1. Inno without PDB -> one WARN about no debug symbols.
    let (res, events) = capture(|| {
        bundle_windows(
            &WindowsArgs {
                config: Some(under_test("plain")),
                out: Some(temp.path().join("inno-no-pdb")),
                ..WindowsArgs::default()
            },
            &inno_host(temp.path()),
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut FakeRunner::new(temp.path()),
        )
    });
    res.unwrap();
    let warns = symbol_warnings(&events);
    assert_eq!(
        warns.len(),
        1,
        "Inno without PDB must log exactly one warn about debug symbols: {events:?}"
    );

    // 2. Inno with PDB -> no WARN about debug symbols.
    let mut with_pdb = FakeRunner::new(temp.path());
    with_pdb.pdb = Some(pdb.clone());
    let (res, events) = capture(|| {
        bundle_windows(
            &WindowsArgs {
                config: Some(under_test("plain")),
                out: Some(temp.path().join("inno-with-pdb")),
                ..WindowsArgs::default()
            },
            &inno_host(temp.path()),
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut with_pdb,
        )
    });
    res.unwrap();
    let warns = symbol_warnings(&events);
    assert!(
        warns.is_empty(),
        "Inno with PDB must not warn about missing debug symbols: {warns:?}"
    );

    // 3. MSIX without PDB -> one WARN about no debug symbols.
    let (res, events) = capture(|| {
        bundle_windows_msix(
            &WindowsArgs {
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Store),
                arch: Some("x64".into()),
                config: Some(msix_cfg.clone()),
                out: Some(temp.path().join("msix-no-pdb")),
                ..WindowsArgs::default()
            },
            &msix_host(temp.path()),
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut FakeRunner::new(temp.path()),
        )
    });
    res.unwrap();
    let warns = symbol_warnings(&events);
    assert_eq!(
        warns.len(),
        1,
        "MSIX without PDB must log exactly one warn about debug symbols: {events:?}"
    );

    // 4. MSIX with PDB -> no WARN about debug symbols.
    let mut with_pdb = FakeRunner::new(temp.path());
    with_pdb.pdb = Some(pdb);
    let (res, events) = capture(|| {
        bundle_windows_msix(
            &WindowsArgs {
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Store),
                arch: Some("x64".into()),
                config: Some(msix_cfg),
                out: Some(temp.path().join("msix-with-pdb")),
                ..WindowsArgs::default()
            },
            &msix_host(temp.path()),
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut with_pdb,
        )
    });
    res.unwrap();
    let warns = symbol_warnings(&events);
    assert!(
        warns.is_empty(),
        "MSIX with PDB must not warn about missing debug symbols: {warns:?}"
    );

    // 5. Removing a stale symbols folder on no-PDB rebuild still logs one WARN.
    let arch = std::env::consts::ARCH;
    let stale_out = temp.path().join("inno-stale-pdb");
    let stale_dir = stale_out.join(format!("Lab-0.1.0-windows-{arch}-symbols"));
    std::fs::create_dir_all(&stale_dir).unwrap();
    std::fs::write(stale_dir.join("stale.pdb"), b"stale").unwrap();
    let (res, events) = capture(|| {
        bundle_windows(
            &WindowsArgs {
                config: Some(under_test("plain")),
                out: Some(stale_out),
                ..WindowsArgs::default()
            },
            &inno_host(temp.path()),
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut FakeRunner::new(temp.path()),
        )
    });
    res.unwrap();
    let warns = symbol_warnings(&events);
    assert_eq!(
        warns.len(),
        1,
        "Inno removing stale symbols folder must still log one warn: {events:?}"
    );
}
