//! The log of writing a file in one step: a write opens a group, and a
//! write that fails is a warning in the diagnostic log.
//!
//! `write_atomic` is not in production, so this test needs the feature `dev`.

fn short_path(value: &str) -> &str {
    value.rsplit(['/', '\\']).next().unwrap()
}

#[test]
fn a_write_opens_a_group_and_a_failed_write_is_a_warning() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("data/note.json");
    // A folder where the file should be: the write fails.
    let taken = home.path().join("taken");
    std::fs::create_dir_all(&taken).unwrap();

    yard_log_capture::capture_logs(|trace| {
        yard_paths::write_atomic(&file, b"four").unwrap();
        assert!(yard_paths::write_atomic(&taken, b"x").is_err());

        let groups = trace.groups();
        assert_eq!(groups.len(), 2, "{groups:#?}");
        assert_eq!(groups[0].level, tracing::Level::INFO);
        assert_eq!(groups[0].name, "file-write");
        assert_eq!(
            groups[0].fields.get("path").map(|p| short_path(p)),
            Some("note.json")
        );
        let first_lines = trace.lines_in(&groups[0]);
        assert_eq!(first_lines.len(), 1, "{first_lines:#?}");
        assert_eq!(first_lines[0].level, tracing::Level::DEBUG);
        assert_eq!(first_lines[0].message, "written");
        assert_eq!(
            first_lines[0].fields.get("bytes").map(String::as_str),
            Some("4")
        );

        assert_eq!(groups[1].level, tracing::Level::INFO);
        assert_eq!(groups[1].name, "file-write");
        assert_eq!(
            groups[1].fields.get("path").map(|p| short_path(p)),
            Some("taken")
        );
        assert!(trace.lines_in(&groups[1]).is_empty());

        let records: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.target.starts_with("yard_paths"))
            .collect();
        assert_eq!(records.len(), 1, "{records:#?}");
        assert_eq!(records[0].level, log::Level::Warn);
        assert!(
            records[0].message.starts_with("could not write "),
            "{records:#?}"
        );
        assert!(records[0].message.contains("taken"), "{records:#?}");
    });

    yard_log_capture::capture_trace(|trace| {
        assert!(yard_paths::write_atomic_if_keeping_mode(&file, b"secret", || Ok(true)).unwrap());
        let groups = trace.groups();
        assert_eq!(groups.len(), 1, "{groups:#?}");
        assert_eq!(groups[0].level, tracing::Level::INFO);
        assert_eq!(groups[0].name, "file-write");
        let lines = trace.lines();
        assert_eq!(lines.len(), 1, "{lines:#?}");
        assert_eq!(lines[0].level, tracing::Level::DEBUG);
        assert_eq!(lines[0].message, "written");
        assert_eq!(lines[0].fields.get("bytes").map(String::as_str), Some("6"));
        trace.assert_absent(&["secret"], "write_atomic_if_keeping_mode");
    });
}
