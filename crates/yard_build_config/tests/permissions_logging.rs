//! Logging contract for `[permissions.macos]` inside `build-config-read`:
//! - counts (descriptions, localizations, resources) are logged at `debug`;
//! - a refusal is an `info` line naming the field, never an `ERROR`;
//! - no planted description text, config file path, or line of the file appears
//!   in any log line, including when the TOML itself is invalid (and the TOML
//!   parser's error does not carry source text).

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
        "yard_build_config-permissions-logging-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    let canonical = path.canonicalize().unwrap();
    TempDir(canonical)
}

fn write_config(dir: &Path, filename: &str, body: &str) -> PathBuf {
    let path = dir.join(filename);
    std::fs::write(&path, body).unwrap();
    path
}

#[test]
fn permissions_logging_reports_counts_and_never_leaks_text_paths_or_source_lines() {
    let dir = tempdir();
    std::fs::write(dir.path().join("icon.png"), ICON_BYTES).unwrap();

    const PLANTED_CAM: &str = "PLANTED_CAMERA_DESC_4821";
    const PLANTED_MIC: &str = "PLANTED_MIC_DESC_9153";
    const PLANTED_CONTACTS: &str = "PLANTED_CONTACTS_DESC_2740";
    const PLANTED_VI: &str = "PLANTED_VI_LOC_7304";
    const PLANTED_EN_GB: &str = "PLANTED_EN_GB_LOC_6019";
    const PLANTED_REFUSED_TEXT: &str = "PLANTED_REFUSED_DESC_5512";
    const PLANTED_TOML_LINE: &str = "PLANTED_BROKEN_TOML_LINE_8845";
    const PLANTED_TOML_TOKEN: &str = "broken_toml_marker_3391";

    let valid_name = "planted_valid_cfg_101.toml";
    let valid_path = write_config(
        dir.path(),
        valid_name,
        &format!(
            "name = \"sample\"\n\
             version = \"1.0\"\n\
             identifier = \"com.example.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"icon.png\"\n\
             \n\
             [permissions.macos]\n\
             development_region = \"en\"\n\
             resource_access = [\"camera\"]\n\
             \n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"{PLANTED_CAM}\"\n\
             NSMicrophoneUsageDescription = \"{PLANTED_MIC}\"\n\
             NSContactsUsageDescription = \"{PLANTED_CONTACTS}\"\n\
             \n\
             [permissions.macos.localizations.vi]\n\
             NSCameraUsageDescription = \"{PLANTED_VI}\"\n\
             \n\
             [permissions.macos.localizations.\"en-GB\"]\n\
             NSCameraUsageDescription = \"{PLANTED_EN_GB}\"\n"
        ),
    );

    let refused_name = "planted_refused_cfg_202.toml";
    let refused_path = write_config(
        dir.path(),
        refused_name,
        &format!(
            "name = \"sample\"\n\
             version = \"1.0\"\n\
             identifier = \"com.example.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"icon.png\"\n\
             \n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"{PLANTED_REFUSED_TEXT}\\u0000\"\n"
        ),
    );

    let bad_toml_name = "planted_bad_toml_cfg_303.toml";
    let bad_toml_path = write_config(
        dir.path(),
        bad_toml_name,
        &format!(
            "name = \"sample\"\n\
             version = \"1.0\"\n\
             identifier = \"com.example.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"icon.png\"\n\
             \n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"{PLANTED_TOML_LINE}\" {PLANTED_TOML_TOKEN} =\n"
        ),
    );

    yard_log_capture::capture_trace(|trace| {
        let valid_result = yard_build_config::read(&valid_path);
        let refused_err = yard_build_config::read(&refused_path).unwrap_err();
        let bad_toml_err = yard_build_config::read(&bad_toml_path).unwrap_err();

        let parsed = valid_result.expect("valid permissions config should parse");
        assert_eq!(parsed.permissions.usage_descriptions.len(), 3);
        assert_eq!(parsed.permissions.localizations.len(), 2);
        assert_eq!(parsed.permissions.resource_access.len(), 1);

        assert!(
            refused_err.contains("`permissions.macos.usage_descriptions.NSCameraUsageDescription`"),
            "refused error should name the field: {refused_err}"
        );
        assert!(
            !bad_toml_err.contains(PLANTED_TOML_LINE) && !bad_toml_err.contains(PLANTED_TOML_TOKEN),
            "TOML parse error must not carry source text: {bad_toml_err}"
        );

        let groups = trace.groups();
        let lines = trace.lines();
        assert!(
            lines.iter().all(|line| line.group.is_some()),
            "every line is inside a group: {lines:?}"
        );
        assert!(
            !lines.iter().any(|line| line.level == tracing::Level::ERROR),
            "neither accepted nor refused configs log at ERROR: {lines:?}"
        );

        let group_for = |path: &Path| {
            let wanted = path.display().to_string();
            groups
                .iter()
                .find(|group| {
                    group.name == "build-config-read"
                        && group.fields.get("file").map(String::as_str) == Some(wanted.as_str())
                })
                .unwrap_or_else(|| panic!("no `build-config-read` group for {path:?}: {groups:?}"))
        };

        let valid_lines = trace.lines_in(group_for(&valid_path));
        let debug_fields: Vec<(&str, &str)> = valid_lines
            .iter()
            .filter(|line| line.level == tracing::Level::DEBUG)
            .flat_map(|line| line.fields.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .collect();
        assert!(
            debug_fields
                .iter()
                .any(|(k, v)| k.contains("description") && *v == "3")
                && debug_fields
                    .iter()
                    .any(|(k, v)| k.contains("localization") && *v == "2")
                && debug_fields.iter().any(|(k, v)| {
                    (k.contains("resource") || k.contains("entitlement")) && *v == "1"
                }),
            "expected debug counts descriptions=3, localizations=2, resources=1 inside `build-config-read`: {valid_lines:?}"
        );

        let refused_lines = trace.lines_in(group_for(&refused_path));
        let has_refusal_info = refused_lines.iter().any(|line| {
            line.level == tracing::Level::INFO
                && (line
                    .message
                    .contains("permissions.macos.usage_descriptions.NSCameraUsageDescription")
                    || line.fields.values().any(|v| {
                        v.contains("permissions.macos.usage_descriptions.NSCameraUsageDescription")
                    }))
        });
        assert!(
            has_refusal_info,
            "expected an info line naming the refused field: {refused_lines:?}"
        );

        let bad_toml_lines = trace.lines_in(group_for(&bad_toml_path));
        assert!(
            bad_toml_lines
                .iter()
                .any(|line| line.level == tracing::Level::INFO),
            "expected an info line for invalid TOML refusal: {bad_toml_lines:?}"
        );

        let valid_path_str = valid_path.display().to_string();
        let refused_path_str = refused_path.display().to_string();
        let bad_toml_path_str = bad_toml_path.display().to_string();
        let forbidden = [
            PLANTED_CAM,
            PLANTED_MIC,
            PLANTED_CONTACTS,
            PLANTED_VI,
            PLANTED_EN_GB,
            PLANTED_REFUSED_TEXT,
            PLANTED_TOML_LINE,
            PLANTED_TOML_TOKEN,
            valid_name,
            refused_name,
            bad_toml_name,
            valid_path_str.as_str(),
            refused_path_str.as_str(),
            bad_toml_path_str.as_str(),
        ];

        for line in &lines {
            for (key, value) in std::iter::once(("message", line.message.as_str()))
                .chain(line.fields.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            {
                for secret in forbidden {
                    assert!(
                        !key.contains(secret) && !value.contains(secret),
                        "log line leaked forbidden text {secret:?} in field {key:?}={value:?}: {line:?}"
                    );
                }
            }
        }
    });
}
