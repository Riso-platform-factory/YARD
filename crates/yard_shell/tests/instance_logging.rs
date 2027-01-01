//! The log of one instance: `instance-check` names the socket and says what
//! the start found, and `instance-request` counts the URLs and paths of a request from
//! a later start, with refused requests as warnings.

use gpui::{App, TestAppContext};
use yard_log_capture::{TraceGroup, TraceLine};
use yard_shell as shell;

yard_log_capture::install_before_main!();

/// The product's identifier in this test.
const ID: &str = "test.yard.instance-logging";

fn norm_group(group: &TraceGroup) -> String {
    let mut s = format!("{} {}", group.level, group.name);
    for (k, v) in &group.fields {
        use std::fmt::Write;
        let value = v.replace('"', "");
        let value = match k.as_str() {
            // The socket's folder differs from run to run.
            "socket" => value.rsplit(['/', '\\']).next().unwrap().to_owned(),
            _ => value,
        };
        write!(s, " {k}={value}").unwrap();
    }
    s
}

fn norm_line(groups: &[TraceGroup], line: &TraceLine) -> String {
    let group = line
        .group
        .and_then(|id| groups.iter().find(|g| g.id == id))
        .map(norm_group)
        .unwrap_or_else(|| "none".into());
    let mut s = if line.message.is_empty() {
        format!("{group}: {}", line.level)
    } else {
        format!("{group}: {} message={}", line.level, line.message)
    };
    for (k, v) in &line.fields {
        use std::fmt::Write;
        let value = v.replace('"', "");
        write!(s, " {k}={value}").unwrap();
    }
    s
}

fn take_combined(
    trace: &yard_log_capture::Trace,
    line_cursor: &mut usize,
    rec_cursor: &mut usize,
) -> Vec<String> {
    let groups = trace.groups();
    let all_lines = trace.lines();
    let all_recs = trace.records();
    let mut items: Vec<(u64, String)> = Vec::new();
    for line in &all_lines[*line_cursor..] {
        if line.target.starts_with("yard_shell") {
            items.push((line.order, norm_line(&groups, line)));
        }
    }
    for rec in &all_recs[*rec_cursor..] {
        if rec.target.starts_with("yard_shell") {
            let group = rec
                .group
                .and_then(|id| groups.iter().find(|g| g.id == id))
                .map(norm_group)
                .unwrap_or_else(|| "none".into());
            items.push((
                rec.order,
                format!("{group}: {} message={}", rec.level, rec.message),
            ));
        }
    }
    *line_cursor = all_lines.len();
    *rec_cursor = all_recs.len();
    items.sort_by_key(|(order, _)| *order);
    items.into_iter().map(|(_, s)| s).collect()
}

fn strings(arguments: &[&str]) -> Vec<String> {
    arguments
        .iter()
        .map(|argument| argument.to_string())
        .collect()
}

#[gpui::test]
fn one_instance_logs_what_each_start_and_request_does(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let paths = yard_paths::Paths::under(home.path());
    yard_log_capture::capture_logs(|trace| {
        let mut line_cursor = 0usize;
        let mut rec_cursor = 0usize;
        #[cfg(target_os = "linux")]
        {
            // A socket left by an instance that ended without removing it.
            std::fs::create_dir_all(paths.instance_dir()).unwrap();
            let normal =
                <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755);
            std::fs::set_permissions(paths.data_dir(), normal).unwrap();
            // Wider than the instance allows, whatever the umask.
            let wide =
                <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755);
            std::fs::set_permissions(paths.instance_dir(), wide).unwrap();
            drop(std::os::unix::net::UnixDatagram::bind(paths.instance_socket()).unwrap());
            let first = shell::check_instance(&paths, ID, &[]);
            assert!(matches!(first, shell::Instance::Listening(_)));
            assert_eq!(
                take_combined(trace, &mut line_cursor, &mut rec_cursor),
                [
                    "INFO instance-check socket=instance.sock: DEBUG message=instance folder made private",
                    "INFO instance-check socket=instance.sock: DEBUG message=stale socket removed",
                    "INFO instance-check socket=instance.sock: DEBUG message=listening",
                ]
            );

            let forwarded =
                shell::check_instance(&paths, ID, &strings(&["test://tour/a?token=secret"]));
            assert!(matches!(forwarded, shell::Instance::Forwarded));
            assert_eq!(
                take_combined(trace, &mut line_cursor, &mut rec_cursor),
                [
                    "INFO instance-check socket=instance.sock: DEBUG message=sent to the running instance bytes=28"
                ]
            );

            let refused = shell::check_instance(&paths, ID, &["a".repeat(shell::MAX_REQUEST_LEN)]);
            assert!(matches!(refused, shell::Instance::Refused(_)));
            assert_eq!(
                take_combined(trace, &mut line_cursor, &mut rec_cursor),
                [
                    "INFO instance-check socket=instance.sock: WARN message=the running instance was not reached: the request is 65538 bytes, more than the 65536 the running instance reads"
                ]
            );
        }
        #[cfg(windows)]
        {
            // The group names the pipe, whose name ends with the session.
            let pipe = format!("socket={}-", shell::instance_name(&paths, ID));
            let lines = |lines: Vec<String>| -> Vec<String> {
                lines
                    .into_iter()
                    // Windows may refuse the foreground to a test process.
                    .filter(|line| !line.contains("may not take the foreground"))
                    .map(|line| {
                        let (group, rest) = line.split_once(": ").unwrap();
                        let session = group.strip_prefix(&format!("INFO instance-check {pipe}"));
                        assert!(
                            session.is_some_and(|session| session.parse::<u32>().is_ok()),
                            "{line}"
                        );
                        format!("INFO instance-check socket=PIPE: {rest}")
                    })
                    .collect()
            };
            let first = shell::check_instance(&paths, ID, &[]);
            assert!(matches!(first, shell::Instance::Listening(_)));
            assert_eq!(
                lines(take_combined(trace, &mut line_cursor, &mut rec_cursor)),
                ["INFO instance-check socket=PIPE: DEBUG message=listening"]
            );

            let forwarded =
                shell::check_instance(&paths, ID, &strings(&["test://tour/a?token=secret"]));
            assert!(matches!(forwarded, shell::Instance::Forwarded));
            assert_eq!(
                lines(take_combined(trace, &mut line_cursor, &mut rec_cursor)),
                [
                    "INFO instance-check socket=PIPE: DEBUG message=sent to the running instance bytes=28"
                ]
            );

            let refused = shell::check_instance(&paths, ID, &["a".repeat(shell::MAX_REQUEST_LEN)]);
            assert!(matches!(refused, shell::Instance::Refused(_)));
            assert_eq!(
                lines(take_combined(trace, &mut line_cursor, &mut rec_cursor)),
                [
                    "INFO instance-check socket=PIPE: WARN message=the running instance was not reached: the request is 65538 bytes, more than the 65536 the running instance reads"
                ]
            );
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            let alone = shell::check_instance(&paths, ID, &[]);
            assert!(matches!(alone, shell::Instance::Alone(_)));
            assert_eq!(
                take_combined(trace, &mut line_cursor, &mut rec_cursor),
                [
                    "INFO instance-check socket=instance.sock: DEBUG reason=no single instance on this system"
                ]
            );
        }

        // The running instance: the product's scheme is `test`, and the
        // extension `tour` opens its URLs.
        cx.update(|cx: &mut App| {
            yard_ui::init(cx);
            shell::set_url_scheme(cx, "test");
            let tour = shell::Extension::new(cx, "tour").unwrap();
            tour.on_open_url(cx, |_, _| {});
            shell::extensions_loaded(cx);
        });
        cx.add_empty_window();
        let _ = take_combined(trace, &mut line_cursor, &mut rec_cursor);
        let (requests, received) = futures::channel::mpsc::unbounded();
        cx.update(|cx| shell::handle_instance_requests(cx, received, "test"));

        let private_path = home.path().join("private-document.labnote");
        let file_url = url::Url::from_file_path(&private_path).unwrap();
        let mixed = strings(&[
            "test://tour/a?token=secret",
            file_url.as_str(),
            "other://x?token=secret",
        ]);
        requests
            .unbounded_send(shell::encode_request(&mixed).unwrap())
            .unwrap();
        cx.run_until_parked();
        let lines = take_combined(trace, &mut line_cursor, &mut rec_cursor);
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.starts_with("INFO instance-request: "))
                .map(String::as_str)
                .collect::<Vec<_>>(),
            [
                "INFO instance-request: DEBUG message=not a URL, ignored ignored=1",
                "INFO instance-request: DEBUG message=received paths=1 urls=1",
                "INFO instance-request: DEBUG message=activation requested",
            ],
            "{lines:#?}"
        );
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.starts_with("INFO url-open"))
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["INFO url-open host=tour scheme=test: DEBUG message=handled"],
            "{lines:#?}"
        );

        let with_urls = strings(&["test://tour/a?token=secret"]);
        requests
            .unbounded_send(shell::encode_request(&with_urls).unwrap())
            .unwrap();
        cx.run_until_parked();
        let url_lines = take_combined(trace, &mut line_cursor, &mut rec_cursor);
        assert_eq!(
            url_lines,
            [
                "INFO instance-request: DEBUG message=received paths=0 urls=1",
                "INFO url-open host=tour scheme=test: DEBUG message=handled",
                "INFO instance-request: DEBUG message=activation requested",
            ]
        );

        let private_path = private_path.to_string_lossy();
        trace.assert_absent(
            &[
                "secret",
                "private-document.labnote",
                private_path.as_ref(),
                file_url.as_str(),
            ],
            "private data in instance logs",
        );

        requests
            .unbounded_send(shell::encode_request(&[]).unwrap())
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            take_combined(trace, &mut line_cursor, &mut rec_cursor),
            [
                "INFO instance-request: DEBUG message=received paths=0 urls=0",
                "INFO instance-request: DEBUG message=activation requested",
            ]
        );

        requests
            .unbounded_send(vec![shell::REQUEST_VERSION + 1])
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            take_combined(trace, &mut line_cursor, &mut rec_cursor),
            [
                "INFO instance-request: WARN message=a request from another start was refused: the request is version 2, and this build reads version 1"
            ]
        );

        for g in trace
            .groups()
            .into_iter()
            .filter(|g| g.target.starts_with("yard_shell"))
        {
            assert!(g.entered, "group {} must be entered: {g:#?}", g.name);
        }
        let records: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|r| r.target.starts_with("yard_shell"))
            .collect();
        assert!(
            records
                .iter()
                .all(|record| record.level == log::Level::Warn),
            "refusals are warnings, never errors: {records:#?}"
        );
    });
}
