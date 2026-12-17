#[path = "support/groups.rs"]
mod support;
use gpui::{Role, TestAppContext, px, size};
use support::*;

fn semantics(cx: &mut TestAppContext, locale: &str) {
    let mut f = fixture(cx, &format!(r#"{{"language":{{"locale":"{locale}"}}}}"#));
    f.open();
    for group in ["preferences", "system", "app"] {
        let tree = f.tree();
        let node = node_at(
            &mut f,
            &tree,
            &format!("settings-group:{group}"),
            Role::Group,
        );
        let label = node.label().expect("group named by heading");
        assert!(
            tree.nodes
                .iter()
                .any(|(_, heading)| heading.role() == Role::Heading
                    && heading.label() == Some(label)),
            "group has a named heading"
        );
    }
    click(&mut f, "settings-nav:general");
    let tree = f.tree();
    for &(page, _, _) in PAGES {
        let node = node_at(
            &mut f,
            &tree,
            &format!("settings-nav:{page}"),
            Role::ListBoxOption,
        );
        assert_eq!(node.is_selected(), Some(page == "general"));
        assert!(!node.label().unwrap_or_default().is_empty());
    }
    f.focus("settings-nav:general");
    f.visual.simulate_keystrokes("down");
    f.draw();
    contracts::assert_native_focus(&mut f, "settings-nav:appearance");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    bounds(&mut f, "settings-card:appearance.theme");
    f.visual.simulate_keystrokes("up");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    contracts::assert_native_focus(&mut f, "settings-nav:general");
    f.visual.simulate_keystrokes("tab");
    f.draw();
    assert!(!f.visual.update(|w, cx| {
        settings_editor::debug_control_focus(w, cx, "settings-nav:general")
            .unwrap()
            .is_focused(w)
    }));
    let tree = f.tree();
    let group = node_at(
        &mut f,
        &tree,
        "settings-subgroup:general.language",
        Role::Group,
    );
    assert!(!group.label().unwrap_or_default().is_empty());
    let advanced_name = f
        .visual
        .read(|cx| yard_i18n::t(cx, "settings_editor.advanced").to_string());
    click(&mut f, "settings-nav:appearance");
    let tree = f.tree();
    let button = node_at(
        &mut f,
        &tree,
        "settings-advanced:appearance.advanced",
        Role::Button,
    );
    assert_eq!(button.label(), Some(advanced_name.as_str()));
    assert_eq!(button.is_expanded(), Some(false));
}
#[gpui::test]
fn english_navigation_groups_selection_keyboard_and_advanced(cx: &mut TestAppContext) {
    semantics(cx, "en");
}
#[gpui::test]
fn vietnamese_navigation_groups_selection_keyboard_and_advanced(cx: &mut TestAppContext) {
    semantics(cx, "vi");
}

#[gpui::test]
fn compact_sidebar_remains_beside_page_and_preserves_page_names(cx: &mut TestAppContext) {
    let mut f = fixture(cx, "{}");
    f.open();
    let wide = bounds(&mut f, "settings-sidebar");
    cx.simulate_window_resize(f.window.into(), size(px(560.), px(900.)));
    f.draw();
    let compact = bounds(&mut f, "settings-sidebar");
    assert!(compact.size.width < wide.size.width);
    assert!(bounds(&mut f, "settings-card:general.language").left() >= compact.right());
    let tree = f.tree();
    for &(page, title, _) in PAGES {
        assert_eq!(
            node_at(
                &mut f,
                &tree,
                &format!("settings-nav:{page}"),
                Role::ListBoxOption
            )
            .label(),
            Some(title)
        );
    }
}
