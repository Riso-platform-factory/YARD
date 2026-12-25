use gpui::{App, Global, TestAppContext};
use std::{
    fs,
    path::{Path, PathBuf},
};
use yard_shell::{Extension, ExternalOpenCall, ExternalOpenError, take_external_open_calls};
use yard_test::{TestApp, capture_trace};

yard_test::install_before_main!();

struct OpenerHandle(Extension);

impl Global for OpenerHandle {}

fn opener_extension(cx: &mut App, extension: &Extension) {
    cx.set_global(OpenerHandle(extension.clone()));
}

fn expected_canonical(path: &Path) -> PathBuf {
    let canonical = fs::canonicalize(path).unwrap();
    #[cfg(windows)]
    {
        if let Some(stripped) = canonical.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
            return PathBuf::from(stripped);
        }
    }
    canonical
}

fn expected_reveal(path: &Path) -> PathBuf {
    #[cfg(windows)]
    if let Some(text) = path.to_str().filter(|text| text.contains('/')) {
        return PathBuf::from(text.replace('/', "\\"));
    }
    path.to_path_buf()
}

fn write_plain_text(path: &Path) {
    fs::write(path, "hello").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
    }
}

#[gpui::test]
fn extension_test_records_accepted_reveal_and_open_while_preserving_refusals(
    cx: &mut TestAppContext,
) {
    let _app = TestApp::builder()
        .extension("opener", opener_extension)
        .boot(cx);
    let ext = cx.read(|cx| cx.global::<OpenerHandle>().0.clone());

    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("document.txt");
    write_plain_text(&plain);
    let folder = dir.path().join("folder");
    fs::create_dir(&folder).unwrap();
    let missing = dir.path().join("missing.txt");
    let script = dir.path().join("run.sh");
    fs::write(&script, "#!/bin/sh\necho hi\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    let alias = {
        use std::os::unix::fs::symlink;
        let alias = dir.path().join("alias.txt");
        symlink(&plain, &alias).unwrap();
        alias
    };

    capture_trace(|trace| {
        assert_eq!(cx.read(take_external_open_calls), Vec::new());

        // Accepted reveal_path and open_path must succeed without panicking on TestPlatform.
        assert_eq!(cx.read(|cx| ext.reveal_path(&plain, cx)), Ok(()));
        assert_eq!(cx.read(|cx| ext.reveal_path(&folder, cx)), Ok(()));
        assert_eq!(cx.read(|cx| ext.open_path(&plain, cx)), Ok(()));
        #[cfg(unix)]
        assert_eq!(cx.read(|cx| ext.open_path(&alias, cx)), Ok(()));
        assert_eq!(cx.read(|cx| ext.open_path(&folder, cx)), Ok(()));

        // Refusals must still be enforced (validation must not be masked in test builds).
        assert_eq!(
            cx.read(|cx| ext.reveal_path(&missing, cx)),
            Err(ExternalOpenError::NotFound)
        );
        assert_eq!(
            cx.read(|cx| ext.open_path(&script, cx)),
            Err(ExternalOpenError::Executable)
        );

        let mut expected_calls = vec![
            ExternalOpenCall::Reveal(expected_reveal(&plain)),
            ExternalOpenCall::Reveal(expected_reveal(&folder)),
            ExternalOpenCall::Open(expected_canonical(&plain)),
        ];
        #[cfg(unix)]
        expected_calls.push(ExternalOpenCall::Open(expected_canonical(&plain)));
        expected_calls.push(ExternalOpenCall::Open(expected_canonical(&folder)));

        assert_eq!(cx.read(take_external_open_calls), expected_calls);
        assert_eq!(
            cx.read(take_external_open_calls),
            Vec::new(),
            "take_external_open_calls must drain the recorder"
        );

        let expected_open_count = if cfg!(unix) { 3 } else { 2 };
        let expected_handed_off = 2 + expected_open_count;

        let groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "external-open")
            .collect();
        assert_eq!(groups.len(), expected_handed_off + 2, "{groups:#?}");

        let handed_off: Vec<_> = groups
            .iter()
            .filter(|group| {
                trace.lines_in(group).iter().any(|line| {
                    line.level == tracing::Level::DEBUG && line.message.contains("handed off")
                })
            })
            .collect();
        assert_eq!(
            handed_off.len(),
            expected_handed_off,
            "expected {expected_handed_off} accepted external-open handoffs, got: {handed_off:#?}"
        );
        assert_eq!(
            handed_off
                .iter()
                .filter(|g| g.fields.get("kind").map(String::as_str) == Some("reveal"))
                .count(),
            2
        );
        assert_eq!(
            handed_off
                .iter()
                .filter(|g| g.fields.get("kind").map(String::as_str) == Some("open"))
                .count(),
            expected_open_count
        );

        let refused: Vec<_> = groups
            .iter()
            .filter(|group| {
                trace.lines_in(group).iter().any(|line| {
                    line.level == tracing::Level::INFO && line.message.contains("refused")
                })
            })
            .collect();
        assert_eq!(
            refused.len(),
            2,
            "expected 2 refused external-open calls, got: {refused:#?}"
        );
        trace.assert_no_errors();
    });
}
