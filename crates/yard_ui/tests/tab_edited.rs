#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;

#[path = "support/forced_colors.rs"]
mod scene_support;

use gpui::{
    Bounds, Hsla, IntoElement, ParentElement, Pixels, Role, SharedString, Styled, TestAppContext,
    VisualTestContext, point, px, size,
};
use scene_support::{
    CUSTOM, PaintedQuad, RoleSlot, SceneHarness, hsla_bytes, probe_box, role_bytes,
};
use std::fs;
use yard_ui::{IconName, Tab, TabBar, h_flex, v_flex};

fn draw_a_frame(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
}

fn set_density(cx: &mut VisualTestContext, density: &str) {
    let path = std::env::temp_dir().join(format!(
        "yard-tab-edited-{}-{density}.json",
        std::process::id()
    ));
    let settings = serde_json::json!({
        "theme": { "ui_density": density, "ui_font_size": 16.0, "mode": "dark" }
    });
    fs::write(&path, settings.to_string()).unwrap();
    cx.update(|window, cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, path.clone());
        yard_ui::apply_theme_setting(cx);
        window.set_rem_size(px(16.));
    });
    let _ = fs::remove_file(&path);
}

fn set_scene_density(harness: &mut SceneHarness, density: &str) {
    let task = harness.update_window(|_, cx| {
        yard_settings::write_value(cx, "theme", "ui_density", serde_json::json!(density))
    });
    harness.cx.update(|cx| {
        cx.spawn(async move |_| {
            let _ = task.await;
        })
        .detach();
    });
    harness.cx.run_until_parked();
    harness.update_window(|window, _| window.set_rem_size(px(16.)));
}

fn find_edited_dots(
    scene: &scene_support::SceneSnapshot,
    region: Bounds<Pixels>,
) -> Vec<&PaintedQuad> {
    scene
        .quads_in(region)
        .into_iter()
        .filter(|q| {
            let w = q.bounds.size.width;
            let h = q.bounds.size.height;
            (w - px(6.)).abs() <= px(0.5)
                && (h - px(6.)).abs() <= px(0.5)
                && q.solid_bg().is_some()
                && q.corner_radii.iter().all(|&r| r >= 2.5)
        })
        .collect()
}

fn glyph_union_in(scene: &scene_support::SceneSnapshot, region: Bounds<Pixels>) -> Bounds<Pixels> {
    let glyphs = scene.glyphs_in(region);
    assert!(!glyphs.is_empty(), "expected text glyphs inside {region:?}");
    let mut left = glyphs[0].bounds.left();
    let mut top = glyphs[0].bounds.top();
    let mut right = glyphs[0].bounds.right();
    let mut bottom = glyphs[0].bounds.bottom();
    for g in &glyphs[1..] {
        left = left.min(g.bounds.left());
        top = top.min(g.bounds.top());
        right = right.max(g.bounds.right());
        bottom = bottom.max(g.bounds.bottom());
    }
    Bounds::from_corners(point(left, top), point(right, bottom))
}

fn relative(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::new(
        point(
            inner.origin.x - outer.origin.x,
            inner.origin.y - outer.origin.y,
        ),
        inner.size,
    )
}

fn accent_icon_color(harness: &mut SceneHarness) -> Hsla {
    harness.update_window(|_, cx| {
        yard_ui::color("icon_accent", cx).expect("icon_accent color token must exist")
    })
}

fn a11y_tab_named<'a>(
    nodes: &'a [(gpui::accesskit::NodeId, gpui::accesskit::Node)],
    label: &str,
) -> &'a gpui::accesskit::Node {
    nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Tab && node.label() == Some(label))
        .map(|(_, node)| node)
        .unwrap_or_else(|| panic!("missing Role::Tab named {label:?}"))
}

#[gpui::test]
fn dot_appears_only_when_edited(cx: &mut TestAppContext) {
    struct Fixture;

    impl gpui::Render for Fixture {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            v_flex()
                .size_full()
                .items_start()
                .child(TabBar::new("edited-bar").tabs(vec![
                        Tab::new("plain", "Plain"),
                        Tab::new("clean", "Clean").edited(false),
                        Tab::new("dirty", "Dirty").edited(true),
                        Tab::new("dirty-selected", "Selected")
                            .selected(true)
                            .edited(true),
                        Tab::new("dirty-closable", "Closable")
                            .edited(true)
                            .on_close(|_, _| {}),
                    ]))
                .child(
                    h_flex()
                        .child(Tab::new("standalone-clean", "SClean").edited(false))
                        .child(Tab::new("standalone-dirty", "SDirty").edited(true)),
                )
        }
    }

    cx.update(yard_ui::init);
    let window = cx.open_window(size(px(800.), px(240.)), |_, _| Fixture);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    draw_a_frame(&mut visual);

    for absent in [
        "tab-edited:plain",
        "tab-edited:clean",
        "tab-edited:standalone-clean",
    ] {
        assert!(
            visual.debug_bounds(absent).is_none(),
            "unedited tab must not draw {absent}"
        );
    }

    for (id, tab_sel, dot_sel) in [
        ("dirty", "TAB-dirty", "tab-edited:dirty"),
        (
            "dirty-selected",
            "TAB-dirty-selected",
            "tab-edited:dirty-selected",
        ),
        (
            "dirty-closable",
            "TAB-dirty-closable",
            "tab-edited:dirty-closable",
        ),
        (
            "standalone-dirty",
            "TAB-standalone-dirty",
            "tab-edited:standalone-dirty",
        ),
    ] {
        let tab = visual
            .debug_bounds(tab_sel)
            .unwrap_or_else(|| panic!("missing tab bounds {tab_sel}"));
        let dot = visual
            .debug_bounds(dot_sel)
            .unwrap_or_else(|| panic!("edited tab {id} must draw {dot_sel}"));
        assert_eq!(
            dot.size,
            size(px(6.), px(6.)),
            "edited dot on {id} must be 6x6 px: {dot:?}"
        );
        assert!(
            tab.contains(&dot.center()),
            "edited dot on {id} must lie inside its tab: {dot:?} in {tab:?}"
        );
        assert!(
            dot.center().x < tab.center().x,
            "edited dot on {id} must sit at the start of the tab: {dot:?} in {tab:?}"
        );
    }
}

#[gpui::test]
fn dot_is_six_px_accent_color_and_stays_visible_on_selected_unselected_and_hovered_close(
    _: &mut TestAppContext,
) {
    let mut harness = SceneHarness::open("dark", size(px(800.), px(240.)), |bounds, _, _| {
        v_flex()
            .size_full()
            .items_start()
            .gap_2()
            .child(h_flex().child(probe_box(
                bounds,
                "unselected-clean",
                Tab::new("uc", "Alpha").edited(false),
            )))
            .child(h_flex().child(probe_box(
                bounds,
                "unselected-dirty",
                Tab::new("ud", "Alpha").edited(true),
            )))
            .child(h_flex().child(probe_box(
                bounds,
                "selected-dirty",
                Tab::new("sd", "Alpha").selected(true).edited(true),
            )))
            .child(
                h_flex().child(probe_box(
                    bounds,
                    "closable-dirty",
                    Tab::new("cd", "Alpha")
                        .icon(IconName::Info)
                        .edited(true)
                        .on_close(|_, _| {}),
                )),
            )
            .into_any_element()
    });

    let expected = hsla_bytes(accent_icon_color(&mut harness));
    let scene = harness.draw();

    let clean_box = harness.box_bounds("unselected-clean");
    assert!(
        find_edited_dots(&scene, clean_box).is_empty(),
        "unedited tab must not paint a 6 px dot"
    );

    for name in ["unselected-dirty", "selected-dirty", "closable-dirty"] {
        let tab_box = harness.box_bounds(name);
        let text_box = glyph_union_in(&scene, tab_box);
        let dots = find_edited_dots(&scene, tab_box);
        assert_eq!(
            dots.len(),
            1,
            "edited tab {name} must paint exactly one 6 px dot, got {dots:?}"
        );
        let dot = dots[0];
        assert_eq!(
            hsla_bytes(dot.solid_bg().unwrap()),
            expected,
            "edited dot on {name} must use icon_accent"
        );
        assert!(
            dot.bounds.left() >= tab_box.left() && dot.bounds.right() <= text_box.left(),
            "edited dot on {name} must sit in the leading padding before the label: dot={:?} text={text_box:?} tab={tab_box:?}",
            dot.bounds
        );
    }

    // Hover the closable edited tab to reveal the close button, then hover the close button.
    let closable_box = harness.box_bounds("closable-dirty");
    let hovered = harness.hover_point(closable_box.center());
    let icons = hovered.icons_in(closable_box);
    assert!(
        icons.len() >= 2,
        "hovering a closable tab with an icon must show both the icon and the close button: {icons:?}"
    );
    let close_icon = icons
        .iter()
        .max_by(|a, b| {
            a.bounds
                .center()
                .x
                .partial_cmp(&b.bounds.center().x)
                .unwrap()
        })
        .unwrap();
    let over_close = harness.hover_point(close_icon.bounds.center());
    let close_dots = find_edited_dots(&over_close, closable_box);
    assert_eq!(
        close_dots.len(),
        1,
        "edited dot must stay visible while the close button is hovered"
    );
    assert_eq!(
        hsla_bytes(close_dots[0].solid_bg().unwrap()),
        expected,
        "edited dot must keep icon_accent while the close button is hovered"
    );
}

#[gpui::test]
fn width_and_bounds_of_text_icon_and_close_are_equal_with_and_without_dot_at_all_densities(
    cx: &mut TestAppContext,
) {
    // Compare both via debug bounds (tab, icon, close) and via painted scene bounds (text, icons).
    for density in ["compact", "default", "comfortable"] {
        struct BoundsFixture;

        impl gpui::Render for BoundsFixture {
            fn render(
                &mut self,
                _: &mut gpui::Window,
                _: &mut gpui::Context<Self>,
            ) -> impl IntoElement {
                v_flex()
                    .size_full()
                    .items_start()
                    .child(
                        h_flex()
                            .child(Tab::new("plain-c", "Alpha").edited(false))
                            .child(Tab::new("plain-d", "Alpha").edited(true)),
                    )
                    .child(
                        h_flex()
                            .child(Tab::new("sel-c", "Alpha").selected(true).edited(false))
                            .child(Tab::new("sel-d", "Alpha").selected(true).edited(true)),
                    )
                    .child(
                        h_flex()
                            .child(
                                Tab::new("full-c", "Alpha")
                                    .icon(IconName::Info)
                                    .on_close(|_, _| {})
                                    .edited(false),
                            )
                            .child(
                                Tab::new("full-d", "Alpha")
                                    .icon(IconName::Info)
                                    .on_close(|_, _| {})
                                    .edited(true),
                            ),
                    )
            }
        }

        let mut app = cx.new_app();
        app.update(yard_ui::init);
        let window = app.open_window(size(px(800.), px(240.)), |_, _| BoundsFixture);
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        set_density(&mut visual, density);
        draw_a_frame(&mut visual);

        for (clean_tab, dirty_tab) in [
            ("TAB-plain-c", "TAB-plain-d"),
            ("TAB-sel-c", "TAB-sel-d"),
            ("TAB-full-c", "TAB-full-d"),
        ] {
            let clean = visual.debug_bounds(clean_tab).unwrap();
            let dirty = visual.debug_bounds(dirty_tab).unwrap();
            assert_eq!(
                clean.size.width, dirty.size.width,
                "{density}: tab width must not change for {clean_tab} vs {dirty_tab}"
            );
        }

        let clean_tab = visual.debug_bounds("TAB-full-c").unwrap();
        let dirty_tab = visual.debug_bounds("TAB-full-d").unwrap();
        let clean_icon = relative(visual.debug_bounds("ICON-full-c").unwrap(), clean_tab);
        let dirty_icon = relative(visual.debug_bounds("ICON-full-d").unwrap(), dirty_tab);
        assert_eq!(
            clean_icon, dirty_icon,
            "{density}: icon bounds must not shift when edited"
        );
        let clean_close = relative(visual.debug_bounds("CLOSE-full-c").unwrap(), clean_tab);
        let dirty_close = relative(visual.debug_bounds("CLOSE-full-d").unwrap(), dirty_tab);
        assert_eq!(
            clean_close, dirty_close,
            "{density}: close button bounds must not shift when edited"
        );

        let mut harness = SceneHarness::open("dark", size(px(800.), px(240.)), |bounds, _, _| {
            let row = |clean_box, dirty_box, selected, closable, icon| {
                let make = |id: &'static str, edited: bool| {
                    let mut tab = Tab::new(id, "Alpha").selected(selected).edited(edited);
                    if icon {
                        tab = tab.icon(IconName::Info);
                    }
                    if closable {
                        tab = tab.on_close(|_, _| {});
                    }
                    tab
                };
                h_flex()
                    .child(probe_box(bounds, clean_box, make(clean_box, false)))
                    .child(probe_box(bounds, dirty_box, make(dirty_box, true)))
            };
            v_flex()
                .size_full()
                .items_start()
                .child(row("p-c", "p-d", false, false, false))
                .child(row("s-c", "s-d", true, false, false))
                .child(row("f-c", "f-d", false, true, true))
                .into_any_element()
        });
        set_scene_density(&mut harness, density);
        let scene = harness.draw();

        for (clean_name, dirty_name) in [("p-c", "p-d"), ("s-c", "s-d"), ("f-c", "f-d")] {
            let cb = harness.box_bounds(clean_name);
            let db = harness.box_bounds(dirty_name);
            assert_eq!(
                cb.size.width, db.size.width,
                "{density}: scene tab width must match for {clean_name} vs {dirty_name}"
            );
            let clean_text = relative(glyph_union_in(&scene, cb), cb);
            let dirty_text = relative(glyph_union_in(&scene, db), db);
            assert_eq!(
                clean_text, dirty_text,
                "{density}: text bounds must match for {clean_name} vs {dirty_name}"
            );
        }
    }
}

#[gpui::test]
fn accessible_name_stays_and_description_says_edited_in_en_and_vi(cx: &mut TestAppContext) {
    struct Fixture;

    impl gpui::Render for Fixture {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            TabBar::new("a11y-bar").tabs(vec![
                Tab::new("clean", "Notes").edited(false),
                Tab::new("dirty", "Draft").edited(true),
                Tab::new("dirty-selected", "Report")
                    .selected(true)
                    .edited(true),
            ])
        }
    }

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    });
    let window = cx.open_window(size(px(800.), px(200.)), |_, _| Fixture);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    let tree = a11y::draw_tree(&mut visual);
    let clean = a11y_tab_named(&tree.nodes, "Notes");
    assert_eq!(clean.description(), None, "clean tab has no description");
    let dirty = a11y_tab_named(&tree.nodes, "Draft");
    assert_eq!(dirty.label(), Some("Draft"));
    assert_eq!(dirty.description(), Some("Edited"));
    let selected = a11y_tab_named(&tree.nodes, "Report");
    assert_eq!(selected.label(), Some("Report"));
    assert_eq!(selected.is_selected(), Some(true));
    assert_eq!(selected.description(), Some("Edited"));

    visual.update(|_, cx| yard_i18n::set_system_locale_for_tests(cx, Some("vi")));
    let tree = a11y::draw_tree(&mut visual);
    let dirty_vi = a11y_tab_named(&tree.nodes, "Draft");
    assert_eq!(dirty_vi.label(), Some("Draft"));
    assert_eq!(dirty_vi.description(), Some("Chưa lưu"));
}

#[gpui::test]
fn clean_tabs_keep_accessible_name_and_have_no_description(cx: &mut TestAppContext) {
    struct Fixture;

    impl gpui::Render for Fixture {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            TabBar::new("clean-bar").tabs(vec![
                Tab::new("a", "Alpha"),
                Tab::new("b", "Bravo").selected(true).on_close(|_, _| {}),
                Tab::new("c", "Charlie").edited(false),
            ])
        }
    }

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    });
    let window = cx.open_window(size(px(800.), px(200.)), |_, _| Fixture);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let tree = a11y::draw_tree(&mut visual);
    for label in ["Alpha", "Bravo", "Charlie"] {
        let tab = a11y_tab_named(&tree.nodes, label);
        assert_eq!(
            tab.description(),
            None,
            "{label} should have no description"
        );
    }
}

#[gpui::test]
fn edited_dot_in_forced_colors_uses_tab_text_color(_: &mut TestAppContext) {
    let mut harness =
        SceneHarness::open_forced(CUSTOM, size(px(800.), px(200.)), |bounds, _, _| {
            v_flex()
                .size_full()
                .items_start()
                .gap_2()
                .child(h_flex().child(probe_box(
                    bounds,
                    "fc-clean",
                    Tab::new("fc-c", "Clean").edited(false),
                )))
                .child(h_flex().child(probe_box(
                    bounds,
                    "fc-dirty",
                    Tab::new("fc-d", "Dirty").edited(true),
                )))
                .child(h_flex().child(probe_box(
                    bounds,
                    "fc-selected-dirty",
                    Tab::new("fc-sd", "Selected").selected(true).edited(true),
                )))
                .into_any_element()
        });

    let scene = harness.draw();
    let window_text = role_bytes(CUSTOM, RoleSlot::WindowText);
    let highlight_text = role_bytes(CUSTOM, RoleSlot::HighlightText);
    assert!(
        find_edited_dots(&scene, harness.box_bounds("fc-clean")).is_empty(),
        "clean tab draws no dot in forced colors"
    );
    for (name, expected, role_name) in [
        ("fc-dirty", window_text, "WindowText"),
        ("fc-selected-dirty", highlight_text, "HighlightText"),
    ] {
        let dots = find_edited_dots(&scene, harness.box_bounds(name));
        assert_eq!(
            dots.len(),
            1,
            "{name} must draw a 6 px dot in forced colors, got {dots:?}"
        );
        assert_eq!(
            hsla_bytes(dots[0].solid_bg().unwrap()),
            expected,
            "{name} dot in forced colors must take the tab text color ({role_name})"
        );
    }
}

#[gpui::test]
fn caller_description_is_kept_alongside_edited_description(cx: &mut TestAppContext) {
    struct Fixture;

    impl gpui::Render for Fixture {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            TabBar::new("desc-bar").tabs(vec![
                Tab::new("req-clean", "CleanRequired")
                    .field_accessibility(Some("Required".into()), false)
                    .edited(false),
                Tab::new("req-dirty", "DirtyRequired")
                    .field_accessibility(Some("Required".into()), false)
                    .edited(true),
                Tab::new("plain-dirty", "PlainDirty").edited(true),
            ])
        }
    }

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    });
    let window = cx.open_window(size(px(800.), px(200.)), |_, _| Fixture);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    let tree = a11y::draw_tree(&mut visual);
    let clean_req = a11y_tab_named(&tree.nodes, "CleanRequired");
    assert_eq!(clean_req.description(), Some("Required"));
    let dirty_req = a11y_tab_named(&tree.nodes, "DirtyRequired");
    assert_eq!(dirty_req.description(), Some("Required, Edited"));
    let plain_dirty = a11y_tab_named(&tree.nodes, "PlainDirty");
    assert_eq!(plain_dirty.description(), Some("Edited"));
}

#[gpui::test]
fn tab_edited_accepts_shared_string_id_in_bar(cx: &mut TestAppContext) {
    struct Fixture;

    impl gpui::Render for Fixture {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            let id = SharedString::from("note.md");
            TabBar::new("shared-bar").tabs(vec![Tab::new(id, "note.md").edited(true)])
        }
    }

    cx.update(yard_ui::init);
    let window = cx.open_window(size(px(640.), px(160.)), |_, _| Fixture);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    draw_a_frame(&mut visual);
    assert!(
        visual.debug_bounds("tab-edited:note.md").is_some(),
        "edited tab must expose tab-edited:<tab id>"
    );
}
