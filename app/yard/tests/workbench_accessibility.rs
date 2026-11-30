use serde_json::{Map, Value};
use std::{fs, path::Path};

const REGIONS: [(&str, &str); 4] = [
    ("Primary Side Bar", "Group"),
    ("Editor", "Main"),
    ("Panel", "Group"),
    ("Secondary Side Bar", "Group"),
];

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
