#![cfg(feature = "dev")]
//! Contract tests for `Bundled::dsym` (YARD #200, 0b-2).
//!
//! Kept in its own integration test file because `Bundled::dsym: PathBuf` does
//! not exist yet, so the other macOS test files still compile before the
//! implementation lands.

#[allow(dead_code)]
mod support;

use std::path::Path;
use support::{FakeRunner, tempdir, under_test};
use xtask::{Interrupt, MacosArgs, Secrets, bundle_macos};

fn options(config: &Path, out: &Path) -> MacosArgs {
    MacosArgs {
        config: Some(config.to_owned()),
        out: Some(out.to_owned()),
        ..MacosArgs::default()
    }
}

#[test]
fn bundled_reports_published_dsym_path_for_single_arch_and_spaced_name() {
    for (folder, name) in [("plain", "Lab"), ("spaced", "Lab Notes Pro")] {
        let temp = tempdir();
        let out = temp.path().join("out");
        let mut runner = FakeRunner::new(temp.path());
        let bundled = bundle_macos(
            &options(&under_test(folder), &out),
            &Secrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap();
        let expected_dsym = out.join(format!("{name}.app.dSYM"));
        assert_eq!(bundled.dsym, expected_dsym, "{folder}: Bundled.dsym");
        assert!(
            bundled.dsym.is_dir(),
            "{folder}: published .dSYM must be a directory bundle"
        );
    }
}

#[test]
fn bundled_reports_published_dsym_path_for_universal_build() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let mut runner = FakeRunner::new(temp.path());
    let bundled = bundle_macos(
        &MacosArgs {
            universal: true,
            ..options(&under_test("plain"), &out)
        },
        &Secrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();
    let expected_dsym = out.join("Lab.app.dSYM");
    assert_eq!(bundled.dsym, expected_dsym);
    assert!(bundled.dsym.is_dir());
}
