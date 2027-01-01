#![cfg(unix)]

use std::{ffi::OsString, os::unix::ffi::OsStringExt as _};
use yard_shell as shell;

#[test]
fn non_utf8_paths_are_dropped_and_counted_in_diagnostics() {
    let cwd = std::env::current_dir().unwrap();
    let raw = OsString::from_vec(b"private-non-utf8-\xff.labnote".to_vec());
    yard_log_capture::capture_logs(|trace| {
        #[cfg(target_os = "linux")]
        let (urls, paths) = {
            use std::os::unix::{fs::PermissionsExt as _, net::UnixDatagram};
            let home = tempfile::tempdir().unwrap();
            let paths = yard_paths::Paths::under(home.path());
            std::fs::create_dir_all(paths.instance_dir()).unwrap();
            std::fs::set_permissions(paths.data_dir(), std::fs::Permissions::from_mode(0o755))
                .unwrap();
            std::fs::set_permissions(paths.instance_dir(), std::fs::Permissions::from_mode(0o700))
                .unwrap();
            let _listener = UnixDatagram::bind(paths.instance_socket()).unwrap();
            let (instance, arguments) = shell::start_instance(
                &paths,
                "test.yard.file-logging",
                [raw, "valid.labnote".into(), "yardlab://notes/open".into()],
                "yardlab",
            );
            assert!(matches!(instance, shell::Instance::Forwarded));
            let lines = trace.lines();
            assert!(
                lines.iter().any(|line| {
                    line.target.starts_with("yard_shell")
                        && line.fields.get("urls").is_some_and(|v| v == "1")
                        && (line.fields.get("paths").is_some_and(|v| v == "1")
                            || line.fields.get("files").is_some_and(|v| v == "1"))
                }),
                "{lines:#?}"
            );
            arguments
        };
        #[cfg(not(target_os = "linux"))]
        let (urls, paths) =
            shell::classify_arguments([raw, "valid.labnote".into()], "yardlab", &cwd);

        #[cfg(target_os = "linux")]
        assert_eq!(urls, ["yardlab://notes/open"]);
        #[cfg(not(target_os = "linux"))]
        assert!(urls.is_empty());
        assert_eq!(paths, [cwd.join("valid.labnote")]);
        let warnings: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|r| r.target.starts_with("yard_shell") && r.level == log::Level::Warn)
            .collect();
        assert_eq!(
            warnings.len(),
            1,
            "diagnostics: {warnings:#?}; trace: {:#?}",
            trace.lines()
        );
        assert!(
            warnings[0]
                .message
                .split(|ch: char| !ch.is_ascii_alphanumeric())
                .any(|word| word == "1"),
            "{warnings:#?}"
        );
        trace.assert_absent(
            &["private-non-utf8-", "valid.labnote"],
            "non-utf8 path logging leaked a path",
        );
    });
}
