//! The log of the Windows listener's thread: a message that the running
//! instance refuses there is a warning in the group `instance-receive`.
//!
//! The work runs on the listener's thread, so this file captures from every
//! thread, and its one test is alone in the binary.

#![cfg(windows)]

use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::CloseHandle,
        Storage::FileSystem::{
            CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING,
            WriteFile,
        },
        System::{RemoteDesktop::ProcessIdToSessionId, Threading::GetCurrentProcessId},
    },
    core::HSTRING,
};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell as shell;

/// The product's identifier in this test.
const ID: &str = "test.yard.instance-listener-logging";

fn pipe_name(paths: &yard_paths::Paths) -> String {
    let mut session = 0;
    // SAFETY: `session` is a valid place for the id.
    unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) }.unwrap();
    format!(r"\\.\pipe\{}-{session}", shell::instance_name(paths, ID))
}

fn captured_lines(trace: &Trace) -> Vec<String> {
    let groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|group| (group.id, group)).collect();
    let mut lines: Vec<(u64, String)> = Vec::new();
    for line in trace.lines() {
        if !line.target.starts_with("yard_shell") {
            continue;
        }
        let group = line
            .group
            .and_then(|id| by_id.get(&id))
            .map_or("none", |group| group.name.as_str());
        lines.push((
            line.order,
            format!("{group}: {} {}", line.level, line.message),
        ));
    }
    for record in trace.records() {
        if !record.target.starts_with("yard_shell") {
            continue;
        }
        let group = record
            .group
            .and_then(|id| by_id.get(&id))
            .map_or("none", |group| group.name.as_str());
        let level = match record.level {
            log::Level::Error => "ERROR",
            log::Level::Warn => "WARN",
            log::Level::Info => "INFO",
            log::Level::Debug => "DEBUG",
            log::Level::Trace => "TRACE",
        };
        lines.push((record.order, format!("{group}: {level} {}", record.message)));
    }
    lines.sort_by_key(|(order, _)| *order);
    lines.into_iter().map(|(_, line)| line).collect()
}

#[test]
fn a_message_refused_by_the_listener_is_a_warning_in_its_group() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let home = tempfile::tempdir().unwrap();
        let paths = yard_paths::Paths::under(home.path());
        let shell::Instance::Listening(_listener) = shell::check_instance(&paths, ID, &[]) else {
            panic!("the first start listens");
        };

        // On a thread of its own, so that a write that blocks fails the test.
        let pipe = pipe_name(&paths);
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // SAFETY: the name is a valid string, and the handle is closed below.
            let client = unsafe {
                CreateFileW(
                    &HSTRING::from(pipe),
                    FILE_GENERIC_WRITE.0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                )
            }
            .unwrap();
            let message = vec![1; shell::MAX_REQUEST_LEN + 1];
            let mut written = 0;
            // The listener may drop the pipe before the whole message is
            // written, so the result is not checked.
            // SAFETY: `client` is an open pipe, and `written` a valid place.
            let _ = unsafe { WriteFile(client, Some(&message), Some(&mut written), None) };
            // SAFETY: opened above, closed once.
            unsafe { CloseHandle(client) }.unwrap();
            let _ = done.send(());
        });
        wait.recv_timeout(Duration::from_secs(5))
            .expect("the raw write did not end");

        let expected = "instance-receive: WARN a request from another start was refused: the request is more than the 65536 bytes the running instance reads";
        let started = Instant::now();
        loop {
            let lines = captured_lines(trace);
            if lines.iter().any(|line| line == expected) {
                assert!(
                    lines.iter().all(|line| !line.contains("ERROR")),
                    "{lines:#?}"
                );
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "no refusal in its group: {lines:#?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    });
}
