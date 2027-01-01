//! `read` runs inside the group `build-config-read{file}`: each accepted
//! value at `debug`, and a refusal at `info`, never as an `ERROR`.

use std::path::{Path, PathBuf};

/// A config under test in `tests/configs/`.
fn under_test(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/configs")
        .join(name)
        .join("product.toml")
}

#[test]
fn reading_runs_inside_the_build_config_read_group() {
    let plain = under_test("plain");
    let bad = under_test("bad-identifier");
    yard_log_capture::capture_trace(|trace| {
        yard_build_config::read(&plain).unwrap();
        yard_build_config::read(&bad).unwrap_err();

        let groups = trace.groups();
        let lines = trace.lines();
        assert!(
            lines.iter().all(|line| line.group.is_some()),
            "every line is inside a group: {lines:?}"
        );

        let group = |path: &Path| {
            let wanted = path.display().to_string();
            groups
                .iter()
                .find(|group| {
                    if group.name != "build-config-read" {
                        return false;
                    }
                    assert_eq!(
                        group.fields.keys().map(String::as_str).collect::<Vec<_>>(),
                        ["file"],
                        "the `build-config-read` group's fields"
                    );
                    group.fields.get("file").map(String::as_str) == Some(wanted.as_str())
                })
                .unwrap_or_else(|| panic!("no `build-config-read` group for {path:?}: {groups:?}"))
        };

        let accepted: Vec<(tracing::Level, String)> = trace
            .lines_in(group(&plain))
            .into_iter()
            .map(|line| (line.level, line.message))
            .collect();
        assert_eq!(
            accepted,
            [
                "name",
                "version",
                "identifier",
                "url scheme",
                "icon",
                "update url",
                "release"
            ]
            .map(|message| (tracing::Level::DEBUG, message.to_owned())),
            "each accepted value is a debug line"
        );

        let refused = trace.lines_in(group(&bad));
        assert!(
            refused.iter().any(|line| {
                line.level == tracing::Level::INFO
                    && line.message.starts_with("refused: ")
                    && line.message.contains("`identifier`")
            }),
            "a refusal is an info line with the reason: {refused:?}"
        );
        assert!(
            !refused
                .iter()
                .any(|line| line.level == tracing::Level::ERROR),
            "a refusal is never an ERROR: {refused:?}"
        );
    });
}
