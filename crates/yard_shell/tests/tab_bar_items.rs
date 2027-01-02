//! Acceptance tests for #82 `tabs-trailing-actions`: bar items at the end of a `yard.tabs` bar.

#[allow(dead_code)]
#[path = "../../yard_ui/tests/support/a11y.rs"]
mod a11y;

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, DismissEvent, EventEmitter, FocusHandle,
    Focusable, Global, InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Point,
    Render, Role, ScrollDelta, ScrollEvent, SharedString, Styled, TestAppContext,
    VisualTestContext, WeakEntity, Window, div, point, px, size,
};
use std::{cell::Cell, rc::Rc};
use yard_shell::{Bar, Bars, Click, Extension, Item, ItemTabs, Items, Side, Slots};
use yard_test::press_key;
use yard_ui::{Button, IconName, v_flex};

gpui::actions!(
    probe,
    [HostAction, WindowAction, FirstAct, SecondAct, PlainAct]
);

type A11yNodes = Vec<(gpui::accesskit::NodeId, gpui::accesskit::Node)>;
type ActionCounter = Rc<Cell<usize>>;

#[derive(Default)]
struct PopupStats {
    created: usize,
    dropped: usize,
    last: Option<WeakEntity<PopupPanel>>,
}

impl Global for PopupStats {}

struct PopupPanel {
    focus: FocusHandle,
    width: f32,
    height: f32,
}

impl Focusable for PopupPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<DismissEvent> for PopupPanel {}

impl Render for PopupPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("tab-popup-panel")
            .w(px(self.width))
            .h(px(self.height))
            .flex_shrink_0()
            .track_focus(&self.focus)
    }
}

struct Card {
    node: String,
    focus: FocusHandle,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        div()
            .id(node.clone())
            .debug_selector(move || format!("CARD-{node}"))
            .track_focus(&self.focus)
            .size_full()
    }
}

struct ButtonCard {
    node: String,
    clicks: ActionCounter,
}

impl Render for ButtonCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        let clicks = self.clicks.clone();
        v_flex()
            .debug_selector(move || format!("CARD-{node}"))
            .size_full()
            .p_2()
            .child(
                Button::new(format!("body-btn-{}", self.node), "Body button").on_click(
                    move |_, _| {
                        clicks.set(clicks.get() + 1);
                    },
                ),
            )
    }
}

struct ActionHost {
    slots: Slots,
    hits: ActionCounter,
}

impl Render for ActionHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let hits = self.hits.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .on_action(move |_: &HostAction, _, _| {
                hits.set(hits.get() + 1);
            })
            .children(
                self.slots
                    .views("body")
                    .into_iter()
                    .map(|view| div().flex_1().min_h_0().size_full().child(view)),
            )
    }
}

struct Names {
    names: Vec<SharedString>,
    new_calls: ActionCounter,
}

impl Items for Names {
    fn items(&self) -> Vec<SharedString> {
        self.names.clone()
    }
}

impl ItemTabs for Names {
    fn close_item(&mut self, key: &SharedString, _: &mut Window, cx: &mut Context<Self>) {
        self.names.retain(|name| name != key);
        cx.notify();
    }

    fn new_item(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.new_calls.set(self.new_calls.get() + 1);
    }
}

struct Keys(Vec<SharedString>);

impl Items for Keys {
    fn items(&self) -> Vec<SharedString> {
        self.0.clone()
    }
}

fn draw(window: AnyWindowHandle, cx: &mut TestAppContext) {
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

fn open_shell(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
    setup: impl FnOnce(&mut App, &Extension),
) -> (Extension, AnyWindowHandle, VisualTestContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::configure_bars(cx, Bars::default());
    });
    let ext = cx.update(|cx| {
        let ext = Extension::new(cx, "probe").unwrap();
        ext.register(cx, "probe.card", &[], |node, _, window, cx| {
            let id = node.to_string();
            let focus = yard_shell::focus_handle(window, cx, &id)
                .unwrap()
                .tab_index(0)
                .tab_stop(true);
            cx.new(|_| Card { node: id, focus }).into()
        });
        setup(cx, &ext);
        ext
    });
    let task =
        cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window: AnyWindowHandle = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap()
        .into();
    cx.simulate_window_resize(window, size(px(width), px(height)));
    draw(window, cx);
    let visual = VisualTestContext::from_window(window, cx);
    (ext, window, visual)
}

fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector}"))
}

fn absent(visual: &mut VisualTestContext, selectors: &[&'static str]) {
    for &selector in selectors {
        assert!(
            visual.debug_bounds(selector).is_none(),
            "{selector} must be absent"
        );
    }
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let at = bounds(visual, selector).center();
    visual.simulate_click(at, Default::default());
    visual.run_until_parked();
}

fn assert_inside(outer: Bounds<Pixels>, inner: Bounds<Pixels>, label: &str) {
    assert!(
        inner.left() >= outer.left() - px(1.)
            && inner.top() >= outer.top() - px(1.)
            && inner.right() <= outer.right() + px(1.)
            && inner.bottom() <= outer.bottom() + px(2.),
        "{label}: {inner:?} is not inside {outer:?}"
    );
}

fn near(actual: Pixels, expected: Pixels, label: &str) {
    assert!(
        (actual - expected).abs() <= px(1.5),
        "{label}: {actual:?} vs {expected:?}"
    );
}

fn tab_bar_rect(visual: &mut VisualTestContext, node: &str) -> Bounds<Pixels> {
    visual.update(|window, cx| {
        let tabs = yard_shell::node_bounds(window, cx, node)
            .unwrap_or_else(|| panic!("missing node bounds for {node}"));
        let height = yard_ui::tab_bar_height(cx);
        Bounds::new(tabs.origin, size(tabs.size.width, height))
    })
}

fn popup_item(id: &'static str, bar: Bar, width: f32, height: f32) -> Item {
    Item::new(id)
        .at(bar)
        .icon(IconName::Check.into())
        .tooltip(id)
        .on_click(Click::popup(move |_, cx| {
            let focus = cx.focus_handle().tab_index(0).tab_stop(true);
            let entity = cx.new(|cx| {
                cx.on_release(|_, cx| cx.default_global::<PopupStats>().dropped += 1)
                    .detach();
                PopupPanel {
                    focus,
                    width,
                    height,
                }
            });
            let stats = cx.default_global::<PopupStats>();
            stats.created += 1;
            stats.last = Some(entity.downgrade());
            entity.into()
        }))
}

fn popup_counts(cx: &TestAppContext) -> (usize, usize) {
    cx.read(|cx| {
        cx.try_global::<PopupStats>()
            .map_or((0, 0), |stats| (stats.created, stats.dropped))
    })
}

fn focused(visual: &mut VisualTestContext) -> Option<FocusHandle> {
    visual.update(|window, cx| window.focused(cx))
}

fn a11y_nodes(visual: &mut VisualTestContext) -> A11yNodes {
    a11y::draw_tree(visual).nodes
}

fn find_a11y_button<'a>(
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

fn has_focus_ring_on(visual: &mut VisualTestContext, selector: &'static str) -> bool {
    let target = bounds(visual, selector);
    visual.update(|window, cx| {
        let color = yard_ui::palette(cx).border_focused;
        let scale = window.scale_factor();
        window.painted_quads().iter().any(|quad| {
            let bordered = quad.border_widths.top.as_f32() > 0.
                || quad.border_widths.right.as_f32() > 0.
                || quad.border_widths.bottom.as_f32() > 0.
                || quad.border_widths.left.as_f32() > 0.;
            if quad.border_color != color || !bordered {
                return false;
            }
            let ring = quad.bounds.map(|edge| px(edge.as_f32() / scale));
            (f32::from(ring.left() - target.left())).abs() <= 4.
                && (f32::from(ring.right() - target.right())).abs() <= 4.
                && (f32::from(ring.top() - target.top())).abs() <= 4.
                && (f32::from(ring.bottom() - target.bottom())).abs() <= 4.
        })
    })
}

#[gpui::test]
fn item_draws_inside_tabs_bar_right_of_tabs_and_stays_put_when_tabs_overflow_and_scroll(
    cx: &mut TestAppContext,
) {
    // Part A: non-overflowing tabs alongside a sibling tabs container.
    let (_ext, _window, mut visual) = open_shell(cx, 900., 600., |cx, ext| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "tabs", "yard.tabs", "root", "children");
        ext.place(cx, "other", "yard.tabs", "root", "children");
        for node in ["a", "b", "c"] {
            ext.place(cx, node, "probe.card", "tabs", "children");
        }
        ext.place(cx, "d", "probe.card", "other", "children");
        let place = Bar::tabs("tabs");
        ext.register_item(cx, Item::new("pin").at(place.clone()).text("Pin"));
        ext.register_item(
            cx,
            Item::new("pin-icon")
                .at(place)
                .icon(IconName::Check.into())
                .order(1),
        );
    });
    let bar = tab_bar_rect(&mut visual, "tabs");
    let other_bar = tab_bar_rect(&mut visual, "other");
    let last_tab = bounds(&mut visual, "TAB-c");
    let drop_target = bounds(&mut visual, "TABBAR-tabs");
    let pin = bounds(&mut visual, "yard-item-pin");
    let pin_icon = bounds(&mut visual, "yard-item-pin-icon");

    assert_inside(bar, pin, "pin inside tabs bar");
    assert_inside(bar, pin_icon, "pin-icon inside tabs bar");
    assert!(
        pin.left() >= last_tab.right(),
        "item sits right of every tab: {pin:?} vs {last_tab:?}"
    );
    assert!(
        pin.left() >= drop_target.right(),
        "item sits outside the scrolling row: {pin:?} vs {drop_target:?}"
    );
    assert!(
        pin.right() <= pin_icon.left(),
        "items stay in order without overlap: {pin:?} vs {pin_icon:?}"
    );
    assert!(
        pin.right() <= other_bar.left(),
        "item does not bleed into sibling tabs bar: {pin:?} vs {other_bar:?}"
    );

    // Part B: 20 overflowing tabs in a 480px bar; scrolling leaves the item in place.
    let mut overflow_app = cx.new_app();
    let (_ext, window, mut visual) = open_shell(&mut overflow_app, 480., 360., |cx, ext| {
        ext.place_root(cx, "tabs", "yard.tabs");
        for index in 1..=20 {
            let node = format!("t{index:02}");
            ext.place(cx, &node, "probe.card", "tabs", "children");
        }
        ext.register_item(
            cx,
            Item::new("stay")
                .at(Bar::tabs("tabs"))
                .icon(IconName::Check.into())
                .text("Stay"),
        );
    });
    let bar = tab_bar_rect(&mut visual, "tabs");
    let stay_before = bounds(&mut visual, "yard-item-stay");
    let first_before = bounds(&mut visual, "TAB-t01");
    let last_before = bounds(&mut visual, "TAB-t20");

    assert!(
        last_before.right() > bar.right(),
        "20 tabs must overflow the 480px bar: {last_before:?} vs {bar:?}"
    );
    assert_inside(bar, stay_before, "stay item inside overflowing bar");
    assert!(
        stay_before.right() > bar.right() - px(80.) && stay_before.right() <= bar.right() + px(1.),
        "stay item sits at the bar's right end: {stay_before:?} in {bar:?}"
    );

    visual.simulate_event(ScrollEvent {
        position: first_before.center(),
        delta: ScrollDelta::Pixels(point(px(-120.), px(0.))),
        ..Default::default()
    });
    draw(window, &mut overflow_app);

    let first_after = bounds(&mut visual, "TAB-t01");
    let stay_after = bounds(&mut visual, "yard-item-stay");
    assert!(
        first_after.origin.x < first_before.origin.x,
        "tabs must scroll left: {first_after:?} vs {first_before:?}"
    );
    assert_eq!(
        stay_after, stay_before,
        "trailing item must stay put while tabs scroll"
    );
}

#[gpui::test]
fn item_tabs_places_plus_first_then_items_sorted_by_order_and_id(cx: &mut TestAppContext) {
    let new_calls = Rc::new(Cell::new(0));
    let calls_for_model = new_calls.clone();
    let (_ext, _window, mut visual) = open_shell(cx, 960., 600., move |cx, ext| {
        let model = cx.new(|_| Names {
            names: vec!["ada".into(), "bob".into(), "cy".into()],
            new_calls: calls_for_model,
        });
        ext.provide_window(cx, model);
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "tabs", "yard.tabs", "root", "children");
        ext.item_tabs::<Names>(cx, "tabs");
        ext.place(cx, "name", "probe.card", "tabs", "children");
        for (id, order) in [("late", 20), ("beta", 10), ("alpha", 10), ("early", -5)] {
            ext.register_item(
                cx,
                Item::new(id).at(Bar::tabs("tabs")).text(id).order(order),
            );
        }
    });

    let bar = tab_bar_rect(&mut visual, "tabs");
    let last_tab = bounds(&mut visual, "TAB-name@cy");
    let ordered = [
        "NEW-tabs",
        "yard-item-early",
        "yard-item-alpha",
        "yard-item-beta",
        "yard-item-late",
    ];
    let mut left_edge = last_tab.right();
    for selector in ordered {
        let rect = bounds(&mut visual, selector);
        assert_inside(bar, rect, selector);
        assert!(
            left_edge <= rect.left(),
            "{selector} must sit right of previous control ({left_edge:?}): {rect:?}"
        );
        left_edge = rect.right();
    }
    assert!(
        left_edge <= bar.right() + px(1.),
        "all end controls fit inside the bar: {left_edge:?} vs {:?}",
        bar.right()
    );
}

#[gpui::test]
fn icon_only_icon_plus_text_and_refused_items_follow_content_and_node_id_rules(
    cx: &mut TestAppContext,
) {
    let (_ext, _window, mut visual) = open_shell(cx, 960., 600., |cx, ext| {
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "a", "probe.card", "tabs", "children");

        ext.register_item(
            cx,
            Item::new("icon-only")
                .at(Bar::tabs("tabs"))
                .icon(IconName::Check.into())
                .tooltip("Check")
                .order(0),
        );
        ext.register_item(
            cx,
            Item::new("icon-and-text")
                .at(Bar::tabs("tabs"))
                .icon(IconName::Check.into())
                .text("Options")
                .order(1),
        );
        ext.register_item(
            cx,
            Item::new("text-only")
                .at(Bar::tabs("tabs"))
                .text("Text")
                .order(2),
        );
        // Refused items: neither icon nor text, blank text, and blank node ids.
        ext.register_item(
            cx,
            Item::new("neither")
                .at(Bar::tabs("tabs"))
                .tooltip("Tooltip alone"),
        );
        ext.register_item(
            cx,
            Item::new("blank-text").at(Bar::tabs("tabs")).text("  \t "),
        );
        ext.register_item(
            cx,
            Item::new("blank-node-empty")
                .at(Bar::tabs(""))
                .text("Empty node"),
        );
        ext.register_item(
            cx,
            Item::new("blank-node-spaces")
                .at(Bar::tabs("   \t "))
                .text("Blank node"),
        );

        // Duplicate item id from another extension is refused; first owner stays.
        let other = Extension::new(cx, "other").unwrap();
        other.register_item(
            cx,
            Item::new("icon-only")
                .at(Bar::tabs("tabs"))
                .text("Stolen wide text"),
        );
    });

    let bar = tab_bar_rect(&mut visual, "tabs");
    let icon_only = bounds(&mut visual, "yard-item-icon-only");
    let icon_and_text = bounds(&mut visual, "yard-item-icon-and-text");
    let text_only = bounds(&mut visual, "yard-item-text-only");

    for (label, rect) in [
        ("icon-only", icon_only),
        ("icon-and-text", icon_and_text),
        ("text-only", text_only),
    ] {
        assert_inside(bar, rect, label);
        assert!(
            rect.size.width > px(0.) && rect.size.height > px(0.),
            "{label} has non-zero bounds: {rect:?}"
        );
    }
    assert!(
        icon_and_text.size.width > icon_only.size.width,
        "icon-plus-text must be wider than icon-only (and duplicate owner did not replace icon-only): {icon_and_text:?} vs {icon_only:?}"
    );
    absent(
        &mut visual,
        &[
            "yard-item-neither",
            "yard-item-blank-text",
            "yard-item-blank-node-empty",
            "yard-item-blank-node-spaces",
        ],
    );
}

#[gpui::test]
fn missing_and_non_tabs_nodes_show_nothing_until_added_and_hide_or_remove_closes_popup(
    cx: &mut TestAppContext,
) {
    let (ext, window, mut visual) = open_shell(cx, 960., 600., |cx, ext| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "plain", "probe.card", "root", "children");
        ext.place(cx, "subrow", "yard.row", "root", "children");
        ext.place(cx, "leaf", "probe.card", "subrow", "children");

        ext.register_item(
            cx,
            popup_item("on-missing", Bar::tabs("future"), 160., 100.),
        );
        ext.register_item(
            cx,
            Item::new("on-card").at(Bar::tabs("plain")).text("On card"),
        );
        ext.register_item(
            cx,
            Item::new("on-row").at(Bar::tabs("subrow")).text("On row"),
        );
    });

    absent(
        &mut visual,
        &[
            "yard-item-on-missing",
            "yard-item-on-card",
            "yard-item-on-row",
        ],
    );

    // Placing the tabs node later makes the item appear inside its bar.
    window
        .update(cx, |_, window, cx| {
            ext.add(window, cx, "future", "yard.tabs", "root", "children");
            ext.add(window, cx, "c1", "probe.card", "future", "children");
        })
        .unwrap();
    draw(window, cx);

    let bar = tab_bar_rect(&mut visual, "future");
    let item = bounds(&mut visual, "yard-item-on-missing");
    assert_inside(bar, item, "item appears after tabs node is added");
    absent(&mut visual, &["yard-item-on-card", "yard-item-on-row"]);

    // Open its popup, then hide the tabs node: item hides and popup closes.
    click(&mut visual, "yard-item-on-missing");
    draw(window, cx);
    bounds(&mut visual, "yard-popup-on-missing");
    assert_eq!(popup_counts(cx), (1, 0));

    window
        .update(cx, |_, window, cx| {
            ext.set_hidden(window, cx, "future", true)
        })
        .unwrap();
    draw(window, cx);
    absent(
        &mut visual,
        &["yard-item-on-missing", "yard-popup-on-missing"],
    );
    assert_eq!(
        popup_counts(cx),
        (1, 1),
        "hiding the tabs node must close and drop its item's open popup"
    );

    // Showing the tabs node brings the item back.
    window
        .update(cx, |_, window, cx| {
            ext.set_hidden(window, cx, "future", false)
        })
        .unwrap();
    draw(window, cx);
    bounds(&mut visual, "yard-item-on-missing");

    // Open the popup again, then remove the tabs node: item hides and popup closes.
    click(&mut visual, "yard-item-on-missing");
    draw(window, cx);
    bounds(&mut visual, "yard-popup-on-missing");
    assert_eq!(popup_counts(cx), (2, 1));

    window
        .update(cx, |_, window, cx| ext.remove(window, cx, "future"))
        .unwrap();
    draw(window, cx);
    absent(
        &mut visual,
        &["yard-item-on-missing", "yard-popup-on-missing"],
    );
    assert_eq!(
        popup_counts(cx),
        (2, 2),
        "removing the tabs node must close and drop its item's open popup"
    );
}

#[gpui::test]
fn item_slot_copy_and_zoomed_tabs_node_keep_their_items(cx: &mut TestAppContext) {
    // Part A: item-slot copy id `<template>@<key>` targets only that copy.
    let (_ext, _window, mut visual) = open_shell(cx, 960., 600., |cx, ext| {
        let keys = cx.new(|_| Keys(vec!["alpha".into(), "beta".into()]));
        ext.provide_window(cx, keys);
        ext.place_root(cx, "root", "yard.row");
        ext.item_slot::<Keys>(cx, "root", "children");
        ext.place(cx, "group", "yard.tabs", "root", "children");
        ext.register_item(
            cx,
            Item::new("alpha-only")
                .at(Bar::tabs("group@alpha"))
                .text("Alpha"),
        );
        ext.register_item(
            cx,
            Item::new("template-only")
                .at(Bar::tabs("group"))
                .text("Template"),
        );
    });
    let alpha_bar = tab_bar_rect(&mut visual, "group@alpha");
    let beta_bar = tab_bar_rect(&mut visual, "group@beta");
    let item = bounds(&mut visual, "yard-item-alpha-only");
    assert_inside(alpha_bar, item, "item draws in group@alpha's bar");
    assert!(
        item.right() <= beta_bar.left() + px(1.),
        "item does not draw in group@beta: {item:?} vs {beta_bar:?}"
    );
    absent(&mut visual, &["yard-item-template-only"]);

    // Part B: zooming a tabs node keeps its tab bar and items shown.
    let mut zoom_app = cx.new_app();
    let (ext, window, mut visual) = open_shell(&mut zoom_app, 960., 600., |cx, ext| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "side", "probe.card", "root", "children");
        ext.place(cx, "tabs", "yard.tabs", "root", "children");
        ext.place(cx, "a", "probe.card", "tabs", "children");
        ext.place(cx, "b", "probe.card", "tabs", "children");
        ext.register_item(
            cx,
            Item::new("zoom-act").at(Bar::tabs("tabs")).text("Action"),
        );
    });
    window
        .update(&mut zoom_app, |_, window, cx| {
            ext.set_zoomed(window, cx, "tabs")
        })
        .unwrap();
    draw(window, &mut zoom_app);
    let bar = tab_bar_rect(&mut visual, "tabs");
    let item = bounds(&mut visual, "yard-item-zoom-act");
    assert_inside(bar, item, "zoomed tabs node keeps its trailing item");
    let margin = visual.update(|window, cx| yard_ui::Space::S8.px(window, cx));
    let expected_width = px(960.) - (margin + px(1.)) * 2.;
    assert_eq!(bar.size.width, expected_width);

    window
        .update(&mut zoom_app, |_, window, cx| ext.zoom_out(window, cx))
        .unwrap();
    draw(window, &mut zoom_app);
    let bar = tab_bar_rect(&mut visual, "tabs");
    let item = bounds(&mut visual, "yard-item-zoom-act");
    assert_inside(bar, item, "unzoomed tabs node keeps its trailing item");
}

#[gpui::test]
fn same_tabs_node_id_in_two_windows_shows_item_in_each(cx: &mut TestAppContext) {
    let (ext, first, mut one) = open_shell(cx, 900., 600., |cx, ext| {
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "a", "probe.card", "tabs", "children");
        ext.place(cx, "b", "probe.card", "tabs", "children");
        ext.register_item(
            cx,
            popup_item("shared", Bar::tabs("tabs"), 160., 100.).text("Short"),
        );
    });
    let task =
        cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let second: AnyWindowHandle = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap()
        .into();
    cx.simulate_window_resize(second, size(px(900.), px(600.)));
    draw(second, cx);
    let mut two = VisualTestContext::from_window(second, cx);

    let widths = [(first, &mut one), (second, &mut two)].map(|(win, visual)| {
        win.update(cx, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        let bar = tab_bar_rect(visual, "tabs");
        let item = bounds(visual, "yard-item-shared");
        assert_inside(bar, item, "shared item draws in window's tabs bar");
        assert!(item.left() >= bounds(visual, "TAB-b").right());
        item.size.width
    });

    // Opening the popup in window one stays local to window one.
    click(&mut one, "yard-item-shared");
    draw(first, cx);
    draw(second, cx);
    bounds(&mut one, "yard-popup-shared");
    absent(&mut two, &["yard-popup-shared"]);

    // Updating the item keeps the open popup and reaches both windows.
    cx.update(|cx| {
        ext.update_item(cx, "shared", |item| {
            item.text("Updated text across both windows")
        })
    });
    for ((win, visual), old_width) in [(first, &mut one), (second, &mut two)]
        .into_iter()
        .zip(widths)
    {
        draw(win, cx);
        if win == first {
            bounds(visual, "yard-popup-shared");
        } else {
            absent(visual, &["yard-popup-shared"]);
        }
        assert!(
            bounds(visual, "yard-item-shared").size.width > old_width,
            "updated text must widen the item in each window"
        );
    }

    // Hiding and showing reach both windows.
    for hidden in [true, false] {
        cx.update(|cx| ext.set_item_hidden(cx, "shared", hidden));
        for (win, visual) in [(first, &mut one), (second, &mut two)] {
            draw(win, cx);
            assert_eq!(
                visual.debug_bounds("yard-item-shared").is_none(),
                hidden,
                "hidden={hidden}"
            );
        }
    }
}

#[gpui::test]
fn update_item_changes_text_order_moves_between_bars_and_set_item_hidden_toggles(
    cx: &mut TestAppContext,
) {
    let (ext, window, mut visual) = open_shell(cx, 960., 600., |cx, ext| {
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "a", "probe.card", "tabs", "children");
        ext.place(cx, "b", "probe.card", "tabs", "children");
        ext.register_item(
            cx,
            Item::new("mover").at(Bar::tabs("tabs")).text("A").order(0),
        );
        ext.register_item(
            cx,
            Item::new("anchor")
                .at(Bar::tabs("tabs"))
                .text("Anchor")
                .order(10),
        );
    });

    let initial_mover = bounds(&mut visual, "yard-item-mover");
    let initial_anchor = bounds(&mut visual, "yard-item-anchor");
    assert!(
        initial_mover.right() <= initial_anchor.left(),
        "mover starts before anchor: {initial_mover:?} vs {initial_anchor:?}"
    );
    absent(&mut visual, &["yard-status-bar"]);

    // Update text and order: mover widens and moves after anchor.
    cx.update(|cx| ext.update_item(cx, "mover", |item| item.text("Much wider label").order(20)));
    draw(window, cx);
    let updated_mover = bounds(&mut visual, "yard-item-mover");
    let anchor = bounds(&mut visual, "yard-item-anchor");
    assert!(
        updated_mover.size.width > initial_mover.size.width,
        "text update widened mover: {updated_mover:?} vs {initial_mover:?}"
    );
    assert!(
        anchor.right() <= updated_mover.left(),
        "order update moved mover after anchor: {anchor:?} vs {updated_mover:?}"
    );

    // Move mover from the tabs bar to Status(Right).
    cx.update(|cx| ext.update_item(cx, "mover", |item| item.at(Bar::Status(Side::Right))));
    draw(window, cx);
    let status_right = bounds(&mut visual, "yard-status-right");
    let in_status = bounds(&mut visual, "yard-item-mover");
    assert_inside(status_right, in_status, "mover moved to status bar right");
    assert_inside(
        tab_bar_rect(&mut visual, "tabs"),
        bounds(&mut visual, "yard-item-anchor"),
        "anchor stays in tabs bar",
    );

    // Move mover back from Status(Right) to the tabs bar before anchor.
    cx.update(|cx| ext.update_item(cx, "mover", |item| item.at(Bar::tabs("tabs")).order(0)));
    draw(window, cx);
    absent(&mut visual, &["yard-status-bar"]);
    let back_in_tabs = bounds(&mut visual, "yard-item-mover");
    let anchor = bounds(&mut visual, "yard-item-anchor");
    assert_inside(
        tab_bar_rect(&mut visual, "tabs"),
        back_in_tabs,
        "mover returned to tabs bar",
    );
    assert!(
        back_in_tabs.right() <= anchor.left(),
        "mover returned ahead of anchor: {back_in_tabs:?} vs {anchor:?}"
    );

    // set_item_hidden hides and shows the item.
    cx.update(|cx| ext.set_item_hidden(cx, "mover", true));
    draw(window, cx);
    absent(&mut visual, &["yard-item-mover"]);
    bounds(&mut visual, "yard-item-anchor");

    cx.update(|cx| ext.set_item_hidden(cx, "mover", false));
    draw(window, cx);
    bounds(&mut visual, "yard-item-mover");

    // Updating to a blank tabs node id is refused and keeps the item in place.
    cx.update(|cx| ext.update_item(cx, "mover", |item| item.at(Bar::tabs("   "))));
    draw(window, cx);
    assert_inside(
        tab_bar_rect(&mut visual, "tabs"),
        bounds(&mut visual, "yard-item-mover"),
        "refused blank-node update keeps mover in tabs bar",
    );
}

#[gpui::test]
fn click_action_dispatches_to_tabs_ancestor_and_window_handler(cx: &mut TestAppContext) {
    let ancestor_hits = Rc::new(Cell::new(0));
    let window_hits = Rc::new(Cell::new(0));
    let host_hits = ancestor_hits.clone();
    let ext_hits = window_hits.clone();

    let (_ext, window, mut visual) = open_shell(cx, 960., 600., move |cx, ext| {
        ext.register(cx, "probe.host", &["body"], move |_, slots, _, cx| {
            let hits = host_hits.clone();
            cx.new(|_| ActionHost { slots, hits }).into()
        });
        ext.on_action(cx, move |_: &WindowAction, _, _| {
            ext_hits.set(ext_hits.get() + 1);
        });
        ext.place_root(cx, "host", "probe.host");
        ext.place(cx, "tabs", "yard.tabs", "host", "body");
        ext.place(cx, "a", "probe.card", "tabs", "children");
        ext.place(cx, "b", "probe.card", "tabs", "children");

        ext.register_item(
            cx,
            Item::new("to-ancestor")
                .at(Bar::tabs("tabs"))
                .text("Ancestor")
                .order(0)
                .on_click(Click::action(HostAction)),
        );
        ext.register_item(
            cx,
            Item::new("to-window")
                .at(Bar::tabs("tabs"))
                .text("Window")
                .order(1)
                .on_click(Click::action(WindowAction)),
        );
    });

    click(&mut visual, "yard-item-to-ancestor");
    draw(window, cx);
    assert_eq!(
        ancestor_hits.get(),
        1,
        "action dispatched from tabs item must reach a handler on an ancestor of the tabs node"
    );

    click(&mut visual, "yard-item-to-window");
    draw(window, cx);
    assert_eq!(
        window_hits.get(),
        1,
        "action dispatched from tabs item must reach the window/extension handler"
    );
}

#[gpui::test]
fn click_popup_aligns_right_edge_under_item_shares_one_popup_and_escape_returns_focus(
    cx: &mut TestAppContext,
) {
    let (_ext, window, mut visual) = open_shell(cx, 1000., 700., |cx, ext| {
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "a", "probe.card", "tabs", "children");
        ext.place(cx, "b", "probe.card", "tabs", "children");
        ext.register_item(cx, popup_item("tab-pop", Bar::tabs("tabs"), 180., 120.));
        ext.register_item(
            cx,
            popup_item("title-pop", Bar::Title(Side::Left), 180., 120.),
        );
    });

    // Click to open under the item with right edges lined up.
    click(&mut visual, "yard-item-tab-pop");
    draw(window, cx);
    let item = bounds(&mut visual, "yard-item-tab-pop");
    let panel = bounds(&mut visual, "yard-popup-tab-pop");
    near(panel.top(), item.bottom(), "popup opens under tab item");
    near(
        panel.right(),
        item.right(),
        "popup right edge aligns with tab item right edge",
    );
    let entity = cx.read(|cx| cx.global::<PopupStats>().last.clone().unwrap());
    let popup_focus = cx.read(|cx| entity.upgrade().unwrap().read(cx).focus.clone());
    assert_eq!(focused(&mut visual), Some(popup_focus));
    assert_eq!(popup_counts(cx), (1, 0));

    // Escape closes the popup, drops its view, and returns focus to the item.
    press_key(&mut visual, "escape");
    draw(window, cx);
    absent(&mut visual, &["yard-popup-tab-pop"]);
    assert_eq!(popup_counts(cx), (1, 1));
    assert!(entity.upgrade().is_none());
    let item_focus = focused(&mut visual).expect("focus returned to tab bar item");
    let card_focus =
        visual.update(|window, cx| yard_shell::node_focus_handle(window, cx, "a").unwrap());
    assert_ne!(item_focus, card_focus);

    // Reopening from the focused item with Enter and closing with Escape returns to the same handle.
    press_key(&mut visual, "enter");
    draw(window, cx);
    bounds(&mut visual, "yard-popup-tab-pop");
    assert_eq!(popup_counts(cx), (2, 1));
    press_key(&mut visual, "escape");
    draw(window, cx);
    absent(&mut visual, &["yard-popup-tab-pop"]);
    assert_eq!(focused(&mut visual), Some(item_focus.clone()));
    assert_eq!(popup_counts(cx), (2, 2));

    // One popup per window, shared with title bar items.
    click(&mut visual, "yard-item-tab-pop");
    draw(window, cx);
    bounds(&mut visual, "yard-popup-tab-pop");
    click(&mut visual, "yard-item-title-pop");
    draw(window, cx);
    absent(&mut visual, &["yard-popup-tab-pop"]);
    bounds(&mut visual, "yard-popup-title-pop");
    assert_eq!(popup_counts(cx), (4, 3));

    // Opening the tab bar popup closes the title bar popup.
    click(&mut visual, "yard-item-tab-pop");
    draw(window, cx);
    absent(&mut visual, &["yard-popup-title-pop"]);
    bounds(&mut visual, "yard-popup-tab-pop");
    assert_eq!(popup_counts(cx), (5, 4));

    // DismissEvent closes it and returns focus to the item.
    let entity = cx.read(|cx| cx.global::<PopupStats>().last.clone().unwrap());
    visual.update(|_, cx| {
        entity
            .upgrade()
            .unwrap()
            .update(cx, |_, cx| cx.emit(DismissEvent));
    });
    draw(window, cx);
    absent(&mut visual, &["yard-popup-tab-pop"]);
    assert_eq!(focused(&mut visual), Some(item_focus));
    assert_eq!(popup_counts(cx), (5, 5));

    // When there is no room below, the popup flips above the item and stays inside margins.
    let mut flip_app = cx.new_app();
    let (_ext, window, mut visual) = open_shell(&mut flip_app, 700., 360., |cx, ext| {
        ext.place_root_with_props(
            cx,
            "root",
            "yard.column",
            serde_json::json!({"shares": {"top": 3, "bottom_tabs": 1}}),
        );
        ext.place(cx, "top", "probe.card", "root", "children");
        ext.place(cx, "bottom_tabs", "yard.tabs", "root", "children");
        ext.place(cx, "bottom_a", "probe.card", "bottom_tabs", "children");
        ext.register_item(
            cx,
            popup_item("flip-pop", Bar::tabs("bottom_tabs"), 180., 160.),
        );
    });
    let item = bounds(&mut visual, "yard-item-flip-pop");
    let (viewport, margin) =
        visual.update(|window, _| (window.viewport_size(), window.rem_size() / 2.));
    assert!(
        item.bottom() + px(160.) > viewport.height - margin,
        "test requires no room below item: {item:?} in {viewport:?}"
    );
    assert!(
        item.top() - px(160.) >= margin,
        "test requires room above item: {item:?} in {viewport:?}"
    );
    click(&mut visual, "yard-item-flip-pop");
    draw(window, &mut flip_app);
    let panel = bounds(&mut visual, "yard-popup-flip-pop");
    near(
        panel.bottom(),
        item.top(),
        "popup flips above tab item when no room below",
    );
    near(
        panel.right(),
        item.right(),
        "flipped popup keeps right-edge alignment",
    );
    assert!(panel.top() >= margin - px(1.) && panel.bottom() <= viewport.height - margin + px(1.));
}

#[gpui::test]
fn tab_reaches_items_after_tabs_and_plus_and_enter_and_space_activate(cx: &mut TestAppContext) {
    let new_calls = Rc::new(Cell::new(0));
    let first_calls = Rc::new(Cell::new(0));
    let second_calls = Rc::new(Cell::new(0));
    let body_calls = Rc::new(Cell::new(0));

    let model_new = new_calls.clone();
    let on_first = first_calls.clone();
    let on_second = second_calls.clone();
    let on_body = body_calls.clone();

    let (_ext, window, mut visual) = open_shell(cx, 960., 600., move |cx, ext| {
        let model = cx.new(|_| Names {
            names: vec!["one".into(), "two".into()],
            new_calls: model_new,
        });
        ext.provide_window(cx, model);
        ext.register(cx, "probe.body_btn", &[], move |node, _, _, cx| {
            let clicks = on_body.clone();
            cx.new(|_| ButtonCard {
                node: node.to_string(),
                clicks,
            })
            .into()
        });
        ext.on_action(cx, move |_: &FirstAct, _, _| {
            on_first.set(on_first.get() + 1);
        });
        ext.on_action(cx, move |_: &SecondAct, _, _| {
            on_second.set(on_second.get() + 1);
        });

        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "tabs", "yard.tabs", "root", "children");
        ext.item_tabs::<Names>(cx, "tabs");
        ext.place(cx, "pane", "probe.body_btn", "tabs", "children");

        ext.register_item(
            cx,
            Item::new("tb-start")
                .at(Bar::Title(Side::Left))
                .text("Start"),
        );
        ext.register_item(
            cx,
            Item::new("first-act")
                .at(Bar::tabs("tabs"))
                .text("First")
                .order(0)
                .on_click(Click::action(FirstAct)),
        );
        ext.register_item(
            cx,
            Item::new("second-act")
                .at(Bar::tabs("tabs"))
                .icon(IconName::Check.into())
                .tooltip("Second")
                .order(1)
                .on_click(Click::action(SecondAct)),
        );
    });

    // Focus the title bar item just before the tabs bar in Tab order.
    click(&mut visual, "yard-item-tb-start");
    draw(window, cx);
    let mut visited = Vec::new();

    // 1. Tab -> selected tab (`TAB-pane@one`).
    press_key(&mut visual, "tab");
    draw(window, cx);
    assert!(
        has_focus_ring_on(&mut visual, "TAB-pane@one"),
        "first Tab stop in tabs bar must be the selected tab"
    );
    visited.push(focused(&mut visual).expect("selected tab focus"));

    // 2. Tab -> `+` new-item button (`NEW-tabs`).
    press_key(&mut visual, "tab");
    draw(window, cx);
    visited.push(focused(&mut visual).expect("new-item button focus"));
    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(
        new_calls.get(),
        1,
        "Tab stop after tabs must be the + button"
    );

    // 3. Tab -> first trailing item (`first-act`); enter and space both activate it.
    press_key(&mut visual, "tab");
    draw(window, cx);
    visited.push(focused(&mut visual).expect("first-act focus"));
    press_key(&mut visual, "enter");
    draw(window, cx);
    assert_eq!(first_calls.get(), 1, "enter must activate focused tab item");
    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(first_calls.get(), 2, "space must activate focused tab item");

    // 4. Tab -> second trailing item (`second-act`); space and enter both activate it.
    press_key(&mut visual, "tab");
    draw(window, cx);
    visited.push(focused(&mut visual).expect("second-act focus"));
    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(
        second_calls.get(),
        1,
        "space must activate focused icon-only tab item"
    );
    press_key(&mut visual, "enter");
    draw(window, cx);
    assert_eq!(
        second_calls.get(),
        2,
        "enter must activate focused icon-only tab item"
    );

    // 5. Tab -> leaves the tab bar into the selected tab's body button.
    press_key(&mut visual, "tab");
    draw(window, cx);
    visited.push(focused(&mut visual).expect("body button focus"));
    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(
        body_calls.get(),
        1,
        "Tab after trailing items must enter the tab's body"
    );

    for i in 0..visited.len() {
        for j in (i + 1)..visited.len() {
            assert_ne!(visited[i], visited[j], "stops {i} and {j} must be distinct");
        }
    }

    // Plain `yard.tabs` (without item tabs): Tab reaches the trailing item right after the tabs.
    let mut plain_app = cx.new_app();
    let plain_calls = Rc::new(Cell::new(0));
    let on_plain = plain_calls.clone();
    let (_ext, window, mut visual) = open_shell(&mut plain_app, 960., 600., move |cx, ext| {
        ext.on_action(cx, move |_: &PlainAct, _, _| {
            on_plain.set(on_plain.get() + 1);
        });
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "a", "probe.card", "tabs", "children");
        ext.place(cx, "b", "probe.card", "tabs", "children");
        ext.register_item(
            cx,
            Item::new("tb-start")
                .at(Bar::Title(Side::Left))
                .text("Start"),
        );
        ext.register_item(
            cx,
            Item::new("plain-act")
                .at(Bar::tabs("tabs"))
                .text("Plain")
                .on_click(Click::action(PlainAct)),
        );
    });
    click(&mut visual, "yard-item-tb-start");
    draw(window, &mut plain_app);
    press_key(&mut visual, "tab");
    draw(window, &mut plain_app);
    assert!(has_focus_ring_on(&mut visual, "TAB-a"));
    press_key(&mut visual, "tab");
    draw(window, &mut plain_app);
    press_key(&mut visual, "enter");
    draw(window, &mut plain_app);
    press_key(&mut visual, "space");
    draw(window, &mut plain_app);
    assert_eq!(
        plain_calls.get(),
        2,
        "enter and space must activate trailing item on plain yard.tabs"
    );
}

#[gpui::test]
fn tab_bar_items_expose_button_role_and_name_precedence(cx: &mut TestAppContext) {
    let (_ext, _window, mut visual) = open_shell(cx, 960., 600., |cx, ext| {
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "a", "probe.card", "tabs", "children");
        ext.register_item(
            cx,
            Item::new("by-text")
                .at(Bar::tabs("tabs"))
                .icon(IconName::Check.into())
                .text("Options")
                .tooltip("More options")
                .order(0),
        );
        ext.register_item(
            cx,
            Item::new("by-tooltip")
                .at(Bar::tabs("tabs"))
                .icon(IconName::Check.into())
                .tooltip("Count clicks")
                .order(1),
        );
        ext.register_item(
            cx,
            Item::new("by-id")
                .at(Bar::tabs("tabs"))
                .icon(IconName::Check.into())
                .order(2),
        );
    });

    let tree = a11y_nodes(&mut visual);
    for (selector, expected_name) in [
        ("yard-item-by-text", "Options"),
        ("yard-item-by-tooltip", "Count clicks"),
        ("yard-item-by-id", "by-id"),
    ] {
        let node = find_a11y_button(&tree, &mut visual, selector).unwrap_or_else(|| {
            panic!(
                "missing accessible Role::Button for {selector} at {:?}",
                bounds(&mut visual, selector)
            )
        });
        assert_eq!(
            node.label(),
            Some(expected_name),
            "{selector} accessible name precedence"
        );
    }
}

#[gpui::test]
fn dragging_a_tab_onto_the_items_area_drops_it_at_the_end_of_the_bar(cx: &mut TestAppContext) {
    let (_ext, window, mut visual) = open_shell(cx, 960., 600., |cx, ext| {
        ext.place_root(cx, "tabs", "yard.tabs");
        for node in ["a", "b", "c"] {
            ext.place(cx, node, "probe.card", "tabs", "children");
        }
        ext.register_item(cx, Item::new("act").at(Bar::tabs("tabs")).text("Action"));
    });

    assert!(bounds(&mut visual, "TAB-a").right() <= bounds(&mut visual, "TAB-b").left());
    assert!(bounds(&mut visual, "TAB-b").right() <= bounds(&mut visual, "TAB-c").left());

    let start = bounds(&mut visual, "TAB-a").center();
    let target = bounds(&mut visual, "yard-item-act").center();
    visual.simulate_mouse_move(start, None, Default::default());
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        point(start.x + px(6.), start.y),
        MouseButton::Left,
        Default::default(),
    );
    draw(window, cx);
    visual.simulate_mouse_move(target, MouseButton::Left, Default::default());
    draw(window, cx);
    visual.simulate_mouse_up(target, MouseButton::Left, Default::default());
    draw(window, cx);

    let tab_b = bounds(&mut visual, "TAB-b");
    let tab_c = bounds(&mut visual, "TAB-c");
    let tab_a = bounds(&mut visual, "TAB-a");
    let act = bounds(&mut visual, "yard-item-act");
    assert!(
        tab_b.right() <= tab_c.left() && tab_c.right() <= tab_a.left(),
        "dropping a onto items area must append a to end of tabs: b={tab_b:?}, c={tab_c:?}, a={tab_a:?}"
    );
    assert!(
        tab_a.right() <= act.left(),
        "trailing item remains right of dropped tab: a={tab_a:?}, act={act:?}"
    );
    let children: Vec<String> = window
        .update(cx, |_, window, cx| {
            yard_shell::inspect(window, cx)
                .into_iter()
                .filter(|node| node.depth == 1)
                .map(|node| node.id.to_string())
                .collect()
        })
        .unwrap();
    assert_eq!(children, ["b", "c", "a"]);
}

fn drag_tab(
    visual: &mut VisualTestContext,
    window: AnyWindowHandle,
    cx: &mut TestAppContext,
    tab_selector: &'static str,
    target: Point<Pixels>,
) {
    let start = bounds(visual, tab_selector).center();
    visual.simulate_mouse_move(start, None, Default::default());
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        point(start.x + px(6.), start.y),
        MouseButton::Left,
        Default::default(),
    );
    draw(window, cx);
    visual.simulate_mouse_move(target, MouseButton::Left, Default::default());
    draw(window, cx);
    visual.simulate_mouse_up(target, MouseButton::Left, Default::default());
    draw(window, cx);
}

fn tabs_children(window: AnyWindowHandle, cx: &mut TestAppContext) -> Vec<String> {
    window
        .update(cx, |_, window, cx| {
            yard_shell::inspect(window, cx)
                .into_iter()
                .filter(|node| node.depth == 1)
                .map(|node| node.id.to_string())
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn tab_bar_items_match_plus_metrics_gaps_and_centering_across_density_and_font(
    cx: &mut TestAppContext,
) {
    #[derive(Clone, Copy, Debug)]
    struct PlusSample {
        width: Pixels,
        height: Pixels,
        gap: Pixels,
    }

    let cases = [
        ("compact", 16.),
        ("default", 16.),
        ("comfortable", 16.),
        ("compact", 24.),
        ("default", 24.),
        ("comfortable", 24.),
    ];
    let tol = px(0.5);
    let mut mismatches = Vec::new();
    let mut samples = Vec::new();

    for (density, font) in cases {
        let mut app = cx.new_app();
        let home = tempfile::tempdir().unwrap();
        let settings_path = home.path().join("settings.json");
        let settings = serde_json::json!({
            "theme": { "ui_density": density, "ui_font_size": font, "mode": "dark" }
        });
        std::fs::write(&settings_path, settings.to_string()).unwrap();

        let (_ext, _window, mut visual) = open_shell(&mut app, 1000., 600., move |cx, ext| {
            yard_settings::init(cx);
            yard_settings::load(cx, settings_path);
            yard_ui::apply_theme_setting(cx);
            assert_eq!(yard_ui::ui_font_size(cx), px(font));

            let model = cx.new(|_| Names {
                names: vec!["ada".into(), "bob".into()],
                new_calls: Rc::new(Cell::new(0)),
            });
            ext.provide_window(cx, model);
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "tabs", "yard.tabs", "root", "children");
            ext.item_tabs::<Names>(cx, "tabs");
            ext.place(cx, "name", "probe.card", "tabs", "children");

            ext.register_item(
                cx,
                Item::new("icon-one")
                    .at(Bar::tabs("tabs"))
                    .icon(IconName::Check.into())
                    .tooltip("First")
                    .order(0),
            );
            ext.register_item(
                cx,
                Item::new("icon-two")
                    .at(Bar::tabs("tabs"))
                    .icon(IconName::Plus.into())
                    .tooltip("Second")
                    .order(1),
            );
            ext.register_item(
                cx,
                Item::new("text-item")
                    .at(Bar::tabs("tabs"))
                    .icon(IconName::Check.into())
                    .text("Options")
                    .order(2),
            );
        });
        assert_eq!(
            visual.update(|window, _| window.rem_size()),
            px(font),
            "{density} font={font}: window rem_size must follow ui_font_size"
        );

        let plus = bounds(&mut visual, "NEW-tabs");
        let icon_one = bounds(&mut visual, "yard-item-icon-one");
        let icon_two = bounds(&mut visual, "yard-item-icon-two");
        let text_item = bounds(&mut visual, "yard-item-text-item");

        let mut check = |label: &str, actual: Pixels, expected: Pixels| {
            if (actual - expected).abs() > tol {
                mismatches.push(format!(
                    "{density} font={font} {label}: actual={actual:?} expected={expected:?} (plus={plus:?}, icon_one={icon_one:?}, icon_two={icon_two:?}, text_item={text_item:?})"
                ));
            }
        };

        check("icon-one height", icon_one.size.height, plus.size.height);
        check("icon-one width", icon_one.size.width, plus.size.width);
        check("icon-two height", icon_two.size.height, plus.size.height);
        check("icon-two width", icon_two.size.width, plus.size.width);
        check("text-item height", text_item.size.height, plus.size.height);
        assert!(
            text_item.size.width > icon_one.size.width,
            "{density} font={font}: text item must be wider than icon-only item: {text_item:?} vs {icon_one:?}"
        );

        let gap_plus_one = icon_one.left() - plus.right();
        let gap_one_two = icon_two.left() - icon_one.right();
        let gap_two_text = text_item.left() - icon_two.right();
        assert!(
            gap_plus_one > px(0.),
            "{density} font={font}: gap between + and first item must be positive: {gap_plus_one:?}"
        );
        check("gap icon-one..icon-two", gap_one_two, gap_plus_one);
        check("gap icon-two..text-item", gap_two_text, gap_plus_one);

        check("icon-one center y", icon_one.center().y, plus.center().y);
        check("icon-two center y", icon_two.center().y, plus.center().y);
        check("text-item center y", text_item.center().y, plus.center().y);

        samples.push(PlusSample {
            width: plus.size.width,
            height: plus.size.height,
            gap: gap_plus_one,
        });
    }

    // Sanity check that density and font settings actually scaled the bar's `+` and gaps.
    let [c16, d16, f16, c24, d24, f24] = samples.as_slice() else {
        unreachable!();
    };
    assert!(
        c16.width < d16.width && d16.width < f16.width,
        "16px + width must grow with density: compact={c16:?}, default={d16:?}, comfortable={f16:?}"
    );
    assert!(
        c16.gap < d16.gap && d16.gap < f16.gap,
        "16px + gap must grow with density: compact={c16:?}, default={d16:?}, comfortable={f16:?}"
    );
    assert!(
        c24.width < d24.width && d24.width < f24.width,
        "24px + width must grow with density: compact={c24:?}, default={d24:?}, comfortable={f24:?}"
    );
    assert!(
        c24.gap < d24.gap && d24.gap < f24.gap,
        "24px + gap must grow with density: compact={c24:?}, default={d24:?}, comfortable={f24:?}"
    );
    for (density, small, large) in [
        ("compact", c16, c24),
        ("default", d16, d24),
        ("comfortable", f16, f24),
    ] {
        assert!(
            small.height < large.height && small.width < large.width && small.gap < large.gap,
            "{density}: 24px font must scale + and gap above 16px: {small:?} vs {large:?}"
        );
    }

    assert!(
        mismatches.is_empty(),
        "tab bar item metrics do not match `+`:\n{}",
        mismatches.join("\n")
    );
}

fn register_two_tabs_items(cx: &mut App, ext: &Extension, node: &str) {
    ext.register_item(
        cx,
        Item::new("first")
            .at(Bar::tabs(node))
            .icon(IconName::Check.into())
            .tooltip("First")
            .order(0),
    );
    ext.register_item(
        cx,
        Item::new("second")
            .at(Bar::tabs(node))
            .icon(IconName::Plus.into())
            .text("Second")
            .order(1),
    );
}

fn direct_children(
    window: AnyWindowHandle,
    cx: &mut TestAppContext,
    parent: &str,
    copies: bool,
) -> Vec<String> {
    window
        .update(cx, |_, window, cx| {
            let nodes = yard_shell::inspect(window, cx);
            let Some(pos) = nodes.iter().position(|node| node.id.as_str() == parent) else {
                return Vec::new();
            };
            let parent_depth = nodes[pos].depth;
            nodes[pos + 1..]
                .iter()
                .take_while(|node| node.depth > parent_depth)
                .filter(|node| {
                    node.depth == parent_depth + 1
                        && matches!(node.origin, yard_shell::Origin::Copy(_)) == copies
                })
                .map(|node| node.id.to_string())
                .collect()
        })
        .unwrap()
}

fn open_source_and_item_tabs(
    cx: &mut TestAppContext,
    with_items: bool,
) -> (AnyWindowHandle, VisualTestContext, ActionCounter) {
    let new_calls = Rc::new(Cell::new(0));
    let calls_for_model = new_calls.clone();
    // An item-tabs container's own tabs are item-slot copies, which `check_shell_rules`
    // always refuses to move. A sibling regular `yard.tabs` bar (`source`) supplies
    // movable tabs `a`, `b`, `c` so drops onto `item_tabs`'s `+`, items area, and blank
    // bar space exercise the actual drop targets.
    let (_ext, window, visual) = open_shell(cx, 1200., 600., move |cx, ext| {
        let model = cx.new(|_| Names {
            names: vec!["one".into()],
            new_calls: calls_for_model,
        });
        ext.provide_window(cx, model);
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "source", "yard.tabs", "root", "children");
        for node in ["a", "b", "c"] {
            ext.place(cx, node, "probe.card", "source", "children");
        }
        ext.place(cx, "item_tabs", "yard.tabs", "root", "children");
        ext.item_tabs::<Names>(cx, "item_tabs");
        for template in ["x", "y"] {
            ext.place(cx, template, "probe.card", "item_tabs", "children");
        }
        if with_items {
            register_two_tabs_items(cx, ext, "item_tabs");
        }
    });
    (window, visual, new_calls)
}

#[gpui::test]
fn dragging_a_tab_onto_items_gap_and_trailing_padding_drops_it_at_end_of_bar(
    cx: &mut TestAppContext,
) {
    let setup_bar = |cx: &mut App, ext: &Extension| {
        ext.place_root(cx, "tabs", "yard.tabs");
        for node in ["a", "b", "c"] {
            ext.place(cx, node, "probe.card", "tabs", "children");
        }
        register_two_tabs_items(cx, ext, "tabs");
    };

    // Case 1: drop at a point in the gap between two trailing items.
    let (_ext, window, mut gap_visual) = open_shell(cx, 960., 600., setup_bar);
    let gap_bar = tab_bar_rect(&mut gap_visual, "tabs");
    let first = bounds(&mut gap_visual, "yard-item-first");
    let second = bounds(&mut gap_visual, "yard-item-second");
    assert!(
        first.right() < second.left(),
        "items must have a positive gap between them: {first:?} vs {second:?}"
    );
    let gap_target = point((first.right() + second.left()) / 2., first.center().y);
    assert!(
        gap_target.x > first.right()
            && gap_target.x < second.left()
            && gap_bar.contains(&gap_target),
        "gap drop point {gap_target:?} must lie strictly between {first:?} and {second:?} inside {gap_bar:?}"
    );
    drag_tab(&mut gap_visual, window, cx, "TAB-a", gap_target);
    let gap_children = tabs_children(window, cx);

    // Case 2: drop at a point in the padding right of the last item (inside the bar).
    let mut pad_app = cx.new_app();
    let (_ext, pad_window, mut pad_visual) = open_shell(&mut pad_app, 960., 600., setup_bar);
    let pad_bar = tab_bar_rect(&mut pad_visual, "tabs");
    let last = bounds(&mut pad_visual, "yard-item-second");
    assert!(
        last.right() < pad_bar.right(),
        "bar must have trailing padding right of the last item: {last:?} vs {pad_bar:?}"
    );
    let pad_target = point((last.right() + pad_bar.right()) / 2., last.center().y);
    assert!(
        pad_target.x > last.right()
            && pad_target.x < pad_bar.right()
            && pad_bar.contains(&pad_target),
        "trailing padding drop point {pad_target:?} must lie strictly right of {last:?} inside {pad_bar:?}"
    );
    drag_tab(
        &mut pad_visual,
        pad_window,
        &mut pad_app,
        "TAB-a",
        pad_target,
    );
    let pad_children = tabs_children(pad_window, &mut pad_app);

    let expected = vec!["b".to_string(), "c".to_string(), "a".to_string()];
    assert_eq!(
        (gap_children, pad_children),
        (expected.clone(), expected),
        "dropping tab `a` in the gap between items ({gap_target:?}) and in the padding right of the last item ({pad_target:?}) must both move `a` to the end of the bar"
    );

    for (label, visual) in [
        ("gap", &mut gap_visual),
        ("trailing padding", &mut pad_visual),
    ] {
        let tab_b = bounds(visual, "TAB-b");
        let tab_c = bounds(visual, "TAB-c");
        let tab_a = bounds(visual, "TAB-a");
        let first_item = bounds(visual, "yard-item-first");
        assert!(
            tab_b.right() <= tab_c.left() && tab_c.right() <= tab_a.left(),
            "{label}: visual tab order must be b, c, a: b={tab_b:?}, c={tab_c:?}, a={tab_a:?}"
        );
        assert!(
            tab_a.right() <= first_item.left(),
            "{label}: trailing item remains right of dropped tab: a={tab_a:?}, first={first_item:?}"
        );
    }
}

fn assert_drop_over_new_button_leaves_tabs_unchanged(cx: &mut TestAppContext, with_items: bool) {
    let (window, mut visual, new_calls) = open_source_and_item_tabs(cx, with_items);
    let item_bar = tab_bar_rect(&mut visual, "item_tabs");
    let blank = bounds(&mut visual, "TABBAR-item_tabs");
    let plus = bounds(&mut visual, "NEW-item_tabs");
    assert_inside(item_bar, plus, "NEW-item_tabs inside item_tabs bar");
    assert!(
        plus.left() >= blank.right() - px(1.),
        "NEW-item_tabs must sit outside the blank drop target: {plus:?} vs {blank:?}"
    );
    if with_items {
        let first = bounds(&mut visual, "yard-item-first");
        let second = bounds(&mut visual, "yard-item-second");
        assert!(
            plus.right() < first.left() && first.right() < second.left(),
            "NEW-item_tabs precedes both trailing items: plus={plus:?}, first={first:?}, second={second:?}"
        );
    }

    assert_eq!(
        direct_children(window, cx, "source", false),
        ["a", "b", "c"]
    );
    assert_eq!(direct_children(window, cx, "item_tabs", false), ["x", "y"]);
    assert_eq!(
        direct_children(window, cx, "item_tabs", true),
        ["x@one", "y@one"]
    );

    drag_tab(&mut visual, window, cx, "TAB-a", plus.center());

    assert_eq!(
        direct_children(window, cx, "source", false),
        ["a", "b", "c"],
        "releasing tab `a` over NEW-item_tabs (with_items={with_items}) must not move `a`"
    );
    assert_eq!(
        direct_children(window, cx, "item_tabs", false),
        ["x", "y"],
        "releasing tab `a` over NEW-item_tabs (with_items={with_items}) must not append `a` to item_tabs"
    );
    assert_eq!(
        direct_children(window, cx, "item_tabs", true),
        ["x@one", "y@one"],
        "item_tabs copies must remain unchanged after drop on NEW-item_tabs (with_items={with_items})"
    );
    assert_eq!(
        visual.update(|window, cx| yard_shell::user_layer_len(window, cx)),
        0,
        "releasing tab `a` over NEW-item_tabs must record no layout move"
    );
    assert_eq!(
        new_calls.get(),
        0,
        "releasing a dragged tab over NEW-item_tabs must not invoke new_item"
    );
    absent(&mut visual, &["TAB-a@one"]);
    let tab_a = bounds(&mut visual, "TAB-a");
    let tab_b = bounds(&mut visual, "TAB-b");
    let tab_c = bounds(&mut visual, "TAB-c");
    assert!(
        tab_a.right() <= tab_b.left() && tab_b.right() <= tab_c.left(),
        "source visual tab order must stay a, b, c: a={tab_a:?}, b={tab_b:?}, c={tab_c:?}"
    );
}

#[gpui::test]
fn releasing_a_tab_over_new_button_without_tabs_items_does_not_move_it(cx: &mut TestAppContext) {
    assert_drop_over_new_button_leaves_tabs_unchanged(cx, false);
}

#[gpui::test]
fn releasing_a_tab_over_new_button_with_tabs_items_does_not_move_it(cx: &mut TestAppContext) {
    assert_drop_over_new_button_leaves_tabs_unchanged(cx, true);
}

#[gpui::test]
fn dragging_a_tab_onto_items_gap_and_trailing_padding_on_item_tabs_bar_appends_it(
    cx: &mut TestAppContext,
) {
    // Subcase 1: gap between the two trailing items on an item-tabs bar.
    let (gap_window, mut gap_visual, gap_new_calls) = open_source_and_item_tabs(cx, true);
    let gap_bar = tab_bar_rect(&mut gap_visual, "item_tabs");
    let plus = bounds(&mut gap_visual, "NEW-item_tabs");
    let first = bounds(&mut gap_visual, "yard-item-first");
    let second = bounds(&mut gap_visual, "yard-item-second");
    assert!(
        plus.right() < first.left() && first.right() < second.left(),
        "item_tabs end controls must sit in order +, first, second: plus={plus:?}, first={first:?}, second={second:?}"
    );
    let gap_target = point((first.right() + second.left()) / 2., first.center().y);
    assert!(
        gap_target.x > first.right()
            && gap_target.x < second.left()
            && gap_bar.contains(&gap_target),
        "gap drop point {gap_target:?} must lie strictly between {first:?} and {second:?} inside {gap_bar:?}"
    );
    drag_tab(&mut gap_visual, gap_window, cx, "TAB-a", gap_target);
    assert_eq!(direct_children(gap_window, cx, "source", false), ["b", "c"]);
    assert_eq!(
        direct_children(gap_window, cx, "item_tabs", false),
        ["x", "y", "a"]
    );
    assert_eq!(
        direct_children(gap_window, cx, "item_tabs", true),
        ["x@one", "y@one", "a@one"]
    );
    assert_eq!(gap_new_calls.get(), 0);

    // Subcase 2: trailing padding right of the last item on an item-tabs bar.
    let mut pad_app = cx.new_app();
    let (pad_window, mut pad_visual, pad_new_calls) = open_source_and_item_tabs(&mut pad_app, true);
    let pad_bar = tab_bar_rect(&mut pad_visual, "item_tabs");
    let last = bounds(&mut pad_visual, "yard-item-second");
    assert!(
        last.right() < pad_bar.right(),
        "item_tabs bar must have trailing padding right of the last item: {last:?} vs {pad_bar:?}"
    );
    let pad_target = point((last.right() + pad_bar.right()) / 2., last.center().y);
    assert!(
        pad_target.x > last.right()
            && pad_target.x < pad_bar.right()
            && pad_bar.contains(&pad_target),
        "trailing padding drop point {pad_target:?} must lie strictly right of {last:?} inside {pad_bar:?}"
    );
    drag_tab(
        &mut pad_visual,
        pad_window,
        &mut pad_app,
        "TAB-a",
        pad_target,
    );
    assert_eq!(
        direct_children(pad_window, &mut pad_app, "source", false),
        ["b", "c"]
    );
    assert_eq!(
        direct_children(pad_window, &mut pad_app, "item_tabs", false),
        ["x", "y", "a"]
    );
    assert_eq!(
        direct_children(pad_window, &mut pad_app, "item_tabs", true),
        ["x@one", "y@one", "a@one"]
    );
    assert_eq!(pad_new_calls.get(), 0);

    for (label, visual) in [
        ("item_tabs gap", &mut gap_visual),
        ("item_tabs trailing padding", &mut pad_visual),
    ] {
        let tab_x = bounds(visual, "TAB-x@one");
        let tab_y = bounds(visual, "TAB-y@one");
        let tab_a = bounds(visual, "TAB-a@one");
        let plus = bounds(visual, "NEW-item_tabs");
        let first_item = bounds(visual, "yard-item-first");
        assert!(
            tab_x.right() <= tab_y.left() && tab_y.right() <= tab_a.left(),
            "{label}: visual tab order must append a@one: x={tab_x:?}, y={tab_y:?}, a={tab_a:?}"
        );
        assert!(
            tab_a.right() <= plus.left() && plus.right() <= first_item.left(),
            "{label}: + and trailing items stay right of appended tab: a={tab_a:?}, plus={plus:?}, first={first_item:?}"
        );
    }
}

#[gpui::test]
fn releasing_a_tab_over_another_tab_keeps_drop_on_tab_order_with_and_without_items(
    cx: &mut TestAppContext,
) {
    for with_items in [false, true] {
        let mut app = cx.new_app();
        let (_ext, window, mut visual) = open_shell(&mut app, 960., 600., move |cx, ext| {
            ext.place_root(cx, "tabs", "yard.tabs");
            for node in ["a", "b", "c"] {
                ext.place(cx, node, "probe.card", "tabs", "children");
            }
            if with_items {
                register_two_tabs_items(cx, ext, "tabs");
            }
        });
        assert_eq!(tabs_children(window, &mut app), ["a", "b", "c"]);

        // `drop_on_tab` passes `slot_index_of("c") == 2` to `Operation::Move` at
        // `Position::Index(2)`: removing `a` leaves `[b, c]` and inserting at 2 yields `[b, c, a]`.
        let target_c = bounds(&mut visual, "TAB-c").center();
        drag_tab(&mut visual, window, &mut app, "TAB-a", target_c);
        assert_eq!(
            tabs_children(window, &mut app),
            ["b", "c", "a"],
            "with_items={with_items}: dropping `a` over `c` must keep pre-#82 `drop_on_tab` order"
        );
        let tab_b = bounds(&mut visual, "TAB-b");
        let tab_c = bounds(&mut visual, "TAB-c");
        let tab_a = bounds(&mut visual, "TAB-a");
        assert!(
            tab_b.right() <= tab_c.left() && tab_c.right() <= tab_a.left(),
            "with_items={with_items}: visual order after a->c must be b, c, a: b={tab_b:?}, c={tab_c:?}, a={tab_a:?}"
        );
        if with_items {
            assert!(tab_a.right() <= bounds(&mut visual, "yard-item-first").left());
        }

        // Now drop `a` onto `b` (at index 0): `drop_on_tab` inserts at index 0 (`[a, b, c]`),
        // proving the tab's own drop handler is not shadowed by an append-to-end target.
        let target_b = bounds(&mut visual, "TAB-b").center();
        drag_tab(&mut visual, window, &mut app, "TAB-a", target_b);
        assert_eq!(
            tabs_children(window, &mut app),
            ["a", "b", "c"],
            "with_items={with_items}: dropping `a` over `b` must insert at index 0, not append"
        );
        let tab_a = bounds(&mut visual, "TAB-a");
        let tab_b = bounds(&mut visual, "TAB-b");
        let tab_c = bounds(&mut visual, "TAB-c");
        assert!(
            tab_a.right() <= tab_b.left() && tab_b.right() <= tab_c.left(),
            "with_items={with_items}: visual order after a->b must be a, b, c: a={tab_a:?}, b={tab_b:?}, c={tab_c:?}"
        );
        if with_items {
            assert!(tab_c.right() <= bounds(&mut visual, "yard-item-first").left());
        }
    }
}

#[gpui::test]
fn releasing_a_tab_over_blank_tab_bar_area_appends_with_and_without_items(cx: &mut TestAppContext) {
    for with_items in [false, true] {
        let mut app = cx.new_app();
        let (_ext, window, mut visual) = open_shell(&mut app, 960., 600., move |cx, ext| {
            ext.place_root(cx, "tabs", "yard.tabs");
            for node in ["a", "b", "c"] {
                ext.place(cx, node, "probe.card", "tabs", "children");
            }
            if with_items {
                register_two_tabs_items(cx, ext, "tabs");
            }
        });
        assert_eq!(tabs_children(window, &mut app), ["a", "b", "c"]);

        let tab_c = bounds(&mut visual, "TAB-c");
        let blank = bounds(&mut visual, "TABBAR-tabs");
        assert!(
            blank.size.width > px(0.) && blank.left() >= tab_c.right() - px(1.),
            "with_items={with_items}: TABBAR-tabs must cover blank area after tabs: {blank:?} vs {tab_c:?}"
        );
        if with_items {
            let first = bounds(&mut visual, "yard-item-first");
            assert!(
                blank.right() <= first.left() + px(1.),
                "TABBAR-tabs must sit left of trailing items: {blank:?} vs {first:?}"
            );
        }

        drag_tab(&mut visual, window, &mut app, "TAB-a", blank.center());
        assert_eq!(
            tabs_children(window, &mut app),
            ["b", "c", "a"],
            "with_items={with_items}: releasing `a` over TABBAR-tabs must append `a`"
        );
        let tab_b = bounds(&mut visual, "TAB-b");
        let tab_c = bounds(&mut visual, "TAB-c");
        let tab_a = bounds(&mut visual, "TAB-a");
        assert!(
            tab_b.right() <= tab_c.left() && tab_c.right() <= tab_a.left(),
            "with_items={with_items}: visual order after blank-area drop must be b, c, a: b={tab_b:?}, c={tab_c:?}, a={tab_a:?}"
        );
        if with_items {
            assert!(tab_a.right() <= bounds(&mut visual, "yard-item-first").left());
        }
    }
}

#[gpui::test]
fn long_tab_bar_item_text_is_bounded_keeps_full_accessible_name_and_scales_with_ui_font(
    cx: &mut TestAppContext,
) {
    let long_text = "Long tab action label ".repeat(10);

    let measure = |font_size: f32, parent_cx: &mut TestAppContext| {
        let mut app = parent_cx.new_app();
        let home = tempfile::tempdir().unwrap();
        let settings_path = home.path().join("settings.json");
        let settings = serde_json::json!({
            "theme": { "ui_font_size": font_size, "mode": "dark" }
        });
        std::fs::write(&settings_path, settings.to_string()).unwrap();

        let label = long_text.clone();
        let (_ext, _window, mut visual) = open_shell(&mut app, 1000., 600., move |cx, ext| {
            yard_settings::init(cx);
            yard_settings::load(cx, settings_path);
            yard_ui::apply_theme_setting(cx);
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "a", "probe.card", "tabs", "children");
            ext.place(cx, "b", "probe.card", "tabs", "children");
            ext.register_item(
                cx,
                Item::new("long").at(Bar::tabs("tabs")).text(label).order(0),
            );
            ext.register_item(
                cx,
                Item::new("tail")
                    .at(Bar::tabs("tabs"))
                    .text("Tail")
                    .order(1),
            );
        });

        let (rem, pad) =
            visual.update(|window, cx| (window.rem_size(), yard_ui::Space::S4.px(window, cx)));
        assert_eq!(rem, px(font_size));
        let max_width = rem * 15. + pad * 2. + px(2.);
        let bar = tab_bar_rect(&mut visual, "tabs");
        let item = bounds(&mut visual, "yard-item-long");
        let tail = bounds(&mut visual, "yard-item-tail");
        assert!(
            item.size.width <= max_width,
            "font={font_size}: width {:?} exceeds 15rem limit {:?}",
            item.size.width,
            max_width
        );
        assert_inside(bar, tail, "neighbour stays inside tabs bar");
        assert!(tail.right() <= px(1000.), "neighbour stays inside window");

        let tree = a11y_nodes(&mut visual);
        let node = find_a11y_button(&tree, &mut visual, "yard-item-long").unwrap_or_else(|| {
            panic!("missing accessible Role::Button for yard-item-long at {item:?}")
        });
        assert_eq!(
            node.label(),
            Some(long_text.as_str()),
            "font={font_size}: accessible name must stay whole"
        );
        item.size.width
    };

    let w16 = measure(16., cx);
    let w24 = measure(24., cx);
    assert!(
        w24 > w16 && w24 >= px(24. * 14.),
        "24px font limit must grow above 16px: w16={w16:?}, w24={w24:?}"
    );
}

#[gpui::test]
fn tab_bar_popup_with_input_survives_updates_and_closes_when_moved(cx: &mut TestAppContext) {
    struct TabInputPopup {
        input: gpui::Entity<yard_ui::TextInput>,
        focus: FocusHandle,
    }
    impl Focusable for TabInputPopup {
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.focus.clone()
        }
    }
    impl EventEmitter<DismissEvent> for TabInputPopup {}
    impl Render for TabInputPopup {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("tab-input-popup")
                .debug_selector(|| "tab-input-popup".into())
                .w(px(200.))
                .h(px(48.))
                .track_focus(&self.focus)
                .child(self.input.clone())
        }
    }
    #[derive(Default)]
    struct Recorded(
        Option<(
            gpui::EntityId,
            gpui::Entity<yard_ui::TextInput>,
            FocusHandle,
        )>,
    );
    impl Global for Recorded {}

    let (ext, window, mut visual) = open_shell(cx, 960., 600., |cx, ext| {
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "a", "probe.card", "tabs", "children");
        ext.place(cx, "b", "probe.card", "tabs", "children");
        ext.register_item(
            cx,
            Item::new("tab-pop")
                .at(Bar::tabs("tabs"))
                .icon(IconName::Check.into())
                .text("Opt")
                .order(0)
                .on_click(Click::popup(|window, cx| {
                    let input = cx.new(|cx| yard_ui::TextInput::new(window, cx));
                    let focus = input.focus_handle(cx);
                    let entity = cx.new(|_| TabInputPopup {
                        input: input.clone(),
                        focus: focus.clone(),
                    });
                    focus.focus(window, cx);
                    cx.set_global(Recorded(Some((entity.entity_id(), input, focus))));
                    entity.into()
                })),
        );
        ext.register_item(
            cx,
            Item::new("tab-other")
                .at(Bar::tabs("tabs"))
                .text("Other")
                .order(1),
        );
    });

    click(&mut visual, "yard-item-tab-pop");
    draw(window, cx);
    let (entity_id, input, input_focus) = cx.read(|cx| cx.global::<Recorded>().0.clone().unwrap());
    assert_eq!(focused(&mut visual), Some(input_focus.clone()));
    visual.simulate_input("note");
    draw(window, cx);

    cx.update(|cx| {
        ext.update_item(cx, "tab-pop", |item| item.text("Options updated").order(5));
    });
    draw(window, cx);
    let item = bounds(&mut visual, "yard-item-tab-pop");
    let panel = bounds(&mut visual, "yard-popup-tab-pop");
    assert!(item.left() >= bounds(&mut visual, "yard-item-tab-other").right());
    near(
        panel.right(),
        item.right(),
        "reordered tab popup right edge",
    );
    near(panel.top(), item.bottom(), "reordered tab popup top edge");
    assert_eq!(
        cx.read(|cx| cx.global::<Recorded>().0.as_ref().unwrap().0),
        entity_id
    );
    assert_eq!(cx.read(|cx| input.read(cx).text().to_owned()), "note");
    assert_eq!(focused(&mut visual), Some(input_focus));

    cx.update(|cx| {
        ext.update_item(cx, "tab-pop", |item| item.at(Bar::Status(Side::Right)));
    });
    draw(window, cx);
    absent(&mut visual, &["yard-popup-tab-pop"]);
}
