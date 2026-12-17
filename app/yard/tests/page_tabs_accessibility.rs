#[path = "window_bars_support/pages.rs"]
mod pages;
#[path = "page_tabs_support/mod.rs"]
mod support;
mod window_bars_support;

use gpui::{Role, TestAppContext};
use pages::*;
use support::*;
use window_bars_support::*;

#[gpui::test]
fn pages_tabs_close_buttons_and_main_have_translated_accessible_names(cx: &mut TestAppContext) {
    let en: serde_json::Value =
        serde_json::from_str(include_str!("../../../crates/yard_shell/locales/en.json")).unwrap();
    let vi: serde_json::Value =
        serde_json::from_str(include_str!("../../../crates/yard_shell/locales/vi.json")).unwrap();
    let catalog = en.as_object().unwrap();
    let pages_key = catalog
        .iter()
        .find(|(_, value)| value.as_str() == Some("Pages"))
        .map(|(key, _)| key)
        .expect("yard_shell catalog must name the Pages tab list");
    let close_key = catalog
        .iter()
        .find(|(_, value)| value.as_str() == Some("Close {title}"))
        .map(|(key, _)| key)
        .expect("yard_shell catalog must name page close buttons with {title}");
    let vi_pages = vi[pages_key]
        .as_str()
        .expect("Vietnamese Pages translation");
    let vi_close = vi[close_key]
        .as_str()
        .expect("Vietnamese close translation");
    assert!(!vi_pages.trim().is_empty());
    assert_ne!(vi_pages, "Pages");
    assert_ne!(vi_close, "Close {title}");
    assert!(vi_close.contains("{title}"));
    for (locale, list_label, close_pattern) in
        [("en", "Pages", "Close {title}"), ("vi", vi_pages, vi_close)]
    {
        let mut run = cx.new_app();
        let app = builder(yard_app::Bars::default(), pages)
            .settings(serde_json::json!({"language":{"locale":locale}}))
            .boot(&mut run);
        let window = app.window().into();
        resize(window, &mut run, 1200., 900.);
        let mut visual = app.visual(&run);
        visual.update(yard_ui::debug_enable_production_a11y);
        draw(window, &mut run);
        let initial = visual.update(yard_ui::debug_take_production_a11y_updates);
        let initial = initial.last().expect("root AccessKit frame");
        let tabs: Vec<_> = initial
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Tab)
            .collect();
        assert_eq!(tabs.len(), 1, "only the root tab before opening pages");
        assert_eq!(tabs[0].1.is_selected(), Some(true));
        open(window, &mut run, "one");
        open(window, &mut run, "two");
        select(&mut visual, "one");
        draw(window, &mut run);
        let frames = visual.update(yard_ui::debug_take_production_a11y_updates);
        let frame = frames.last().expect("production AccessKit frame");
        let nodes = &frame.nodes;
        let list = nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TabList && node.label() == Some(list_label))
            .expect("named Pages tab list");
        for (label, selected) in [("Page One", true), ("Page Two", false)] {
            let tab = nodes
                .iter()
                .find(|(_, node)| node.role() == Role::Tab && node.label() == Some(label))
                .expect("page tab with its title");
            assert_eq!(tab.1.is_selected(), Some(selected));
            assert!(contains(nodes, list.0, tab.0), "tabs belong to Pages");
        }
        assert_eq!(
            nodes
                .iter()
                .filter(|(_, node)| node.role() == Role::Tab && node.is_selected() == Some(true))
                .count(),
            1
        );
        let title = visual.window_title().expect("native title");
        assert!(
            nodes.iter().any(|(_, node)| node.role() == Role::Tab
                && node.label() == Some(&title)
                && node.is_selected() == Some(false)),
            "root carries the window title"
        );
        let close = close_pattern.replace("{title}", "Page One");
        assert!(
            nodes
                .iter()
                .any(|(_, node)| node.role() == Role::Button && node.label() == Some(&close)),
            "{locale}: selected tab close name {close}"
        );
        assert!(
            nodes
                .iter()
                .any(|(_, node)| node.role() == Role::Main && node.label() == Some("Page One"))
        );
    }
}

fn contains(
    nodes: &[(gpui::accesskit::NodeId, gpui::accesskit::Node)],
    root: gpui::accesskit::NodeId,
    target: gpui::accesskit::NodeId,
) -> bool {
    let mut pending = vec![root];
    let mut visited = std::collections::BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !visited.insert(id) {
            continue;
        }
        if id == target {
            return true;
        }
        if let Some((_, node)) = nodes.iter().find(|(candidate, _)| *candidate == id) {
            pending.extend(node.children());
        }
    }
    false
}
