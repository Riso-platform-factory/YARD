#![cfg(unix)]

use std::{ffi::OsString, os::unix::ffi::OsStringExt as _};
use yard_shell as shell;

#[allow(dead_code)]
#[path = "support/open_trace.rs"]
mod open_trace;
use open_trace::{Diagnostics, Trace, records};

#[test]
fn non_utf8_paths_are_dropped_and_counted_in_diagnostics() {
    log::set_logger(&Diagnostics).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    let trace = Trace::including_trace_events();
    let cwd = std::env::current_dir().unwrap();
    let raw = OsString::from_vec(b"private-non-utf8-\xff.labnote".to_vec());
    tracing::subscriber::with_default(trace.clone(), || {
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
            let lines = trace.since(0);
            assert!(
                lines.iter().any(|line| line.contains("urls=1")
                    && (line.contains("paths=1") || line.contains("files=1"))),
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
        let warnings: Vec<_> = records()
            .into_iter()
            .filter(|(level, _)| *level == log::Level::Warn)
            .collect();
        assert_eq!(
            warnings.len(),
            1,
            "diagnostics: {warnings:#?}; trace: {:#?}",
            trace.since(0)
        );
        assert!(
            warnings[0]
                .1
                .split(|ch: char| !ch.is_ascii_alphanumeric())
                .any(|word| word == "1"),
            "{warnings:#?}"
        );
    });
    trace.assert_private(&["private-non-utf8-", "valid.labnote"]);
}
