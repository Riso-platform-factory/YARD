//! Logging contract for `[release.linux]` inside `build-config-read`:
//! - logs only presence (comment, metainfo) and count (categories) at `debug`;
//! - a refusal is an `info` line naming the field, never an `ERROR`;
//! - no planted comment text, metainfo path, metainfo XML content, bad category
//!   value, or non-config file path appears in any event or span field (only
//!   the product config's own path is allowed on the `build-config-read` span,
//!   and no path appears in any event line).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

const ICON_BYTES: &[u8] = include_bytes!("configs/plain/icon.png");

struct TempDir(PathBuf);
impl TempDir {
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tempdir() -> TempDir {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "yard_build_config-linux-meta-logging-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    TempDir(path.canonicalize().unwrap())
}

fn write_config(dir: &Path, filename: &str, body: &str) -> PathBuf {
    let path = dir.join(filename);
    std::fs::write(&path, body).unwrap();
    path
}

#[test]
fn linux_release_config_logging_reports_counts_and_presence_without_leaking_values_or_paths() {
    let dir = tempdir();
    const PLANTED_ICON_NAME: &str = "planted_linux_icon_7711.png";
    std::fs::write(dir.path().join(PLANTED_ICON_NAME), ICON_BYTES).unwrap();

    const PLANTED_COMMENT: &str = "PLANTED_LINUX_COMMENT_8341 private note editor";
    const PLANTED_COMMENT_TOKEN: &str = "PLANTED_LINUX_COMMENT_8341";
    const PLANTED_META_DIR: &str = "planted_meta_dir_5512";
    const PLANTED_META_FILE: &str = "planted_metainfo_9024.metainfo.xml";
    const PLANTED_META_REL: &str = "planted_meta_dir_5512/planted_metainfo_9024.metainfo.xml";
    const PLANTED_META_SUMMARY: &str = "PLANTED_META_SUMMARY_3319";
    const PLANTED_BAD_CATEGORY: &str = "PLANTED_BAD_CAT_4418";
    const PLANTED_MISSING_META: &str = "planted_missing_meta_7729.metainfo.xml";
    const PLANTED_BAD_COMMENT_TOKEN: &str = "PLANTED_BAD_COMMENT_6601";

    let meta_dir = dir.path().join(PLANTED_META_DIR);
    std::fs::create_dir_all(&meta_dir).unwrap();
    std::fs::write(
        meta_dir.join(PLANTED_META_FILE),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <component type=\"desktop-application\">\n\
               <id>org.yardtest.sample</id>\n\
               <metadata_license>CC0-1.0</metadata_license>\n\
               <project_license>MIT</project_license>\n\
               <summary>{PLANTED_META_SUMMARY}</summary>\n\
               <description><p>Sample.</p></description>\n\
             </component>\n"
        ),
    )
    .unwrap();

    let with_linux_name = "planted_linux_cfg_101.toml";
    let with_linux_path = write_config(
        dir.path(),
        with_linux_name,
        &format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"org.yardtest.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n\
             \n\
             [release.linux]\n\
             comment = \"{PLANTED_COMMENT}\"\n\
             categories = [\"Utility\", \"TextEditor\"]\n\
             metainfo = \"{PLANTED_META_REL}\"\n"
        ),
    );

    let without_linux_name = "planted_plain_cfg_102.toml";
    let without_linux_path = write_config(
        dir.path(),
        without_linux_name,
        &format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"org.yardtest.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n"
        ),
    );

    let bad_cat_name = "planted_bad_cat_cfg_103.toml";
    let bad_cat_path = write_config(
        dir.path(),
        bad_cat_name,
        &format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"org.yardtest.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n\
             \n\
             [release.linux]\n\
             categories = [\"{PLANTED_BAD_CATEGORY}\"]\n"
        ),
    );

    let bad_meta_name = "planted_bad_meta_cfg_104.toml";
    let bad_meta_path = write_config(
        dir.path(),
        bad_meta_name,
        &format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"org.yardtest.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n\
             \n\
             [release.linux]\n\
             metainfo = \"{PLANTED_MISSING_META}\"\n"
        ),
    );

    let bad_comment_name = "planted_bad_comment_cfg_105.toml";
    let bad_comment_path = write_config(
        dir.path(),
        bad_comment_name,
        &format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"org.yardtest.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n\
             \n\
             [release.linux]\n\
             comment = \"{PLANTED_BAD_COMMENT_TOKEN}\\nsecond line\"\n"
        ),
    );

    yard_log_capture::capture_trace(|trace| {
        let with_linux = yard_build_config::read(&with_linux_path);
        let without_linux = yard_build_config::read(&without_linux_path);
        let bad_cat_err = yard_build_config::read(&bad_cat_path).unwrap_err();
        let bad_meta_err = yard_build_config::read(&bad_meta_path).unwrap_err();
        let bad_comment_err = yard_build_config::read(&bad_comment_path).unwrap_err();

        let parsed_with = with_linux.unwrap();
        assert_eq!(parsed_with.linux.comment.as_deref(), Some(PLANTED_COMMENT));
        assert_eq!(parsed_with.linux.categories, ["Utility", "TextEditor"]);
        assert!(parsed_with.linux.metainfo.is_some());

        let parsed_without = without_linux.unwrap();
        assert_eq!(
            parsed_without.linux,
            yard_build_config::LinuxRelease::default()
        );

        assert!(bad_cat_err.contains("`release.linux.categories`"));
        assert!(bad_meta_err.contains("`release.linux.metainfo`"));
        assert!(bad_comment_err.contains("`release.linux.comment`"));

        let groups = trace.groups();
        let lines = trace.lines();
        assert!(
            lines.iter().all(|line| line.group.is_some()),
            "every line must be inside a group: {lines:?}"
        );
        assert!(
            !lines.iter().any(|line| line.level == tracing::Level::ERROR),
            "neither accepted nor refused configs may log at ERROR: {lines:?}"
        );

        let group_for = |path: &Path| {
            let wanted = path.display().to_string();
            groups
                .iter()
                .find(|group| {
                    group.name == "build-config-read"
                        && group.fields.get("file").map(String::as_str) == Some(wanted.as_str())
                })
                .unwrap_or_else(|| panic!("no build-config-read group for {path:?}: {groups:?}"))
        };

        let with_lines = trace.lines_in(group_for(&with_linux_path));
        let has_debug_field =
            |lines: &[yard_log_capture::TraceLine], needle: &str, pred: &dyn Fn(&str) -> bool| {
                lines.iter().any(|line| {
                    line.level == tracing::Level::DEBUG
                        && line.fields.iter().any(|(key, value)| {
                            key.to_ascii_lowercase().contains(needle) && pred(value)
                        })
                })
            };
        assert!(
            has_debug_field(&with_lines, "comment", &|v| v == "true"),
            "valid config with [release.linux].comment should log comment presence as true at DEBUG: {with_lines:?}"
        );
        assert!(
            has_debug_field(&with_lines, "metainfo", &|v| v == "true"),
            "valid config with [release.linux].metainfo should log metainfo presence as true at DEBUG: {with_lines:?}"
        );
        assert!(
            has_debug_field(&with_lines, "categories", &|v| v == "2"),
            "valid config with 2 categories should log categories count = 2 at DEBUG: {with_lines:?}"
        );

        let without_lines = trace.lines_in(group_for(&without_linux_path));
        let is_present = |v: &str| v == "true" || v.parse::<i64>().is_ok_and(|n| n >= 1);
        assert!(
            !has_debug_field(&without_lines, "comment", &is_present),
            "plain config must not log comment as present: {without_lines:?}"
        );
        assert!(
            !has_debug_field(&without_lines, "metainfo", &is_present),
            "plain config must not log metainfo as present: {without_lines:?}"
        );
        assert!(
            !has_debug_field(&without_lines, "categories", &is_present),
            "plain config must not log non-zero categories: {without_lines:?}"
        );

        for (path, expected_field) in [
            (&bad_cat_path, "`release.linux.categories`"),
            (&bad_meta_path, "`release.linux.metainfo`"),
            (&bad_comment_path, "`release.linux.comment`"),
        ] {
            let group_lines = trace.lines_in(group_for(path));
            assert!(
                group_lines.iter().any(|line| {
                    line.level == tracing::Level::INFO
                        && line.message.starts_with("refused: ")
                        && line.message.contains(expected_field)
                }),
                "refusal should log INFO naming {expected_field}: {group_lines:?}"
            );
        }

        trace.assert_absent(
            &[
                PLANTED_COMMENT,
                PLANTED_COMMENT_TOKEN,
                PLANTED_META_DIR,
                PLANTED_META_FILE,
                PLANTED_META_REL,
                PLANTED_META_SUMMARY,
                PLANTED_BAD_CATEGORY,
                PLANTED_MISSING_META,
                PLANTED_BAD_COMMENT_TOKEN,
            ],
            "linux release config logging",
        );

        let allowed_config_paths = [
            with_linux_path.display().to_string(),
            without_linux_path.display().to_string(),
            bad_cat_path.display().to_string(),
            bad_meta_path.display().to_string(),
            bad_comment_path.display().to_string(),
        ];
        let dir_root = dir.path().display().to_string();
        let file_markers = [
            with_linux_name,
            without_linux_name,
            bad_cat_name,
            bad_meta_name,
            bad_comment_name,
        ];

        for line in &lines {
            for (key, text) in std::iter::once(("message", line.message.as_str()))
                .chain(line.fields.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            {
                assert!(
                    !text.contains('/')
                        && !text.contains('\\')
                        && !text.contains(".toml")
                        && !text.contains(".xml")
                        && !text.contains(".png")
                        && !text.contains(&dir_root)
                        && !text.contains(PLANTED_ICON_NAME),
                    "event line leaked path in {key:?}={text:?}: {line:?}"
                );
                for marker in file_markers {
                    assert!(
                        !key.contains(marker) && !text.contains(marker),
                        "event line leaked config file path {marker:?} in {key:?}={text:?}: {line:?}"
                    );
                }
            }
        }
        for group in &groups {
            for (key, text) in &group.fields {
                let mut scrubbed = text.clone();
                for allowed in &allowed_config_paths {
                    scrubbed = scrubbed.replace(allowed, "");
                }
                assert!(
                    !scrubbed.contains('/')
                        && !scrubbed.contains('\\')
                        && !scrubbed.contains(".toml")
                        && !scrubbed.contains(".xml")
                        && !scrubbed.contains(".png")
                        && !scrubbed.contains(&dir_root)
                        && !scrubbed.contains(PLANTED_ICON_NAME),
                    "span field leaked disallowed path in {key:?}={text:?}: {group:?}"
                );
            }
        }
    });
}
