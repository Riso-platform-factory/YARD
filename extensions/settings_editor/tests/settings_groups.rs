#[path = "support/groups.rs"]
mod support;
use gpui::{Role, TestAppContext, px, size};
use support::*;

// Startup registers updates before language and describes updates after network.
// The editor must keep the same layout regardless of that order.
#[gpui::test]
fn real_platform_sections_follow_the_documented_page_group_and_row_order(cx: &mut TestAppContext) {
    let app = yard_test::TestApp::builder()
        .extension("settings_editor", settings_editor::init)
        .extension("sample", |_, _| {})
        .boot(cx);
    cx.simulate_window_resize(app.window().into(), size(px(1200.), px(1200.)));
    let mut visual = app.visual(cx);
    visual.simulate_accessibility_activation();
    visual.dispatch_action(settings_editor::Open);
    app.draw(cx);
    let mut nav_bottom = drawn_bounds(&mut visual, "settings-group:preferences").top();
    for &(page, title, groups) in PAGES {
        if page == "network" {
            let shortcuts = drawn_bounds(&mut visual, "settings-nav:shortcuts");
            assert!(shortcuts.top() >= nav_bottom);
            let system = drawn_bounds(&mut visual, "settings-group:system");
            assert!(system.top() >= shortcuts.bottom());
            nav_bottom = system.top();
        }
        let nav = drawn_bounds(&mut visual, &format!("settings-nav:{page}"));
        assert!(nav.top() >= nav_bottom, "navigation order at {page}");
        nav_bottom = nav.bottom();
        visual.simulate_click(nav.center(), Default::default());
        app.draw(cx);
        let tree = contracts::a11y::draw_tree(&mut visual);
        assert!(
            tree.nodes
                .iter()
                .any(|(_, n)| n.role() == Role::Heading && n.label() == Some(title))
        );
        let mut bottom = drawn_bounds(&mut visual, "settings-page-title").bottom();
        for &(group, fields) in groups {
            let key = format!("{page}.{group}");
            let section = drawn_bounds(&mut visual, &format!("settings-subgroup:{key}"));
            assert!(section.top() >= bottom, "subgroup order at {key}");
            bottom = section.bottom();
            let heading =
                visual.read(|cx| yard_i18n::t(cx, &format!("settings_editor.subgroup.{key}")));
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, n)| n.role() == Role::Group && n.label() == Some(heading.as_str())),
                "{key}"
            );
            let card = drawn_bounds(&mut visual, &format!("settings-card:{key}"));
            contains(section, card);
            if group == "advanced" {
                let button = drawn_bounds(&mut visual, "settings-advanced:appearance.advanced");
                contains(card, button);
                assert!(
                    visual
                        .debug_bounds("settings-row:theme.color_customizations")
                        .is_none()
                );
                visual.simulate_click(button.center(), Default::default());
                app.draw(cx);
                contains(
                    drawn_bounds(&mut visual, "settings-card:appearance.advanced"),
                    drawn_bounds(&mut visual, "settings-row:theme.color_customizations"),
                );
            }
            let fields = match group {
                "proxy" => &["network.proxy", "network.no_proxy"][..],
                "extensions" => &["extensions.settings_editor", "extensions.sample"][..],
                _ => fields,
            };
            let mut row_bottom = card.top();
            for field in fields {
                let row = drawn_bounds(&mut visual, &format!("settings-row:{field}"));
                contains(card, row);
                assert!(row.top() >= row_bottom, "row order at {field}");
                row_bottom = row.bottom();
            }
        }
    }
}

#[gpui::test]
fn sidebar_contains_search_then_ordered_grouped_pages(cx: &mut TestAppContext) {
    let mut f = fixture(cx, "{}");
    f.open();
    let sidebar = bounds(&mut f, "settings-sidebar");
    contains(sidebar, bounds(&mut f, "settings-search"));
    let mut bottom = bounds(&mut f, "settings-search").bottom();
    for selector in [
        "settings-group:preferences",
        "settings-nav:general",
        "settings-nav:appearance",
        "settings-nav:accessibility",
        "settings-group:system",
        "settings-nav:network",
        "settings-nav:extensions",
        "settings-group:app",
        "settings-nav:app:sample",
    ] {
        let b = bounds(&mut f, selector);
        contains(sidebar, b);
        assert!(b.top() >= bottom, "sidebar order at {selector}");
        bottom = if selector.starts_with("settings-group:") {
            b.top()
        } else {
            b.bottom()
        };
    }
}

#[gpui::test]
fn unregistered_pages_and_their_empty_group_are_hidden(cx: &mut TestAppContext) {
    let mut f = Fixture::without_app_section(cx);
    f.open();
    bounds(&mut f, "settings-group:preferences");
    assert!(f.visual.debug_bounds("settings-nav:network").is_none());
    assert!(
        f.visual
            .debug_bounds("settings-nav:accessibility")
            .is_none()
    );
    // Extensions is registered by the shell, so System still has one page.
    bounds(&mut f, "settings-nav:extensions");
    assert!(f.visual.debug_bounds("settings-group:app").is_none());
}

#[gpui::test]
fn each_page_has_breadcrumb_headline_description_and_framed_subgroups(cx: &mut TestAppContext) {
    let mut f = fixture(cx, "{}");
    f.open();
    for &(page, title, subgroups) in PAGES {
        click(&mut f, &format!("settings-nav:{page}"));
        text_at(
            &mut f,
            "settings-breadcrumb",
            &format!("Settings › {title}"),
        );
        let tree = f.tree();
        assert_eq!(
            node_at(&mut f, &tree, "settings-page-title", Role::Heading).label(),
            Some(title)
        );
        let description = f.visual.read(|cx| {
            yard_i18n::t(cx, &format!("settings_editor.page.{page}.description")).to_string()
        });
        assert_ne!(
            description,
            format!("settings_editor.page.{page}.description")
        );
        text_at(&mut f, "settings-page-description", &description);
        let mut bottom = bounds(&mut f, "settings-page-description").bottom();
        for &(subgroup, fields) in subgroups {
            let group = bounds(&mut f, &format!("settings-subgroup:{page}.{subgroup}"));
            assert!(group.top() >= bottom);
            let card_selector = format!("settings-card:{page}.{subgroup}");
            let card = bounds(&mut f, &card_selector);
            contains(group, card);
            frame(&mut f, &card_selector);
            for field in fields {
                let row = bounds(&mut f, &format!("settings-row:{field}"));
                contains(card, row);
                contains(row, bounds(&mut f, &format!("field:{field}")));
            }
            bottom = group.bottom();
        }
    }
}

#[gpui::test]
fn application_section_is_a_page_with_its_schema_description_and_one_card(cx: &mut TestAppContext) {
    let mut f = fixture(cx, "{}");
    f.open();
    click(&mut f, "settings-nav:app:sample");
    text_at(&mut f, "settings-group:app", "S44 Product");
    let tree = f.tree();
    assert_eq!(
        node_at(
            &mut f,
            &tree,
            "settings-nav:app:sample",
            Role::ListBoxOption
        )
        .label(),
        Some("Sample")
    );
    frame(&mut f, "settings-card:app:sample.sample");
    for field in [
        "folders", "colours", "switches", "sample", "enabled", "greeting",
    ] {
        let card = bounds(&mut f, "settings-card:app:sample.sample");
        contains(
            card,
            bounds(&mut f, &format!("settings-row:sample.{field}")),
        );
    }
}

#[gpui::test]
fn application_pages_keep_registration_order_and_schema_description(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{}", |cx| {
        cx.set_app_identity("test.settings.groups", "Second Product");
        yard_shell::set_window_title(cx, "Second Product");
        yard_settings::register_described::<Zeta>(cx);
        yard_settings::register_described::<Alpha>(cx);
    });
    f.open();
    text_at(&mut f, "settings-group:app", "Second Product");
    assert!(
        bounds(&mut f, "settings-nav:app:sample").top()
            < bounds(&mut f, "settings-nav:app:zeta").top()
    );
    assert!(
        bounds(&mut f, "settings-nav:app:zeta").top()
            < bounds(&mut f, "settings-nav:app:alpha").top()
    );
    click(&mut f, "settings-nav:app:zeta");
    text_at(
        &mut f,
        "settings-page-description",
        "Tools belonging to the application.",
    );
    text_at(&mut f, "settings-page-title", "Zeta tools");
    frame(&mut f, "settings-card:app:zeta.zeta");
    click(&mut f, "settings-nav:app:alpha");
    assert!(
        f.visual.debug_bounds("settings-page-description").is_none(),
        "section without description omits it"
    );
}

#[gpui::test]
fn sidebar_stays_fixed_and_page_is_bounded_and_start_aligned(cx: &mut TestAppContext) {
    let mut f = fixture(cx, "{}");
    f.open();
    click(&mut f, "settings-nav:general");
    let sidebar = bounds(&mut f, "settings-sidebar");
    let card = bounds(&mut f, "settings-card:general.language");
    cx.simulate_window_resize(f.window.into(), size(px(2200.), px(1000.)));
    f.draw();
    let wide_sidebar = bounds(&mut f, "settings-sidebar");
    let wide_card = bounds(&mut f, "settings-card:general.language");
    assert_eq!(sidebar.size.width, wide_sidebar.size.width);
    assert_eq!(card.left(), wide_card.left(), "column stays at start");
    let maximum = f
        .visual
        .read(|cx| (yard_ui::Space::S48.rems(cx) * 16.).to_pixels(yard_ui::ui_font_size(cx)));
    assert!(wide_card.size.width <= maximum);
    assert!(wide_card.right() < px(2200.) - wide_sidebar.size.width);
}

#[gpui::test]
fn broken_section_repair_is_at_top_of_its_page_and_preserves_other_sections(
    cx: &mut TestAppContext,
) {
    let mut f = fixture(
        cx,
        r#"{"network":{"proxy":42},"sample":{"greeting":"keep"}}"#,
    );
    let before = f.bytes();
    f.open();
    click(&mut f, "settings-nav:general");
    assert!(f.visual.debug_bounds("repair-section:network").is_none());
    click(&mut f, "settings-nav:network");
    assert!(
        bounds(&mut f, "repair-section:network").top()
            < bounds(&mut f, "settings-card:network.proxy").top()
    );
    assert_eq!(f.bytes(), before);
    f.click("repair-section:network");
    f.click("repair-confirm");
    assert_eq!(f.json()["sample"]["greeting"], "keep");
    assert!(f.json().get("network").is_none());
}

#[gpui::test]
fn search_field_is_outside_the_sections_listbox(cx: &mut TestAppContext) {
    let mut f = fixture(cx, "{}");
    f.open();
    let tree = f.tree();
    let root = contracts::a11y::root_id(&tree);
    let (search_id, _) = contracts::a11y::find_in(&tree, root, Role::TextInput, "Search settings");
    let mut current = contracts::a11y::parent_of(&tree, search_id);
    while let Some(ancestor_id) = current {
        let ancestor = contracts::a11y::node(&tree, ancestor_id);
        assert_ne!(
            ancestor.role(),
            Role::ListBox,
            "search field must not sit inside a ListBox: {ancestor:?}"
        );
        current = contracts::a11y::parent_of(&tree, ancestor_id);
    }
}

#[gpui::test]
fn sections_listbox_holds_only_section_groups_and_options(cx: &mut TestAppContext) {
    let mut f = fixture(cx, "{}");
    f.open();
    let tree = f.tree();
    let root = contracts::a11y::root_id(&tree);
    let (listbox_id, listbox) =
        contracts::a11y::find_in(&tree, root, Role::ListBox, "Settings sections");
    assert!(!listbox.children().is_empty());
    for &child_id in listbox.children() {
        let child = contracts::a11y::node(&tree, child_id);
        assert_eq!(
            child.role(),
            Role::Group,
            "direct child of sections ListBox must be a section Group, found {child:?}"
        );
    }
    for (_, node) in contracts::a11y::descendants(&tree, listbox_id) {
        assert_ne!(
            node.role(),
            Role::TextInput,
            "sections ListBox must not contain a text input: {node:?}"
        );
        assert!(
            matches!(
                node.role(),
                Role::Group | Role::Heading | Role::ListBoxOption | Role::Label | Role::TextRun
            ),
            "unexpected role inside sections ListBox: {node:?}"
        );
    }
}

#[gpui::test]
fn keyboard_moves_between_search_and_sections_and_among_section_rows(cx: &mut TestAppContext) {
    let mut f = fixture(cx, "{}");
    f.open();
    f.focus("settings-search");
    contracts::assert_native_focus(&mut f, "settings-search");
    f.visual.simulate_keystrokes("tab");
    f.draw();
    contracts::assert_native_focus(&mut f, "settings-nav:general");
    f.visual.simulate_keystrokes("down");
    f.draw();
    contracts::assert_native_focus(&mut f, "settings-nav:appearance");
    f.visual.simulate_keystrokes("up");
    f.draw();
    contracts::assert_native_focus(&mut f, "settings-nav:general");
    f.visual.simulate_keystrokes("shift-tab");
    f.draw();
    contracts::assert_native_focus(&mut f, "settings-search");
}

#[gpui::test]
fn status_bar_hidden_items_list_shows_on_appearance_page(cx: &mut TestAppContext) {
    let app = yard_test::TestApp::builder()
        .settings(serde_json::json!({ "status_bar": { "hidden_items": ["sync"] } }))
        .extension("settings_editor", settings_editor::init)
        .boot(cx);
    cx.simulate_window_resize(app.window().into(), size(px(1200.), px(1200.)));
    let mut visual = app.visual(cx);
    visual.simulate_accessibility_activation();
    visual.dispatch_action(settings_editor::Open);
    app.draw(cx);

    let nav = drawn_bounds(&mut visual, "settings-nav:appearance");
    visual.simulate_click(nav.center(), Default::default());
    app.draw(cx);

    let row = drawn_bounds(&mut visual, "settings-row:status_bar.hidden_items");
    let item = drawn_bounds(&mut visual, "item:status_bar.hidden_items:0");
    contains(row, item);

    let tree = contracts::a11y::draw_tree(&mut visual);
    let scale = visual.update(|window, _| f64::from(window.scale_factor()));
    let x = f64::from(f32::from(item.center().x)) * scale;
    let y = f64::from(f32::from(item.center().y)) * scale;
    let node = tree
        .nodes
        .iter()
        .map(|(_, node)| node)
        .find(|node| {
            node.role() == Role::TextInput
                && node
                    .bounds()
                    .is_some_and(|b| b.x0 <= x && x <= b.x1 && b.y0 <= y && y <= b.y1)
        })
        .expect("list item input on appearance page");
    assert_eq!(node.value(), Some("sync"));
}
