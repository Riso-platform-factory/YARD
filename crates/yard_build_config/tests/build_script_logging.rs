//! `build_script::directives` runs inside the group
//! `build-script{config, target_os}`: a `debug` line per file written, and
//! nothing at `ERROR` for a good config (nor from this module for a refused
//! config).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use yard_build_config::build_script;

/// A folder of its own under the system's temporary folder, removed when it
/// drops.
struct TempDir(PathBuf);
impl TempDir {
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn tempdir() -> TempDir {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "yard_build_config-build-script-logging-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    TempDir(path)
}

/// A config under test in `tests/configs/`.
fn under_test(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/configs")
        .join(name)
        .join("product.toml")
}

#[test]
fn directives_opens_the_build_script_group_and_logs_each_written_file_at_debug() {
    let plain = under_test("plain");
    let bad = under_test("bad-identifier");
    let targets: [(&str, &[&str]); 4] = [
        ("macos", &[]),
        ("linux", &["window_icon.png"]),
        ("freebsd", &["window_icon.png"]),
        ("windows", &["app.ico", "app.rc"]),
    ];

    yard_log_capture::capture_trace(|trace| {
        let mut expected_by_target: Vec<(&str, Vec<String>)> = Vec::new();
        for (target_os, expected_files) in targets {
            let out_dir = tempdir();
            let expected_paths = expected_files
                .iter()
                .map(|file| out_dir.path().join(file).display().to_string())
                .collect();
            expected_by_target.push((target_os, expected_paths));
            build_script::directives(&plain, target_os, out_dir.path()).unwrap();
        }
        let out_dir = tempdir();
        build_script::directives(&bad, "windows", out_dir.path()).unwrap_err();

        let groups = trace.groups();
        let lines = trace.lines();
        assert!(
            lines.iter().all(|line| line.group.is_some()),
            "every line is inside a group: {lines:?}"
        );
        assert!(
            !lines.iter().any(|line| line.level == tracing::Level::ERROR),
            "neither a good config nor a refused config logs at ERROR: {lines:?}"
        );

        let find_group = |path: &Path, target_os: &str| {
            let config_str = path.display().to_string();
            groups
                .iter()
                .find(|group| {
                    if group.name != "build-script" {
                        return false;
                    }
                    let keys: Vec<&str> = group.fields.keys().map(String::as_str).collect();
                    assert_eq!(
                        keys,
                        ["config", "target_os"],
                        "the `build-script` group's fields"
                    );
                    let matches = group.fields.get("config").map(String::as_str)
                        == Some(config_str.as_str())
                        && group.fields.get("target_os").map(String::as_str) == Some(target_os);
                    if matches {
                        assert_eq!(
                            group.level,
                            tracing::Level::INFO,
                            "`build-script` is an info_span"
                        );
                    }
                    matches
                })
                .unwrap_or_else(|| {
                    panic!("no `build-script` group for {path:?} on {target_os}: {groups:?}")
                })
        };

        let find_child_read_group = |parent_id: u64, path: &Path| {
            let file_str = path.display().to_string();
            groups
                .iter()
                .find(|group| {
                    group.name == "build-config-read"
                        && group.parent == Some(parent_id)
                        && group.fields.get("file").map(String::as_str) == Some(file_str.as_str())
                })
                .unwrap_or_else(|| {
                    panic!(
                        "no `build-config-read` child group for {path:?} inside `build-script`: {groups:?}"
                    )
                })
        };

        for (target_os, expected_paths) in &expected_by_target {
            let group = find_group(&plain, target_os);
            find_child_read_group(group.id, &plain);
            let debug_lines: Vec<_> = trace
                .lines_in(group)
                .into_iter()
                .filter(|line| line.level == tracing::Level::DEBUG)
                .collect();
            let logged_files: Vec<Option<&str>> = debug_lines
                .iter()
                .map(|line| line.fields.get("file").map(String::as_str))
                .collect();
            let expected: Vec<Option<&str>> = expected_paths
                .iter()
                .map(|path| Some(path.as_str()))
                .collect();
            assert_eq!(
                logged_files, expected,
                "expected debug lines naming each written file in order for {target_os}: {debug_lines:?}"
            );
        }

        let bad_group = find_group(&bad, "windows");
        let bad_read = find_child_read_group(bad_group.id, &bad);
        assert!(
            !trace
                .lines_in(bad_group)
                .iter()
                .any(|line| line.level == tracing::Level::DEBUG),
            "a refused config writes no files and logs no file-written debug lines"
        );
        let refused_info_lines: Vec<_> = trace
            .lines_in(bad_read)
            .into_iter()
            .filter(|line| line.level == tracing::Level::INFO)
            .collect();
        assert!(
            refused_info_lines.iter().any(|line| {
                line.message.starts_with("refused: ") && line.message.contains("`identifier`")
            }),
            "reader logs the refusal at info inside the `build-script` group: {lines:?}"
        );
    });
}
