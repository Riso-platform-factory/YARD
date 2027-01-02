mod window_bars_support;

use gpui::{AnyWindowHandle, App, FocusHandle, TestAppContext, VisualTestContext, px};
use window_bars_support::*;
use yard_app::{Bar, Bars, Click, End, Item, Page, Side};
use yard_shell::Extension;
use yard_test::press_key;
use yard_ui::IconName;

gpui::actions!(probe, [ItemPressed]);

#[derive(Default)]
struct Presses(Vec<FocusHandle>);
impl gpui::Global for Presses {}

fn ordered(cx: &mut App, ext: &Extension) {
    use gpui::AppContext;
    with_bars(cx, ext);
    ext.register_page(cx, Page::new("sample").title("Sample"), |_, cx| {
        cx.new(|_| gpui::Empty).into()
    });
    for (id, order) in [("late", 20), ("beta", 10), ("alpha", 10)] {
        ext.register_item(
            cx,
            Item::new(id)
                .at(Bar::Title(Side::Center))
                .text(id)
                .order(order),
        );
    }
    for (id, end, order) in [
        ("top-late", End::Top, 20),
        ("top-beta", End::Top, 10),
        ("top-alpha", End::Top, 10),
        ("bottom-late", End::Bottom, 20),
        ("bottom-early", End::Bottom, 10),
    ] {
        ext.register_item(
            cx,
            Item::new(id)
                .at(Bar::Activity(end))
                .icon(IconName::Check.into())
                .order(order),
        );
    }
}

#[gpui::test]
fn items_go_in_their_groups_and_sort_by_order_then_id(cx: &mut TestAppContext) {
    let app = large_app(cx, both_open(), ordered);
    let mut visual = app.visual(cx);
    let assert_group =
        |visual: &mut VisualTestContext, group: &'static str, items: &[&'static str]| {
            let region = bounds(visual, group);
            let mut edge = region.left();
            for &selector in items {
                let item = bounds(visual, selector);
                assert_eq!(region.intersect(&item), item, "{selector}");
                assert!(edge <= item.left(), "{selector}");
                edge = item.right();
            }
            region
        };
    for (group, items) in [
        (
            "yard-title-left",
            &["yard-item-probe-title-left", TOGGLE_LEFT][..],
        ),
        (
            "yard-title-middle",
            &[
                "window-title",
                "yard-item-probe-title-center",
                "yard-item-alpha",
                "yard-item-beta",
                "yard-item-late",
            ][..],
        ),
        (
            "yard-title-right",
            &[
                "yard-view-icon-outline",
                "yard-view-icon-history",
                "yard-item-probe-title-right",
                TOGGLE_RIGHT,
            ][..],
        ),
        ("yard-status-left", &["yard-item-probe-status-left"][..]),
        ("yard-status-middle", &["yard-item-probe-status-center"][..]),
        ("yard-status-right", &["yard-item-probe-status-right"][..]),
    ] {
        assert_group(&mut visual, group, items);
    }
    let activity = bounds(&mut visual, ACTIVITY);
    let mut edge = activity.top();
    for selector in [
        "yard-view-icon-explorer",
        "yard-view-icon-favorites",
        "yard-view-icon-search",
        "yard-item-top-alpha",
        "yard-item-top-beta",
        "yard-item-top-late",
        "yard-item-bottom-early",
        "yard-item-bottom-late",
    ] {
        let item = bounds(&mut visual, selector);
        assert_eq!(activity.intersect(&item), item, "{selector}");
        assert!(edge <= item.top(), "{selector}");
        if selector == "yard-item-bottom-early" {
            assert!(item.top() - edge > activity.size.height / 2.);
        }
        edge = item.bottom();
    }
    assert!(activity.bottom() - edge <= px(16.));

    visual.update(|window, cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .open_page(window, cx, "sample");
    });
    app.draw(cx);
    absent(&mut visual, &["window-title"]);
    let left = assert_group(
        &mut visual,
        "yard-title-left",
        &[
            "yard-item-probe-title-left",
            "yard-item-probe-title-center",
            "yard-item-alpha",
            "yard-item-beta",
            "yard-item-late",
            TOGGLE_LEFT,
        ],
    );
    assert!(left.right() <= bounds(&mut visual, "page-tabs").left());
}

fn changing(cx: &mut App, ext: &Extension) {
    root(cx, ext);
    ext.register_item(
        cx,
        Item::new("changing").at(Bar::Status(Side::Left)).text("A"),
    );
    ext.register_item(
        cx,
        Item::new("activity-only")
            .at(Bar::Activity(End::Bottom))
            .icon(IconName::Check.into()),
    );
}

#[test]
fn edits_and_visibility_reach_both_open_windows() {
    let text = std::sync::Arc::new(TextRecorder::default());
    let mut context =
        TestAppContext::build_with_text_system(gpui::TestDispatcher::new(0), None, text.clone());
    let cx = &mut context;
    let app = large_app(cx, Bars::default(), changing);
    let first = AnyWindowHandle::from(app.window());
    let mut one = app.visual(cx);
    dispatch(&mut one, "yard::NewWindow");
    cx.run_until_parked();
    let second = cx
        .windows()
        .into_iter()
        .find(|window| *window != first)
        .unwrap();
    resize(second, cx, 1200., 900.);
    let mut two = VisualTestContext::from_window(second, cx);
    let changes = [&mut one, &mut two].map(|visual| {
        let item = bounds(visual, "yard-item-changing");
        let status = bounds(visual, STATUS);
        assert_eq!(bounds(visual, BODY).bottom(), status.top());
        bounds(visual, ACTIVITY);
        item.size.width
    });
    cx.update(|cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .update_item(cx, "changing", |item| {
                item.text("Synchronization in progress")
            })
    });
    for (window, visual, old_width) in [
        (first, &mut one, changes[0]),
        (second, &mut two, changes[1]),
    ] {
        draw(window, cx);
        assert!(bounds(visual, "yard-item-changing").size.width > old_width);
    }
    assert!(
        text.lines
            .lock()
            .unwrap()
            .iter()
            .any(|line| line == "Synchronization in progress")
    );
    for hidden in [true, false] {
        cx.update(|cx| {
            let ext = cx.global::<Probe>().0.clone();
            for id in ["changing", "activity-only"] {
                ext.set_item_hidden(cx, id, hidden);
            }
        });
        for (window, visual) in [(first, &mut one), (second, &mut two)] {
            draw(window, cx);
            for selector in [
                STATUS,
                ACTIVITY,
                "yard-item-changing",
                "yard-item-activity-only",
            ] {
                assert_eq!(
                    visual.debug_bounds(selector).is_none(),
                    hidden,
                    "{selector}"
                );
            }
            bounds(visual, TITLE);
        }
    }
}

fn contents(cx: &mut App, ext: &Extension) {
    root(cx, ext);
    ext.register_item(
        cx,
        Item::new("icon-content")
            .at(Bar::Title(Side::Left))
            .icon(IconName::Check.into())
            .tooltip("Icon description"),
    );
    ext.register_item(
        cx,
        Item::new("text-content")
            .at(Bar::Title(Side::Center))
            .text("Text alone"),
    );
    ext.register_item(
        cx,
        Item::new("both-content")
            .at(Bar::Title(Side::Right))
            .icon(IconName::Check.into())
            .text("Icon and text")
            .tooltip("A different name"),
    );
    ext.register_item(
        cx,
        Item::new("fallback-id")
            .at(Bar::Activity(End::Top))
            .icon(IconName::Check.into()),
    );
    ext.register_item(
        cx,
        Item::new("empty")
            .at(Bar::Status(Side::Left))
            .tooltip("Tooltip alone"),
    );
    ext.register_item(
        cx,
        Item::new("missing-icon")
            .at(Bar::Activity(End::Top))
            .text("Text without icon"),
    );
    ext.register_item(
        cx,
        Item::new("shared")
            .at(Bar::Status(Side::Left))
            .text("First owner")
            .on_click(Click::action(ItemPressed)),
    );
    ext.on_action(cx, |_: &ItemPressed, window, cx| {
        let focus = window.focused(cx).expect("dispatch from a focused item");
        cx.default_global::<Presses>().0.push(focus);
    });
}

fn duplicate(cx: &mut App, ext: &Extension) {
    ext.register_item(
        cx,
        Item::new("shared")
            .at(Bar::Title(Side::Right))
            .text("Second owner"),
    );
}

#[gpui::test]
fn content_rules_keep_the_first_owner_and_omit_invalid_items(cx: &mut TestAppContext) {
    let app = builder(Bars::default(), contents)
        .extension("second", duplicate)
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    let mut visual = app.visual(cx);
    let title = bounds(&mut visual, TITLE);
    for selector in [
        "yard-item-icon-content",
        "yard-item-text-content",
        "yard-item-both-content",
    ] {
        let item = bounds(&mut visual, selector);
        assert_eq!(title.intersect(&item), item);
        assert!(item.size.width > px(0.) && item.size.height > px(0.));
    }
    let status = bounds(&mut visual, STATUS);
    let item = bounds(&mut visual, "yard-item-shared");
    assert_eq!(status.intersect(&item), item);
    absent(&mut visual, &["yard-item-empty", "yard-item-missing-icon"]);
}

#[test]
fn item_text_and_hover_tooltip_are_drawn_from_distinct_fields() {
    let text = std::sync::Arc::new(TextRecorder::default());
    let mut cx =
        TestAppContext::build_with_text_system(gpui::TestDispatcher::new(0), None, text.clone());
    let app = builder(Bars::default(), contents)
        .extension("second", duplicate)
        .boot(&mut cx);
    resize(app.window().into(), &mut cx, 1200., 900.);
    let mut visual = app.visual(&cx);
    {
        let lines = text.lines.lock().unwrap();
        for label in ["Text alone", "Icon and text", "First owner"] {
            assert!(lines.iter().any(|line| line == label), "{label}: {lines:?}");
        }
        for label in ["Icon description", "A different name", "Second owner"] {
            assert!(
                !lines.iter().any(|line| line == label),
                "{label}: {lines:?}"
            );
        }
    }
    let with_icon = bounds(&mut visual, "yard-item-both-content").size.width;
    visual.update(|_, cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .update_item(cx, "text-content", |item| item.text("Icon and text"));
    });
    app.draw(&mut cx);
    assert!(with_icon > bounds(&mut visual, "yard-item-text-content").size.width);
    let at = bounds(&mut visual, "yard-item-icon-content").center();
    visual.simulate_mouse_move(at, None, Default::default());
    app.draw(&mut cx);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(600));
    cx.run_until_parked();
    app.draw(&mut cx);
    let lines = text.lines.lock().unwrap();
    assert!(
        lines.iter().any(|line| line == "Icon description"),
        "{lines:?}"
    );
}

#[gpui::test]
fn a_disabled_extension_contributes_no_items(cx: &mut TestAppContext) {
    fn optional(cx: &mut App, ext: &Extension) {
        ext.register_item(
            cx,
            Item::new("optional")
                .at(Bar::Status(Side::Center))
                .text("Optional"),
        );
    }
    for enabled in [true, false] {
        let mut app_context = cx.new_app();
        let app = builder(Bars::default(), root)
            .extension("optional", optional)
            .settings(serde_json::json!({"extensions":{"optional":enabled}}))
            .boot(&mut app_context);
        let mut visual = app.visual(&app_context);
        for selector in ["yard-item-optional", STATUS] {
            assert_eq!(
                visual.debug_bounds(selector).is_some(),
                enabled,
                "{selector}"
            );
        }
    }
}

fn clickable(cx: &mut App, ext: &Extension) {
    root(cx, ext);
    action_item(cx, ext);
}

fn action_item(cx: &mut App, ext: &Extension) {
    ext.register_item(
        cx,
        Item::new("action")
            .at(Bar::Status(Side::Right))
            .text("Run action")
            .on_click(Click::action(ItemPressed)),
    );
    ext.on_action(cx, |_: &ItemPressed, window, cx| {
        let focus = window.focused(cx).expect("dispatch from a focused item");
        cx.default_global::<Presses>().0.push(focus);
    });
}

#[gpui::test]
fn mouse_enter_and_space_dispatch_from_the_item_and_hiding_removes_its_focus_stop(
    cx: &mut TestAppContext,
) {
    let app = large_app(cx, Bars::default(), clickable);
    let mut visual = app.visual(cx);
    let body =
        visual.update(|window, cx| yard_shell::node_focus_handle(window, cx, "document").unwrap());
    let focus_next_from_body = |visual: &mut VisualTestContext| {
        visual.update(|window, cx| body.focus(window, cx));
        press_key(visual, "tab");
        visual.update(|window, cx| window.focused(cx).unwrap())
    };
    let item = focus_next_from_body(&mut visual);
    assert_ne!(item, body);
    click(&mut visual, "yard-item-action");
    for key in ["enter", "space"] {
        press_key(&mut visual, key);
        app.draw(cx);
    }
    assert_eq!(
        cx.read(|cx| cx.global::<Presses>().0.clone()),
        [item.clone(), item.clone(), item.clone()]
    );
    visual.update(|_, cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .set_item_hidden(cx, "action", true)
    });
    app.draw(cx);
    absent(&mut visual, &["yard-item-action", STATUS]);
    assert_ne!(focus_next_from_body(&mut visual), item);
}

fn assert_accessible_items(tree: &serde_json::Value) {
    let nodes = tree["nodes"].as_object().expect("AccessKit nodes");
    for label in [
        "Icon description",
        "Text alone",
        "Icon and text",
        "fallback-id",
        "First owner",
    ] {
        assert_eq!(
            nodes
                .values()
                .filter(|node| node["aria"]["label"] == label && node["aria"]["role"] == "Button")
                .count(),
            1,
            "{label}"
        );
    }
    for label in [
        "A different name",
        "Second owner",
        "Tooltip alone",
        "Text without icon",
    ] {
        assert!(
            !nodes.values().any(|node| node["aria"]["label"] == label),
            "{label}"
        );
    }
}

// GPUI's test platform does not activate AccessKit. Check the snapshot if the
// platform exposes it, and use the native dump below to exercise the same assertions.
#[gpui::test]
fn headless_item_tree_reports_button_roles_and_name_precedence_when_available(
    cx: &mut TestAppContext,
) {
    let app = builder(Bars::default(), contents)
        .extension("second", duplicate)
        .boot(cx);
    app.draw(cx);
    let (active, tree) = app
        .visual(cx)
        .update(|window, _| (window.is_a11y_active(), window.debug_a11y_tree_json()));
    if let Some(tree) = tree {
        assert_accessible_items(&serde_json::from_str(&tree).unwrap());
    } else {
        assert!(
            !active,
            "an active AccessKit adapter must expose a debug tree"
        );
    }
}

// Capture Window::debug_a11y_tree_json() with a screen reader active after
// registering the contents and duplicate fixtures in a native window.
#[test]
#[ignore = "requires a native AccessKit dump with accessibility active"]
fn item_buttons_have_names_from_text_then_tooltip_then_id() {
    let path =
        std::env::var_os("WINDOW_BARS_ITEMS_A11Y_DUMP").expect("set WINDOW_BARS_ITEMS_A11Y_DUMP");
    let tree = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_accessible_items(&tree);
}

#[gpui::test]
fn empty_and_whitespace_text_do_not_make_an_item_drawable(cx: &mut TestAppContext) {
    fn fixture(cx: &mut App, ext: &Extension) {
        root(cx, ext);
        for (id, text) in [("empty-text", ""), ("blank-text", " \t ")] {
            ext.register_item(cx, Item::new(id).at(Bar::Status(Side::Left)).text(text));
        }
    }
    let app = large_app(cx, Bars::default(), fixture);
    absent(
        &mut app.visual(cx),
        &[STATUS, "yard-item-empty-text", "yard-item-blank-text"],
    );
}

#[gpui::test]
fn reregistering_an_item_preserves_its_hidden_state(cx: &mut TestAppContext) {
    let app = large_app(cx, Bars::default(), changing);
    let mut visual = app.visual(cx);
    visual.update(|_, cx| {
        let ext = cx.global::<Probe>().0.clone();
        ext.set_item_hidden(cx, "changing", true);
        ext.register_item(
            cx,
            Item::new("changing")
                .at(Bar::Status(Side::Left))
                .text("Replacement text"),
        );
    });
    app.draw(cx);
    absent(&mut visual, &["yard-item-changing", STATUS]);
    visual.update(|_, cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .set_item_hidden(cx, "changing", false)
    });
    app.draw(cx);
    bounds(&mut visual, "yard-item-changing");
}

struct KeepBodyFocus(gpui::FocusHandle);

impl gpui::Render for KeepBodyFocus {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement, ParentElement, Styled};
        gpui::div()
            .size_full()
            .id("keep-body-focus")
            .track_focus(&self.0)
            .on_action(|_: &ItemPressed, _, _| {})
            .child(
                gpui::canvas(
                    |_, _, _| {},
                    |_, (), window, _| {
                        window.on_mouse_event(|_: &gpui::MouseDownEvent, phase, window, _| {
                            if phase == gpui::DispatchPhase::Capture {
                                window.prevent_default();
                            }
                        });
                    },
                )
                .size_full(),
            )
    }
}

#[gpui::test]
fn a_mouse_click_dispatches_the_item_action_with_focus_still_in_the_body(cx: &mut TestAppContext) {
    use gpui::AppContext;
    // Build a separate root so the capture listener is painted in the normal shell.
    fn capture_fixture(cx: &mut App, ext: &Extension) {
        cx.set_global(Probe(ext.clone()));
        ext.register(cx, "probe.capture", &[], |_, _, window, cx| {
            let handle = yard_shell::focus_handle(window, cx, "document")
                .unwrap()
                .tab_stop(true);
            cx.new(|_| KeepBodyFocus(handle)).into()
        });
        ext.place_root(cx, "document", "probe.capture");
        action_item(cx, ext);
    }
    let app = large_app(cx, Bars::default(), capture_fixture);
    let mut visual = app.visual(cx);
    let body = visual.update(|window, cx| {
        let body = yard_shell::node_focus_handle(window, cx, "document").unwrap();
        body.focus(window, cx);
        body
    });
    app.draw(cx);
    click(&mut visual, "yard-item-action");
    app.draw(cx);
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(body.clone())
    );
    assert_eq!(cx.read(|cx| cx.global::<Presses>().0.clone()), [body]);
}

#[gpui::test]
fn short_activity_bar_clips_top_items_and_reserves_room_for_bottom_items(cx: &mut TestAppContext) {
    fn fixture(cx: &mut App, ext: &Extension) {
        root(cx, ext);
        for (order, id) in [
            "top-first",
            "top-second",
            "top-third",
            "top-fourth",
            "top-last",
        ]
        .into_iter()
        .enumerate()
        {
            ext.register_item(
                cx,
                Item::new(id)
                    .at(Bar::Activity(End::Top))
                    .icon(IconName::Check.into())
                    .order(order as i32),
            );
        }
        ext.register_item(
            cx,
            Item::new("activity-bottom")
                .at(Bar::Activity(End::Bottom))
                .icon(IconName::Check.into()),
        );
        ext.register_item(
            cx,
            Item::new("status")
                .at(Bar::Status(Side::Left))
                .text("Status"),
        );
    }
    let app = large_app(cx, Bars::default(), fixture);
    let mut visual = app.visual(cx);
    let clipped = control_focus(&mut visual, "yard-item-top-last");
    let bottom = control_focus(&mut visual, "yard-item-activity-bottom");
    assert_ne!(clipped, bottom);
    resize(app.window().into(), cx, 700., 150.);
    app.draw(cx);
    let activity = bounds(&mut visual, ACTIVITY);
    let status = bounds(&mut visual, STATUS);
    let bottom_box = bounds(&mut visual, "yard-item-activity-bottom");
    assert_eq!(bottom_box.intersect(&activity), bottom_box);
    assert!(bottom_box.bottom() <= status.top());
    assert!(activity.bottom() - bottom_box.bottom() <= px(8.));
    let body = visual.update(|window, cx| {
        let body = yard_shell::node_focus_handle(window, cx, "document").unwrap();
        body.focus(window, cx);
        body
    });
    let mut visited = Vec::new();
    for _ in 0..10 {
        press_key(&mut visual, "tab");
        app.draw(cx);
        let next = visual.update(|window, cx| window.focused(cx)).unwrap();
        if next == body {
            break;
        }
        visited.push(next);
    }
    assert!(visited.contains(&bottom));
    assert!(!visited.contains(&clipped));
    assert_eq!(visual.update(|window, cx| window.focused(cx)), Some(body));
}

#[gpui::test]
fn a_fully_clipped_item_cannot_dispatch_an_action_even_if_it_had_focus(cx: &mut TestAppContext) {
    fn fixture(cx: &mut App, ext: &Extension) {
        root(cx, ext);
        ext.register_item(
            cx,
            Item::new("before")
                .at(Bar::Status(Side::Left))
                .text("W".repeat(43))
                .order(-1),
        );
        ext.register_item(
            cx,
            Item::new("clipped-action")
                .at(Bar::Status(Side::Left))
                .icon(IconName::Check.into())
                .on_click(Click::action(ItemPressed)),
        );
        ext.register_item(
            cx,
            Item::new("right")
                .at(Bar::Status(Side::Right))
                .text("Right"),
        );
        ext.on_action(cx, |_: &ItemPressed, window, cx| {
            let focus = window.focused(cx).unwrap();
            cx.default_global::<Presses>().0.push(focus);
        });
    }
    let app = large_app(cx, Bars::default(), fixture);
    let mut visual = app.visual(cx);
    let selector = "yard-item-clipped-action";
    let action = control_focus(&mut visual, selector);
    app.draw(cx);
    assert_eq!(
        cx.read(|cx| cx.global::<Presses>().0.len()),
        1,
        "the control originally works"
    );
    let formerly_visible = bounds(&mut visual, selector);
    let right = bounds(&mut visual, "yard-item-right");
    let width = formerly_visible.left() + (px(1200.) - right.left()) / 2.;
    resize(app.window().into(), cx, width.as_f32(), 480.);
    app.draw(cx);
    let left = bounds(&mut visual, "yard-status-left");
    let item = visual.debug_bounds(selector);
    assert!(
        item.is_none_or(|item| item.left() >= left.right()),
        "the action must be fully clipped: {item:?} vs {left:?}"
    );
    let press_count = |cx: &TestAppContext| cx.read(|cx| cx.global::<Presses>().0.len());
    let mut counts = Vec::new();
    for key in ["enter", "space"] {
        press_key(&mut visual, key);
        app.draw(cx);
        counts.push((key, press_count(cx)));
    }
    // Click where the item would lie without the left group's clip.
    let status_y = bounds(&mut visual, STATUS).center().y;
    let at = gpui::point(
        item.map_or(formerly_visible.center().x, |item| item.center().x),
        status_y,
    );
    assert!(at.x < width);
    visual.simulate_click(at, Default::default());
    app.draw(cx);
    counts.push(("click", press_count(cx)));
    assert!(counts.iter().all(|(_, count)| *count == 1), "{counts:?}");
    assert_eq!(cx.read(|cx| cx.global::<Presses>().0.clone()), [action]);
}

const BOTTOM_ITEMS: [(&str, &str); 6] = [
    ("bottom-0", "yard-item-bottom-0"),
    ("bottom-1", "yard-item-bottom-1"),
    ("bottom-2", "yard-item-bottom-2"),
    ("bottom-3", "yard-item-bottom-3"),
    ("bottom-4", "yard-item-bottom-4"),
    ("bottom-5", "yard-item-bottom-5"),
];

#[gpui::test]
fn an_overfull_activity_bottom_group_clips_its_paint_hitboxes_and_tab_stops(
    cx: &mut TestAppContext,
) {
    fn fixture(cx: &mut App, ext: &Extension) {
        root(cx, ext);
        for (id, _) in BOTTOM_ITEMS {
            ext.register_item(
                cx,
                Item::new(id)
                    .at(Bar::Activity(End::Bottom))
                    .icon(IconName::Check.into())
                    .on_click(Click::action(ItemPressed)),
            );
        }
        ext.register_item(
            cx,
            Item::new("status")
                .at(Bar::Status(Side::Right))
                .text("Status"),
        );
        ext.on_action(cx, |_: &ItemPressed, window, cx| {
            let focus = window.focused(cx).unwrap();
            cx.default_global::<Presses>().0.push(focus);
        });
    }
    let app = large_app(cx, Bars::default(), fixture);
    let mut visual = app.visual(cx);
    let handles = BOTTOM_ITEMS.map(|(_, selector)| {
        let focus = control_focus(&mut visual, selector);
        app.draw(cx);
        focus
    });
    assert_eq!(cx.read(|cx| cx.global::<Presses>().0.clone()), handles);

    resize(app.window().into(), cx, 700., 150.);
    app.draw(cx);
    let activity = bounds(&mut visual, ACTIVITY);
    let status = bounds(&mut visual, STATUS);
    assert!(activity.bottom() <= status.top());
    let body = visual.update(|window, cx| {
        let body = yard_shell::node_focus_handle(window, cx, "document").unwrap();
        body.focus(window, cx);
        body
    });
    app.draw(cx);
    let mut visited = Vec::new();
    for _ in 0..10 {
        press_key(&mut visual, "tab");
        app.draw(cx);
        let next = visual.update(|window, cx| window.focused(cx)).unwrap();
        if next == body {
            break;
        }
        visited.push(next);
    }
    assert_eq!(visual.update(|window, cx| window.focused(cx)), Some(body));
    let mut visible = 0;
    let mut clipped_focus = Vec::new();
    let mut outside_paint = Vec::new();
    for ((_, selector), handle) in BOTTOM_ITEMS.into_iter().zip(&handles) {
        let item = visual.debug_bounds(selector);
        let within_bar = item.is_some_and(|item| item.intersect(&activity).size.height > px(0.));
        visible += usize::from(within_bar);
        if !within_bar && visited.contains(handle) {
            clipped_focus.push(selector);
        }
        if let Some(item) = item {
            let in_status = item.intersect(&status);
            if in_status.size.height <= px(0.) {
                continue;
            }
            let at = in_status.center();
            visual.simulate_mouse_move(at, None, Default::default());
            app.draw(cx);
            let paints_over_status = visual.update(|window, _| {
                let scale = window.scale_factor();
                window.painted_quads().iter().any(|quad| {
                    let unscale = |edge: gpui::ScaledPixels| px(edge.as_f32() / scale);
                    let raw = quad.bounds.map(unscale);
                    let painted = raw.intersect(&quad.content_mask.bounds.map(unscale));
                    raw.size == item.size
                        && painted.contains(&at)
                        && painted.intersect(&status).size.height > px(0.)
                })
            });
            if paints_over_status {
                outside_paint.push(selector);
            }
            visual.simulate_click(at, Default::default());
        }
    }
    assert!(
        visible > 0 && visible < BOTTOM_ITEMS.len(),
        "fixture must clip some buttons"
    );
    let after_clicks = cx.read(|cx| cx.global::<Presses>().0.len());
    assert!(
        clipped_focus.is_empty() && outside_paint.is_empty() && after_clicks == handles.len(),
        "clipped Tab stops: {clipped_focus:?}, paint over status: {outside_paint:?}, actions: {after_clicks}"
    );
}

#[gpui::test]
fn long_item_text_is_bounded_keeps_full_accessible_name_and_scales_with_ui_font(
    cx: &mut TestAppContext,
) {
    let long_title = "Long title label ".repeat(10);
    let long_status = "Long status label ".repeat(10);
    let long_page = "Long page label ".repeat(10);

    fn fixture(cx: &mut App, ext: &Extension) {
        use gpui::AppContext;
        let long_title = "Long title label ".repeat(10);
        let long_status = "Long status label ".repeat(10);
        root(cx, ext);
        ext.register_page(cx, Page::new("wide").title("Wide"), |_, cx| {
            cx.new(|_| gpui::Empty).into()
        });
        ext.register_item(
            cx,
            Item::new("title-before")
                .at(Bar::Title(Side::Left))
                .text("TL")
                .order(0),
        );
        ext.register_item(
            cx,
            Item::new("title-long")
                .at(Bar::Title(Side::Left))
                .text(long_title)
                .order(1),
        );
        ext.register_item(
            cx,
            Item::new("title-after")
                .at(Bar::Title(Side::Left))
                .text("TR")
                .order(2),
        );
        ext.register_item(
            cx,
            Item::new("status-before")
                .at(Bar::Status(Side::Left))
                .text("SL")
                .order(0),
        );
        ext.register_item(
            cx,
            Item::new("status-long")
                .at(Bar::Status(Side::Left))
                .text(long_status)
                .order(1),
        );
        ext.register_item(
            cx,
            Item::new("status-after")
                .at(Bar::Status(Side::Right))
                .text("SR")
                .order(2),
        );
    }

    let measure = |font_size: f32, parent_cx: &mut TestAppContext| {
        let mut app_cx = parent_cx.new_app();
        let app = builder(Bars::default(), fixture)
            .settings(serde_json::json!({"theme":{"ui_font_size":font_size}}))
            .boot(&mut app_cx);
        resize(app.window().into(), &mut app_cx, 1200., 900.);
        let mut visual = app.visual(&app_cx);
        let p = long_page.clone();
        visual.update(|window, cx| {
            let ext = cx.global::<Probe>().0.clone();
            ext.open_page(window, cx, "wide");
            ext.set_page_bars(
                window,
                cx,
                "wide",
                yard_app::PageBars::new().status_bar([
                    Item::new("page-before").text("PL").order(0),
                    Item::new("page-long").text(p).order(1),
                    Item::new("page-after").text("PR").order(2),
                ]),
            );
        });
        visual.simulate_accessibility_activation();
        app.draw(&mut app_cx);

        let rem = visual.update(|window, _| window.rem_size());
        assert_eq!(rem, px(font_size));
        let window_rect = rect(px(0.), px(0.), px(1200.), px(900.));
        // Text-only items in window bars and page bars use 0.375rem horizontal padding per side.
        let max_width = rem * 15. + rem * 0.75 + px(2.);

        for neighbour in [
            "yard-item-title-before",
            "yard-item-title-after",
            "yard-item-status-before",
            "yard-item-status-after",
            "yard-item-page-before",
            "yard-item-page-after",
        ] {
            let nb = bounds(&mut visual, neighbour);
            assert!(nb.size.width > px(0.), "font={font_size} {neighbour}");
            assert_eq!(
                window_rect.intersect(&nb),
                nb,
                "font={font_size} {neighbour} must stay inside window"
            );
        }

        let scale = visual.update(|window, _| window.scale_factor()) as f64;
        let nodes =
            visual.update(|window, _| window.last_a11y_tree_update().unwrap().nodes.clone());
        let mut widths = Vec::new();
        for (selector, expected_name) in [
            ("yard-item-title-long", long_title.as_str()),
            ("yard-item-status-long", long_status.as_str()),
            ("yard-item-page-long", long_page.as_str()),
        ] {
            let item = bounds(&mut visual, selector);
            assert!(
                item.size.width <= max_width,
                "font={font_size} {selector} width {:?} exceeds 15rem limit {:?}",
                item.size.width,
                max_width
            );
            let node = nodes
                .iter()
                .find_map(|(_, node)| {
                    if node.role() != gpui::Role::Button {
                        return None;
                    }
                    let b = node.bounds()?;
                    let tol = 2.0;
                    let matches = ((b.x0 / scale) as f32 - f32::from(item.left())).abs() <= tol
                        && ((b.y0 / scale) as f32 - f32::from(item.top())).abs() <= tol
                        && ((b.x1 / scale) as f32 - f32::from(item.right())).abs() <= tol
                        && ((b.y1 / scale) as f32 - f32::from(item.bottom())).abs() <= tol;
                    matches.then_some(node)
                })
                .unwrap_or_else(|| panic!("missing a11y button for {selector} at {item:?}"));
            assert_eq!(
                node.label(),
                Some(expected_name),
                "font={font_size} {selector} must keep full accessible name"
            );
            widths.push(item.size.width);
        }
        widths
    };

    let widths_16 = measure(16., cx);
    let widths_24 = measure(24., cx);
    for (name, w16, w24) in ["title", "status", "page"]
        .into_iter()
        .zip(widths_16)
        .zip(widths_24)
        .map(|((n, a), b)| (n, a, b))
    {
        assert!(
            w24 > w16 && w24 >= px(24. * 14.),
            "{name}: 24px font limit must grow above 16px: w16={w16:?}, w24={w24:?}"
        );
    }
}
