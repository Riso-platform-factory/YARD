use gpui::{
    AnyView, App, AppContext, Bounds, Context, IntoElement, Pixels, Render, Styled, TestAppContext,
    VisualTestContext, Window, div, px, size,
};
use yard_shell::{Bar, Bars, End, Extension, Item, Side};
use yard_ui::IconName;

struct FixedView;

impl Render for FixedView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(32.)).h(px(16.)).flex_none()
    }
}

fn fixed_view(_: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|_| FixedView).into()
}

fn draw(window: gpui::AnyWindowHandle, cx: &mut TestAppContext) {
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn item_size(visual: &mut VisualTestContext, selector: &'static str) -> Option<[f32; 2]> {
    let bounds: Bounds<Pixels> = visual.debug_bounds(selector)?;
    Some([f32::from(bounds.size.width), f32::from(bounds.size.height)])
}

#[gpui::test]
fn bar_item_bounds_across_bars_contents_and_densities(cx: &mut TestAppContext) {
    let mut recorded = Vec::new();
    for (density, expected_s4) in [("default", 4.), ("compact", 2.)] {
        let mut app = cx.new_app();
        let home = tempfile::tempdir().unwrap();
        let settings_path = home.path().join("settings.json");
        let settings = serde_json::json!({
            "theme": { "ui_density": density, "ui_font_size": 16., "mode": "dark" }
        });
        std::fs::write(&settings_path, settings.to_string()).unwrap();

        app.update(|cx| {
            yard_ui::init(cx);
            yard_settings::init(cx);
            yard_settings::load(cx, settings_path);
            yard_ui::apply_theme_setting(cx);
            yard_shell::configure_bars(cx, Bars::default());
        });

        app.update(|cx| {
            let ext = Extension::new(cx, "probe").unwrap();
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.register(cx, "probe.card", &[], |_, _, _, cx| {
                cx.new(|_| gpui::Empty).into()
            });
            ext.place(cx, "card", "probe.card", "tabs", "children");

            let bars = [
                ("title", Bar::Title(Side::Left)),
                ("status", Bar::Status(Side::Left)),
                ("activity", Bar::Activity(End::Top)),
                ("tabs", Bar::tabs("tabs")),
            ];
            for (bar_name, bar) in bars {
                let is_activity = matches!(bar, Bar::Activity(_));
                ext.register_item(
                    cx,
                    Item::new(format!("{bar_name}-icon"))
                        .at(bar.clone())
                        .icon(IconName::Check.into())
                        .order(0),
                );
                ext.register_item(
                    cx,
                    Item::new(format!("{bar_name}-text"))
                        .at(bar.clone())
                        .text("Item")
                        .order(1),
                );
                ext.register_item(
                    cx,
                    Item::new(format!("{bar_name}-both"))
                        .at(bar.clone())
                        .icon(IconName::Check.into())
                        .text("Item")
                        .order(2),
                );
                let view_item = Item::new(format!("{bar_name}-view"))
                    .at(bar)
                    .tooltip("View")
                    .view(fixed_view)
                    .order(3);
                let view_item = if is_activity {
                    view_item.icon(IconName::Check.into())
                } else {
                    view_item
                };
                ext.register_item(cx, view_item);
            }
        });

        let open =
            app.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        app.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(open.await);
            })
            .detach();
        });
        app.run_until_parked();
        let window: gpui::AnyWindowHandle = slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
            .into();
        app.simulate_window_resize(window, size(px(1200.), px(900.)));
        draw(window, &mut app);
        let mut visual = VisualTestContext::from_window(window, &app);

        let s4 = visual.update(|window, cx| f32::from(yard_ui::Space::S4.px(window, cx)));
        assert_eq!(s4, expected_s4, "{density}: Space::S4 at 16px font");

        let get = |visual: &mut VisualTestContext, selector: &'static str| {
            item_size(visual, selector).unwrap_or_else(|| panic!("{density}: missing {selector}"))
        };
        let title_icon = get(&mut visual, "yard-item-title-icon");
        let title_text = get(&mut visual, "yard-item-title-text");
        let title_both = get(&mut visual, "yard-item-title-both");
        let title_view = get(&mut visual, "yard-item-title-view");
        let status_icon = get(&mut visual, "yard-item-status-icon");
        let status_text = get(&mut visual, "yard-item-status-text");
        let status_both = get(&mut visual, "yard-item-status-both");
        let status_view = get(&mut visual, "yard-item-status-view");
        let activity_icon = get(&mut visual, "yard-item-activity-icon");
        let activity_text = item_size(&mut visual, "yard-item-activity-text");
        let activity_both = get(&mut visual, "yard-item-activity-both");
        let activity_view = get(&mut visual, "yard-item-activity-view");
        let tabs_icon = get(&mut visual, "yard-item-tabs-icon");
        let tabs_text = get(&mut visual, "yard-item-tabs-text");
        let tabs_both = get(&mut visual, "yard-item-tabs-both");
        let tabs_view = get(&mut visual, "yard-item-tabs-view");

        // Window bars and Activity Bar keep 1.5rem height, 0.375rem horizontal
        // padding, 0.25rem gap, and 1rem icons across default and compact density.
        let label_w = title_text[0] - 12.;
        assert!(label_w > 0., "{density}: label width must be positive");
        for (name, actual, expected) in [
            ("title-icon", title_icon, [24., 24.]),
            ("title-text", title_text, [label_w + 12., 24.]),
            ("title-both", title_both, [label_w + 32., 24.]),
            ("title-view", title_view, [44., 24.]),
            ("status-icon", status_icon, [24., 24.]),
            ("status-text", status_text, [label_w + 12., 24.]),
            ("status-both", status_both, [label_w + 32., 24.]),
            ("status-view", status_view, [44., 24.]),
            ("activity-icon", activity_icon, [24., 24.]),
            ("activity-both", activity_both, [24., 24.]),
            ("activity-view", activity_view, [24., 24.]),
            ("tabs-icon", tabs_icon, [14. + 2. * s4, 22.]),
            ("tabs-text", tabs_text, [label_w + 2. * s4, 22.]),
            ("tabs-both", tabs_both, [label_w + 14. + 3. * s4, 22.]),
            ("tabs-view", tabs_view, [32. + 2. * s4, 22.]),
        ] {
            assert_eq!(actual, expected, "{density} {name}");
        }
        assert_eq!(
            activity_text, None,
            "{density}: Activity Bar refuses text-only items"
        );
        recorded.push((
            density,
            tabs_icon[0],
            tabs_text[0],
            tabs_both[0],
            tabs_view[0],
        ));
    }
    assert_eq!(recorded.len(), 2);
}
