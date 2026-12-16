//! YARD#19: the existing open_path API opens a plain directory, canonically.

use gpui::TestAppContext;
#[cfg(target_os = "macos")]
use yard_shell::ExternalOpenError;
use yard_shell::{Extension, ExternalOpenCall, take_external_open_calls};

#[gpui::test]
fn plain_folder_is_opened_instead_of_revealed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("ordinary-folder");
    std::fs::create_dir(&folder).unwrap();
    let extension = cx.update(|cx| Extension::new(cx, "folders").unwrap());
    assert_eq!(cx.read(|cx| extension.open_path(&folder, cx)), Ok(()));
    let canonical = std::fs::canonicalize(&folder).unwrap();
    #[cfg(windows)]
    let canonical =
        std::path::PathBuf::from(canonical.to_str().unwrap().trim_start_matches(r"\\?\"));
    assert_eq!(
        cx.read(take_external_open_calls),
        vec![ExternalOpenCall::Open(canonical)]
    );
}

#[cfg(unix)]
#[gpui::test]
fn symlink_to_plain_folder_hands_off_the_canonical_target(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let alias = dir.path().join("alias");
    std::os::unix::fs::symlink(&folder, &alias).unwrap();
    let extension = cx.update(|cx| Extension::new(cx, "folders").unwrap());
    assert_eq!(cx.read(|cx| extension.open_path(&alias, cx)), Ok(()));
    assert_eq!(
        cx.read(take_external_open_calls),
        vec![ExternalOpenCall::Open(
            std::fs::canonicalize(folder).unwrap()
        )]
    );
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn executable_app_package_and_its_alias_are_refused(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("Unsafe.app");
    std::fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();
    std::fs::write(bundle.join("Contents/Info.plist"), r#"<?xml version="1.0"?><plist version="1.0"><dict><key>CFBundlePackageType</key><string>APPL</string><key>CFBundleExecutable</key><string>Unsafe</string></dict></plist>"#).unwrap();
    std::fs::write(bundle.join("Contents/MacOS/Unsafe"), "#!/bin/sh\nexit 0\n").unwrap();
    let alias = dir.path().join("innocent-folder");
    std::os::unix::fs::symlink(&bundle, &alias).unwrap();
    let extension = cx.update(|cx| Extension::new(cx, "folders").unwrap());
    for path in [&bundle, &alias] {
        assert_eq!(
            cx.read(|cx| extension.open_path(path, cx)),
            Err(ExternalOpenError::Executable)
        );
    }
    assert!(cx.read(take_external_open_calls).is_empty());
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn non_blocklisted_rtfd_package_is_refused(cx: &mut TestAppContext) {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::NSString;
    let dir = tempfile::tempdir().unwrap();
    let package = dir.path().join("Document.rtfd");
    std::fs::create_dir(&package).unwrap();
    std::fs::write(package.join("TXT.rtf"), r"{\rtf1 fixture}").unwrap();
    assert!(
        NSWorkspace::sharedWorkspace()
            .isFilePackageAtPath(&NSString::from_str(package.to_str().unwrap())),
        "fixture must exercise the macOS package check"
    );
    let extension = cx.update(|cx| Extension::new(cx, "rtfd-package").unwrap());
    assert_eq!(
        cx.read(|cx| extension.open_path(&package, cx)),
        Err(ExternalOpenError::Executable)
    );
    assert!(cx.read(take_external_open_calls).is_empty());
}
