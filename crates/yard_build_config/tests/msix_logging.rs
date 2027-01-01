//! Logging contract for `[release.windows.msix]` inside `build-config-read`:
//! - logs only presence or counts at `debug` (for example `windows_msix = true/false`
//!   on the `release` debug event or a `debug` event for msix presence);
//! - a refusal is an `info` line naming the field, never an `ERROR`;
//! - no planted publisher, publisher display name, identity name, or config
//!   file path appears in any event line (nor do planted publisher/display/identity
//!   values appear in any span field).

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
        "yard_build_config-msix-logging-{}-{}",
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
fn msix_config_logging_reports_presence_and_never_leaks_planted_publisher() {
    let dir = tempdir();
    const PLANTED_ICON_NAME: &str = "planted_msix_icon_7711.png";
    std::fs::write(dir.path().join(PLANTED_ICON_NAME), ICON_BYTES).unwrap();

    const PLANTED_PUBLISHER: &str = "CN=PLANTED_MSIX_PUBLISHER_7419, O=PLANTED_ORG_2851, C=US";
    const PLANTED_PUB_TOKEN: &str = "PLANTED_MSIX_PUBLISHER_7419";
    const PLANTED_ORG_TOKEN: &str = "PLANTED_ORG_2851";
    const PLANTED_DISPLAY: &str = "PLANTED_PUB_DISPLAY_6193";
    const PLANTED_IDENTITY: &str = "Planted.MsixIdentity.5042";
    const PLANTED_BAD_PUB: &str = "PLANTED_BAD_PUBLISHER_9038";
    const PLANTED_BAD_ID: &str = "PLANTED_BAD_IDENTITY_3317!";

    let with_msix_name = "planted_msix_cfg_101.toml";
    let with_msix_path = write_config(
        dir.path(),
        with_msix_name,
        &format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"com.example.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n\
             \n\
             [release.windows.msix]\n\
             identity_name = \"{PLANTED_IDENTITY}\"\n\
             publisher = \"{PLANTED_PUBLISHER}\"\n\
             publisher_display_name = \"{PLANTED_DISPLAY}\"\n\
             version = \"1.2.3.0\"\n"
        ),
    );

    let without_msix_name = "planted_plain_cfg_102.toml";
    let without_msix_path = write_config(
        dir.path(),
        without_msix_name,
        &format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"com.example.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n"
        ),
    );

    let bad_pub_name = "planted_bad_pub_cfg_103.toml";
    let bad_pub_path = write_config(
        dir.path(),
        bad_pub_name,
        &format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"com.example.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n\
             \n\
             [release.windows.msix]\n\
             identity_name = \"{PLANTED_IDENTITY}\"\n\
             publisher = \"{PLANTED_BAD_PUB}\"\n\
             publisher_display_name = \"{PLANTED_DISPLAY}\"\n"
        ),
    );

    let bad_id_name = "planted_bad_id_cfg_104.toml";
    let bad_id_path = write_config(
        dir.path(),
        bad_id_name,
        &format!(
            "name = \"sample\"\n\
             version = \"0.1.0\"\n\
             identifier = \"com.example.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"{PLANTED_ICON_NAME}\"\n\
             \n\
             [release.windows.msix]\n\
             identity_name = \"{PLANTED_BAD_ID}\"\n\
             publisher = \"{PLANTED_PUBLISHER}\"\n\
             publisher_display_name = \"{PLANTED_DISPLAY}\"\n"
        ),
    );

    yard_log_capture::capture_trace(|trace| {
        let with_msix = yard_build_config::read(&with_msix_path);
        let without_msix = yard_build_config::read(&without_msix_path);
        let bad_pub_err = yard_build_config::read(&bad_pub_path).unwrap_err();
        let bad_id_err = yard_build_config::read(&bad_id_path).unwrap_err();

        assert!(with_msix.unwrap().windows.msix.is_some());
        assert!(without_msix.unwrap().windows.msix.is_none());
        assert!(bad_pub_err.contains("`release.windows.msix.publisher`"));
        assert!(bad_id_err.contains("`release.windows.msix.identity_name`"));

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
        let is_present = |v: &str| v == "true" || v.parse::<i64>().is_ok_and(|n| n >= 1);
        let reports_msix_true = |group_lines: &[yard_log_capture::TraceLine]| {
            group_lines.iter().any(|line| {
                line.level == tracing::Level::DEBUG
                    && line.fields.iter().any(|(key, value)| {
                        let msix_key = key.to_ascii_lowercase().contains("msix");
                        let msix_msg = line.message.to_ascii_lowercase().contains("msix");
                        (msix_key || msix_msg) && is_present(value)
                    })
            })
        };

        let with_lines = trace.lines_in(group_for(&with_msix_path));
        assert!(
            reports_msix_true(&with_lines),
            "valid config with [release.windows.msix] should log msix presence/count at DEBUG: {with_lines:?}"
        );

        let without_lines = trace.lines_in(group_for(&without_msix_path));
        assert!(
            !reports_msix_true(&without_lines),
            "config without [release.windows.msix] must not log msix presence as true: {without_lines:?}"
        );

        for (path, expected_field) in [
            (&bad_pub_path, "`release.windows.msix.publisher`"),
            (&bad_id_path, "`release.windows.msix.identity_name`"),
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
                PLANTED_PUBLISHER,
                PLANTED_PUB_TOKEN,
                PLANTED_ORG_TOKEN,
                PLANTED_DISPLAY,
                PLANTED_IDENTITY,
                PLANTED_BAD_PUB,
                PLANTED_BAD_ID,
            ],
            "msix config logging",
        );

        let allowed_config_paths = [
            with_msix_path.display().to_string(),
            without_msix_path.display().to_string(),
            bad_pub_path.display().to_string(),
            bad_id_path.display().to_string(),
        ];
        let dir_root = dir.path().display().to_string();
        let file_markers = [with_msix_name, without_msix_name, bad_pub_name, bad_id_name];

        for line in &lines {
            for (key, text) in std::iter::once(("message", line.message.as_str()))
                .chain(line.fields.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            {
                assert!(
                    !text.contains('/')
                        && !text.contains('\\')
                        && !text.contains(".toml")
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
                        && !scrubbed.contains(".png")
                        && !scrubbed.contains(&dir_root)
                        && !scrubbed.contains(PLANTED_ICON_NAME),
                    "span field leaked disallowed path in {key:?}={text:?}: {group:?}"
                );
            }
        }
    });
}
