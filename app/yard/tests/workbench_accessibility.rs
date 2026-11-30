mod workbench_support;

use gpui::TestAppContext;
use serde_json::{Map, Value};
use std::{fs, path::Path};
use workbench_support::{builder, with_bars};
use yard_app::{Arrangement, BarSpan, Span};
use yard_test::capture_trace;

const REGIONS: [(&str, &str); 4] = [
    ("Primary Side Bar", "Group"),
    ("Editor", "Main"),
    ("Panel", "Group"),
    ("Secondary Side Bar", "Group"),
];
const BAR_REGIONS: [(&str, &str); 2] = [("Title Bar", "Group"), ("Status Bar", "Toolbar")];

fn nodes(directory: &Path, filename: &str) -> Map<String, Value> {
    let path = directory.join(filename);
    let json: Value = serde_json::from_slice(
        &fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display())),
    )
    .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let nodes = json["nodes"].as_object().expect("AccessKit nodes");
    let root = json["root"].as_str().expect("AccessKit root");
    assert_eq!(nodes[root]["aria"]["role"], "Window", "{filename}");
    nodes.clone()
}

fn named<'a>(nodes: &'a Map<String, Value>, name: &str) -> Vec<&'a Value> {
    nodes
        .values()
        .filter(|node| node["aria"]["label"].as_str() == Some(name))
        .collect()
}

fn collect_children<'a>(
    nodes: &'a Map<String, Value>,
    node: &'a Value,
    children: &mut Vec<&'a Value>,
) {
    if let Some(ids) = node["children"].as_array() {
        for id in ids {
            let child = &nodes[id.as_str().expect("child ID")];
            children.push(child);
            collect_children(nodes, child, children);
        }
    }
}

// The pinned GPUI test platform cannot activate AccessKit. Capture the dumps
// with Window::debug_a11y_tree_json(), as in the #19 accessibility tour:
// - en-shown.json and vi-shown.json: all four populated parts shown in the
//   same window, changing only the language between dumps.
// - en-hidden.json: same window in English with all three populated anchors
//   hidden, leaving the editor shown.
// - en-empty.json: same window in English after showing all three anchors and
//   removing their content; leave a document open in the editor.
// Run with WORKBENCH_A11Y_DUMPS set to the directory containing these dumps.
#[test]
#[ignore = "requires native AccessKit dumps with accessibility active"]
fn shown_workbench_parts_are_named_regions_and_hidden_or_empty_anchors_are_absent() {
    let directory = std::env::var_os("WORKBENCH_A11Y_DUMPS").expect("set WORKBENCH_A11Y_DUMPS");
    let directory = Path::new(&directory);
    let shown = nodes(directory, "en-shown.json");
    let translated = nodes(directory, "vi-shown.json");
    let hidden = nodes(directory, "en-hidden.json");
    let empty = nodes(directory, "en-empty.json");

    for (label, role) in REGIONS {
        let matches = named(&shown, label);
        assert_eq!(matches.len(), 1, "{label} appears once in the English tree");
        let region = matches[0];
        assert_eq!(region["aria"]["role"], role, "{label}");

        let id = region["accesskit_id"]
            .as_str()
            .expect("stable AccessKit ID");
        let translated_region = translated
            .values()
            .find(|node| node["accesskit_id"].as_str() == Some(id))
            .unwrap_or_else(|| panic!("{label} missing after changing locale"));
        assert_eq!(translated_region["aria"]["role"], role, "{label}");
        let vi_label = translated_region["aria"]["label"]
            .as_str()
            .expect("Vietnamese region name");
        assert!(!vi_label.trim().is_empty(), "{label}");
        assert_ne!(
            vi_label, label,
            "Vietnamese region label falls back to English"
        );
        assert_eq!(named(&translated, vi_label).len(), 1, "{vi_label}");

        for (state, snapshot) in [("hidden", &hidden), ("empty", &empty)] {
            let matches = named(snapshot, label);
            if role == "Main" {
                assert_eq!(matches.len(), 1, "editor remains present");
                assert_eq!(matches[0]["aria"]["role"], role);
            } else {
                assert!(matches.is_empty(), "{state} {label} must be absent");
                assert!(
                    snapshot
                        .values()
                        .all(|node| node["accesskit_id"].as_str() != Some(id)),
                    "{state} {label} remains as an unnamed region"
                );
            }
        }
    }

    for snapshot in [&shown, &hidden, &empty] {
        assert!(
            named(snapshot, "Activity Bar").is_empty(),
            "empty Activity Bar is absent"
        );
    }
}

// Capture en-inset-bars.json and vi-inset-bars.json from the same native
// window with an inset title and a populated status bar. Change only the locale.
#[test]
#[ignore = "requires native AccessKit dumps with accessibility active"]
fn inset_title_and_status_bars_have_translated_accessibility_names() {
    let directory = std::env::var_os("WORKBENCH_A11Y_DUMPS").expect("set WORKBENCH_A11Y_DUMPS");
    let directory = Path::new(&directory);
    let english = nodes(directory, "en-inset-bars.json");
    let vietnamese = nodes(directory, "vi-inset-bars.json");

    for (label, role) in BAR_REGIONS {
        let matches = named(&english, label);
        assert_eq!(matches.len(), 1, "{label} appears once in the English tree");
        let region = matches[0];
        assert_eq!(region["aria"]["role"], role, "{label}");
        let id = region["accesskit_id"]
            .as_str()
            .expect("stable AccessKit ID");
        let translated = vietnamese
            .values()
            .find(|node| node["accesskit_id"].as_str() == Some(id))
            .unwrap_or_else(|| panic!("{label} missing after changing locale"));
        assert_eq!(translated["aria"]["role"], role, "{label}");
        let vi = translated["aria"]["label"]
            .as_str()
            .expect("Vietnamese label");
        assert!(!vi.trim().is_empty(), "{label}");
        assert_ne!(vi, label, "{label} falls back to English");
        assert_eq!(named(&vietnamese, vi).len(), 1, "{vi}");
    }
}

// Accessibility: the controls belong to the Title Bar group and the tabs
// stay in their sidebar group. Capture en-inset-tab-bar-controls.json on Windows
// or client-decorated Linux with three drawn controls and two tabs in their flank.
#[test]
#[ignore = "requires a native AccessKit dump with drawn controls in an inset tab bar"]
fn inset_tab_bar_controls_belong_to_the_title_group_and_tabs_to_their_flank() {
    let directory = std::env::var_os("WORKBENCH_A11Y_DUMPS").expect("set WORKBENCH_A11Y_DUMPS");
    let snapshot = nodes(Path::new(&directory), "en-inset-tab-bar-controls.json");
    let title = named(&snapshot, "Title Bar");
    assert_eq!(title.len(), 1);
    assert_eq!(title[0]["aria"]["role"], "Group");

    let mut children = Vec::new();
    collect_children(&snapshot, title[0], &mut children);
    for label in ["Minimize", "Maximize", "Close"] {
        assert_eq!(
            children
                .iter()
                .filter(|node| node["aria"]["role"] == "Button" && node["aria"]["label"] == label)
                .count(),
            1,
            "{label} belongs to the Title Bar group"
        );
    }
    assert!(children.iter().all(|node| node["aria"]["role"] != "Tab"));

    assert!(
        ["Primary Side Bar", "Secondary Side Bar"]
            .iter()
            .any(|label| {
                named(&snapshot, label).into_iter().any(|flank| {
                    let mut descendants = Vec::new();
                    collect_children(&snapshot, flank, &mut descendants);
                    descendants
                        .iter()
                        .filter(|node| node["aria"]["role"] == "Tab")
                        .count()
                        >= 2
                })
            }),
        "the flank's two tabs belong to its sidebar group"
    );
}

// Capture en-status-center.json with a focusable button labeled "Status center"
// contributed to status_bar/center. The GPUI test platform cannot activate AccessKit.
#[test]
#[ignore = "requires a native AccessKit dump with a status center contribution"]
fn status_center_button_is_a_descendant_of_the_status_bar_toolbar() {
    let directory = std::env::var_os("WORKBENCH_A11Y_DUMPS").expect("set WORKBENCH_A11Y_DUMPS");
    let snapshot = nodes(Path::new(&directory), "en-status-center.json");
    let status = named(&snapshot, "Status Bar");
    assert_eq!(status.len(), 1);
    assert_eq!(status[0]["aria"]["role"], "Toolbar");

    let mut children = Vec::new();
    collect_children(&snapshot, status[0], &mut children);
    assert_eq!(
        children
            .iter()
            .filter(
                |node| node["aria"]["role"] == "Button" && node["aria"]["label"] == "Status center"
            )
            .count(),
        1,
        "the center button belongs to the Status Bar toolbar"
    );
}

#[gpui::test]
fn drawing_the_bars_looks_up_their_names_in_both_locales(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let app = builder(with_bars)
            .application(
                yard::startup::application()
                    .workbench_with(Arrangement::default().title_bar(BarSpan::both(Span::Inset))),
            )
            .settings(serde_json::json!({"language": {"locale": "en"}}))
            .boot(cx);
        app.draw(cx);

        let keys_for = |locale: &str| -> Vec<String> {
            trace
                .lines()
                .into_iter()
                .filter(|line| {
                    line.message == "translated"
                        && line.fields.get("locale").map(String::as_str) == Some(locale)
                })
                .filter_map(|line| line.fields.get("key").cloned())
                .collect()
        };
        let english_keys = keys_for("en");
        let keys = cx.read(|cx| {
            BAR_REGIONS.map(|(label, _)| {
                english_keys
                    .iter()
                    .find(|key| yard_i18n::t(cx, key).as_ref() == label)
                    .unwrap_or_else(|| panic!("drawing did not translate {label}"))
                    .clone()
            })
        });

        app.write_settings(cx, serde_json::json!({"language": {"locale": "vi"}}));
        app.draw(cx);
        let vietnamese_keys = keys_for("vi");
        cx.read(|cx| {
            assert_eq!(yard_i18n::locale(cx).as_ref(), "vi");
            for (key, (english, _)) in keys.iter().zip(BAR_REGIONS) {
                assert!(
                    vietnamese_keys.contains(key),
                    "drawing did not translate {key}"
                );
                let label = yard_i18n::t(cx, key);
                assert!(!label.trim().is_empty(), "{key}");
                assert_ne!(label.as_ref(), english, "{key} falls back to English");
                assert_ne!(label.as_ref(), key, "{key} is untranslated");
            }
        });
    });
}
