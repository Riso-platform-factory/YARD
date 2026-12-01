//! window-bars part C: a page claiming the middle of the title bar and of the status bar.
#[path = "window_bars_support/pages.rs"]
mod pages;
mod window_bars_support;

use gpui::{
    AnyWindowHandle, App, AppContext, Context, DismissEvent, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, Render, Styled, TestAppContext, VisualTestContext, Window,
    div, px,
};
use pages::*;
use serde_json::{Map, Value};
use std::{fs, path::Path};
use window_bars_support::*;
use yard_app::{Bar, Click, End, Item, Meet, Side};
use yard_shell::Extension;
use yard_test::{capture_logs, press_key};

fn both(window: AnyWindowHandle, cx: &mut TestAppContext, id: &str) {
    // `Tabs`, `[Item; N]`, and `Vec<Item>` convert into `Zone`; `AnyView` and
    // `View` have no conversion and cannot be passed to `title_bar` or `status_bar`.
    set_bars(
        window,
        cx,
        id,
        PageBars::new()
            .title_bar(Zone::from(recording(
                Tabs::new([tab("a"), tab("b")]).selected("a"),
            )))
            .status_bar(vec![status_item("branch", "main")]),
    );
}

fn center_items(visual: &mut VisualTestContext) -> [gpui::Bounds<gpui::Pixels>; 2] {
    [
        bounds(visual, "yard-item-probe-title-center"),
        bounds(visual, "yard-item-probe-status-center"),
    ]
}

fn bar_groups(visual: &mut VisualTestContext) -> [[gpui::Bounds<gpui::Pixels>; 3]; 2] {
    [
        ["yard-title-left", "yard-title-middle", "yard-title-right"]
            .map(|selector| bounds(visual, selector)),
        [
            "yard-status-left",
            "yard-status-middle",
            "yard-status-right",
        ]
        .map(|selector| bounds(visual, selector)),
    ]
}

#[gpui::test]
fn a_claim_takes_all_the_room_between_the_groups_of_each_bar(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    let before = bar_groups(&mut visual);
    open(window, cx, "one");
    no_zones(&mut visual);

    both(window, cx, "one");
    let title = title_zone(&mut visual);
    let status = status_zone(&mut visual);
    let tab_b = bounds(&mut visual, "yard-tab-b");
    let branch = bounds(&mut visual, "yard-item-branch");
    bounds(&mut visual, "yard-tab-a");
    assert_eq!(title.intersect(&tab_b), tab_b);
    assert_eq!(status.intersect(&branch), branch);

    // In `Plain` bars, the side groups hug their controls instead of keeping
    // blank `flex_1` space, so the zone gets the whole middle.
    assert!(
        bounds(&mut visual, "yard-title-left").right()
            <= bounds(&mut visual, "yard-item-probe-title-center").right() + px(24.)
    );
    assert!(
        bounds(&mut visual, "yard-title-right").left()
            >= bounds(&mut visual, "yard-item-probe-title-right").left() - px(24.)
    );
    assert!(
        bounds(&mut visual, "yard-status-left").right()
            <= bounds(&mut visual, "yard-item-probe-status-center").right() + px(24.)
    );
    assert!(
        bounds(&mut visual, "yard-status-right").left()
            >= bounds(&mut visual, "yard-item-probe-status-right").left() - px(24.)
    );

    // Each bar claims on its own, and releasing restores the exact group bounds.
    set_bars(
        window,
        cx,
        "one",
        PageBars::new().title_bar(Tabs::new([tab("a")])),
    );
    title_zone(&mut visual);
    absent(&mut visual, &[STATUS_ZONE, "yard-item-branch"]);
    assert_eq!(bar_groups(&mut visual)[1], before[1]);

    set_bars(
        window,
        cx,
        "one",
        PageBars::new().status_bar([status_item("branch", "main")]),
    );
    status_zone(&mut visual);
    absent(&mut visual, &[TITLE_ZONE, "yard-tab-a"]);
    assert_eq!(bar_groups(&mut visual)[0], before[0]);

    set_bars(window, cx, "one", PageBars::new());
    no_zones(&mut visual);
    assert_eq!(bar_groups(&mut visual), before);
}

#[gpui::test]
fn joined_bars_align_both_zones_with_the_body_between_open_side_bars(cx: &mut TestAppContext) {
    fn joined_fixture(cx: &mut App, ext: &Extension) {
        with_bars(cx, ext);
        register_page(cx, ext, "one", "Page One");
    }

    let mut cx = cx.new_app();
    let app = large_app(
        &mut cx,
        both_open().title_bar(Meet::Joined).status_bar(Meet::Joined),
        joined_fixture,
    );
    let window: AnyWindowHandle = app.window().into();
    let mut visual = app.visual(&cx);
    open(window, &mut cx, "one");
    both(window, &mut cx, "one");

    let body = bounds(&mut visual, BODY);
    let title = title_zone(&mut visual);
    let status = status_zone(&mut visual);
    assert_eq!(
        (title.left(), title.right()),
        (body.left(), body.right()),
        "joined title zone lines up with the body"
    );
    assert_eq!(
        (status.left(), status.right()),
        (body.left(), body.right()),
        "joined status zone lines up with the body"
    );
}

#[gpui::test]
fn a_claim_keeps_the_zone_exact_when_the_window_is_resized(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    both(window, cx, "one");
    for width in [1200., 900., 700.] {
        resize(window, cx, width, 900.);
        title_zone(&mut visual);
        status_zone(&mut visual);
    }
}

#[gpui::test]
fn center_items_move_to_the_end_of_the_left_group_and_come_back(cx: &mut TestAppContext) {
    fn multi_center(cx: &mut App, ext: &Extension) {
        pages(cx, ext);
        ext.register_item(
            cx,
            Item::new("probe-title-center-late")
                .at(Bar::Title(Side::Center))
                .text("title-late")
                .order(10),
        );
        ext.register_item(
            cx,
            Item::new("probe-status-center-late")
                .at(Bar::Status(Side::Center))
                .text("status-late")
                .order(10),
        );
    }

    let (app, window) = app(cx, multi_center);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    let selectors = [
        "yard-item-probe-title-center",
        "yard-item-probe-title-center-late",
        "yard-item-probe-status-center",
        "yard-item-probe-status-center-late",
    ];
    let before = selectors.map(|selector| bounds(&mut visual, selector));
    for item in &before[..2] {
        assert_eq!(
            bounds(&mut visual, "yard-title-middle").intersect(item),
            *item
        );
    }
    for item in &before[2..] {
        assert_eq!(
            bounds(&mut visual, "yard-status-middle").intersect(item),
            *item
        );
    }

    both(window, cx, "one");
    for (group, left_item, first_center, second_center) in [
        (
            "yard-title-left",
            "yard-item-probe-title-left",
            "yard-item-probe-title-center",
            "yard-item-probe-title-center-late",
        ),
        (
            "yard-status-left",
            "yard-item-probe-status-left",
            "yard-item-probe-status-center",
            "yard-item-probe-status-center-late",
        ),
    ] {
        let group = bounds(&mut visual, group);
        let left = bounds(&mut visual, left_item);
        let first = bounds(&mut visual, first_center);
        let second = bounds(&mut visual, second_center);
        assert_eq!(group.intersect(&first), first, "{first_center}");
        assert_eq!(group.intersect(&second), second, "{second_center}");
        assert!(
            left.right() <= first.left(),
            "{first_center} follows {left_item}"
        );
        assert!(
            first.right() <= second.left(),
            "{second_center} keeps its center order after {first_center}"
        );
    }

    set_bars(window, cx, "one", PageBars::new());
    assert_eq!(
        selectors.map(|selector| bounds(&mut visual, selector)),
        before,
        "released: back where they were"
    );
    no_zones(&mut visual);
}

#[gpui::test]
fn a_claim_in_the_title_bar_hides_the_window_title_until_released(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    cx.update(|cx| yard_shell::set_window_title(cx, "Window bars probe"));
    visual.update(|_, cx| {
        let ext = ext(cx);
        for id in ["probe-title-center", "probe-status-center"] {
            ext.set_item_hidden(cx, id, true);
        }
    });
    draw(window, cx);
    bounds(&mut visual, "WINDOW-TITLE-Window bars probe");

    open(window, cx, "one");
    // Claiming only the status bar leaves the window title in the title bar.
    set_bars(
        window,
        cx,
        "one",
        PageBars::new().status_bar([status_item("branch", "main")]),
    );
    bounds(&mut visual, "WINDOW-TITLE-Window bars probe");

    both(window, cx, "one");
    absent(&mut visual, &["WINDOW-TITLE-Window bars probe"]);
    set_bars(window, cx, "one", PageBars::new());
    bounds(&mut visual, "WINDOW-TITLE-Window bars probe");
}

#[gpui::test]
fn closing_the_page_releases_the_claim(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    let normal = center_items(&mut visual);
    open(window, cx, "one");
    both(window, cx, "one");
    title_zone(&mut visual);
    close(window, cx, "one");
    no_zones(&mut visual);
    assert_eq!(center_items(&mut visual), normal);
    absent(&mut visual, &["yard-tab-a", "yard-item-branch"]);
}

#[gpui::test]
fn another_page_showing_over_a_claim_releases_it_and_the_last_claim_comes_back(
    cx: &mut TestAppContext,
) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    let normal = center_items(&mut visual);
    open(window, cx, "one");
    both(window, cx, "one");
    let title = title_zone(&mut visual);
    let status = status_zone(&mut visual);

    open(window, cx, "two");
    no_zones(&mut visual);
    assert_eq!(center_items(&mut visual), normal);

    // A page over it claims only what it wants, and it gives the claim up in turn.
    set_bars(
        window,
        cx,
        "two",
        PageBars::new().status_bar([status_item("two-status", "two")]),
    );
    status_zone(&mut visual);
    absent(&mut visual, &[TITLE_ZONE, "yard-item-branch"]);
    open(window, cx, "three");
    no_zones(&mut visual);
    close(window, cx, "three");
    status_zone(&mut visual);
    bounds(&mut visual, "yard-item-two-status");

    // Closing the page above brings the last claim of the page below back.
    close(window, cx, "two");
    assert_eq!(title_zone(&mut visual), title);
    assert_eq!(status_zone(&mut visual), status);
    bounds(&mut visual, "yard-tab-b");
    bounds(&mut visual, "yard-item-branch");
    absent(&mut visual, &["yard-item-two-status"]);

    // So does opening it again to the top.
    open(window, cx, "two");
    open(window, cx, "one");
    assert_eq!(title_zone(&mut visual), title);
    bounds(&mut visual, "yard-item-branch");
}

#[gpui::test]
fn a_page_with_no_claim_keeps_the_middle_with_what_it_held(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    let normal = center_items(&mut visual);
    open(window, cx, "one");
    assert_eq!(center_items(&mut visual), normal);
    no_zones(&mut visual);
    bounds(&mut visual, "yard-title-middle");
}

#[gpui::test]
fn set_page_bars_again_replaces_the_claim(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    both(window, cx, "one");
    bounds(&mut visual, "yard-tab-a");

    set_bars(
        window,
        cx,
        "one",
        PageBars::new()
            .title_bar([status_item("swap", "Swapped")])
            .status_bar(Tabs::new([tab("s1"), tab("s2")])),
    );
    let title = title_zone(&mut visual);
    let status = status_zone(&mut visual);
    absent(
        &mut visual,
        &["yard-tab-a", "yard-tab-b", "yard-item-branch"],
    );
    let swapped = bounds(&mut visual, "yard-item-swap");
    assert_eq!(title.intersect(&swapped), swapped);
    let s1 = bounds(&mut visual, "yard-tab-s1");
    assert_eq!(status.intersect(&s1), s1);

    set_bars(
        window,
        cx,
        "one",
        PageBars::new().title_bar(Tabs::new([tab("a"), tab("b"), tab("c")])),
    );
    bounds(&mut visual, "yard-tab-c");
    absent(&mut visual, &[STATUS_ZONE, "yard-tab-s1", "yard-item-swap"]);
}

#[gpui::test]
fn a_claim_belongs_to_its_window(cx: &mut TestAppContext) {
    let (app, first) = app(cx, pages);
    let mut one = app.visual(cx);
    let second = second_window(first, &mut one, cx);
    let mut two = VisualTestContext::from_window(second, cx);
    open(first, cx, "one");
    open(second, cx, "one");

    both(first, cx, "one");
    title_zone(&mut one);
    no_zones(&mut two);
    bounds(&mut two, "yard-title-middle");

    set_bars(
        second,
        cx,
        "one",
        PageBars::new().title_bar(Tabs::new([tab("x"), tab("y")])),
    );
    bounds(&mut two, "yard-tab-x");
    bounds(&mut one, "yard-tab-a");
    absent(&mut one, &["yard-tab-x"]);
    absent(&mut two, &["yard-tab-a", STATUS_ZONE]);

    // Changing it in the first window leaves the second's alone.
    set_bars(first, cx, "one", PageBars::new());
    no_zones(&mut one);
    bounds(&mut two, "yard-tab-y");

    close(second, cx, "one");
    no_zones(&mut two);
}

#[gpui::test]
fn the_status_bar_is_drawn_for_a_claim_alone_and_goes_with_it(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages_with_only_side_items);
    let mut visual = app.visual(cx);
    absent(&mut visual, &[STATUS]);
    open(window, cx, "one");
    set_bars(
        window,
        cx,
        "one",
        PageBars::new().status_bar([status_item("branch", "main")]),
    );
    let status = bounds(&mut visual, STATUS);
    let zone = bounds(&mut visual, STATUS_ZONE);
    assert_eq!(status.intersect(&zone), zone);
    assert_eq!(bounds(&mut visual, BODY).bottom(), status.top());
    set_bars(window, cx, "one", PageBars::new());
    absent(&mut visual, &[STATUS, STATUS_ZONE]);
    set_bars(
        window,
        cx,
        "one",
        PageBars::new().status_bar([status_item("branch", "main")]),
    );
    bounds(&mut visual, STATUS);
    close(window, cx, "one");
    absent(&mut visual, &[STATUS, STATUS_ZONE]);
}

#[derive(Default)]
struct PopupDrops(usize);
impl gpui::Global for PopupDrops {}

struct Popup(FocusHandle);
impl Focusable for Popup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}
impl EventEmitter<DismissEvent> for Popup {}
impl Render for Popup {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("page-popup")
            .w(px(120.))
            .h(px(60.))
            .track_focus(&self.0)
    }
}

fn popup_item(id: &'static str, at: Bar) -> Item {
    Item::new(id)
        .at(at)
        .text(id)
        .on_click(Click::popup(|_, cx| {
            let focus = cx.focus_handle().tab_index(0).tab_stop(true);
            cx.new(|cx| {
                cx.on_release(|_, cx| cx.default_global::<PopupDrops>().0 += 1)
                    .detach();
                Popup(focus)
            })
            .into()
        }))
}

#[gpui::test]
fn page_items_run_actions_and_ignore_their_placement(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    set_bars(
        window,
        cx,
        "one",
        PageBars::new()
            .title_bar([
                Item::new("p-action")
                    .at(Bar::Activity(End::Top))
                    .text("Run")
                    .on_click(Click::action(PageAction)),
                Item::new("p-right")
                    .at(Bar::Title(Side::Right))
                    .text("Right"),
            ])
            .status_bar([Item::new("p-status")
                .at(Bar::Title(Side::Left))
                .text("Status")
                .on_click(Click::action(PageAction))]),
    );
    // `at` does not send an item to the Activity Bar or to the other bar.
    absent(&mut visual, &[ACTIVITY]);
    let title = title_zone(&mut visual);
    let status = status_zone(&mut visual);
    for (selector, zone) in [
        ("yard-item-p-action", title),
        ("yard-item-p-right", title),
        ("yard-item-p-status", status),
    ] {
        let item = bounds(&mut visual, selector);
        assert_eq!(zone.intersect(&item), item, "{selector}");
    }
    let (left, right) = (
        bounds(&mut visual, "yard-item-p-action"),
        bounds(&mut visual, "yard-item-p-right"),
    );
    assert!(
        left.right() <= right.left(),
        "items keep their declared order"
    );

    assert_eq!(calls(cx).actions, 0);
    click(&mut visual, "yard-item-p-action");
    assert_eq!(calls(cx).actions, 1);
    click(&mut visual, "yard-item-p-status");
    assert_eq!(calls(cx).actions, 2);

    // The items belong to the page: they go when it does.
    close(window, cx, "one");
    absent(&mut visual, &["yard-item-p-action", "yard-item-p-status"]);
}

#[gpui::test]
fn page_items_open_popups_that_close_with_escape_or_when_the_claim_ends(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    set_bars(
        window,
        cx,
        "one",
        PageBars::new()
            .title_bar([popup_item("p-title", Bar::Status(Side::Right))])
            .status_bar([popup_item("p-status", Bar::Title(Side::Left))]),
    );
    click(&mut visual, "yard-item-p-title");
    app.draw(cx);
    let item = bounds(&mut visual, "yard-item-p-title");
    let popup = bounds(&mut visual, "yard-popup-p-title");
    assert!(
        popup.top() >= item.bottom(),
        "a title bar popup opens below its item"
    );
    press_key(&mut visual, "escape");
    app.draw(cx);
    absent(&mut visual, &["yard-popup-p-title"]);

    click(&mut visual, "yard-item-p-status");
    app.draw(cx);
    let item = bounds(&mut visual, "yard-item-p-status");
    let popup = bounds(&mut visual, "yard-popup-p-status");
    assert!(
        popup.bottom() <= item.top(),
        "a status bar popup opens above its item"
    );
    press_key(&mut visual, "escape");
    app.draw(cx);
    absent(&mut visual, &["yard-popup-p-status"]);

    // Closing the page while its item's popup is open closes the popup too.
    click(&mut visual, "yard-item-p-title");
    app.draw(cx);
    bounds(&mut visual, "yard-popup-p-title");
    close(window, cx, "one");
    absent(&mut visual, &["yard-popup-p-title", "yard-item-p-title"]);
}

fn queue_a_frame(cx: &mut TestAppContext, step: u8) {
    use gpui::{KeyUpEvent, Keystroke};

    let (app, first) = app(cx, pages);
    let mut visual = app.visual(cx);
    if step > 0 {
        open(first, cx, "one");
    }
    if step > 1 {
        both(first, cx, "one");
    }
    dispatch(&mut visual, "yard::NewWindow");
    cx.run_until_parked();
    let second = cx
        .windows()
        .into_iter()
        .find(|window| *window != first)
        .unwrap();
    let mut foreground = VisualTestContext::from_window(second, cx);
    foreground.update(|window, _| window.activate_window());
    cx.run_until_parked();
    draw(second, cx);
    visual.update(|window, cx| {
        window.simulate_next_frame(cx);
    });
    app.draw(cx);
    assert!(!visual.update(|window, _| window.is_window_active()));

    // The operation runs without a frame being drawn by hand afterwards.
    first
        .update(cx, |_, window, cx| {
            let ext = ext(cx);
            match step {
                0 => ext.open_page(window, cx, "one"),
                1 => ext.set_page_bars(
                    window,
                    cx,
                    "one",
                    PageBars::new().title_bar(Tabs::new([tab("a")])),
                ),
                _ => ext.close_page(window, cx, "one"),
            }
        })
        .unwrap();
    cx.run_until_parked();
    let callbacks = visual.update(|window, cx| window.simulate_next_frame(cx));
    assert!(callbacks > 0, "step {step} must wake the inactive window");
    cx.run_until_parked();
    visual.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("f12").unwrap(),
    });
    assert!(!visual.update(|window, _| window.is_window_active()));
    match step {
        0 => {
            bounds(&mut visual, "page-one");
            absent(&mut foreground, &["page-one"]);
        }
        1 => {
            bounds(&mut visual, "yard-tab-a");
            absent(&mut foreground, &[TITLE_ZONE, "yard-tab-a"]);
        }
        _ => {
            absent(&mut visual, &["page-one", TITLE_ZONE]);
        }
    }
}

#[gpui::test]
fn opening_a_page_queues_a_frame_in_an_inactive_window(cx: &mut TestAppContext) {
    queue_a_frame(cx, 0);
}

#[gpui::test]
fn changing_a_claim_queues_a_frame_in_an_inactive_window(cx: &mut TestAppContext) {
    queue_a_frame(cx, 1);
}

#[gpui::test]
fn closing_a_page_queues_a_frame_in_an_inactive_window(cx: &mut TestAppContext) {
    queue_a_frame(cx, 2);
}

fn descendants<'a>(nodes: &'a Map<String, Value>, node: &'a Value, into: &mut Vec<&'a Value>) {
    if let Some(children) = node["children"].as_array() {
        for id in children {
            let child = &nodes[id.as_str().expect("child AccessKit ID")];
            into.push(child);
            descendants(nodes, child, into);
        }
    }
}

fn one_a11y(nodes: &Map<String, Value>, predicate: impl Fn(&Value) -> bool) -> &Value {
    let matches: Vec<_> = nodes
        .values()
        .filter(|node| predicate(&node["aria"]))
        .collect();
    assert_eq!(matches.len(), 1, "{matches:?}; available nodes: {nodes:?}");
    matches[0]
}

fn assert_accessible_root(tree: &Value) {
    let nodes = tree["nodes"].as_object().expect("AccessKit nodes");
    one_a11y(nodes, |aria| {
        aria["role"] == "Main" && aria["label"] == "Document"
    });
}

fn assert_accessible_page_and_tabs(tree: &Value) {
    let nodes = tree["nodes"].as_object().expect("AccessKit nodes");
    one_a11y(nodes, |aria| {
        aria["role"] == "Main" && aria["label"] == "Page One"
    });
    assert!(
        !nodes
            .values()
            .any(|node| node["aria"]["role"] == "Main" && node["aria"]["label"] == "Document")
    );
    let title = one_a11y(nodes, |aria| {
        aria["role"] == "Group" && aria["label"] == "Title Bar"
    });
    let mut in_title = Vec::new();
    descendants(nodes, title, &mut in_title);
    let tab_lists: Vec<_> = in_title
        .iter()
        .copied()
        .filter(|node| node["aria"]["role"] == "TabList")
        .collect();
    assert_eq!(tab_lists.len(), 1, "{in_title:?}");
    let mut tabs = Vec::new();
    descendants(nodes, tab_lists[0], &mut tabs);
    for (label, selected) in [("Alpha", false), ("Bravo", true), ("Charlie", false)] {
        let matches: Vec<_> = tabs
            .iter()
            .filter(|node| node["aria"]["role"] == "Tab" && node["aria"]["label"] == label)
            .collect();
        assert_eq!(matches.len(), 1, "{label}: {tabs:?}");
        assert_eq!(matches[0]["aria"]["selected"], selected, "{label}");
    }
}

// GPUI's test platform does not activate AccessKit. Check the snapshot if the
// platform exposes it, verify no accessibility element warnings are emitted,
// and use the native dump test below for active-screen-reader dumps.
#[gpui::test]
fn headless_page_and_tabs_a11y_tree_reports_main_title_tab_list_and_selected_state_when_available(
    cx: &mut TestAppContext,
) {
    fn a11y_fixture(cx: &mut App, ext: &Extension) {
        pages(cx, ext);
        ext.register_page(cx, Page::new("untitled"), |_, cx| {
            cx.new(|_| gpui::Empty).into()
        });
    }

    capture_logs(|trace| {
        let (app, window) = app(cx, a11y_fixture);
        let mut visual = app.visual(cx);
        let (active, root_tree) =
            visual.update(|window, _| (window.is_a11y_active(), window.debug_a11y_tree_json()));
        if let Some(tree) = root_tree {
            assert_accessible_root(&serde_json::from_str(&tree).unwrap());
        } else {
            assert!(
                !active,
                "an active AccessKit adapter must expose a debug tree"
            );
        }

        open(window, cx, "one");
        set_bars(
            window,
            cx,
            "one",
            PageBars::new().title_bar(
                Tabs::new([
                    Tab::new("a", "Alpha"),
                    Tab::new("b", "Bravo").closable(),
                    Tab::new("c", "Charlie"),
                ])
                .selected("b"),
            ),
        );
        let (active, page_tree) =
            visual.update(|window, _| (window.is_a11y_active(), window.debug_a11y_tree_json()));
        if let Some(tree) = page_tree {
            assert_accessible_page_and_tabs(&serde_json::from_str(&tree).unwrap());
        } else {
            assert!(!active);
        }
        assert!(trace.warnings().is_empty(), "{:?}", trace.warnings());
        trace.assert_no_errors();
    });
}

// Capture Window::debug_a11y_tree_json() with a screen reader active:
// root.json: fresh `pages` window showing the root ("Document");
// page-tabs.json: page "one" ("Page One") open with Tabs Alpha, Bravo (selected, closable), Charlie.
#[test]
#[ignore = "requires native AccessKit dumps with accessibility active"]
fn body_main_region_and_bar_tabs_expose_page_title_tab_list_and_selected_state() {
    let dir =
        std::env::var_os("WINDOW_BARS_PAGES_A11Y_DUMPS").expect("set WINDOW_BARS_PAGES_A11Y_DUMPS");
    let dir = Path::new(&dir);
    let read = |name: &str| -> Value {
        let path = dir.join(name);
        serde_json::from_slice(
            &fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())),
        )
        .unwrap()
    };
    assert_accessible_root(&read("root.json"));
    assert_accessible_page_and_tabs(&read("page-tabs.json"));
}

#[gpui::test]
fn a_page_item_dispatches_its_own_click_when_a_registered_item_has_the_same_id(
    cx: &mut TestAppContext,
) {
    use yard_ui::IconName;

    fn action_details() -> Item {
        Item::new("details")
            .icon(IconName::Check.into())
            .on_click(Click::action(PageAction))
    }

    fn fixture(cx: &mut App, ext: &Extension) {
        pages(cx, ext);
        ext.register_item(cx, popup_item("details", Bar::Title(Side::Right)));
    }

    let (app, window) = app(cx, fixture);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    let marker = |id| Item::new(id).icon(IconName::Check.into());
    set_bars(
        window,
        cx,
        "one",
        PageBars::new().status_bar([
            marker("left-neighbor"),
            action_details(),
            marker("right-neighbor"),
        ]),
    );
    // The colliding item IDs may share a debug selector. Find the page
    // control by the gap between its two distinct neighboring controls.
    let left = bounds(&mut visual, "yard-item-left-neighbor");
    let right = bounds(&mut visual, "yard-item-right-neighbor");
    let target = gpui::point((left.right() + right.left()) / 2., left.center().y);
    assert!(status_zone(&mut visual).contains(&target));
    visual.simulate_click(target, Default::default());
    app.draw(cx);
    assert_eq!(calls(cx).actions, 1);
    absent(&mut visual, &["yard-popup-details"]);
}

#[derive(Clone, Copy)]
enum ClaimChange {
    SwitchPage,
    Replace,
    Release,
}

fn assert_popup_does_not_outlive_its_claim(cx: &mut TestAppContext, change: ClaimChange) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    let action = || {
        Item::new("details")
            .text("Replacement")
            .on_click(Click::action(PageAction))
    };
    open(window, cx, "one");
    set_bars(
        window,
        cx,
        "one",
        PageBars::new().status_bar([popup_item("details", Bar::Status(Side::Center))]),
    );
    set_bars(window, cx, "two", PageBars::new().status_bar([action()]));
    click(&mut visual, "yard-item-details");
    app.draw(cx);
    bounds(&mut visual, "yard-popup-details");

    match change {
        ClaimChange::SwitchPage => open(window, cx, "two"),
        ClaimChange::Replace => set_bars(window, cx, "one", PageBars::new().status_bar([action()])),
        ClaimChange::Release => set_bars(window, cx, "one", PageBars::new()),
    }
    absent(&mut visual, &["yard-popup-details"]);
    assert_eq!(cx.read(|cx| cx.global::<PopupDrops>().0), 1);
    if !matches!(change, ClaimChange::Release) {
        click(&mut visual, "yard-item-details");
        assert_eq!(calls(cx).actions, 1);
    }
}

#[gpui::test]
fn switching_to_a_page_with_the_same_item_id_closes_the_old_popup(cx: &mut TestAppContext) {
    assert_popup_does_not_outlive_its_claim(cx, ClaimChange::SwitchPage);
}

#[gpui::test]
fn replacing_a_popup_item_with_an_action_of_the_same_id_closes_the_popup(cx: &mut TestAppContext) {
    assert_popup_does_not_outlive_its_claim(cx, ClaimChange::Replace);
}

#[gpui::test]
fn releasing_a_claim_closes_its_item_popup(cx: &mut TestAppContext) {
    assert_popup_does_not_outlive_its_claim(cx, ClaimChange::Release);
}

#[gpui::test]
fn old_page_item_focus_handles_are_released_when_the_claim_changes(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    set_bars(
        window,
        cx,
        "one",
        PageBars::new().status_bar([status_item("old", "Old")]),
    );
    let old = control_focus(&mut visual, "yard-item-old").downgrade();
    assert!(old.upgrade().is_some());

    set_bars(
        window,
        cx,
        "one",
        PageBars::new().status_bar([status_item("new", "New")]),
    );
    let replacement_released_old = old.upgrade().is_none();
    let new = control_focus(&mut visual, "yard-item-new").downgrade();
    assert!(new.upgrade().is_some());
    set_bars(window, cx, "one", PageBars::new());
    absent(&mut visual, &["yard-item-old", "yard-item-new"]);
    assert_eq!(
        (replacement_released_old, new.upgrade().is_none()),
        (true, true)
    );
}

#[derive(Default)]
struct PopupFactories(Vec<&'static str>);
impl gpui::Global for PopupFactories {}

#[gpui::test]
fn same_id_page_items_in_both_bars_dispatch_and_anchor_independently(cx: &mut TestAppContext) {
    use yard_ui::IconName;

    fn claim_items(kind: &'static str, left: &'static str, right: &'static str) -> [Item; 3] {
        let marker = |id| Item::new(id).icon(IconName::Check.into());
        let item = marker("details").on_click(Click::popup(move |_, cx| {
            cx.default_global::<PopupFactories>().0.push(kind);
            let focus = cx.focus_handle().tab_index(0).tab_stop(true);
            cx.new(|_| Popup(focus)).into()
        }));
        [marker(left), item, marker(right)]
    }

    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    set_bars(
        window,
        cx,
        "one",
        PageBars::new()
            .title_bar(claim_items("title", "title-before", "title-after"))
            .status_bar(claim_items("status", "status-before", "status-after")),
    );

    let mut opened = Vec::new();
    for (kind, left, right) in [
        ("title", "yard-item-title-before", "yard-item-title-after"),
        (
            "status",
            "yard-item-status-before",
            "yard-item-status-after",
        ),
    ] {
        // Equal-sized icon controls on either side identify the trigger even
        // when both triggers share the same public debug selector.
        let left = bounds(&mut visual, left);
        let right = bounds(&mut visual, right);
        let at = gpui::point((left.right() + right.left()) / 2., left.center().y);
        visual.simulate_click(at, Default::default());
        app.draw(cx);
        let popup = bounds(&mut visual, "yard-popup-details");
        let factory = cx.read(|cx| cx.global::<PopupFactories>().0.last().copied());
        let item_edge = if kind == "title" {
            left.bottom()
        } else {
            left.top()
        };
        let popup_edge = if kind == "title" {
            popup.top()
        } else {
            popup.bottom()
        };
        opened.push((kind, factory, popup_edge - item_edge));
        press_key(&mut visual, "escape");
        app.draw(cx);
        absent(&mut visual, &["yard-popup-details"]);
    }
    assert!(
        opened
            .iter()
            .all(|(kind, factory, gap)| *factory == Some(*kind) && gap.abs() <= px(1.)),
        "popup factory and placement by bar: {opened:?}"
    );
}

fn claim_opaque_item(
    cx: &mut TestAppContext,
    page: &'static str,
    item: &'static str,
    selector: &'static str,
) {
    fn fixture(cx: &mut App, ext: &Extension) {
        pages(cx, ext);
        register_page(cx, ext, "prefix\u{1f}suffix", "Opaque page");
    }
    let (app, window) = app(cx, fixture);
    let mut visual = app.visual(cx);
    open(window, cx, page);
    assert_eq!(open_ids(window, cx), [page]);
    set_bars(
        window,
        cx,
        page,
        PageBars::new().status_bar([Item::new(item)
            .text("Opaque item")
            .on_click(Click::action(PageAction))]),
    );
    click(&mut visual, selector);
    assert_eq!(calls(cx).actions, 1);
}

#[gpui::test]
fn a_page_id_may_contain_a_unit_separator(cx: &mut TestAppContext) {
    claim_opaque_item(cx, "prefix\u{1f}suffix", "command", "yard-item-command");
}

#[gpui::test]
fn a_page_item_id_may_contain_a_unit_separator(cx: &mut TestAppContext) {
    claim_opaque_item(
        cx,
        "one",
        "prefix\u{1f}suffix",
        "yard-item-prefix\u{1f}suffix",
    );
}

#[gpui::test]
fn a_registered_item_id_may_begin_with_a_unit_separator(cx: &mut TestAppContext) {
    fn fixture(cx: &mut App, ext: &Extension) {
        pages(cx, ext);
        ext.register_item(
            cx,
            Item::new("\u{1f}registered")
                .at(Bar::Status(Side::Right))
                .text("Opaque registered item")
                .on_click(Click::action(PageAction)),
        );
    }
    let (app, _) = app(cx, fixture);
    click(&mut app.visual(cx), "yard-item-\u{1f}registered");
    assert_eq!(calls(cx).actions, 1);
}
