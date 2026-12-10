mod window_bars_support;

use gpui::{App, TestAppContext};
use serde_json::{Map, Value, json};
use std::{fs, path::Path};
use window_bars_support::*;
use yard_shell::Extension;
use yard_test::capture_trace;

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
        assert_eq!(aria["selected"], selected);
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
