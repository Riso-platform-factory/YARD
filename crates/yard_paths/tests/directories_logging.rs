//! The log of working out the application's directories: the work runs inside its
//! group, which names where the directories come from and each of them.
//!
//! This file sets `TESTAPP_HOME` for the whole process, so it holds one test.

#[test]
fn working_out_the_directories_runs_inside_its_group() {
    let home = tempfile::tempdir().unwrap();
    // SAFETY: this file holds one test, and it has started no thread yet.
    unsafe { std::env::set_var("TESTAPP_HOME", home.path().join("home")) };
    let paths = yard_log_capture::capture_trace(|trace| {
        let paths = yard_paths::Paths::from_env(&yard_product::Product {
            name: "testapp",
            version: "0",
            identifier: "test.app",
        });
        let group = trace.group("paths-resolve").expect("paths-resolve group");
        assert_eq!(group.level, tracing::Level::INFO);
        let lines: Vec<String> = trace
            .lines_in(&group)
            .into_iter()
            .map(|line| {
                let mut formatted = format!("  {} message={}", line.level, line.message);
                for (key, value) in line.fields {
                    let value = match key.as_str() {
                        "path" => value.rsplit(['/', '\\']).next().unwrap().to_owned(),
                        _ => value,
                    };
                    formatted.push_str(&format!(" {key}={value}"));
                }
                formatted
            })
            .collect();
        let all_lines = trace.lines();
        assert!(
            all_lines.iter().all(|line| line.group == Some(group.id)),
            "every event is inside paths-resolve: {all_lines:#?}"
        );
        let cache_line = "  DEBUG message=cache path=cache";
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.as_str() == cache_line)
                .count(),
            1,
            "{lines:#?}"
        );
        assert_eq!(
            lines
                .iter()
                .map(String::as_str)
                .filter(|line| *line != cache_line)
                .collect::<Vec<_>>(),
            [
                "  DEBUG message=resolved origin=Home variable=TESTAPP_HOME",
                "  DEBUG message=config path=config",
                "  DEBUG message=data path=data",
                "  DEBUG message=logs path=logs",
            ],
            "{lines:#?}"
        );
        paths
    });
    assert_eq!(paths.origin(), yard_paths::Origin::Home);
    assert_eq!(paths.cache_dir(), home.path().join("home/cache"));
    assert!(!paths.cache_dir().exists());
}
