use gpui::{App, TestAppContext, rgb};
use serde_json::{Value, json};
use std::path::PathBuf;
use theme::ActiveTheme;
use yard_log_capture::{Trace, TraceGroup, group_and_descendants};

yard_log_capture::install_before_main!();

struct TempSettings {
    _dir: tempfile::TempDir,
    file: PathBuf,
}

impl TempSettings {
    fn new(content: &Value) -> Self {
        let dir = tempfile::tempdir().expect("create temp dir");
        let file = dir.path().join("settings.json");
        std::fs::write(&file, content.to_string()).expect("write settings");
        Self { _dir: dir, file }
    }
}

fn boot(cx: &mut App, settings: &TempSettings) {
    yard_settings::init(cx);
    yard_settings::load(cx, settings.file.clone());
    yard_ui::init(cx);
    yard_ui::register_theme_setting(cx);
    yard_ui::register_accessibility_setting(cx);
    yard_ui::finish_theme_startup(cx);
}

fn write_setting(cx: &mut TestAppContext, key: &str, value: Value) {
    let task = cx.update(|cx| yard_settings::write_value(cx, "theme", key, value));
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let outcome = slot.borrow_mut().take().expect("write task did not finish");
    assert!(
        matches!(outcome, yard_settings::WriteOutcome::Written),
        "expected Written outcome, got {outcome:?}"
    );
}

fn in_theme_apply(groups: &[TraceGroup], group_id: Option<u64>) -> bool {
    let Some(group_id) = group_id else {
        return false;
    };
    groups.iter().any(|group| {
        group.target.starts_with("yard_ui::")
            && group.name == "theme-apply"
            && group_and_descendants(groups, group.id).contains(&group_id)
    })
}

fn warnings(trace: &Trace) -> Vec<(String, bool)> {
    let groups = trace.groups();
    trace
        .records()
        .into_iter()
        .filter(|d| d.target.starts_with("yard_ui::colors") && d.level == log::Level::Warn)
        .map(|d| (d.message, in_theme_apply(&groups, d.group)))
        .collect()
}

fn assert_no_secret_values(trace: &Trace, secrets: &[&str]) {
    for secret in secrets {
        let needle = secret.to_ascii_lowercase();
        for diag in trace.records() {
            if !diag.target.starts_with("yard_ui::colors") {
                continue;
            }
            assert!(
                !diag.message.to_ascii_lowercase().contains(&needle),
                "diagnostic leaked color value {secret}: {}",
                diag.message
            );
        }
        for event in trace.lines() {
            if !event.target.starts_with("yard_ui::colors") {
                continue;
            }
            let text = format!("{} {:?}", event.message, event.fields);
            assert!(
                !text.to_ascii_lowercase().contains(&needle),
                "trace event leaked color value {secret}: {text}"
            );
        }
        for group in trace.groups() {
            if !group.target.starts_with("yard_ui::colors") {
                continue;
            }
            let text = format!("{} {:?}", group.name, group.fields);
            assert!(
                !text.to_ascii_lowercase().contains(&needle),
                "trace group leaked color value {secret}: {text}"
            );
        }
    }
}

#[gpui::test]
fn content_keys_log_no_warnings(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let settings = TempSettings::new(&json!({
            "theme": {
                "mode": "dark",
                "color_customizations": {
                    "content_background": "#112233",
                    "content_foreground": "#445566"
                }
            }
        }));
        cx.update(|cx| boot(cx, &settings));
        cx.read(|cx| {
            assert_eq!(cx.theme().colors().editor_background, rgb(0x112233).into());
            assert_eq!(cx.theme().colors().editor_foreground, rgb(0x445566).into());
        });
        let warns = warnings(trace);
        assert!(
            warns.is_empty(),
            "new content_* keys must not log WARN, got {warns:?}"
        );
    });
}

#[gpui::test]
fn legacy_keys_warn_once_per_run_without_color_values(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let settings = TempSettings::new(&json!({
            "theme": {
                "mode": "dark",
                "color_customizations": {
                    "editor_background": "#112233",
                    "editor_foreground": "#445566"
                }
            }
        }));
        cx.update(|cx| boot(cx, &settings));
        cx.read(|cx| {
            assert_eq!(cx.theme().colors().editor_background, rgb(0x112233).into());
            assert_eq!(cx.theme().colors().editor_foreground, rgb(0x445566).into());
        });

        write_setting(cx, "mode", json!("light"));
        write_setting(cx, "mode", json!("dark"));
        write_setting(
            cx,
            "color_customizations",
            json!({
                "editor_background": "#778899",
                "editor_foreground": "#aabbcc"
            }),
        );
        cx.read(|cx| {
            assert_eq!(cx.theme().colors().editor_background, rgb(0x778899).into());
            assert_eq!(cx.theme().colors().editor_foreground, rgb(0xaabbcc).into());
        });

        let warns = warnings(trace);
        let bg_warns: Vec<_> = warns
            .iter()
            .filter(|(msg, _)| msg.contains("editor_background"))
            .collect();
        let fg_warns: Vec<_> = warns
            .iter()
            .filter(|(msg, _)| msg.contains("editor_foreground"))
            .collect();
        assert_eq!(
            bg_warns.len(),
            1,
            "expected exactly one WARN for editor_background, got {warns:?}"
        );
        assert!(
            bg_warns[0].0.contains("content_background"),
            "WARN for editor_background must name content_background: {}",
            bg_warns[0].0
        );
        assert!(
            bg_warns[0].1,
            "WARN for editor_background must sit inside theme-apply"
        );

        assert_eq!(
            fg_warns.len(),
            1,
            "expected exactly one WARN for editor_foreground, got {warns:?}"
        );
        assert!(
            fg_warns[0].0.contains("content_foreground"),
            "WARN for editor_foreground must name content_foreground: {}",
            fg_warns[0].0
        );
        assert!(
            fg_warns[0].1,
            "WARN for editor_foreground must sit inside theme-apply"
        );

        assert_eq!(warns.len(), 2, "unexpected extra warnings: {warns:?}");
        assert_no_secret_values(trace, &["112233", "445566", "778899", "aabbcc"]);
    });
}

#[gpui::test]
fn both_names_in_one_scope_warn_once_and_keep_content_value(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let settings = TempSettings::new(&json!({
            "theme": {
                "mode": "dark",
                "color_customizations": {
                    "editor_background": "#445566",
                    "content_background": "#112233",
                    "editor_foreground": "#556677",
                    "content_foreground": "#223344"
                }
            }
        }));
        cx.update(|cx| boot(cx, &settings));
        cx.read(|cx| {
            assert_eq!(cx.theme().colors().editor_background, rgb(0x112233).into());
            assert_eq!(cx.theme().colors().editor_foreground, rgb(0x223344).into());
        });

        let warns = warnings(trace);
        let bg_warns: Vec<_> = warns
            .iter()
            .filter(|(msg, _)| msg.contains("editor_background"))
            .collect();
        let fg_warns: Vec<_> = warns
            .iter()
            .filter(|(msg, _)| msg.contains("editor_foreground"))
            .collect();
        assert_eq!(
            bg_warns.len(),
            1,
            "expected exactly one WARN for editor_background when both names exist, got {warns:?}"
        );
        assert!(
            bg_warns[0].0.contains("content_background"),
            "WARN must name content_background: {}",
            bg_warns[0].0
        );
        assert_eq!(
            fg_warns.len(),
            1,
            "expected exactly one WARN for editor_foreground when both names exist, got {warns:?}"
        );
        assert!(
            fg_warns[0].0.contains("content_foreground"),
            "WARN must name content_foreground: {}",
            fg_warns[0].0
        );
        assert_no_secret_values(trace, &["112233", "445566", "223344", "556677"]);
    });
}

#[gpui::test]
fn unknown_key_keeps_existing_warning_alongside_alias(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let settings = TempSettings::new(&json!({
            "theme": {
                "mode": "dark",
                "color_customizations": {
                    "editor_background": "#112233",
                    "no_such.color": "#998877"
                }
            }
        }));
        cx.update(|cx| boot(cx, &settings));
        let warns = warnings(trace);
        let unknown: Vec<_> = warns
            .iter()
            .filter(|(msg, _)| msg.starts_with("unknown color customization key "))
            .collect();
        assert_eq!(
            unknown.len(),
            1,
            "expected only the unknown key to emit unknown-key WARN, got {warns:?}"
        );
        assert_eq!(
            unknown[0].0,
            "unknown color customization key \"no_such.color\""
        );
        assert_no_secret_values(trace, &["112233", "998877"]);
    });
}

#[gpui::test]
fn status_keys_log_no_warnings(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let settings = TempSettings::new(&json!({
            "theme": {
                "mode": "dark",
                "color_customizations": {
                    "error": "#111111",
                    "error_background": "#111122",
                    "error_border": "#111133",
                    "warning": "#222211",
                    "warning_background": "#222222",
                    "warning_border": "#222233",
                    "success": "#333311",
                    "success_background": "#333322",
                    "success_border": "#333333",
                    "info": "#444411",
                    "info_background": "#444422",
                    "info_border": "#444433"
                }
            }
        }));
        cx.update(|cx| boot(cx, &settings));
        let warns = warnings(trace);
        assert!(
            warns.is_empty(),
            "status keys must not log WARN, got {warns:?}"
        );
        assert_no_secret_values(
            trace,
            &[
                "111111", "111122", "111133", "222211", "222222", "222233", "333311", "333322",
                "333333", "444411", "444422", "444433",
            ],
        );
    });
}

#[gpui::test]
fn invalid_status_key_value_is_ignored_with_usual_warning(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let settings = TempSettings::new(&json!({ "theme": { "mode": "dark" } }));
        cx.update(|cx| boot(cx, &settings));
        let baseline = cx.read(|cx| cx.theme().status().warning_background);

        write_setting(
            cx,
            "color_customizations",
            json!({ "warning_background": "private-invalid-value" }),
        );
        cx.read(|cx| {
            assert_eq!(cx.theme().status().warning_background, baseline);
        });

        let warns = warnings(trace);
        let invalid: Vec<_> = warns
            .iter()
            .filter(|(msg, _)| msg == "invalid color customization for \"warning_background\"")
            .collect();
        assert_eq!(
            invalid.len(),
            1,
            "expected invalid-value WARN for warning_background, got {warns:?}"
        );
        assert!(
            !warns
                .iter()
                .any(|(msg, _)| msg.starts_with("unknown color customization key ")),
            "invalid status key value must not emit unknown-key WARN, got {warns:?}"
        );
        assert_no_secret_values(trace, &["private-invalid-value"]);
    });
}
