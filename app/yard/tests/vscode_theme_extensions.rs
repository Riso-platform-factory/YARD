use gpui::{App, TestAppContext, rgb};
use serde_json::json;
use std::{fs, time::Duration};
use yard_shell::Extension;
use yard_test::{TestApp, capture_logs};
use yard_ui::{ColorDefinition, ThemeAppearance, ThemeAsset, active_theme, color, theme_list};

yard_test::install_before_main!();

fn contribute(cx: &mut App, ext: &Extension) {
    ext.register_theme(
        cx,
        ThemeAsset::vscode(
            "Extension Dark",
            include_bytes!("fixtures/vscode/extension-child.json"),
        )
        .appearance(ThemeAppearance::Dark)
        .include(
            "base.json",
            include_bytes!("fixtures/vscode/extension-base.json"),
        ),
    );
    ext.register_theme(
        cx,
        ThemeAsset::zed(include_bytes!("fixtures/vscode/extension-family.json")),
    );
    ext.register_colors(
        cx,
        &[
            ColorDefinition::new("badge", "Badge")
                .light(rgb(0x111111))
                .dark(rgb(0x222222)),
            ColorDefinition::new("inherited", "Inherited")
                .light(rgb(0x333333))
                .dark(rgb(0x444444)),
        ],
    );
}

fn expect(cx: &App, key: &str, value: u32) {
    assert_eq!(color(key, cx), Some(rgb(value).into()), "{key}");
}

#[gpui::test]
fn configured_extension_theme_is_ready_at_startup(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let _app = TestApp::builder()
            .extension("theme_lab", contribute)
            .settings(json!({"theme":{"mode":"dark","dark":"Extension Dark"}}))
            .boot(cx);
        cx.read(|cx| {
            assert_eq!(active_theme(cx), "Extension Dark");
            expect(cx, "background", 0x123456);
            expect(cx, "text", 0x345678);
            expect(cx, "theme_lab.badge", 0x2468ac);
            expect(cx, "theme_lab.inherited", 0x13579b);
            let list = theme_list(cx);
            for (name, light) in [("Extension Dark", false), ("Extension Light", true)] {
                let entry = list.iter().find(|entry| entry.name == name).expect(name);
                assert_eq!(matches!(entry.appearance, ThemeAppearance::Light), light);
            }
            for hidden in ["File name must not win", "base"] {
                assert!(!list.iter().any(|entry| entry.name == hidden));
            }
        });
        assert!(
            !trace
                .warnings()
                .iter()
                .any(|warning| warning.contains("Extension Dark")),
            "warnings during startup: {:?}",
            trace.warnings()
        );
        let groups = trace.groups();
        let window = groups
            .iter()
            .position(|group| group.name == "window-open")
            .expect("startup opens a window");
        assert!(
            groups[..window]
                .iter()
                .any(|group| group.name == "theme-apply"
                    && group
                        .fields
                        .get("theme")
                        .is_some_and(|name| name == "Extension Dark")),
            "the configured theme must be applied before the first window opens"
        );
        let registrations: Vec<_> = groups
            .iter()
            .filter(|group| group.name == "theme-register")
            .collect();
        assert_eq!(registrations.len(), 2);
        for registration in registrations {
            assert_eq!(
                registration.fields.get("extension").map(String::as_str),
                Some("theme_lab")
            );
            assert!(
                groups.iter().any(
                    |group| group.name == "theme-load" && group.parent == Some(registration.id)
                )
            );
        }
        let output = format!("{:?} {:?} {:?}", groups, trace.lines(), trace.records());
        for value in ["#123456", "#345678", "#2468ac", "#13579b"] {
            assert!(
                !output.contains(value),
                "raw theme color leaked in startup logs"
            );
        }
        cx.update(|cx| yard_ui::choose_theme(cx, "Extension Light"));
        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(active_theme(cx), "Extension Light");
            expect(cx, "background", 0x789abc);
            expect(cx, "theme_lab.badge", 0x642086);
        });
    });
}

#[gpui::test]
fn disabled_extension_contributes_neither_theme(cx: &mut TestAppContext) {
    let _app = TestApp::builder()
        .extension("theme_lab", contribute)
        .settings(json!({"extensions":{"theme_lab":false},"theme":{"mode":"dark"}}))
        .boot(cx);
    cx.read(|cx| {
        let list = theme_list(cx);
        for name in ["Extension Dark", "Extension Light"] {
            assert!(!list.iter().any(|entry| entry.name == name), "{name}");
        }
        assert_eq!(active_theme(cx), "One Dark");
        assert_eq!(color("theme_lab.badge", cx), None);
    });
}

#[gpui::test]
fn user_theme_shadows_extension_and_removal_restores_it_over_bundled(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("theme_lab", contribute)
        .settings(json!({"theme":{"mode":"dark"}}))
        .boot(cx);
    cx.read(|cx| {
        assert_eq!(active_theme(cx), "One Dark");
        expect(cx, "background", 0x516273);
    });
    let dir = app.paths().themes_dir();
    let path = dir.join("user-one.json");
    fs::create_dir_all(dir).unwrap();
    fs::write(
        &path,
        r##"{"name":"One Dark","colors":{"editor.background":"#918273"}}"##,
    )
    .unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.read(|cx| expect(cx, "background", 0x918273));
    fs::remove_file(path).unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.read(|cx| expect(cx, "background", 0x516273));
}
