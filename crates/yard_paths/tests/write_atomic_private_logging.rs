//! Lifecycle trace and privacy checks for `yard_paths::write_atomic_private`.

#[test]
fn a_private_write_opens_file_write_without_path_on_success_and_failure() {
    let home = tempfile::tempdir().unwrap();
    let folder_name = "secret-private-dir-41c9";
    let file_name = "secret-private-file-82b7.json";
    let taken_name = "secret-taken-dir-93d5";
    let file = home.path().join(folder_name).join(file_name);
    let taken = home.path().join(taken_name);
    std::fs::create_dir_all(&taken).unwrap();
    let file_path = file.display().to_string();
    let taken_path = taken.display().to_string();

    yard_log_capture::capture_logs(|trace| {
        yard_paths::write_atomic_private(&file, b"secret-bytes-ok").unwrap();
        assert!(yard_paths::write_atomic_private(&taken, b"secret-bytes-err").is_err());

        let groups = trace.groups();
        assert_eq!(groups.len(), 2, "{groups:#?}");

        assert_eq!(groups[0].level, tracing::Level::INFO);
        assert_eq!(groups[0].name, "file-write");
        assert!(groups[0].entered);
        let first_lines = trace.lines_in(&groups[0]);
        assert_eq!(first_lines.len(), 1, "{first_lines:#?}");
        assert_eq!(first_lines[0].level, tracing::Level::DEBUG);
        assert_eq!(first_lines[0].message, "written");
        assert_eq!(
            first_lines[0].fields.get("bytes").map(String::as_str),
            Some("15")
        );

        assert_eq!(groups[1].level, tracing::Level::INFO);
        assert_eq!(groups[1].name, "file-write");
        assert!(groups[1].entered);
        assert!(trace.lines_in(&groups[1]).is_empty());

        let records: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.target.starts_with("yard_paths"))
            .collect();
        assert!(records.is_empty(), "{records:#?}");

        trace.assert_absent(
            &[
                folder_name,
                file_name,
                "secret-private-file-82b7",
                taken_name,
                file_path.as_str(),
                taken_path.as_str(),
                "secret-bytes-ok",
                "secret-bytes-err",
            ],
            "write_atomic_private",
        );
    });
}
