use gpui::{App, TestAppContext, rgb};
use yard_shell::Extension;
use yard_test::{TestApp, capture_logs};
use yard_ui::{ColorDefinition, color};

yard_test::install_before_main!();

fn register(cx: &mut App, ext: &Extension) {
    ext.register_colors(
        cx,
        &[
            ColorDefinition::new("badge", "Badge color")
                .light(rgb(0x102030))
                .dark(rgb(0x405060)),
            ColorDefinition::new("0invalid", "Invalid local name")
                .light(rgb(0x102030))
                .dark(rgb(0x405060)),
        ],
    );
}

#[gpui::test]
fn color_diagnostics_are_grouped_rate_limited_and_redacted(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let app = TestApp::builder()
            .extension("sample", register)
            .settings(
                r##"{"theme":{"mode":"dark","color_customizations":{
                    "sample.badge":"#12e4b7",
                    "border":"private-invalid-color",
                    "disabled.badge":"#a2c5d8"
                }}}"##
                    .parse()
                    .unwrap(),
            )
            .boot(cx);

        cx.read(|cx| {
            assert_eq!(color("sample.badge", cx), Some(rgb(0x12e4b7).into()));
            assert_eq!(color("border", cx), Some(yard_ui::palette(cx).border));
            assert_ne!(color("border", cx), None);
            assert_eq!(color("disabled.badge", cx), None);
            for _ in 0..100 {
                assert_eq!(color("sample.missing", cx), None);
            }
        });

        // A second snapshot with the same unknown key must not warn again.
        app.write_settings(
            cx,
            r##"{"theme":{"mode":"dark","color_customizations":{
                "sample.badge":"#23f5a8",
                "disabled.badge":"#a2c5d8"
            }}}"##
                .parse()
                .unwrap(),
        );
        cx.read(|cx| assert_eq!(color("sample.badge", cx), Some(rgb(0x23f5a8).into())));
        let on_disk = std::fs::read_to_string(app.paths().settings_file()).unwrap();
        assert!(on_disk.contains("\"disabled.badge\""));

        let registration = trace
            .groups()
            .into_iter()
            .find(|group| {
                group.name == "color-register"
                    && group.fields["extension"].trim_matches('"') == "sample"
            })
            .expect("sample registration group");
        assert_eq!(registration.fields["extension"].trim_matches('"'), "sample");
        assert_eq!(registration.fields["count"], "2");
        assert!(
            trace.lines_in(&registration).iter().any(|line| {
                line.fields
                    .get("accepted")
                    .is_some_and(|count| count == "1")
                    && line.fields.get("refused").is_some_and(|count| count == "1")
            }),
            "registration logs accepted and refused counts"
        );

        let snapshots: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "color-snapshot")
            .collect();
        assert!(snapshots.len() >= 2, "startup and a same-name edit rebuild");
        assert!(snapshots.iter().all(|snapshot| {
            snapshot.fields["theme"].trim_matches('"') == "One Dark"
                && trace
                    .lines_in(snapshot)
                    .iter()
                    .any(|line| line.level == tracing::Level::DEBUG)
        }));

        let groups = trace.groups();
        let lines = trace.lines();
        let resolves: Vec<_> = lines
            .iter()
            .filter(|line| {
                line.target == "color-resolve"
                    || line.message.contains("color-resolve")
                    || groups
                        .iter()
                        .any(|group| Some(group.id) == line.group && group.name == "color-resolve")
            })
            .collect();
        assert!(
            !resolves.is_empty(),
            "lookup misses emit color-resolve traces"
        );
        assert!(resolves.len() < 100, "repeated misses must be rate-limited");
        assert!(
            resolves
                .iter()
                .all(|line| line.level == tracing::Level::TRACE)
        );

        let diagnostics = trace.records();
        let warnings: Vec<_> = lines
            .iter()
            .filter(|line| line.level == tracing::Level::WARN)
            .map(|line| format!("{} {:?}", line.message, line.fields))
            .chain(
                diagnostics
                    .iter()
                    .filter(|record| record.level == log::Level::Warn)
                    .map(|record| record.message.clone()),
            )
            .collect();
        assert!(warnings.iter().any(|warning| warning.contains("border")));
        assert!(warnings.iter().any(|warning| warning.contains("0invalid")));
        assert!(
            !warnings
                .iter()
                .any(|warning| warning.contains("sample.badge"))
        );
        assert_eq!(
            warnings
                .iter()
                .filter(|warning| warning.contains("disabled.badge"))
                .count(),
            1,
            "{warnings:?}"
        );
        let captured = format!("{groups:?} {lines:?} {diagnostics:?}").to_lowercase();
        for value in ["#12e4b7", "private-invalid-color", "#a2c5d8", "#23f5a8"] {
            assert!(
                !captured.contains(value),
                "a settings value appeared in logging"
            );
        }
    });
}

#[gpui::test]
fn disabled_extension_leaves_its_customization_in_settings_and_warns_once(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let app = TestApp::builder()
            .extension("disabled", |cx, ext| {
                ext.register_colors(
                    cx,
                    &[ColorDefinition::new("badge", "Disabled extension's badge")
                        .light(rgb(0x102030))
                        .dark(rgb(0x405060))],
                );
            })
            .settings(serde_json::json!({
                "extensions": { "disabled": false },
                "theme": { "mode": "dark", "color_customizations": { "disabled.badge": "#a2c5d8" } }
            }))
            .boot(cx);

        cx.read(|cx| assert_eq!(color("disabled.badge", cx), None));
        cx.update(|cx| yard_ui::choose_theme(cx, "One Light"));
        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(yard_ui::active_theme(cx), "One Light");
            assert_eq!(color("disabled.badge", cx), None);
        });

        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(app.paths().settings_file()).unwrap()).unwrap();
        assert_eq!(
            saved["theme"]["color_customizations"]["disabled.badge"],
            "#a2c5d8"
        );
        assert!(
            !trace
                .groups()
                .iter()
                .any(|group| group.name == "color-register"
                    && group.fields["extension"].trim_matches('"') != "yard")
        );
        let warnings: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| line.level == tracing::Level::WARN)
            .map(|line| format!("{} {:?}", line.message, line.fields))
            .chain(
                trace
                    .records()
                    .into_iter()
                    .filter(|record| record.level == log::Level::Warn)
                    .map(|record| record.message),
            )
            .filter(|message| message.contains("disabled.badge"))
            .collect();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(!warnings[0].contains("#a2c5d8"));
    });
}
