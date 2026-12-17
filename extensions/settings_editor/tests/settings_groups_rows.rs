#[path = "support/groups.rs"]
mod support;
use gpui::{TestAppContext, px};
use support::*;

#[gpui::test]
fn scalar_controls_align_to_card_end_and_rows_have_quiet_dividers(cx: &mut TestAppContext) {
    let mut f = fixture(cx, "{}");
    f.open();
    click(&mut f, "settings-nav:appearance");
    let card = bounds(&mut f, "settings-card:appearance.theme");
    let mut previous = None;
    let mut ends = Vec::new();
    for field in ["mode", "light", "dark", "product_icon_theme"] {
        let row = bounds(&mut f, &format!("settings-row:theme.{field}"));
        let control = bounds(&mut f, &format!("field:theme.{field}"));
        contains(card, row);
        contains(row, control);
        ends.push(control.right());
        assert!(control.left() >= row.center().x, "control trails title");
        if let Some(bottom) = previous {
            assert!(row.top() >= bottom);
            let divider = f.visual.update(|w, cx| {
                let scale = w.scale_factor();
                let color = yard_ui::color("border_variant", cx).unwrap();
                w.painted_quads().iter().any(|q| {
                    let b = q.bounds.map(|v| px(v.as_f32() / scale));
                    b.top() >= bottom - px(1.)
                        && b.bottom() <= row.top() + px(1.)
                        && b.size.width >= card.size.width / 2.
                        && (q.background == gpui::Background::from(color)
                            || q.border_color == color)
                })
            });
            assert!(divider, "divider before theme.{field}");
        }
        previous = Some(row.bottom());
    }
    assert!(
        ends.iter().all(|end| (*end - ends[0]).abs() <= px(1.)),
        "controls share trailing edge"
    );
    assert!(
        card.right() - ends[0]
            <= f.visual.read(|cx| yard_ui::Space::S24
                .rems(cx)
                .to_pixels(yard_ui::ui_font_size(cx)))
    );
}

#[gpui::test]
fn list_and_map_controls_span_the_card_below_their_title_and_keep_reset_in_row(
    cx: &mut TestAppContext,
) {
    let mut f = fixture(
        cx,
        r#"{"sample":{"folders":["one"],"colours":{"key":"blue"}}}"#,
    );
    f.open();
    click(&mut f, "settings-nav:app:sample");
    let card = bounds(&mut f, "settings-card:app:sample.sample");
    for (field, item) in [
        ("folders", "item:sample.folders:0"),
        ("colours", "value:sample.colours:key"),
    ] {
        let row = bounds(&mut f, &format!("settings-row:sample.{field}"));
        let reset = bounds(&mut f, &format!("reset:sample.{field}"));
        let control = bounds(&mut f, item);
        contains(row, reset);
        contains(row, control);
        assert!(
            control.top() >= reset.bottom(),
            "structured value below title"
        );
        let field_control = bounds(&mut f, &format!("field:sample.{field}"));
        assert!(field_control.size.width >= card.size.width * 0.75);
    }
}

#[gpui::test]
fn sidebar_and_page_scroll_independently(cx: &mut TestAppContext) {
    let bytes = serde_json::json!({"sample":{"folders":(0..30).map(|i| format!("folder {i}")).collect::<Vec<_>>()}}).to_string();
    let mut f = fixture(cx, &bytes);
    f.open();
    click(&mut f, "settings-nav:app:sample");
    cx.simulate_window_resize(f.window.into(), gpui::size(px(1100.), px(320.)));
    f.draw();
    let nav_before = bounds(&mut f, "settings-nav:general");
    let item_before = bounds(&mut f, "item:sample.folders:0");
    let viewport = f.visual.update(|w, _| w.viewport_size());
    f.visual.simulate_event(gpui::ScrollEvent {
        position: gpui::point(item_before.center().x, viewport.height - px(60.)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-120.))),
        ..Default::default()
    });
    f.draw();
    assert_eq!(
        bounds(&mut f, "settings-nav:general"),
        nav_before,
        "page scroll leaves sidebar still"
    );
    let item_after = bounds(&mut f, "item:sample.folders:0");
    assert!(
        item_after.top() < item_before.top(),
        "page actually scrolled"
    );
    let sidebar = bounds(&mut f, "settings-sidebar");
    f.visual.simulate_event(gpui::ScrollEvent {
        position: gpui::point(sidebar.center().x, viewport.height - px(60.)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-120.))),
        ..Default::default()
    });
    f.draw();
    assert_eq!(
        bounds(&mut f, "item:sample.folders:0"),
        item_after,
        "sidebar scroll leaves page still"
    );
    assert!(
        bounds(&mut f, "settings-nav:general").top() < nav_before.top(),
        "sidebar actually scrolled"
    );
}

#[gpui::test]
fn modified_reset_and_refusal_stay_inside_the_field_row(cx: &mut TestAppContext) {
    let mut f = fixture(cx, r#"{"sample":{"greeting":"hello"}}"#);
    f.open();
    click(&mut f, "settings-nav:app:sample");
    let row = bounds(&mut f, "settings-row:sample.greeting");
    contains(row, bounds(&mut f, "reset:sample.greeting"));
    text_at(&mut f, "settings-row:sample.greeting", "Modified");
    let before = f.bytes();
    f.edit("field:sample.greeting", "REFUSED_PRIVATE_S44");
    assert_eq!(f.bytes(), before);
    text_at(
        &mut f,
        "settings-row:sample.greeting",
        contracts::GREETING_ERROR,
    );
    let tree = f.tree();
    let control = node_at(
        &mut f,
        &tree,
        "field:sample.greeting",
        gpui::Role::TextInput,
    );
    assert_eq!(control.invalid(), Some(gpui::accesskit::Invalid::True));
    assert!(
        control
            .description()
            .unwrap()
            .starts_with(contracts::GREETING_HELP)
    );
    f.click("reset:sample.greeting");
    assert!(f.json().get("sample").is_none());
}

#[gpui::test]
fn nested_object_and_long_text_use_full_width_below_the_title(cx: &mut TestAppContext) {
    let bytes = serde_json::json!({"zeta":{"enabled":false,"dimensions":{"width":12,"height":24},"notes":"A long line of application notes. ".repeat(40)}}).to_string();
    let mut f = Fixture::with(cx, &bytes, yard_settings::register_described::<Zeta>);
    f.open();
    click(&mut f, "settings-nav:app:zeta");
    let card = bounds(&mut f, "settings-card:app:zeta.zeta");
    for (field, selector) in [
        ("dimensions", "field:zeta.dimensions.width"),
        ("notes", "field:zeta.notes"),
    ] {
        let row = bounds(&mut f, &format!("settings-row:zeta.{field}"));
        let reset = bounds(&mut f, &format!("reset:zeta.{field}"));
        let control = bounds(&mut f, selector);
        contains(row, control);
        assert!(
            control.top() >= reset.bottom(),
            "{field} sits below its title"
        );
        let field_control = bounds(&mut f, &format!("field:zeta.{field}"));
        assert!(
            field_control.size.width >= card.size.width * 0.75,
            "{field} spans card"
        );
    }
}
