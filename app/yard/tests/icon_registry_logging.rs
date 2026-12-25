#[path = "fixtures/icon_registry/mod.rs"]
mod fixtures;

use fixtures::{INVALID, ORIGINAL, OTHER, OVERSIZED, REPLACEMENT, mount};
use gpui::{App, IntoElement, TestAppContext};
use serde_json::json;
use tracing::Level;
use yard_shell::Extension;
use yard_test::{TestApp, Trace, capture_logs};
use yard_ui::{Icon, IconName, ProductIconTheme, clear_icon_draws_for_test, icon_draws_for_test};

yard_test::install_before_main!();

fn register(cx: &mut App, ext: &Extension) {
    ext.register_icon(cx, "badge", ORIGINAL).unwrap();
    assert!(ext.register_icon(cx, "badge", OTHER).is_err());
    for (name, svg) in [
        ("0bad", ORIGINAL),
        ("empty", &[][..]),
        ("oversized", &OVERSIZED[..]),
        ("broken", INVALID),
    ] {
        assert!(ext.register_icon(cx, name, svg).is_err());
    }
    ext.register_product_icon_theme(
        cx,
        ProductIconTheme::new("Shapes")
            .icon("yard.close", REPLACEMENT)
            .icon("yard.plus", INVALID)
            .icon("missing.badge", OTHER),
    );
    ext.register_product_icon_theme(
        cx,
        ProductIconTheme::new("Default").icon("yard.close", OTHER),
    );
    cx.set_global(SavedExtension(ext.clone()));
}

struct SavedExtension(Extension);
impl gpui::Global for SavedExtension {}

fn warnings(trace: &Trace) -> Vec<String> {
    trace
        .lines()
        .into_iter()
        .filter(|line| line.level == Level::WARN)
        .map(|line| format!("{} {:?}", line.message, line.fields))
        .chain(
            trace
                .records()
                .into_iter()
                .filter(|record| record.level == log::Level::Warn)
                .map(|record| record.message),
        )
        .collect()
}

fn warns_once(warnings: &[String], value: &str) {
    assert_eq!(
        warnings.iter().filter(|line| line.contains(value)).count(),
        1,
        "expected one warning for {value}: {warnings:?}",
    );
}

#[gpui::test]
fn icon_lifecycle_records_registration_and_apply_but_drawing_is_quiet(cx: &mut TestAppContext) {
    let app = capture_logs(|trace| {
        let app = TestApp::builder()
            .extension("sample", register)
            .extension("second", |cx, ext| {
                ext.register_product_icon_theme(
                    cx,
                    ProductIconTheme::new("Shapes").icon("yard.close", OTHER),
                );
            })
            .boot(cx);
        cx.update(|cx| {
            let ext = cx.global::<SavedExtension>().0.clone();
            assert!(ext.register_icon(cx, "late", ORIGINAL).is_err());
        });

        let groups = trace.groups();
        let registrations: Vec<_> = groups
            .iter()
            .filter(|group| group.name == "icon-register")
            .collect();
        assert_eq!(registrations.len(), 7);
        assert!(
            registrations
                .iter()
                .all(|group| group.fields["extension"].trim_matches('"') == "sample")
        );
        let badge: Vec<_> = registrations
            .iter()
            .filter(|group| group.fields["name"].trim_matches('"') == "badge")
            .collect();
        assert_eq!(badge.len(), 2);
        assert!(
            trace
                .lines_in(badge[0])
                .iter()
                .any(|line| line.level == Level::DEBUG)
        );
        for name in ["0bad", "empty", "oversized", "broken", "late"] {
            assert_eq!(
                registrations
                    .iter()
                    .filter(|group| group.fields["name"].trim_matches('"') == name)
                    .count(),
                1,
                "{name}",
            );
        }
        let warnings = warnings(trace);
        for id in [
            "sample.badge",
            "sample.0bad",
            "sample.empty",
            "sample.oversized",
            "sample.broken",
            "sample.late",
            "yard.plus",
        ] {
            warns_once(&warnings, id);
        }
        warns_once(&warnings, "Default");
        warns_once(
            &warnings,
            r#"product icon theme "Shapes" is already reserved or registered"#,
        );
        warns_once(
            &warnings,
            r#"product icon theme "Shapes": unknown icon id missing.badge"#,
        );

        let registered = groups
            .iter()
            .find(|group| {
                group.name == "product-icon-theme-register"
                    && group.fields["extension"].trim_matches('"') == "sample"
                    && group.fields["theme"].trim_matches('"') == "Shapes"
            })
            .expect("product icon theme registration");
        assert_eq!(registered.fields["count"], "3");
        assert!(
            trace
                .lines_in(registered)
                .iter()
                .any(|line| line.level == Level::DEBUG)
        );

        assert!(
            !groups
                .iter()
                .any(|group| group.name == "product-icon-theme-apply"),
            "starting with Default must not open an apply group"
        );
        app
    });

    capture_logs(|trace| {
        app.write_settings(cx, json!({"theme": {"product_icon_theme": "Shapes"}}));
        let groups = trace.groups();
        let applied = groups
            .iter()
            .find(|group| {
                group.name == "product-icon-theme-apply"
                    && group.fields["theme"].trim_matches('"') == "Shapes"
            })
            .expect("product icon theme apply");
        assert!(
            trace
                .lines_in(applied)
                .iter()
                .any(|line| line.level == Level::DEBUG)
        );
    });

    capture_logs(|trace| {
        app.write_settings(
            cx,
            json!({"theme": {"product_icon_theme": "Unknown Shapes"}}),
        );
        warns_once(&warnings(trace), "Unknown Shapes");
    });
    app.write_settings(cx, json!({"theme": {"product_icon_theme": "Shapes"}}));

    mount(&app, cx, |_, _| {
        Icon::new(IconName::Close).into_any_element()
    });
    capture_logs(|trace| {
        cx.update(clear_icon_draws_for_test);
        let frame = tracing::info_span!("test-frame");
        frame.in_scope(|| app.draw(cx));
        assert!(trace.group("test-frame").is_some());
        let close_draws = cx.read(|cx| {
            icon_draws_for_test(cx)
                .iter()
                .filter(|draw| draw.id.as_str() == "yard.close" && draw.bytes == REPLACEMENT)
                .count()
        });
        assert!(close_draws > 0, "the themed close icon must draw");
        let is_icon_target = |target: &str| target.starts_with("yard_ui::icon");
        assert!(
            !trace
                .groups()
                .iter()
                .any(|group| is_icon_target(&group.target) || group.name.contains("icon"))
        );
        let lines = trace.lines();
        let icon_lines: Vec<_> = lines
            .iter()
            .filter(|line| {
                is_icon_target(&line.target)
                    || line.message.contains("rendering icon")
                    || line
                        .fields
                        .get("id")
                        .is_some_and(|id| id.trim_matches('"') == "yard.close")
            })
            .collect();
        assert_eq!(
            icon_lines.len(),
            close_draws,
            "one trace event per icon draw"
        );
        for line in icon_lines {
            assert_eq!(line.level, Level::TRACE);
            assert_eq!(line.group, None);
            assert_eq!(line.fields["id"].trim_matches('"'), "yard.close");
            assert!(line.fields.contains_key("size"));
            assert!(line.fields.contains_key("color"));
        }
        assert!(
            trace.records().is_empty(),
            "drawing must not write to the diagnostic log"
        );
    });
}

#[gpui::test]
fn reentering_init_after_startup_runs_the_callback_without_registration(cx: &mut TestAppContext) {
    TestApp::builder()
        .extension("sample", |cx, ext| {
            cx.set_global(SavedExtension(ext.clone()));
        })
        .boot(cx);

    capture_logs(|trace| {
        let mut called = false;
        cx.update(|cx| {
            let ext = cx.global::<SavedExtension>().0.clone();
            ext.run_init(cx, |cx, ext| {
                called = true;
                assert!(ext.register_icon(cx, "reopened", ORIGINAL).is_err());
            });
            assert!(yard_ui::icon_id(cx, "sample.reopened").is_none());
        });
        assert!(called, "run_init must still run the callback");
        let warnings = warnings(trace);
        assert_eq!(
            warnings.len(),
            2,
            "one reentry and one registration warning: {warnings:?}"
        );
        warns_once(&warnings, "sample.reopened");
    });
}

#[gpui::test]
fn nested_init_runs_the_callback_without_reopening_or_closing_outer_registration(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        TestApp::builder()
            .extension("sample", |cx, ext| {
                ext.register_icon(cx, "before", ORIGINAL).unwrap();
                let mut called = false;
                ext.run_init(cx, |cx, ext| {
                    called = true;
                    assert!(ext.register_icon(cx, "nested", OTHER).is_err());
                });
                assert!(called, "nested run_init must still run the callback");
                assert!(yard_ui::icon_id(cx, "sample.nested").is_none());
                ext.register_icon(cx, "after", ORIGINAL).unwrap();
            })
            .boot(cx);
        let warnings = warnings(trace);
        warns_once(&warnings, "sample.nested");
        assert!(
            warnings
                .iter()
                .any(|line| line.contains("sample") && !line.contains("sample.nested")),
            "expected a separate warning for reentering init: {warnings:?}"
        );
    });
}

#[gpui::test]
fn finishing_product_icon_themes_logs_counts_and_unknown_ids_inside_the_group(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        TestApp::builder()
            .extension("sample", |cx, ext| {
                ext.register_product_icon_theme(
                    cx,
                    ProductIconTheme::new("One")
                        .icon("yard.close", ORIGINAL)
                        .icon("missing.one", ORIGINAL),
                );
                ext.register_product_icon_theme(
                    cx,
                    ProductIconTheme::new("Two")
                        .icon("yard.close", ORIGINAL)
                        .icon("yard.check", ORIGINAL)
                        .icon("missing.two", ORIGINAL),
                );
            })
            .boot(cx);
        let finish = trace
            .group("product-icon-themes-finish")
            .expect("themes finish group");
        let lines = trace.lines_in(&finish);
        let kept: Vec<_> = lines
            .iter()
            .filter(|line| line.level == Level::DEBUG)
            .collect();
        assert_eq!(kept.len(), 2, "one debug line per finished theme");
        for (theme, count) in [("One", "1"), ("Two", "2")] {
            assert!(
                kept.iter().any(|line| {
                    line.fields
                        .get("theme")
                        .is_some_and(|value| value.trim_matches('"') == theme)
                        && ["kept", "count"].iter().any(|field| {
                            line.fields.get(*field).is_some_and(|value| value == count)
                        })
                }),
                "missing kept count for {theme}: {kept:?}"
            );
        }
        // DiagnosticRecord does not expose span membership. The finish span
        // and the diagnostic warnings are observable independently.
        let diagnostics = trace.records();
        for (id, theme) in [("missing.one", "One"), ("missing.two", "Two")] {
            let matching: Vec<_> = diagnostics
                .iter()
                .filter(|record| record.level == log::Level::Warn && record.message.contains(id))
                .collect();
            assert_eq!(
                matching.len(),
                1,
                "expected one diagnostic WARN for {id}: {diagnostics:?}"
            );
            assert!(
                matching[0].message.contains(theme),
                "warning must name {theme}: {matching:?}"
            );
        }
    });
}

fn assert_single_apply(trace: &Trace, theme: &str) {
    let groups: Vec<_> = trace
        .groups()
        .into_iter()
        .filter(|group| group.name == "product-icon-theme-apply")
        .collect();
    assert_eq!(
        groups.len(),
        1,
        "expected one apply for {theme}: {groups:?}"
    );
    assert_eq!(groups[0].fields["theme"].trim_matches('"'), theme);
}

#[gpui::test]
fn a_second_theme_startup_warns_and_leaves_one_settings_observer(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("sample", |cx, ext| {
            ext.register_product_icon_theme(
                cx,
                ProductIconTheme::new("Shapes").icon("yard.close", REPLACEMENT),
            );
        })
        .boot(cx);
    let (warnings, groups) = capture_logs(|trace| {
        cx.update(yard_ui::finish_theme_startup);
        (warnings(trace), trace.groups())
    });
    capture_logs(|trace| {
        app.write_settings(cx, json!({"theme": {"product_icon_theme": "Shapes"}}));
        assert_single_apply(trace, "Shapes");
        // Each settings observer reaches theme-apply before product icon
        // application can deduplicate identical selections.
        let groups = trace.groups();
        assert_eq!(
            groups
                .iter()
                .filter(|group| group.name == "theme-apply")
                .count(),
            1,
            "expected one theme settings observer invocation: {groups:?}"
        );
    });
    assert!(
        !groups
            .iter()
            .any(|group| group.name == "product-icon-themes-finish")
    );
    assert_eq!(
        warnings.len(),
        1,
        "second finish must warn once: {warnings:?}"
    );
}

#[gpui::test]
fn switching_from_an_unknown_product_icon_theme_to_default_logs_apply(cx: &mut TestAppContext) {
    let app = TestApp::builder().boot(cx);
    capture_logs(|trace| {
        app.write_settings(cx, json!({"theme": {"product_icon_theme": "Missing"}}));
        assert_single_apply(trace, "Missing");
    });
    capture_logs(|trace| {
        app.write_settings(cx, json!({"theme": {"product_icon_theme": "Default"}}));
        assert_single_apply(trace, "Default");
    });
}
