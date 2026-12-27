use gpui::TestAppContext;
use serde_json::json;
use std::{fs, time::Duration};
use yard_test::{TestApp, Trace, capture_logs};

yard_test::install_before_main!();

fn group_count(trace: &Trace, name: &str) -> usize {
    trace
        .groups()
        .iter()
        .filter(|group| group.name == name)
        .count()
}

fn assert_reconcile(trace: &Trace, added: &str, changed: &str, removed: &str) {
    let groups = trace.groups();
    let reconciles: Vec<_> = groups
        .iter()
        .filter(|group| group.name == "themes-reconcile")
        .collect();
    assert_eq!(reconciles.len(), 1, "{groups:?}");
    let fields = &reconciles[0].fields;
    for (field, expected) in [("added", added), ("changed", changed), ("removed", removed)] {
        assert!(
            fields.get(field).is_some_and(|value| value == expected),
            "{fields:?}"
        );
    }
}

fn tick(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
}

#[gpui::test]
fn theme_watcher_logs_reconciliation_and_one_snapshot_per_active_change(cx: &mut TestAppContext) {
    let app = capture_logs(|trace| {
        let app = TestApp::builder()
            .settings(json!({"theme":{"mode":"dark"}}))
            .boot(cx);
        assert_eq!(
            group_count(trace, "themes-watch"),
            1,
            "startup must open a themes-watch group"
        );
        app
    });
    let dir = app.paths().themes_dir();
    let path = dir.join("logged-theme.json");
    let broken_new = dir.join("broken-new.json");
    fs::create_dir_all(dir).unwrap();
    let write = |color| {
        let theme = json!({"name":"Logged Theme","colors":{"editor.background":color}});
        fs::write(&path, theme.to_string()).unwrap();
    };

    write("#17395b");
    capture_logs(|trace| {
        tick(cx);
        assert_reconcile(trace, "1", "0", "0");
        assert_eq!(group_count(trace, "color-snapshot"), 0);
    });
    cx.update(|cx| yard_ui::choose_theme(cx, "Logged Theme"));
    cx.run_until_parked();
    cx.read(|cx| assert_eq!(yard_ui::active_theme(cx), "Logged Theme"));

    write("#284a6c");
    capture_logs(|trace| {
        tick(cx);
        assert_reconcile(trace, "0", "1", "0");
        assert_eq!(group_count(trace, "color-snapshot"), 1);
        let output = format!(
            "{:?} {:?} {:?}",
            trace.groups(),
            trace.lines(),
            trace.records()
        );
        for value in ["17395b", "284a6c"] {
            assert!(!output.contains(value), "color value leaked: {output}");
        }
    });
    capture_logs(|trace| {
        tick(cx);
        assert_eq!(group_count(trace, "themes-reconcile"), 0);
        assert_eq!(group_count(trace, "theme-load"), 0);
        assert_eq!(group_count(trace, "color-snapshot"), 0);
    });

    fs::write(
        &path,
        r##"{"colors":{"foreground":"#395b7d"},"yard.colors":{broken"##,
    )
    .unwrap();
    fs::write(&broken_new, r#"{"name":"Broken New","colors":[]"#).unwrap();
    capture_logs(|trace| {
        for _ in 0..3 {
            tick(cx);
        }
        let warnings = trace.warnings();
        for file in ["logged-theme.json", "broken-new.json"] {
            let matching = warnings
                .iter()
                .filter(|message| message.contains(file))
                .count();
            assert_eq!(matching, 1, "{file}: {warnings:?}");
        }
        assert_eq!(group_count(trace, "color-snapshot"), 0);
        assert!(!format!("{:?} {:?}", trace.lines(), trace.records()).contains("395b7d"));
        cx.read(|cx| {
            assert_eq!(yard_ui::active_theme(cx), "Logged Theme");
            assert_eq!(
                yard_ui::color("background", cx),
                Some(gpui::rgb(0x284a6c).into())
            );
        });
    });
    fs::remove_file(&path).unwrap();
    capture_logs(|trace| {
        tick(cx);
        assert_reconcile(trace, "0", "0", "1");
        assert_eq!(group_count(trace, "color-snapshot"), 1);
        cx.read(|cx| assert_eq!(yard_ui::active_theme(cx), "One Dark"));
    });
}
#[gpui::test]
fn unchanged_include_warning_is_only_logged_again_after_the_include_changes(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        let app = TestApp::builder().boot(cx);
        let dir = app.paths().themes_dir();
        let base = dir.join("includes/base.json");
        let child = dir.join("child.json");
        fs::create_dir_all(base.parent().unwrap()).unwrap();
        let write_base = |value| {
            let document =
                json!({"colors":{"foreground":"invalid-private-color","editor.background":value}});
            fs::write(&base, document.to_string()).unwrap();
        };
        let write_child = |value| {
            let document = json!({"name":"Child Warning","include":"./includes/base.json","colors":{"descriptionForeground":value}});
            fs::write(&child, document.to_string()).unwrap();
        };
        let warning_count = || {
            let warnings = trace.warnings();
            assert!(
                !warnings
                    .iter()
                    .any(|line| line.contains("invalid-private-color"))
            );
            warnings
                .iter()
                .filter(|line| line.contains("base.json") && line.contains("foreground"))
                .count()
        };
        write_base("#303030");
        write_child("#242424");
        tick(cx);
        cx.update(|cx| yard_ui::choose_theme(cx, "Child Warning"));
        cx.run_until_parked();
        assert_eq!(warning_count(), 1);
        for (value, rgb_value) in [
            ("#252525", 0x252525),
            ("#262626", 0x262626),
            ("#272727", 0x272727),
        ] {
            write_child(value);
            tick(cx);
            cx.read(|cx| {
                assert_eq!(
                    yard_ui::color("text_muted", cx),
                    Some(gpui::rgb(rgb_value).into())
                )
            });
        }
        let after_child_edits = warning_count();
        write_base("#404040");
        tick(cx);
        cx.read(|cx| {
            assert_eq!(
                yard_ui::color("background", cx),
                Some(gpui::rgb(0x404040).into())
            )
        });
        let after_base_edit = warning_count();
        assert_eq!(
            (after_child_edits, after_base_edit),
            (1, 2),
            "only a change to the warned-about file permits another warning"
        );
    });
}
