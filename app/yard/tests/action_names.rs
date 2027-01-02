#[allow(dead_code)]
#[path = "../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;

use gpui::{Role, TestAppContext, VisualTestContext};
use serde_json::json;
use std::collections::BTreeSet;
use yard_test::TestApp;

#[cfg(target_os = "macos")]
const PALETTE_KEY: &str = "cmd-shift-p";
#[cfg(not(target_os = "macos"))]
const PALETTE_KEY: &str = "ctrl-shift-p";

#[cfg(target_os = "macos")]
const SELECT_ALL: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL: &str = "ctrl-a";

fn boot_sample_app(cx: &mut TestAppContext) -> TestApp {
    let application = yard::startup::application();
    let mut builder = TestApp::builder()
        .application(application)
        .settings(json!({}));
    for &(name, init) in yard::startup::EXTENSIONS {
        builder = builder.extension(name, init);
    }
    cx.update(yard::menus::register_catalogs);
    builder.menus(yard::menus::menus).boot(cx)
}

fn to_snake(name: &str) -> String {
    let mut snake = String::new();
    let chars: Vec<_> = name.chars().collect();
    for (index, ch) in chars.iter().copied().enumerate() {
        if ch.is_uppercase()
            && index > 0
            && (chars[index - 1].is_lowercase()
                || chars.get(index + 1).is_some_and(|next| next.is_lowercase()))
        {
            snake.push('_');
        }
        snake.extend(ch.to_lowercase());
    }
    snake
}

fn expected_catalog_key(action: &str) -> String {
    let Some((namespace, name)) = action.rsplit_once("::") else {
        return format!("{action} (missing namespace)");
    };
    let snake = to_snake(name);
    if namespace == "yard" {
        format!("yard_shell: \"action.{snake}\"")
    } else {
        format!("{namespace}: \"action.{snake}\" (or yard_ui: \"action.{namespace}.{snake}\")")
    }
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
}

fn set_locale(cx: &mut TestAppContext, app: &TestApp, locale: &str) {
    cx.update(|cx| yard_i18n::set_system_locale_for_tests(cx, Some(locale)));
    app.draw(cx);
}

fn palette_label_for(
    app: &TestApp,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    action: &str,
) -> String {
    visual.simulate_accessibility_activation();
    visual.simulate_keystrokes(PALETTE_KEY);
    app.draw(cx);
    assert!(visual.update(|window, cx| yard_shell::has_modal(window, cx)));
    visual.simulate_input(action);
    app.draw(cx);
    let tree = visual.update(|window, _| a11y::last_tree(window));
    let expected = visual.read(|cx| {
        yard_ui::action_label(cx, action)
            .unwrap_or_else(|| panic!("missing action_label for {action}"))
            .to_string()
    });
    let found = tree
        .nodes
        .iter()
        .find(|(_, node)| {
            node.role() == Role::ListBoxOption && node.label() == Some(expected.as_str())
        })
        .map(|(_, node)| node.label().unwrap().to_owned());
    visual.simulate_keystrokes("escape");
    app.draw(cx);
    found.unwrap_or_else(|| panic!("command palette did not show {expected:?} for {action}"))
}

fn shortcuts_row_label(
    app: &TestApp,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    action: &str,
) -> String {
    let search_bounds = visual
        .debug_bounds("settings-search")
        .expect("settings search input bounds");
    visual.simulate_click(search_bounds.center(), gpui::Modifiers::default());
    visual.simulate_keystrokes(SELECT_ALL);
    visual.simulate_keystrokes("backspace");
    visual.simulate_input(action);
    app.draw(cx);
    let selector: &'static str = Box::leak(format!("shortcut-row:{action}").into_boxed_str());
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing shortcut row {selector}"));
    visual.simulate_accessibility_activation();
    app.draw(cx);
    let tree = visual.update(|window, _| a11y::last_tree(window));
    let scale = visual.update(|window, _| f64::from(window.scale_factor()));
    let cx_px = f64::from(f32::from(bounds.center().x)) * scale;
    let cy_px = f64::from(f32::from(bounds.center().y)) * scale;
    tree.nodes
        .iter()
        .find(|(_, node)| {
            node.role() == Role::ListItem
                && node.bounds().is_some_and(|b| {
                    b.x0 <= cx_px && cx_px <= b.x1 && b.y0 <= cy_px && cy_px <= b.y1
                })
        })
        .and_then(|(_, node)| node.label().map(str::to_owned))
        .unwrap_or_else(|| panic!("missing ListItem label for {selector}"))
}

fn is_tour_action(action: &str) -> bool {
    // Linked tours are not registered by this sample application.
    action
        .rsplit_once("::")
        .is_some_and(|(namespace, _)| namespace.ends_with("_tour") || namespace == "tour_list")
}

#[gpui::test]
fn every_shortcut_row_has_distinct_en_and_vi_labels_and_excludes_gpui_markers(
    cx: &mut TestAppContext,
) {
    let app = boot_sample_app(cx);
    let rows: Vec<_> = cx
        .read(yard_keymap::shortcuts)
        .into_iter()
        .filter(|row| !is_tour_action(&row.action))
        .collect();
    assert!(!rows.is_empty(), "sample app must expose shortcut rows");
    for namespace in ["yard", "text_input", "settings_editor"] {
        assert!(
            rows.iter().any(|row| row
                .action
                .rsplit_once("::")
                .is_some_and(|(row_namespace, _)| row_namespace == namespace)),
            "sample app must retain {namespace} shortcut rows"
        );
    }

    let names: BTreeSet<&str> = rows.iter().map(|row| row.action.as_str()).collect();
    for excluded in ["zed::NoAction", "zed::Unbind", "NoAction", "Unbind"] {
        assert!(
            !names.contains(excluded),
            "{excluded} must not be a row of yard_keymap::shortcuts"
        );
    }

    set_locale(cx, &app, "en");
    let en_labels: Vec<(String, Option<String>)> = cx.read(|cx| {
        rows.iter()
            .map(|row| {
                (
                    row.action.clone(),
                    yard_ui::action_label(cx, &row.action).map(|label| label.to_string()),
                )
            })
            .collect()
    });

    set_locale(cx, &app, "vi");
    let vi_labels: Vec<(String, Option<String>)> = cx.read(|cx| {
        rows.iter()
            .map(|row| {
                (
                    row.action.clone(),
                    yard_ui::action_label(cx, &row.action).map(|label| label.to_string()),
                )
            })
            .collect()
    });

    let mut problems = Vec::new();
    for ((action, en), (_, vi)) in en_labels.iter().zip(vi_labels.iter()) {
        match (en, vi) {
            (None, None) => problems.push(format!(
                "missing en & vi for {action}: {}",
                expected_catalog_key(action)
            )),
            (None, Some(_)) => problems.push(format!(
                "missing en for {action}: {}",
                expected_catalog_key(action)
            )),
            (Some(_), None) => problems.push(format!(
                "missing vi for {action}: {}",
                expected_catalog_key(action)
            )),
            (Some(en), Some(vi)) if en == vi => problems.push(format!(
                "vi equals en ({en:?}) for {action}: {}",
                expected_catalog_key(action)
            )),
            _ => {}
        }
    }

    assert!(
        problems.is_empty(),
        "sample app action label problems ({}):\n  {}",
        problems.len(),
        problems.join("\n  ")
    );
}

#[gpui::test]
fn palette_and_shortcuts_page_show_matching_labels_and_preserve_existing_texts(
    cx: &mut TestAppContext,
) {
    let app = boot_sample_app(cx);
    let mut visual = app.visual(cx);

    // Existing texts stay word for word, and legacy yard_shell keys remain registered.
    visual.read(|cx| {
        assert_eq!(
            yard_ui::action_label(cx, "yard::ToggleZoom").as_deref(),
            Some("yard: toggle zoom")
        );
        assert_eq!(
            yard_ui::action_label(cx, "yard::CopySystemInfo").as_deref(),
            Some("Copy System Information")
        );
        assert_eq!(
            yard_ui::action_label(cx, "yard::ToggleLeftSideBar").as_deref(),
            Some("Toggle Left Side Bar")
        );
        for key in [
            "yard_shell.system_info.copy",
            "yard_shell.frame_timing.copy",
            "yard_shell.recent.open",
        ] {
            let value = yard_i18n::t(cx, key);
            assert!(
                !value.starts_with("yard_shell."),
                "{key} must remain in yard_shell catalog"
            );
        }
    });

    visual.dispatch_action(settings_editor::Open);
    app.draw(cx);
    click(&mut visual, "settings-nav:shortcuts");
    app.draw(cx);

    let sample_actions = [
        "yard::ToggleZoom",
        "yard::CopySystemInfo",
        "yard::ToggleThemeMode",
        "yard::CloseWindow",
        "yard::NewWindow",
        "settings_editor::Open",
    ];

    for locale in ["en", "vi", "en"] {
        set_locale(cx, &app, locale);
        if locale == "vi" {
            visual.read(|cx| {
                assert_eq!(
                    yard_ui::action_label(cx, "yard::ToggleZoom").as_deref(),
                    Some("yard: bật/tắt thu phóng")
                );
            });
        }
        for action in sample_actions {
            let page_label = shortcuts_row_label(&app, cx, &mut visual, action);
            let palette_label = palette_label_for(&app, cx, &mut visual, action);
            let expected = visual.read(|cx| yard_ui::action_label(cx, action).unwrap().to_string());
            assert_eq!(
                page_label, expected,
                "Shortcuts page label mismatch for {action} in {locale}"
            );
            assert_eq!(
                palette_label, expected,
                "Command palette label mismatch for {action} in {locale}"
            );
            assert_eq!(
                page_label, palette_label,
                "Shortcuts page and command palette disagree for {action} in {locale}"
            );
        }
    }
}
