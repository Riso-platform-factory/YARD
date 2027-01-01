#[path = "support/vscode.rs"]
mod support;

use gpui::TestAppContext;
use support::ThemeHome;
use tracing::Level;
use yard_log_capture::{TraceGroup, group_and_descendants};

yard_log_capture::install_before_main!();

fn in_theme_load(groups: &[TraceGroup], group_id: Option<u64>) -> bool {
    let Some(group_id) = group_id else {
        return false;
    };
    groups.iter().any(|group| {
        group.target.starts_with("yard_ui::")
            && group.name == "theme-load"
            && group_and_descendants(groups, group.id).contains(&group_id)
    })
}

#[gpui::test]
fn user_load_groups_counts_and_warns_once_without_logging_color_values(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    home.add_refused_themes();
    home.add("invalid.json", include_str!("fixtures/vscode/invalid.json"));
    home.add("broken.json", include_str!("fixtures/vscode/broken.json"));
    cx.update(yard_ui::init);

    yard_log_capture::capture_logs(|trace| {
        let count = cx.update(|cx| yard_ui::load_user_themes(cx, &home.themes()));

        let all_groups = trace.groups();
        let spans: Vec<_> = all_groups
            .iter()
            .filter(|g| g.target.starts_with("yard_ui::") && g.name == "theme-load")
            .collect();
        assert_eq!(spans.len(), 1, "{spans:?}");
        let group = &spans[0].fields;
        assert!(
            group.get("source").is_some_and(|source| !source.is_empty()),
            "{group:?}"
        );
        assert!(
            group
                .get("count")
                .is_some_and(|value| value.parse::<usize>() == Ok(count)),
            "{group:?}"
        );

        let diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|d| d.target.starts_with("yard_ui::"))
            .collect();
        let warnings = [
            ("invalid.json", "foreground"),
            ("broken.json", ""),
            ("cycle.json", "cycl"),
            ("escaping.json", ""),
            ("depth.json", ""),
            ("absolute.json", "relative"),
            #[cfg(unix)]
            ("symlink-include.json", "escape"),
        ];
        for (file, reason) in warnings {
            let matching: Vec<_> = diagnostics
                .iter()
                .filter(|d| d.message.contains(file))
                .collect();
            assert_eq!(matching.len(), 1, "{file}: {diagnostics:?}");
            let d = matching[0];
            assert_eq!(d.level, log::Level::Warn, "{}", d.message);
            assert!(
                in_theme_load(&all_groups, d.group),
                "{} must be logged within theme-load",
                d.message
            );
            assert!(d.message.to_lowercase().contains(reason), "{}", d.message);
        }
        assert_eq!(diagnostics.len(), warnings.len(), "{diagnostics:?}");

        let events: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|e| e.target.starts_with("yard_ui::"))
            .collect();
        let ignored: Vec<_> = events
            .iter()
            .filter(|e| {
                e.fields.keys().any(|key| key.contains("ignored")) || e.message.contains("ignor")
            })
            .collect();
        assert_eq!(ignored.len(), 1, "{events:?}");
        let event = ignored[0];
        assert_eq!(event.level, Level::DEBUG);
        assert!(in_theme_load(&all_groups, event.group));
        assert!(
            event
                .fields
                .iter()
                .any(|(key, value)| (key == "count" || key.contains("ignored")) && value == "2")
                || event.message.contains("2"),
            "{event:?}"
        );

        trace.assert_absent(
            &[
                "private-invalid-color",
                "711a39",
                "e12b47",
                "f13b57",
                "activityBar.foreground",
                "terminal.background",
            ],
            "sensitive color value or ignored ID logged",
        );
    });
    assert_same_name_reload_rebuilds_once(cx);
    assert_unreadable_folder_logs_zero_count(cx);
}

fn assert_same_name_reload_rebuilds_once(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    let theme = |value| {
        serde_json::json!({
            "name": "Reload Sample",
            "type": "dark",
            "colors": {"foreground": "#525354"},
            "yard.colors": {"sample.badge": value}
        })
        .to_string()
    };
    home.add("reload.json", &theme("#112233"));
    home.write(
        "settings.json",
        r#"{"theme":{"mode":"dark","dark":"Reload Sample"}}"#,
    );
    let app = cx.new_app();
    app.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, home.themes().with_file_name("settings.json"));
        yard_ui::init(cx);
        assert_eq!(yard_ui::load_user_themes(cx, &home.themes()), 1);
        yard_ui::apply_theme_setting(cx);
        let owner = yard_ui::claim_color_namespace(cx, "sample").unwrap();
        yard_ui::close_color_namespace_claims(cx);
        yard_ui::register_colors(
            cx,
            &owner,
            &[yard_ui::ColorDefinition::new("badge", "Badge")
                .light(gpui::rgb(0xffffff))
                .dark(gpui::rgb(0x101010))],
        );
        yard_ui::describe_theme_settings(cx);
        assert_eq!(yard_ui::active_theme(cx), "Reload Sample");
        assert_eq!(
            yard_ui::color("sample.badge", cx),
            Some(gpui::rgb(0x112233).into())
        );
    });

    home.add("reload.json", &theme("#334455"));
    yard_log_capture::capture_logs(|trace| {
        app.update(|cx| {
            assert_eq!(yard_ui::load_user_themes(cx, &home.themes()), 1);
            assert_eq!(yard_ui::active_theme(cx), "Reload Sample");
            assert_eq!(
                yard_ui::color("sample.badge", cx),
                Some(gpui::rgb(0x334455).into())
            );
            assert_eq!(yard_ui::color("text", cx), Some(gpui::rgb(0x525354).into()));
        });
        let snapshots = trace
            .groups()
            .into_iter()
            .filter(|g| g.target.starts_with("yard_ui::") && g.name == "color-snapshot")
            .count();
        assert_eq!(snapshots, 1, "reload must rebuild exactly one snapshot");
    });
}

fn assert_unreadable_folder_logs_zero_count(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    // A regular file produces a directory-read failure independent of permissions.
    home.write("not-a-directory", "");
    let path = home.themes().with_file_name("not-a-directory");
    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            assert_eq!(yard_ui::load_user_themes(cx, &path), 0);
        });
        let all_groups = trace.groups();
        let diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|d| d.target.starts_with("yard_ui::"))
            .collect();
        let [diag] = diagnostics.as_slice() else {
            panic!("expected one diagnostic: {diagnostics:?}");
        };
        assert_eq!(diag.level, log::Level::Warn);
        assert!(
            in_theme_load(&all_groups, diag.group) && diag.message.contains("not-a-directory"),
            "{}",
            diag.message
        );
        let events: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|e| e.target.starts_with("yard_ui::"))
            .collect();
        assert!(
            events.iter().any(|e| {
                in_theme_load(&all_groups, e.group)
                    && e.level == Level::DEBUG
                    && e.fields.get("count").is_some_and(|value| value == "0")
            }),
            "expected a DEBUG count=0 inside theme-load, got {events:?}"
        );
    });
}

fn rgba_bytes(color: gpui::Hsla) -> [u8; 4] {
    let rgba = gpui::Rgba::from(color);
    [rgba.r, rgba.g, rgba.b, rgba.a].map(|v| (v * 255.).round() as u8)
}

#[gpui::test]
fn low_contrast_user_vscode_theme_warns_without_color_values_and_loads_unchanged(
    cx: &mut TestAppContext,
) {
    let home = ThemeHome::new();
    // WCAG 2.0 on #ffffff: #777777 is 4.4781:1 -> cut to 4.4 (not rounded to 4.5).
    home.add(
        "low-vscode.json",
        r##"{"name":"Low VS Code","type":"light","colors":{"foreground":"#777777","editor.background":"#ffffff"}}"##,
    );
    cx.update(yard_ui::init);
    yard_log_capture::capture_logs(|trace| {
        let count = cx.update(|cx| yard_ui::load_user_themes(cx, &home.themes()));
        assert_eq!(count, 1);
        let all_groups = trace.groups();
        let diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|d| d.target.starts_with("yard_ui::"))
            .collect();
        let [diag] = diagnostics.as_slice() else {
            panic!("expected 1 warning, got {diagnostics:?}");
        };
        assert_eq!(diag.level, log::Level::Warn, "{}", diag.message);
        assert!(
            in_theme_load(&all_groups, diag.group),
            "{} must be logged within theme-load",
            diag.message
        );
        for part in [
            "low-vscode.json",
            "hard to read",
            "\"Low VS Code\"",
            "4.4:1",
            "4.5:1",
        ] {
            assert!(diag.message.contains(part), "{}", diag.message);
        }
        assert!(!diag.message.contains('#'), "{}", diag.message);
        trace.assert_absent(&["777777", "ffffff"], "color value logged");
    });
    cx.read(|cx| {
        let theme = theme::ThemeRegistry::global(cx)
            .get("Low VS Code")
            .expect("low-contrast theme must still be registered");
        assert_eq!(
            rgba_bytes(theme.styles.colors.text),
            [0x77, 0x77, 0x77, 0xff]
        );
        assert_eq!(
            rgba_bytes(theme.styles.colors.background),
            [0xff, 0xff, 0xff, 0xff]
        );
    });
}

#[gpui::test]
fn vscode_contrast_limit_and_translucent_text(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    // WCAG 2.0 on #ffffff: #767676 is 4.5422:1 (over 4.5); #00000070 composites to 3.2340:1 -> 3.2.
    home.add(
        "just-over.json",
        r##"{"name":"Just Over VS Code","type":"light","colors":{"foreground":"#767676","editor.background":"#ffffff"}}"##,
    );
    home.add(
        "translucent.json",
        r##"{"name":"Translucent VS Code","type":"light","colors":{"foreground":"#00000070","editor.background":"#ffffff"}}"##,
    );
    cx.update(yard_ui::init);
    yard_log_capture::capture_logs(|trace| {
        let count = cx.update(|cx| yard_ui::load_user_themes(cx, &home.themes()));
        assert_eq!(count, 2);
        let all_groups = trace.groups();
        let diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|d| d.target.starts_with("yard_ui::"))
            .collect();
        let [diag] = diagnostics.as_slice() else {
            panic!("expected 1 warning, got {diagnostics:?}");
        };
        assert_eq!(diag.level, log::Level::Warn, "{}", diag.message);
        assert!(
            in_theme_load(&all_groups, diag.group),
            "{} must be logged within theme-load",
            diag.message
        );
        for part in [
            "translucent.json",
            "hard to read",
            "\"Translucent VS Code\"",
            "3.2:1",
            "4.5:1",
        ] {
            assert!(diag.message.contains(part), "{}", diag.message);
        }
        assert!(!diag.message.contains('#'), "{}", diag.message);
    });
    cx.read(|cx| {
        let theme = theme::ThemeRegistry::global(cx)
            .get("Translucent VS Code")
            .expect("translucent theme must still be registered");
        assert_eq!(
            rgba_bytes(theme.styles.colors.text),
            [0x00, 0x00, 0x00, 0x70]
        );
        assert_eq!(
            rgba_bytes(theme.styles.colors.background),
            [0xff, 0xff, 0xff, 0xff]
        );
    });
}
