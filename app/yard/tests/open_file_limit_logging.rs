//! Keep the diagnostic capture in its own binary. Exercise the startup logic
//! with a fake setter so the real process limit never changes here.
#![cfg(unix)]

use std::io;
use tracing::Level;
use yard_app::raise_open_file_limit_with;
use yard_test::{Trace, capture_logs};

fn assert_event(trace: &Trace, message: &str) {
    let group = trace.group("open-file-limit").expect("limit group");
    assert_eq!(group.level, Level::INFO);
    let lines = trace.lines_in(&group);
    assert_eq!(lines.len(), 1, "{lines:?}");
    let line = &lines[0];
    assert_eq!(line.level, Level::DEBUG);
    assert_eq!(line.message, message);
    if message == "raised" {
        assert_eq!(line.fields["from"], "256");
        assert_eq!(line.fields["to"], "1024");
    }
    assert!(trace.warnings().is_empty());
    trace.assert_no_errors();
}

#[test]
fn raising_and_keeping_are_debug_and_a_failed_raise_warns_once() {
    capture_logs(|trace| {
        let mut requested = None;
        raise_open_file_limit_with(256, 1024, |limit| {
            requested = Some(limit);
            Ok(())
        });
        assert_eq!(requested, Some(1024));
        assert_event(trace, "raised");
    });
    capture_logs(|trace| {
        raise_open_file_limit_with(100_000, u64::MAX, |_| panic!("would lower the limit"));
        assert_event(trace, "kept");
    });
    capture_logs(|trace| {
        raise_open_file_limit_with(256, 1024, |_| Err(io::ErrorKind::PermissionDenied.into()));
        let group = trace.group("open-file-limit").expect("limit group");
        assert_eq!(group.level, Level::INFO);
        assert_eq!(trace.warnings().len(), 1);
        assert_eq!(
            trace
                .records()
                .iter()
                .filter(|record| record.level == log::Level::Warn)
                .count(),
            1
        );
        assert!(
            trace
                .lines_in(&group)
                .iter()
                .all(|line| !matches!(line.message.as_str(), "raised" | "kept"))
        );
        trace.assert_no_errors();
    });
}
