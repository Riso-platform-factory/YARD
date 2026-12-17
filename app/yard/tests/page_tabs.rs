//! S43: the shell owns page navigation, independently of the root layout.
#[path = "window_bars_support/pages.rs"]
mod pages;
#[path = "page_tabs_support/mod.rs"]
mod support;
mod window_bars_support;

use gpui::{App, TestAppContext, px};
use pages::*;
use support::*;
use window_bars_support::*;
use yard_shell::Extension;
use yard_test::press_key;

fn menu_collapses_before_selected_tab_is_cut(cx: &mut TestAppContext, page: bool) {
    fn fixture(cx: &mut App, ext: &Extension) {
        yard_shell::force_menu_bar(cx, true);
        yard::menus::register_catalogs(cx);
        counted_root(cx, ext);
        register_page(cx, ext, "one", "Page One");
    }
    let app = builder(yard_app::Bars::default(), fixture)
        .menus(yard::menus::menus)
        .boot(cx);
    let window = app.window().into();
    resize(window, cx, 1200., 900.);
    let mut visual = app.visual(cx);
    cx.update(|cx| yard_shell::set_window_title(cx, "Document"));
    app.draw(cx);
    if page {
        open(window, cx, "one");
    }
    let selector = if page {
        "page-tab:one"
    } else {
        "page-tab:document"
    };
    let full = bounds(&mut visual, selector);
    assert!(full.size.width > px(0.));
    bounds(&mut visual, "app-menu-0");
    let menu = bounds(&mut visual, "yard-menu-bar");
    let [left_caption, right_caption] =
        visual.update(|window, cx| yard_ui::caption_footprint(window, cx));
    // Leave room for the expanded menus but only half the selected tab.
    // The menu must yield its space to the complete selected tab first.
    let narrow = left_caption + menu.size.width + right_caption + full.size.width / 2.;
    resize(window, cx, narrow.into(), 900.);
    app.draw(cx);
    let tab = bounds(&mut visual, selector);
    let strip = bounds(&mut visual, "page-tabs");
    // Compare against the same selected tab at full width, including its
    // label and close button, so a shrunken or truncated tab cannot pass.
    assert_eq!(
        tab.size.width, full.size.width,
        "selected tab label must retain its full width"
    );
    assert_eq!(
        strip.intersect(&tab),
        tab,
        "selected tab must be fully visible after resize"
    );
    assert_eq!(bounds(&mut visual, TITLE).intersect(&tab), tab);
    bounds(&mut visual, "yard-menu-bar-overflow");
    absent(&mut visual, &["app-menu-0"]);
    resize(window, cx, 1200., 900.);
    app.draw(cx);
    absent(&mut visual, &["yard-menu-bar-overflow"]);
    bounds(&mut visual, "app-menu-0");
    bounds(&mut visual, "app-menu-3");
}

#[gpui::test]
fn application_menu_collapses_before_the_root_tab_is_cut(cx: &mut TestAppContext) {
    menu_collapses_before_selected_tab_is_cut(cx, false);
}

#[gpui::test]
fn application_menu_collapses_before_the_selected_page_tab_is_cut(cx: &mut TestAppContext) {
    menu_collapses_before_selected_tab_is_cut(cx, true);
}

#[gpui::test]
fn page_navigation_actions_are_registered(cx: &mut TestAppContext) {
    let (_app, _) = app(cx, pages);
    for name in [
        "yard::SelectNextPage",
        "yard::SelectPreviousPage",
        "yard::ClosePage",
    ] {
        assert!(
            cx.read(|cx| cx.build_action(name, None).is_ok()),
            "missing {name}"
        );
    }
}

#[gpui::test]
fn root_is_the_first_tab_and_cannot_be_closed_by_any_route(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    bounds(&mut visual, "page-tabs");
    bounds(&mut visual, "page-tab:document");
    absent(&mut visual, &["page-tab-close:document"]);
    middle(&mut visual, "page-tab:document");
    close(window, cx, "document");
    dispatch(&mut visual, "yard::ClosePage");
    press_key(&mut visual, CLOSE_KEY);
    draw(window, cx);
    assert_eq!(shown(&mut visual), None);
    bounds(&mut visual, "page-tab:document");
    assert_eq!(cx.windows(), [window]);
}

#[gpui::test]
fn open_inserts_after_selection_and_reopening_selects_without_reordering(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    open(window, cx, "two");
    select(&mut visual, "one");
    open(window, cx, "three");
    assert_eq!(open_ids(window, cx), ["one", "three", "two"]);
    assert_order(&mut visual, &["document", "one", "three", "two"]);
    assert_eq!(shown(&mut visual), Some("three"));
    open(window, cx, "one");
    assert_eq!(open_ids(window, cx), ["one", "three", "two"]);
    assert_eq!(shown(&mut visual), Some("one"));
    for id in ["one", "two", "three"] {
        assert_eq!(constructions(cx, id), 1);
    }
}

#[gpui::test]
fn closing_uses_selection_history_then_left_neighbour_and_keeps_cached_views(
    cx: &mut TestAppContext,
) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    for id in ["one", "two", "three"] {
        open(window, cx, id);
    }
    select(&mut visual, "one");
    select(&mut visual, "three");
    close(window, cx, "two");
    assert_eq!(
        shown(&mut visual),
        Some("three"),
        "closing an unselected tab keeps selection"
    );
    click(&mut visual, "page-tab-close:three");
    draw(window, cx);
    assert_eq!(
        shown(&mut visual),
        Some("one"),
        "return to the previous selection"
    );
    open(window, cx, "two");
    open(window, cx, "three");
    close(window, cx, "two");
    close(window, cx, "three");
    assert_eq!(
        shown(&mut visual),
        Some("one"),
        "missing previous selection falls back left"
    );
    open(window, cx, "three");
    assert_eq!(
        constructions(cx, "three"),
        1,
        "closed views retain their state"
    );
    middle(&mut visual, "page-tab:three");
    draw(window, cx);
    assert_eq!(shown(&mut visual), Some("one"));
    absent(&mut visual, &["page-tab:three", "page-tab-close:three"]);
}

#[gpui::test]
fn page_actions_and_keys_wrap_and_close_only_the_selected_page(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    for id in ["one", "two"] {
        open(window, cx, id);
    }
    for (key, expected) in [
        ("ctrl-tab", None),
        ("ctrl-tab", Some("one")),
        ("ctrl-tab", Some("two")),
        ("ctrl-shift-tab", Some("one")),
        ("ctrl-shift-tab", None),
        ("ctrl-shift-tab", Some("two")),
    ] {
        press_key(&mut visual, key);
        draw(window, cx);
        assert_eq!(shown(&mut visual), expected, "{key}");
    }
    dispatch(&mut visual, "yard::SelectNextPage");
    draw(window, cx);
    assert_eq!(shown(&mut visual), None);
    dispatch(&mut visual, "yard::SelectPreviousPage");
    draw(window, cx);
    assert_eq!(shown(&mut visual), Some("two"));
    press_key(&mut visual, CLOSE_KEY);
    draw(window, cx);
    assert_eq!(open_ids(window, cx), ["one"]);
    assert_eq!(shown(&mut visual), None);
    dispatch(&mut visual, "yard::ClosePage");
    draw(window, cx);
    assert_eq!(shown(&mut visual), None);
    assert_eq!(cx.windows(), [window]);
}

#[gpui::test]
fn escape_belongs_to_the_page_and_does_not_close_it(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    press_key(&mut visual, "escape");
    draw(window, cx);
    assert_eq!(shown(&mut visual), Some("one"));
    bounds(&mut visual, "page-tab:one");
}

#[gpui::test]
fn layout_tab_keys_still_switch_the_focused_root_container(cx: &mut TestAppContext) {
    fn fixture(cx: &mut App, ext: &Extension) {
        register_doc_component(cx, ext);
        ext.place_root(cx, "document", "yard.tabs");
        for id in ["first", "second"] {
            ext.place(cx, id, "probe.doc", "document", "children");
        }
        register_page(cx, ext, "one", "Page One");
    }
    let (app, window) = app(cx, fixture);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    select(&mut visual, "document");
    draw(window, cx);
    click(&mut visual, "first");
    draw(window, cx);
    assert_eq!(
        visual
            .update(|window, cx| yard_shell::focused_node(window, cx).map(|node| node.to_string()))
            .as_deref(),
        Some("first")
    );
    #[cfg(target_os = "macos")]
    press_key(&mut visual, "cmd-}");
    #[cfg(not(target_os = "macos"))]
    press_key(&mut visual, "ctrl-pagedown");
    draw(window, cx);
    assert_eq!(
        cx.read(|cx| yard_shell::selected_tab(cx, "document").map(|id| id.to_string()))
            .as_deref(),
        Some("second")
    );
    assert_eq!(open_ids(window, cx), ["one"]);
    absent(&mut visual, &["page-one"]);
    bounds(&mut visual, "second");
}

#[gpui::test]
fn window_menu_exposes_page_actions(cx: &mut TestAppContext) {
    cx.update(yard::menus::register_catalogs);
    let _app = builder(yard_app::Bars::default(), pages)
        .menus(yard::menus::menus)
        .boot(cx);
    let menus = cx.read(|cx| cx.get_menus().expect("native menus"));
    let window = menus.last().expect("Window menu");
    for (label, action_name) in [
        ("Select Next Page", "yard::SelectNextPage"),
        ("Select Previous Page", "yard::SelectPreviousPage"),
        ("Close Page", "yard::ClosePage"),
    ] {
        assert!(window.items.iter().any(|item| matches!(item, gpui::OwnedMenuItem::Action { name, action, .. } if name == label && action.name() == action_name)), "Window menu missing {label}");
    }
}

#[gpui::test]
fn first_selection_focuses_the_page_and_clicking_back_restores_its_control(
    cx: &mut TestAppContext,
) {
    let (app, window) = app(cx, focus_pages);
    let mut visual = app.visual(cx);
    let root = visual
        .update(|_, cx| yard_shell::node_focus_handle(cx, "document"))
        .expect("root focus");
    visual.update(|window, cx| root.focus(window, cx));
    open(window, cx, "one");
    bounds(&mut visual, "page-tab:one");
    assert_focused(&mut visual, cx, "one", 0);
    let second = control(cx, "one", 1);
    visual.update(|window, cx| second.focus(window, cx));
    open(window, cx, "two");
    assert_focused(&mut visual, cx, "two", 0);
    select(&mut visual, "one");
    draw(window, cx);
    assert_focused(&mut visual, cx, "one", 1);
    press_key(&mut visual, "ctrl-tab");
    draw(window, cx);
    assert_focused(&mut visual, cx, "two", 0);
    press_key(&mut visual, "ctrl-shift-tab");
    draw(window, cx);
    assert_focused(&mut visual, cx, "one", 1);
}

#[gpui::test]
fn selection_leaves_side_bar_focus_alone(cx: &mut TestAppContext) {
    fn fixture(cx: &mut App, ext: &Extension) {
        with_bars(cx, ext);
        for (id, title) in PAGES {
            register_page(cx, ext, id, title);
        }
    }
    let (app, window) = app(cx, fixture);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    open(window, cx, "two");
    dispatch(&mut visual, "yard::ToggleLeftSideBar");
    draw(window, cx);
    let focus = cx.read(|cx| cx.global::<Views>().focus["explorer"].clone());
    visual.update(|window, cx| focus.focus(window, cx));
    select(&mut visual, "one");
    draw(window, cx);
    assert!(visual.update(|window, _| focus.is_focused(window)));
    press_key(&mut visual, "ctrl-tab");
    draw(window, cx);
    assert!(visual.update(|window, _| focus.is_focused(window)));
}

#[gpui::test]
fn selection_leaves_bar_focus_alone(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    open(window, cx, "two");
    let focus = control_focus(&mut visual, "yard-item-probe-title-left");
    select(&mut visual, "one");
    draw(window, cx);
    assert!(visual.update(|window, _| focus.is_focused(window)));
}

#[gpui::test]
fn title_center_items_move_to_the_end_of_the_left_group(cx: &mut TestAppContext) {
    let (app, _) = app(cx, pages);
    let mut visual = app.visual(cx);
    let left = bounds(&mut visual, "yard-title-left");
    let item = bounds(&mut visual, "yard-item-probe-title-center");
    let preceding = bounds(&mut visual, "yard-item-probe-title-left");
    let strip = bounds(&mut visual, "page-tabs");
    assert_eq!(left.intersect(&item), item);
    assert!(preceding.right() <= item.left());
    assert!(item.right() <= strip.left());
}

#[gpui::test]
fn close_buttons_show_for_selection_and_hover_and_closing_hovered_keeps_selection(
    cx: &mut TestAppContext,
) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    open(window, cx, "two");
    bounds(&mut visual, "page-tab-close:two");
    let at = bounds(&mut visual, "page-tab:one").center();
    visual.simulate_mouse_move(at, None, Default::default());
    draw(window, cx);
    bounds(&mut visual, "page-tab-close:one");
    click(&mut visual, "page-tab-close:one");
    draw(window, cx);
    assert_eq!(shown(&mut visual), Some("two"));
    assert_eq!(open_ids(window, cx), ["two"]);
}

#[gpui::test]
fn selected_tab_paints_differently_and_the_paint_follows_selection(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    open(window, cx, "two");
    let before = paint(&mut visual, "page-tab:one");
    assert!(!before.is_empty(), "tabs paint a surface or border");
    select(&mut visual, "one");
    draw(window, cx);
    let body = bounds(&mut visual, BODY).center();
    visual.simulate_mouse_move(body, None, Default::default());
    draw(window, cx);
    let after = paint(&mut visual, "page-tab:one");
    assert_ne!(before, after, "selection changes the painted tab");
    assert_eq!(shown(&mut visual), Some("one"));
}

#[gpui::test]
fn f6_then_arrows_reaches_the_page_tabs(cx: &mut TestAppContext) {
    fn fixture(cx: &mut App, ext: &Extension) {
        counted_root(cx, ext);
        register_page(cx, ext, "one", "Page One");
    }
    let (app, window) = app(cx, fixture);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    bounds(&mut visual, "page-tab:one");
    let page = focus_of(window, cx, "one");
    visual.update(|window, cx| page.focus(window, cx));
    press_key(&mut visual, "f6");
    draw(window, cx);
    let first = visual.update(|window, cx| window.focused(cx));
    assert!(first.is_some());
    press_key(&mut visual, "left");
    draw(window, cx);
    let next = visual.update(|window, cx| window.focused(cx));
    assert!(next.is_some());
    assert_ne!(first, next, "arrows reach another page tab");
    press_key(&mut visual, "right");
    draw(window, cx);
    assert_eq!(visual.update(|window, cx| window.focused(cx)), first);
}

#[gpui::test]
fn overflowing_pages_scroll_and_selection_is_fully_visible(cx: &mut TestAppContext) {
    fn fixture(cx: &mut App, ext: &Extension) {
        counted_root(cx, ext);
        for id in MANY {
            register_page(cx, ext, id, "Long document title");
        }
    }
    let (app, window) = app(cx, fixture);
    let mut visual = app.visual(cx);
    for id in MANY {
        open(window, cx, id);
    }
    let strip = bounds(&mut visual, "page-tabs");
    let last = bounds(&mut visual, "page-tab:t29");
    assert_eq!(strip.intersect(&last), last);
    let root = bounds(&mut visual, "page-tab:document");
    assert!(
        root.left() < strip.left(),
        "opening the last page scrolled the strip"
    );
    press_key(&mut visual, "ctrl-tab");
    draw(window, cx);
    let root = bounds(&mut visual, "page-tab:document");
    assert_eq!(strip.intersect(&root), root);
    press_key(&mut visual, "ctrl-shift-tab");
    draw(window, cx);
    let last = bounds(&mut visual, "page-tab:t29");
    assert_eq!(strip.intersect(&last), last);
    assert!(last.size.width > px(0.));
}

#[gpui::test]
fn status_claim_tracks_selection_and_root_releases_it(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    for (id, item) in [("one", "claim-one"), ("two", "claim-two")] {
        open(window, cx, id);
        set_bars(
            window,
            cx,
            id,
            PageBars::new().status_bar([status_item(item, item)]),
        );
    }
    select(&mut visual, "one");
    draw(window, cx);
    bounds(&mut visual, "yard-item-claim-one");
    absent(&mut visual, &["yard-item-claim-two"]);
    select(&mut visual, "two");
    draw(window, cx);
    bounds(&mut visual, "yard-item-claim-two");
    absent(&mut visual, &["yard-item-claim-one"]);
    select(&mut visual, "document");
    draw(window, cx);
    absent(&mut visual, &[STATUS_ZONE, "yard-item-claim-two"]);
}
