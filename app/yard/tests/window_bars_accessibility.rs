mod window_bars_support;

use gpui::{App, Hsla, Role, TestAppContext, VisualTestContext, accesskit::Toggled};
use serde_json::{Map, Value, json};
use std::{fs, path::Path};
use window_bars_support::*;
use yard_app::SideBar;
use yard_shell::Extension;
use yard_test::{TestApp, capture_trace, press_key};
use yard_ui::{color, debug_enable_production_a11y, debug_take_production_a11y_updates};

yard_test::install_before_main!();

const SHELL_NAMES: [&str; 3] = ["Title Bar", "Activity Bar", "Status Bar"];
const REGIONS: [(&str, &str); 6] = [
    ("Title Bar", "Group"),
    ("Activity Bar", "Toolbar"),
    ("Explorer", "Group"),
    ("Document", "Main"),
    ("Outline", "Group"),
    ("Status Bar", "Toolbar"),
];

fn snapshot(dir: &Path, name: &str) -> Map<String, Value> {
    let path = dir.join(name);
    let tree: Value = serde_json::from_slice(
        &fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())),
    )
    .unwrap();
    let nodes = tree["nodes"].as_object().expect("AccessKit nodes");
    let root = tree["root"].as_str().expect("AccessKit root");
    assert_eq!(nodes[root]["aria"]["role"], "Window");
    nodes.clone()
}

fn one(nodes: &Map<String, Value>, predicate: impl Fn(&Value) -> bool) -> &Value {
    let matches: Vec<_> = nodes
        .values()
        .filter(|node| predicate(&node["aria"]))
        .collect();
    assert_eq!(matches.len(), 1, "{matches:?}; available nodes: {nodes:?}");
    matches[0]
}

fn descendants<'a>(nodes: &'a Map<String, Value>, node: &'a Value, into: &mut Vec<&'a Value>) {
    if let Some(children) = node["children"].as_array() {
        for id in children {
            let child = &nodes[id.as_str().expect("child AccessKit ID")];
            into.push(child);
            descendants(nodes, child, into);
        }
    }
}

// The pinned GPUI headless platform cannot activate AccessKit. Capture
// Window::debug_a11y_tree_json() with the screen reader active and the fixture
// registered (with_bars, both_open, width 1200):
// en-open.json: both initial views are open; explorer has a badge of 3.
// vi-open.json: same window, change only the locale to Vietnamese.
// en-closed.json: same window, English, click both toggles to close the views
// and remove the three status contributions. Keep Explorer selected.
#[test]
#[ignore = "requires native AccessKit dumps with accessibility active"]
fn regions_and_derived_controls_report_roles_names_and_states() {
    let dir = std::env::var_os("WINDOW_BARS_A11Y_DUMPS").expect("set WINDOW_BARS_A11Y_DUMPS");
    let dir = Path::new(&dir);
    let open = snapshot(dir, "en-open.json");
    let translated = snapshot(dir, "vi-open.json");
    let closed = snapshot(dir, "en-closed.json");

    for (name, role) in REGIONS {
        let region = one(&open, |aria| aria["role"] == role && aria["label"] == name);
        let id = &region["accesskit_id"];
        if SHELL_NAMES.contains(&name) {
            let vi = translated
                .values()
                .find(|node| &node["accesskit_id"] == id)
                .unwrap_or_else(|| panic!("{name} absent after changing locale"));
            assert_eq!(vi["aria"]["role"], role);
            let label = vi["aria"]["label"].as_str().expect("translated name");
            assert!(!label.trim().is_empty());
            assert_ne!(label, name);
        }
        let survives = !["Explorer", "Outline", "Status Bar"].contains(&name);
        assert_eq!(
            closed
                .values()
                .any(|node| node["aria"]["role"] == role && node["aria"]["label"] == name),
            survives,
            "{name}"
        );
        if !survives {
            assert!(closed.values().all(|node| &node["accesskit_id"] != id));
        }
    }

    for (nodes, opened) in [(&open, true), (&closed, false)] {
        let title = one(nodes, |aria| {
            aria["role"] == "Group" && aria["label"] == "Title Bar"
        });
        let mut buttons = Vec::new();
        descendants(nodes, title, &mut buttons);
        for side in ["left", "right"] {
            let toggles: Vec<_> = buttons
                .iter()
                .filter(|node| {
                    let aria = &node["aria"];
                    aria["label"].as_str().is_some_and(|label| {
                        label
                            .to_ascii_lowercase()
                            .contains(&format!("{side} side bar"))
                    })
                })
                .collect();
            assert_eq!(toggles.len(), 1, "{side}: {buttons:?}");
            let aria = &toggles[0]["aria"];
            assert_eq!(aria["role"], "Button");
            assert!(
                aria["expanded"] == opened
                    || aria["toggled"] == if opened { "True" } else { "False" },
                "{side} toggle must expose its open state: {aria}"
            );
        }
    }

    let activity = one(&open, |aria| {
        aria["role"] == "Toolbar" && aria["label"] == "Activity Bar"
    });
    let mut icons = Vec::new();
    descendants(&open, activity, &mut icons);
    for (name, selected) in [("Explorer", true), ("Search", false)] {
        let matches: Vec<_> = icons
            .iter()
            .filter(|node| node["aria"]["label"] == name)
            .collect();
        assert_eq!(matches.len(), 1, "{name}");
        let aria = &matches[0]["aria"];
        assert_eq!(aria["role"], "Button");
        assert_eq!(
            aria["toggled"],
            if selected { "True" } else { "False" },
            "{name} view icon must report toggled state: {aria}"
        );
        if selected {
            assert!(
                aria["description"]
                    .as_str()
                    .is_some_and(|description| description
                        .split(|c: char| !c.is_ascii_digit())
                        .any(|digits| digits == "3")),
                "Explorer's accessible description contains its badge value: {aria}"
            );
        }
    }

    let closed_activity = one(&closed, |aria| {
        aria["role"] == "Toolbar" && aria["label"] == "Activity Bar"
    });
    let mut closed_icons = Vec::new();
    descendants(&closed, closed_activity, &mut closed_icons);
    for name in ["Explorer", "Search"] {
        let matches: Vec<_> = closed_icons
            .iter()
            .filter(|node| node["aria"]["label"] == name)
            .collect();
        assert_eq!(matches.len(), 1, "closed {name}");
        let aria = &matches[0]["aria"];
        assert_eq!(aria["role"], "Button");
        assert_eq!(
            aria["toggled"], "False",
            "closed side bar's {name} view icon must not be toggled: {aria}"
        );
    }

    let open_title = one(&open, |aria| {
        aria["role"] == "Group" && aria["label"] == "Title Bar"
    });
    let mut title_buttons = Vec::new();
    descendants(&open, open_title, &mut title_buttons);
    for (name, selected) in [("Outline", true), ("History", false)] {
        let matches: Vec<_> = title_buttons
            .iter()
            .filter(|node| node["aria"]["label"] == name)
            .collect();
        assert_eq!(matches.len(), 1, "title bar {name}");
        let aria = &matches[0]["aria"];
        assert_eq!(aria["role"], "Button");
        assert_eq!(
            aria["toggled"],
            if selected { "True" } else { "False" },
            "right side bar {name} title icon must report toggled state: {aria}"
        );
    }

    let status = one(&open, |aria| {
        aria["role"] == "Toolbar" && aria["label"] == "Status Bar"
    });
    let mut children = Vec::new();
    descendants(&open, status, &mut children);
    assert_eq!(
        children
            .iter()
            .filter(|node| node["aria"]["role"] == "Button"
                && node["aria"]["label"] == "probe-status-center")
            .count(),
        1,
        "the center button belongs to the status toolbar"
    );
}

fn with_badge(cx: &mut App, ext: &Extension) {
    with_bars(cx, ext);
    ext.set_view_badge(cx, "explorer", Some(3));
}

#[gpui::test]
fn drawing_looks_up_shell_region_names_in_english_and_vietnamese(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let app = builder(both_open(), with_badge)
            .settings(json!({"language":{"locale":"en"}}))
            .boot(cx);
        let before_english_draw = trace.lines().len();
        app.draw(cx);
        let mut visual = app.visual(cx);
        let control = bounds(&mut visual, "yard-view-icon-explorer");
        let badge = bounds(&mut visual, "yard-view-badge-explorer");
        let glyph = bounds(&mut visual, "yard-view-glyph-explorer");
        assert!(badge.left() >= control.center().x && badge.right() <= control.right());
        assert!(badge.top() >= control.top() && badge.bottom() <= control.center().y);
        assert!(
            !badge.contains(&glyph.center()),
            "the badge leaves the icon visible"
        );
        let keys_since = |start: usize| -> Vec<String> {
            trace
                .lines()
                .into_iter()
                .skip(start)
                .filter(|line| line.target.starts_with("yard_i18n") && line.message == "translated")
                .filter_map(|line| line.fields.get("key").cloned())
                .collect()
        };
        let english_keys = keys_since(before_english_draw);
        let keys = cx.read(|cx| {
            assert_eq!(yard_i18n::locale(cx).as_ref(), "en");
            SHELL_NAMES.map(|name| {
                english_keys
                    .iter()
                    .find(|key| yard_i18n::t(cx, key).as_ref() == name)
                    .unwrap_or_else(|| panic!("drawing did not translate {name}"))
                    .clone()
            })
        });
        app.write_settings(cx, json!({"language":{"locale":"vi"}}));
        let before_vietnamese_draw = trace.lines().len();
        app.draw(cx);
        let vietnamese_keys = keys_since(before_vietnamese_draw);
        cx.read(|cx| {
            assert_eq!(yard_i18n::locale(cx).as_ref(), "vi");
            for (key, original) in keys.iter().zip(SHELL_NAMES) {
                assert!(
                    vietnamese_keys.contains(key),
                    "drawing did not translate {key}"
                );
                let translated = yard_i18n::t(cx, key);
                assert!(!translated.trim().is_empty());
                assert_ne!(translated.as_ref(), original);
                assert_ne!(translated.as_ref(), key);
            }
        });
    });
}

#[gpui::test]
fn badge_pill_and_icon_glyph_have_disjoint_rectangles(cx: &mut TestAppContext) {
    let app = large_app(cx, both_open(), with_badge);
    let mut visual = app.visual(cx);
    let mut overlap = Vec::new();
    for count in [3, 42] {
        visual.update(|_, cx| {
            cx.global::<Probe>()
                .0
                .clone()
                .set_view_badge(cx, "explorer", Some(count))
        });
        app.draw(cx);
        let pill = bounds(&mut visual, "yard-view-badge-explorer");
        let glyph = bounds(&mut visual, "yard-view-glyph-explorer");
        for rect in [pill, glyph] {
            assert!(
                rect.size.width > gpui::Pixels::ZERO && rect.size.height > gpui::Pixels::ZERO,
                "a nonempty rectangle for {count}: {rect:?}"
            );
        }
        let intersection = pill.intersect(&glyph).size;
        if intersection.width > gpui::Pixels::ZERO && intersection.height > gpui::Pixels::ZERO {
            overlap.push((count, pill, glyph, intersection));
        }
    }
    assert!(
        overlap.is_empty(),
        "badge pill and glyph overlap: {overlap:?}"
    );
}

#[test]
#[ignore = "requires native AccessKit dumps with accessibility active"]
fn badges_keep_the_exact_count_in_the_accessible_description() {
    // Capture the same window as en-open.json at each count, after setting
    // Explorer's badge via Extension::set_view_badge.
    let dir = std::env::var_os("WINDOW_BARS_A11Y_DUMPS").expect("set WINDOW_BARS_A11Y_DUMPS");
    let dir = Path::new(&dir);
    for (file, count) in [
        ("en-open.json", "3"),
        ("en-badge-42.json", "42"),
        ("en-badge-99.json", "99"),
        ("en-badge-123.json", "123"),
    ] {
        let nodes = snapshot(dir, file);
        let control = one(&nodes, |aria| {
            aria["role"] == "Button" && aria["label"] == "Explorer"
        });
        let description = control["aria"]["description"]
            .as_str()
            .expect("badge description");
        let numbers: Vec<_> = description
            .split(|c: char| !c.is_ascii_digit())
            .filter(|part| !part.is_empty())
            .collect();
        assert_eq!(numbers, [count], "{file}: {description}");
        assert!(!description.contains('+'), "{file}: a capped description");
    }
}

#[path = "window_bars_support/badge_text.rs"]
mod badge_text;

type A11yNodes = Vec<(gpui::accesskit::NodeId, gpui::accesskit::Node)>;

fn a11y_nodes(app: &TestApp, cx: &mut TestAppContext) -> A11yNodes {
    app.visual(cx).update(debug_enable_production_a11y);
    app.draw(cx);
    app.visual(cx)
        .update(debug_take_production_a11y_updates)
        .pop()
        .expect("AccessKit frame")
        .nodes
}

fn find_view_icon_node<'a>(
    tree: &'a A11yNodes,
    visual: &mut VisualTestContext,
    selector: &'static str,
) -> Option<&'a gpui::accesskit::Node> {
    let target = bounds(visual, selector);
    let scale = visual.update(|window, _| window.scale_factor()) as f64;
    tree.iter().find_map(|(_, node)| {
        if node.role() != Role::Button {
            return None;
        }
        let rect = node.bounds()?;
        let tol = 2.0;
        let matches = ((rect.x0 / scale) as f32 - f32::from(target.left())).abs() <= tol
            && ((rect.y0 / scale) as f32 - f32::from(target.top())).abs() <= tol
            && ((rect.x1 / scale) as f32 - f32::from(target.right())).abs() <= tol
            && ((rect.y1 / scale) as f32 - f32::from(target.bottom())).abs() <= tol;
        matches.then_some(node)
    })
}

fn icon_has_selected_bg(
    visual: &mut VisualTestContext,
    selector: &'static str,
    selected_bg: Hsla,
) -> bool {
    let target = bounds(visual, selector);
    visual.update(|window, _| {
        let scale = window.scale_factor();
        let center = target.center().scale(scale);
        window.painted_quads().iter().any(|quad| {
            quad.bounds.contains(&center)
                && quad.content_mask.bounds.contains(&center)
                && quad.background.as_solid() == Some(selected_bg)
        })
    })
}

fn assert_view_icons(
    app: &TestApp,
    cx: &mut TestAppContext,
    expected: &[(&'static str, &str, bool)],
    context: &str,
    a11y_failures: &mut Vec<String>,
) {
    // Move the pointer off the bar controls so hover styling does not confound visual selection.
    let away = bounds(&mut app.visual(cx), BODY).center();
    app.visual(cx)
        .simulate_mouse_move(away, None, Default::default());
    let tree = a11y_nodes(app, cx);
    let selected_bg = cx.read(|cx| color("ghost_element_selected", cx).unwrap());
    let mut visual = app.visual(cx);
    for &(selector, label, selected) in expected {
        assert_eq!(
            icon_has_selected_bg(&mut visual, selector, selected_bg),
            selected,
            "{context}: {selector} ({label}) visual selected background"
        );
    }
    for &(selector, label, selected) in expected {
        let Some(node) = find_view_icon_node(&tree, &mut visual, selector) else {
            a11y_failures.push(format!(
                "{context}: missing accessible Role::Button node for {selector} ({label:?}) at {:?}",
                bounds(&mut visual, selector)
            ));
            continue;
        };
        assert_eq!(
            node.label(),
            Some(label),
            "{context}: {selector} accessible label"
        );
        let expected_toggled = if selected {
            Toggled::True
        } else {
            Toggled::False
        };
        if node.toggled() != Some(expected_toggled) {
            a11y_failures.push(format!(
                "{context}: {selector} ({label}) toggled state: got {:?}, expected Some({expected_toggled:?})",
                node.toggled()
            ));
        }
    }
}

#[gpui::test]
fn activity_bar_view_icons_report_toggled_state_and_follow_clicks_and_shortcut(
    cx: &mut TestAppContext,
) {
    capture_trace(|_| {
        let app = large_app(cx, both_open(), with_bars);
        let toggle_left = if cfg!(target_os = "macos") {
            "cmd-b"
        } else {
            "ctrl-b"
        };
        let mut failures = Vec::new();

        assert_state(&mut app.visual(cx), SideBar::Left, true, "explorer");
        assert_view_icons(
            &app,
            cx,
            &[
                ("yard-view-icon-explorer", "Explorer", true),
                ("yard-view-icon-favorites", "Favorites", false),
                ("yard-view-icon-search", "Search", false),
            ],
            "initial open left side bar on Explorer",
            &mut failures,
        );

        // Clicking another view's icon switches selection to that view.
        click(&mut app.visual(cx), "yard-view-icon-search");
        app.draw(cx);
        assert_state(&mut app.visual(cx), SideBar::Left, true, "search");
        assert_view_icons(
            &app,
            cx,
            &[
                ("yard-view-icon-explorer", "Explorer", false),
                ("yard-view-icon-favorites", "Favorites", false),
                ("yard-view-icon-search", "Search", true),
            ],
            "after switching left side bar to Search",
            &mut failures,
        );

        // Clicking the shown view's icon closes the side bar; every icon reports False.
        click(&mut app.visual(cx), "yard-view-icon-search");
        app.draw(cx);
        assert_state(&mut app.visual(cx), SideBar::Left, false, "search");
        assert_view_icons(
            &app,
            cx,
            &[
                ("yard-view-icon-explorer", "Explorer", false),
                ("yard-view-icon-favorites", "Favorites", false),
                ("yard-view-icon-search", "Search", false),
            ],
            "after closing left side bar by clicking Search icon",
            &mut failures,
        );

        // Toggling open and closed with cmd-b / ctrl-b updates the remembered view's icon.
        press_key(&mut app.visual(cx), toggle_left);
        app.draw(cx);
        assert_state(&mut app.visual(cx), SideBar::Left, true, "search");
        assert_view_icons(
            &app,
            cx,
            &[
                ("yard-view-icon-explorer", "Explorer", false),
                ("yard-view-icon-favorites", "Favorites", false),
                ("yard-view-icon-search", "Search", true),
            ],
            "after reopening left side bar with shortcut",
            &mut failures,
        );

        press_key(&mut app.visual(cx), toggle_left);
        app.draw(cx);
        assert_state(&mut app.visual(cx), SideBar::Left, false, "search");
        assert_view_icons(
            &app,
            cx,
            &[
                ("yard-view-icon-explorer", "Explorer", false),
                ("yard-view-icon-favorites", "Favorites", false),
                ("yard-view-icon-search", "Search", false),
            ],
            "after closing left side bar with shortcut",
            &mut failures,
        );

        // Clicking a different view's icon while closed reopens on that view.
        click(&mut app.visual(cx), "yard-view-icon-explorer");
        app.draw(cx);
        assert_state(&mut app.visual(cx), SideBar::Left, true, "explorer");
        assert_view_icons(
            &app,
            cx,
            &[
                ("yard-view-icon-explorer", "Explorer", true),
                ("yard-view-icon-favorites", "Favorites", false),
                ("yard-view-icon-search", "Search", false),
            ],
            "after reopening left side bar on Explorer by click",
            &mut failures,
        );

        assert!(
            failures.is_empty(),
            "Activity Bar view icon accessibility mismatches:\n{}",
            failures.join("\n")
        );
    });
}

#[gpui::test]
fn right_side_bar_title_icons_report_toggled_state_and_follow_selection_and_toggle(
    cx: &mut TestAppContext,
) {
    capture_trace(|_| {
        let app = large_app(cx, both_open(), with_bars);
        let toggle_right = if cfg!(target_os = "macos") {
            "cmd-alt-b"
        } else {
            "ctrl-alt-b"
        };
        let mut failures = Vec::new();

        assert_state(&mut app.visual(cx), SideBar::Right, true, "outline");
        assert_view_icons(
            &app,
            cx,
            &[
                ("yard-view-icon-outline", "Outline", true),
                ("yard-view-icon-history", "History", false),
            ],
            "initial open right side bar on Outline",
            &mut failures,
        );

        // Clicking History switches selection in the title bar.
        click(&mut app.visual(cx), "yard-view-icon-history");
        app.draw(cx);
        assert_state(&mut app.visual(cx), SideBar::Right, true, "history");
        assert_view_icons(
            &app,
            cx,
            &[
                ("yard-view-icon-outline", "Outline", false),
                ("yard-view-icon-history", "History", true),
            ],
            "after switching right side bar to History",
            &mut failures,
        );

        // Clicking the already-shown title bar view icon keeps the right side bar open on it.
        click(&mut app.visual(cx), "yard-view-icon-history");
        app.draw(cx);
        assert_state(&mut app.visual(cx), SideBar::Right, true, "history");
        assert_view_icons(
            &app,
            cx,
            &[
                ("yard-view-icon-outline", "Outline", false),
                ("yard-view-icon-history", "History", true),
            ],
            "after clicking History title icon again",
            &mut failures,
        );

        // Closing the right side bar hides its title-bar icons; reopening restores toggled state.
        press_key(&mut app.visual(cx), toggle_right);
        app.draw(cx);
        assert_state(&mut app.visual(cx), SideBar::Right, false, "history");
        absent(
            &mut app.visual(cx),
            &["yard-view-icon-outline", "yard-view-icon-history"],
        );
        let closed_tree = a11y_nodes(&app, cx);
        assert!(
            !closed_tree
                .iter()
                .any(|(_, node)| node.role() == Role::Button
                    && matches!(node.label(), Some("Outline" | "History"))),
            "closed right side bar must not expose title-bar view icons"
        );

        press_key(&mut app.visual(cx), toggle_right);
        app.draw(cx);
        assert_state(&mut app.visual(cx), SideBar::Right, true, "history");
        assert_view_icons(
            &app,
            cx,
            &[
                ("yard-view-icon-outline", "Outline", false),
                ("yard-view-icon-history", "History", true),
            ],
            "after reopening right side bar with shortcut",
            &mut failures,
        );

        assert!(
            failures.is_empty(),
            "Right side bar title view icon accessibility mismatches:\n{}",
            failures.join("\n")
        );
    });
}
