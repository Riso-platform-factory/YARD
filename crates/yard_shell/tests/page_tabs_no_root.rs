//! S47 acceptance tests for `yard_shell`: only pages have tabs, the root has none.

#[allow(dead_code)]
#[path = "../../yard_ui/tests/support/a11y.rs"]
mod a11y;

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, FocusHandle, Global, InteractiveElement,
    IntoElement, ParentElement, Pixels, Render, Role, StatefulInteractiveElement, Styled,
    TestAppContext, VisualTestContext, Window, div, px, size,
};
use std::collections::BTreeMap;
use yard_shell::{
    Bar, Bars, ClosePage, Extension, Item, Meet, Page, SelectNextPage, SelectPreviousPage, Side,
    SideBar, View, open_pages,
};
use yard_test::press_key;

#[cfg(target_os = "macos")]
const CLOSE_KEY: &str = "cmd-w";
#[cfg(not(target_os = "macos"))]
const CLOSE_KEY: &str = "ctrl-w";

type PageControls = BTreeMap<&'static str, [FocusHandle; 2]>;
type A11yNodes = Vec<(gpui::accesskit::NodeId, gpui::accesskit::Node)>;

#[derive(Default)]
struct Controls {
    pages: PageControls,
    side_bar: Option<FocusHandle>,
}

impl Global for Controls {}

struct RootPane {
    selector: String,
    focus: FocusHandle,
}

impl Render for RootPane {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let selector = self.selector.clone();
        div()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .role(Role::Group)
            .track_focus(&self.focus)
            .size_full()
    }
}

struct PageForm {
    selector: &'static str,
    controls: [FocusHandle; 2],
}

impl Render for PageForm {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let selector = self.selector;
        div()
            .id(selector)
            .debug_selector(move || selector.into())
            .size_full()
            .children(self.controls.iter().enumerate().map(|(index, focus)| {
                div()
                    .id(index)
                    .role(Role::Button)
                    .track_focus(focus)
                    .w_20()
                    .h_8()
            }))
    }
}

struct SideView(FocusHandle);

impl Render for SideView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("side-view-control")
            .role(Role::Button)
            .track_focus(&self.0)
            .w_20()
            .h_8()
    }
}

fn draw(window: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector}"))
}

fn assert_inside(outer: Bounds<Pixels>, inner: Bounds<Pixels>, label: &str) {
    assert!(
        inner.left() >= outer.left()
            && inner.top() >= outer.top()
            && inner.right() <= outer.right()
            && inner.bottom() <= outer.bottom(),
        "{label}: {inner:?} is not inside {outer:?}"
    );
}

fn a11y_nodes(visual: &mut VisualTestContext) -> A11yNodes {
    a11y::draw_tree(visual).nodes
}

fn contains_node(
    nodes: &A11yNodes,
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

fn register_pages(cx: &mut App, ext: &Extension) {
    for (id, title, selector) in [
        ("one", "Page One", "page-one"),
        ("two", "Page Two", "page-two"),
        ("three", "Page Three", "page-three"),
    ] {
        ext.register_page(cx, Page::new(id).title(title), move |_, cx| {
            let controls = [
                cx.focus_handle().tab_index(0).tab_stop(true),
                cx.focus_handle().tab_index(0).tab_stop(true),
            ];
            cx.default_global::<Controls>()
                .pages
                .insert(id, controls.clone());
            cx.new(|_| PageForm { selector, controls }).into()
        });
    }
}

fn open_shell(
    cx: &mut TestAppContext,
    bars: Bars,
    setup: impl FnOnce(&mut App, &Extension),
) -> (Extension, AnyWindowHandle, VisualTestContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::configure_bars(cx, bars);
        yard_shell::set_window_title(cx, "Workspace");
    });
    let ext = cx.update(|cx| {
        let ext = Extension::new(cx, "probe").unwrap();
        ext.register(cx, "probe.pane", &[], |node, _, window, cx| {
            let selector = node.to_string();
            let focus = yard_shell::focus_handle(window, cx, &selector)
                .unwrap()
                .tab_index(0)
                .tab_stop(true);
            cx.new(|_| RootPane { selector, focus }).into()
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
    cx.simulate_window_resize(window, size(px(1200.), px(800.)));
    draw(window, cx);
    let visual = VisualTestContext::from_window(window, cx);
    (ext, window, visual)
}

fn open_page(ext: &Extension, window: AnyWindowHandle, cx: &mut TestAppContext, id: &str) {
    window
        .update(cx, |_, window, cx| ext.open_page(window, cx, id))
        .unwrap();
    draw(window, cx);
}

fn close_page(ext: &Extension, window: AnyWindowHandle, cx: &mut TestAppContext, id: &str) {
    window
        .update(cx, |_, window, cx| ext.close_page(window, cx, id))
        .unwrap();
    draw(window, cx);
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let at = bounds(visual, selector).center();
    visual.simulate_click(at, Default::default());
    visual.run_until_parked();
}

#[gpui::test]
fn root_alone_shows_centered_window_title_and_no_tab_list(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_shell(cx, Bars::default(), |cx, ext| {
        ext.place_root(cx, "root", "probe.pane");
        register_pages(cx, ext);
    });

    assert!(
        visual
            .update(|window, cx| open_pages(window, cx))
            .is_empty()
    );
    assert!(
        visual.debug_bounds("page-tabs").is_none(),
        "no tab list while no page is open"
    );
    assert!(
        visual.debug_bounds("page-tab:root").is_none(),
        "the root gets no tab"
    );
    let title = bounds(&mut visual, "window-title");
    let middle = bounds(&mut visual, "yard-title-middle");
    let bar = bounds(&mut visual, "yard-title-bar");
    assert_inside(middle, title, "window-title inside middle");
    assert!(
        (title.center().x - bar.center().x).abs() <= px(2.),
        "window title should be centered in the title bar: title={title:?}, bar={bar:?}"
    );
    assert!(visual.debug_bounds("root").is_some());

    open_page(&ext, window, cx, "one");
    assert!(
        visual.debug_bounds("window-title").is_none(),
        "opening a page hides the window title"
    );
    assert!(visual.debug_bounds("page-tabs").is_some());
    assert!(visual.debug_bounds("page-tab:one").is_some());
    assert!(visual.debug_bounds("page-tab:root").is_none());
    assert!(visual.debug_bounds("page-one").is_some());

    close_page(&ext, window, cx, "one");
    assert!(
        visual
            .update(|window, cx| open_pages(window, cx))
            .is_empty()
    );
    assert!(
        visual.debug_bounds("page-tabs").is_none(),
        "closing the last page removes the tab list"
    );
    assert!(
        visual.debug_bounds("window-title").is_some(),
        "closing the last page restores the window title"
    );
    assert!(visual.debug_bounds("root").is_some());
}

#[gpui::test]
fn closing_the_last_page_restores_root_title_and_focus_rules(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_shell(
        cx,
        Bars::default().open_at_first(SideBar::Left),
        |cx, ext| {
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "left-pane", "probe.pane", "root", "children");
            ext.place(cx, "right-pane", "probe.pane", "root", "children");
            register_pages(cx, ext);
            ext.register_view(
                cx,
                View::new("explorer").at(SideBar::Left).title("Explorer"),
                |_, cx| {
                    let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                    cx.default_global::<Controls>().side_bar = Some(focus.clone());
                    cx.new(|_| SideView(focus)).into()
                },
            );
        },
    );

    let left = visual
        .update(|window, cx| yard_shell::node_focus_handle(window, cx, "left-pane"))
        .expect("left-pane focus");
    let right = visual
        .update(|window, cx| yard_shell::node_focus_handle(window, cx, "right-pane"))
        .expect("right-pane focus");

    // 1. Focus remembered root control -> open page -> close last page -> focus returns to right.
    visual.update(|window, cx| right.focus(window, cx));
    draw(window, cx);
    open_page(&ext, window, cx, "one");
    let page_control = cx.read(|cx| cx.global::<Controls>().pages["one"][0].clone());
    assert!(visual.update(|window, _| page_control.is_focused(window)));

    close_page(&ext, window, cx, "one");
    assert!(visual.debug_bounds("window-title").is_some());
    assert!(visual.debug_bounds("page-tabs").is_none());
    assert!(
        visual.update(|window, _| right.is_focused(window)),
        "closing the last page must restore the root's remembered control"
    );

    // 2. Focus nowhere (blurred) -> closing the last page still returns focus to remembered control.
    open_page(&ext, window, cx, "one");
    visual.update(|window, cx| window.blur(cx));
    close_page(&ext, window, cx, "one");
    assert!(
        visual.update(|window, _| right.is_focused(window)),
        "closing the last page from nowhere must restore the root's remembered control"
    );

    // 3. Focus in a side bar stays in the side bar when the last page closes.
    open_page(&ext, window, cx, "one");
    let side_bar_focus = cx.read(|cx| cx.global::<Controls>().side_bar.clone().unwrap());
    visual.update(|window, cx| side_bar_focus.focus(window, cx));
    draw(window, cx);
    close_page(&ext, window, cx, "one");
    assert!(
        visual.update(|window, _| side_bar_focus.is_focused(window)),
        "closing the last page must leave side bar focus alone"
    );

    // 4. Remembered root control removed -> falls back to the root's first focusable control.
    visual.update(|window, cx| right.focus(window, cx));
    draw(window, cx);
    open_page(&ext, window, cx, "one");
    visual.update(|window, cx| ext.remove(window, cx, "right-pane"));
    draw(window, cx);
    close_page(&ext, window, cx, "one");
    assert!(
        visual.update(|window, _| left.is_focused(window)),
        "when remembered root control is gone, focus must fall back to the root's first control"
    );
}

#[gpui::test]
fn remembered_root_control_survives_window_blur_and_draw_before_page_open(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_shell(cx, Bars::default(), |cx, ext| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "left-pane", "probe.pane", "root", "children");
        ext.place(cx, "right-pane", "probe.pane", "root", "children");
        register_pages(cx, ext);
    });

    let left = visual
        .update(|window, cx| yard_shell::node_focus_handle(window, cx, "left-pane"))
        .expect("left-pane focus");
    let right = visual
        .update(|window, cx| yard_shell::node_focus_handle(window, cx, "right-pane"))
        .expect("right-pane focus");

    // 1. Focus the second root control.
    visual.update(|window, cx| right.focus(window, cx));
    assert!(
        visual.update(|window, _| right.is_focused(window)),
        "second root control should be focused before blurring"
    );

    // 2. Blur the window, then 3. draw (the shell's fallback focus handle becomes active).
    visual.update(|window, cx| window.blur(cx));
    draw(window, cx);
    assert!(
        visual.update(|window, cx| {
            window.focused(cx).is_some() && !left.is_focused(window) && !right.is_focused(window)
        }),
        "after blur and draw, shell fallback focus should replace root control focus"
    );

    // 4. Open a page, then close it -> focus returns to the second root control.
    open_page(&ext, window, cx, "one");
    let page_control = cx.read(|cx| cx.global::<Controls>().pages["one"][0].clone());
    assert!(
        visual.update(|window, _| page_control.is_focused(window)),
        "opening a page after a window blur must move focus into the page"
    );

    close_page(&ext, window, cx, "one");
    assert!(
        visual.update(|window, _| right.is_focused(window)),
        "closing the page must return focus to the second root control remembered before the blur"
    );
    assert!(
        !visual.update(|window, _| left.is_focused(window)),
        "focus must not fall back to the first root control"
    );
}

#[gpui::test]
fn closing_order_follows_previous_then_left_then_right_then_root(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_shell(cx, Bars::default(), |cx, ext| {
        ext.place_root(cx, "root", "probe.pane");
        register_pages(cx, ext);
    });

    // Open one, two, three. Select one, then three -> three's previous is one.
    open_page(&ext, window, cx, "one");
    open_page(&ext, window, cx, "two");
    open_page(&ext, window, cx, "three");
    click(&mut visual, "page-tab:one");
    draw(window, cx);
    click(&mut visual, "page-tab:three");
    draw(window, cx);

    // Closing unselected page keeps selection.
    close_page(&ext, window, cx, "two");
    assert_eq!(
        visual.update(|window, cx| open_pages(window, cx)),
        ["one", "three"]
    );
    assert!(visual.debug_bounds("page-three").is_some());

    // Closing selected page selects its previous selection ("one").
    close_page(&ext, window, cx, "three");
    assert_eq!(visual.update(|window, cx| open_pages(window, cx)), ["one"]);
    assert!(visual.debug_bounds("page-one").is_some());

    // Reopen two and three (order: [one, two, three]).
    // Close two (unselected), then close three (its previous was two, now gone) -> left neighbour "one".
    open_page(&ext, window, cx, "two");
    open_page(&ext, window, cx, "three");
    close_page(&ext, window, cx, "two");
    close_page(&ext, window, cx, "three");
    assert_eq!(visual.update(|window, cx| open_pages(window, cx)), ["one"]);
    assert!(visual.debug_bounds("page-one").is_some());

    // Right neighbour fallback: open two, three; select one (previous = three),
    // close three (so one's previous is gone), then close one (index 0, no left neighbour) -> right neighbour "two".
    open_page(&ext, window, cx, "two");
    open_page(&ext, window, cx, "three");
    click(&mut visual, "page-tab:one");
    draw(window, cx);
    close_page(&ext, window, cx, "three");
    assert_eq!(
        visual.update(|window, cx| open_pages(window, cx)),
        ["one", "two"]
    );
    assert!(visual.debug_bounds("page-one").is_some());
    close_page(&ext, window, cx, "one");
    assert_eq!(visual.update(|window, cx| open_pages(window, cx)), ["two"]);
    assert!(
        visual.debug_bounds("page-two").is_some(),
        "closing the first page with no live previous selection must select its right neighbour"
    );

    // Closing the last page shows the root again.
    close_page(&ext, window, cx, "two");
    assert!(
        visual
            .update(|window, cx| open_pages(window, cx))
            .is_empty()
    );
    assert!(visual.debug_bounds("root").is_some());
    assert!(visual.debug_bounds("page-tabs").is_none());
    assert!(visual.debug_bounds("window-title").is_some());
}

#[gpui::test]
fn page_cycle_keys_cycle_through_pages_only_and_do_nothing_with_no_page(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_shell(cx, Bars::default(), |cx, ext| {
        ext.place_root(cx, "root", "probe.pane");
        register_pages(cx, ext);
    });

    // With no page open, ctrl-tab / ctrl-shift-tab and actions do nothing.
    for key in ["ctrl-tab", "ctrl-shift-tab"] {
        press_key(&mut visual, key);
        draw(window, cx);
        assert!(
            visual
                .update(|window, cx| open_pages(window, cx))
                .is_empty()
        );
        assert!(visual.debug_bounds("root").is_some());
        assert!(visual.debug_bounds("page-tabs").is_none());
    }
    visual.dispatch_action(SelectNextPage);
    draw(window, cx);
    visual.dispatch_action(SelectPreviousPage);
    draw(window, cx);
    assert!(visual.debug_bounds("root").is_some());
    assert!(visual.debug_bounds("page-tabs").is_none());

    // With one page open, ctrl-tab / ctrl-shift-tab stay on that page (never visit root).
    open_page(&ext, window, cx, "one");
    for key in ["ctrl-tab", "ctrl-shift-tab"] {
        press_key(&mut visual, key);
        draw(window, cx);
        assert!(
            visual.debug_bounds("page-one").is_some(),
            "{key} with one page open must keep that page selected, not show root"
        );
    }

    // With three pages open, cycle wraps across pages only (never visits root).
    open_page(&ext, window, cx, "two");
    open_page(&ext, window, cx, "three");
    assert!(visual.debug_bounds("page-three").is_some());
    for (key, expected) in [
        ("ctrl-tab", "page-one"),
        ("ctrl-tab", "page-two"),
        ("ctrl-tab", "page-three"),
        ("ctrl-tab", "page-one"),
        ("ctrl-shift-tab", "page-three"),
        ("ctrl-shift-tab", "page-two"),
        ("ctrl-shift-tab", "page-one"),
    ] {
        press_key(&mut visual, key);
        draw(window, cx);
        assert!(
            visual.debug_bounds(expected).is_some(),
            "{key} must select {expected}"
        );
        assert!(visual.debug_bounds("root").is_none());
    }

    // Close all pages with ClosePage / close key -> root shows; another close does nothing.
    for _ in 0..3 {
        press_key(&mut visual, CLOSE_KEY);
        draw(window, cx);
    }
    assert!(
        visual
            .update(|window, cx| open_pages(window, cx))
            .is_empty()
    );
    assert!(visual.debug_bounds("root").is_some());
    assert!(visual.debug_bounds("window-title").is_some());
    visual.dispatch_action(ClosePage);
    press_key(&mut visual, CLOSE_KEY);
    draw(window, cx);
    assert_eq!(cx.windows(), [window]);
    assert!(visual.debug_bounds("root").is_some());
}

#[gpui::test]
fn center_items_follow_title_without_page_and_move_left_with_a_page(cx: &mut TestAppContext) {
    for meet in [Meet::Plain, Meet::Joined] {
        let mut run = cx.new_app();
        let bars = if meet == Meet::Joined {
            Bars::default()
                .title_bar(Meet::Joined)
                .open_at_first(SideBar::Left)
        } else {
            Bars::default()
        };
        let (ext, window, mut visual) = open_shell(&mut run, bars, |cx, ext| {
            ext.place_root(cx, "root", "probe.pane");
            register_pages(cx, ext);
            ext.register_item(
                cx,
                Item::new("title-left")
                    .at(Bar::Title(Side::Left))
                    .text("Left"),
            );
            ext.register_item(
                cx,
                Item::new("title-center")
                    .at(Bar::Title(Side::Center))
                    .text("Center"),
            );
            if meet == Meet::Joined {
                ext.register_view(
                    cx,
                    View::new("explorer").at(SideBar::Left).title("Explorer"),
                    |_, cx| {
                        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                        cx.new(|_| SideView(focus)).into()
                    },
                );
            }
        });

        // No page open: window-title and center item are both in yard-title-middle, item after title.
        assert!(visual.debug_bounds("page-tabs").is_none());
        let middle = bounds(&mut visual, "yard-title-middle");
        let title = bounds(&mut visual, "window-title");
        let center = bounds(&mut visual, "yard-item-title-center");
        assert_inside(middle, title, "title inside middle");
        assert_inside(middle, center, "center item inside middle");
        assert!(
            title.right() <= center.left(),
            "{meet:?}: center item must sit after window-title ({title:?} vs {center:?})"
        );

        // Open a page: window-title hidden, center item moves as page-tabs point 1 says.
        open_page(&ext, window, &mut run, "one");
        assert!(visual.debug_bounds("window-title").is_none());
        let left_group = bounds(&mut visual, "yard-title-left");
        let left_item = bounds(&mut visual, "yard-item-title-left");
        let center = bounds(&mut visual, "yard-item-title-center");
        let tabs = bounds(&mut visual, "page-tabs");
        assert!(center.right() <= tabs.left());
        if meet == Meet::Plain {
            assert_inside(left_group, center, "plain center item moves to left group");
            assert!(left_item.right() <= center.left());
        } else {
            assert_eq!(
                center.left(),
                left_group.right(),
                "joined center item follows the fixed left group before page-tabs"
            );
        }

        // Close the last page: center item returns to the middle after window-title.
        close_page(&ext, window, &mut run, "one");
        assert!(visual.debug_bounds("page-tabs").is_none());
        let middle = bounds(&mut visual, "yard-title-middle");
        let title = bounds(&mut visual, "window-title");
        let center = bounds(&mut visual, "yard-item-title-center");
        assert_inside(middle, title, "restored title inside middle");
        assert_inside(middle, center, "restored center item inside middle");
        assert!(title.right() <= center.left());
    }
}

#[gpui::test]
fn accessibility_has_no_pages_list_without_page_and_names_body_by_window_title(
    cx: &mut TestAppContext,
) {
    let (ext, window, mut visual) = open_shell(cx, Bars::default(), |cx, ext| {
        ext.place_root(cx, "root", "probe.pane");
        register_pages(cx, ext);
    });

    // No page open: no "Pages" tab list, no Tab, title is plain text in Title Bar group,
    // and body (`main`) is named by the window's title.
    let nodes = a11y_nodes(&mut visual);
    assert!(
        !nodes
            .iter()
            .any(|(_, node)| node.role() == Role::TabList && node.label() == Some("Pages")),
        "no Pages tab list with no page open"
    );
    assert!(
        !nodes.iter().any(|(_, node)| node.role() == Role::Tab),
        "no Tab nodes with no page open"
    );
    assert!(
        nodes
            .iter()
            .any(|(_, node)| node.role() == Role::Group && node.label() == Some("Title Bar")),
        "Title Bar group"
    );
    assert!(
        nodes
            .iter()
            .any(|(_, node)| node.role() == Role::Label && node.label() == Some("Workspace")),
        "window title as plain text label"
    );
    assert_inside(
        bounds(&mut visual, "yard-title-bar"),
        bounds(&mut visual, "window-title"),
        "window title lies inside the Title Bar",
    );
    assert!(
        nodes
            .iter()
            .any(|(_, node)| node.role() == Role::Main && node.label() == Some("Workspace")),
        "body main landmark must be named by the window title when no page is open"
    );
    assert_eq!(a11y::main_landmark_label(&nodes), Some("Workspace"));

    // Open a page: Pages tab list appears with only the open page, title plain text goes,
    // and body (`main`) is named by the selected page's title.
    open_page(&ext, window, cx, "one");
    let nodes = a11y_nodes(&mut visual);
    let list = nodes
        .iter()
        .find(|(_, node)| node.role() == Role::TabList && node.label() == Some("Pages"))
        .expect("Pages tab list while a page is open");
    let tabs: Vec<_> = nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Tab)
        .collect();
    assert_eq!(tabs.len(), 1, "only open pages have tabs");
    assert_eq!(tabs[0].1.label(), Some("Page One"));
    assert_eq!(tabs[0].1.is_selected(), Some(true));
    assert!(contains_node(&nodes, list.0, tabs[0].0));
    assert!(
        !nodes
            .iter()
            .any(|(_, node)| node.role() == Role::Label && node.label() == Some("Workspace")),
        "window title is not drawn while a page is open"
    );
    assert!(
        visual.debug_bounds("window-title").is_none(),
        "window-title bounds absent while a page is open"
    );
    assert!(
        nodes
            .iter()
            .any(|(_, node)| node.role() == Role::Main && node.label() == Some("Page One")),
        "body main landmark is named by the selected page"
    );

    // Close the last page: Pages tab list goes away, title and main return to the window title.
    close_page(&ext, window, cx, "one");
    let nodes = a11y_nodes(&mut visual);
    assert!(
        !nodes
            .iter()
            .any(|(_, node)| node.role() == Role::TabList && node.label() == Some("Pages"))
    );
    assert!(!nodes.iter().any(|(_, node)| node.role() == Role::Tab));
    assert!(
        nodes
            .iter()
            .any(|(_, node)| node.role() == Role::Main && node.label() == Some("Workspace"))
    );
}
