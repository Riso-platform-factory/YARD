//! S43: the shell owns page navigation, independently of the root layout.
#[allow(dead_code)]
#[path = "../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;
#[path = "window_bars_support/pages.rs"]
mod pages;
#[path = "page_tabs_support/mod.rs"]
mod support;
mod window_bars_support;

use gpui::{
    AnyWindowHandle, App, AppContext, FocusHandle, Focusable, Keystroke, Role, TestAppContext,
    VisualTestContext, point, px,
};
use pages::*;
use support::*;
use window_bars_support::*;
use yard_shell::Extension;
use yard_test::press_key;

fn menu_collapses_when_narrow_without_clipping_title_or_selected_tab(
    cx: &mut TestAppContext,
    page: bool,
) {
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
        let full = bounds(&mut visual, "page-tab:one");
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
        let tab = bounds(&mut visual, "page-tab:one");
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
    } else {
        absent(&mut visual, &["page-tabs", "page-tab:document"]);
        let title = bounds(&mut visual, "window-title");
        assert!(title.size.width > px(0.));
        bounds(&mut visual, "app-menu-0");
        let menu = bounds(&mut visual, "yard-menu-bar");
        let [left_caption, right_caption] =
            visual.update(|window, cx| yard_ui::caption_footprint(window, cx));
        let narrow = left_caption + menu.size.width + right_caption + title.size.width - px(16.);
        resize(window, cx, narrow.into(), 900.);
        app.draw(cx);
        absent(&mut visual, &["page-tabs"]);
        bounds(&mut visual, "window-title");
    }
    bounds(&mut visual, "yard-menu-bar-overflow");
    absent(&mut visual, &["app-menu-0"]);
    resize(window, cx, 1200., 900.);
    app.draw(cx);
    absent(&mut visual, &["yard-menu-bar-overflow"]);
    bounds(&mut visual, "app-menu-0");
    bounds(&mut visual, "app-menu-3");
}

#[gpui::test]
fn application_menu_collapses_when_narrow_with_window_title(cx: &mut TestAppContext) {
    menu_collapses_when_narrow_without_clipping_title_or_selected_tab(cx, false);
}

#[gpui::test]
fn application_menu_collapses_before_the_selected_page_tab_is_cut(cx: &mut TestAppContext) {
    menu_collapses_when_narrow_without_clipping_title_or_selected_tab(cx, true);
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
fn root_has_no_tab_and_close_with_no_page_keeps_root_and_window(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    absent(
        &mut visual,
        &["page-tabs", "page-tab:document", "page-tab-close:document"],
    );
    bounds(&mut visual, "window-title");
    close(window, cx, "document");
    dispatch(&mut visual, "yard::ClosePage");
    press_key(&mut visual, CLOSE_KEY);
    draw(window, cx);
    assert_eq!(shown(&mut visual), None);
    bounds(&mut visual, "window-title");
    absent(&mut visual, &["page-tabs", "page-tab:document"]);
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
    assert_order(&mut visual, &["one", "three", "two"]);
    absent(&mut visual, &["page-tab:document", "window-title"]);
    assert_eq!(shown(&mut visual), Some("three"));
    open(window, cx, "one");
    assert_eq!(open_ids(window, cx), ["one", "three", "two"]);
    assert_eq!(shown(&mut visual), Some("one"));
    for id in ["one", "two", "three"] {
        assert_eq!(constructions(cx, id), 1);
    }
}

#[gpui::test]
fn closing_uses_selection_history_then_left_then_right_and_keeps_cached_views(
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
    open(window, cx, "two");
    open(window, cx, "three");
    select(&mut visual, "one");
    close(window, cx, "three");
    close(window, cx, "one");
    assert_eq!(
        shown(&mut visual),
        Some("two"),
        "missing previous selection with no left neighbour falls back right"
    );
    open(window, cx, "three");
    assert_eq!(
        constructions(cx, "three"),
        1,
        "closed views retain their state"
    );
    middle(&mut visual, "page-tab:three");
    draw(window, cx);
    assert_eq!(shown(&mut visual), Some("two"));
    absent(&mut visual, &["page-tab:three", "page-tab-close:three"]);
    close(window, cx, "two");
    assert_eq!(shown(&mut visual), None);
    absent(&mut visual, &["page-tabs"]);
    bounds(&mut visual, "window-title");
}

#[gpui::test]
fn page_actions_and_keys_cycle_pages_only_and_close_selected_page(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    // With no page open, ctrl-tab and ctrl-shift-tab do nothing.
    for key in ["ctrl-tab", "ctrl-shift-tab"] {
        press_key(&mut visual, key);
        draw(window, cx);
        assert_eq!(shown(&mut visual), None, "{key} with no page");
        absent(&mut visual, &["page-tabs"]);
    }
    for id in ["one", "two"] {
        open(window, cx, id);
    }
    for (key, expected) in [
        ("ctrl-tab", Some("one")),
        ("ctrl-tab", Some("two")),
        ("ctrl-shift-tab", Some("one")),
        ("ctrl-shift-tab", Some("two")),
    ] {
        press_key(&mut visual, key);
        draw(window, cx);
        assert_eq!(shown(&mut visual), expected, "{key}");
    }
    dispatch(&mut visual, "yard::SelectNextPage");
    draw(window, cx);
    assert_eq!(shown(&mut visual), Some("one"));
    dispatch(&mut visual, "yard::SelectPreviousPage");
    draw(window, cx);
    assert_eq!(shown(&mut visual), Some("two"));
    press_key(&mut visual, CLOSE_KEY);
    draw(window, cx);
    assert_eq!(open_ids(window, cx), ["one"]);
    assert_eq!(shown(&mut visual), Some("one"));
    // With one page open, cycling keeps that page selected instead of showing root.
    press_key(&mut visual, "ctrl-tab");
    draw(window, cx);
    assert_eq!(shown(&mut visual), Some("one"));
    press_key(&mut visual, CLOSE_KEY);
    draw(window, cx);
    assert!(open_ids(window, cx).is_empty());
    assert_eq!(shown(&mut visual), None);
    absent(&mut visual, &["page-tabs"]);
    bounds(&mut visual, "window-title");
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
    close(window, cx, "one");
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
        visual
            .update(|window, cx| {
                yard_shell::selected_tab(window, cx, "document").map(|id| id.to_string())
            })
            .as_deref(),
        Some("second")
    );
    assert!(open_ids(window, cx).is_empty());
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
    let window = menus
        .iter()
        .find(|menu| menu.name.as_ref() == "Window")
        .expect("Window menu");
    for (label, action_name) in [
        ("Select Next Page", "yard::SelectNextPage"),
        ("Select Previous Page", "yard::SelectPreviousPage"),
        ("Close Tab", "yard::CloseTab"),
    ] {
        assert!(window.items.iter().any(|item| matches!(item, gpui::MenuItem::Action { name, action, .. } if name == label && action.name() == action_name)), "Window menu missing {label}");
    }
}

#[gpui::test]
fn first_selection_focuses_the_page_and_clicking_back_restores_its_control(
    cx: &mut TestAppContext,
) {
    let (app, window) = app(cx, focus_pages);
    let mut visual = app.visual(cx);
    let root = visual
        .update(|window, cx| yard_shell::node_focus_handle(window, cx, "document"))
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
    close(window, cx, "one");
    close(window, cx, "two");
    assert!(
        visual.update(|window, _| root.is_focused(window)),
        "closing the last page restores focus to the root"
    );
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
fn title_center_items_follow_title_without_page_and_move_left_with_page(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    absent(&mut visual, &["page-tabs"]);
    let middle = bounds(&mut visual, "yard-title-middle");
    let title = bounds(&mut visual, "window-title");
    let item = bounds(&mut visual, "yard-item-probe-title-center");
    assert_eq!(middle.intersect(&title), title);
    assert_eq!(middle.intersect(&item), item);
    assert!(title.right() <= item.left());

    open(window, cx, "one");
    absent(&mut visual, &["window-title"]);
    let left = bounds(&mut visual, "yard-title-left");
    let item = bounds(&mut visual, "yard-item-probe-title-center");
    let preceding = bounds(&mut visual, "yard-item-probe-title-left");
    let strip = bounds(&mut visual, "page-tabs");
    assert_eq!(left.intersect(&item), item);
    assert!(preceding.right() <= item.left());
    assert!(item.right() <= strip.left());

    close(window, cx, "one");
    absent(&mut visual, &["page-tabs"]);
    let middle = bounds(&mut visual, "yard-title-middle");
    let title = bounds(&mut visual, "window-title");
    let item = bounds(&mut visual, "yard-item-probe-title-center");
    assert_eq!(middle.intersect(&item), item);
    assert!(title.right() <= item.left());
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
        register_page(cx, ext, "two", "Page Two");
    }
    let (app, window) = app(cx, fixture);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    open(window, cx, "two");
    bounds(&mut visual, "page-tab:two");
    let page = focus_of(window, cx, "two");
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
    let first = bounds(&mut visual, "page-tab:t00");
    assert!(
        first.left() < strip.left(),
        "opening the last page scrolled the strip"
    );
    press_key(&mut visual, "ctrl-tab");
    draw(window, cx);
    let first = bounds(&mut visual, "page-tab:t00");
    assert_eq!(strip.intersect(&first), first);
    press_key(&mut visual, "ctrl-shift-tab");
    draw(window, cx);
    let last = bounds(&mut visual, "page-tab:t29");
    assert_eq!(strip.intersect(&last), last);
    assert!(last.size.width > px(0.));
}

#[gpui::test]
fn status_claim_tracks_selection_and_closing_last_page_releases_it(cx: &mut TestAppContext) {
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
    close(window, cx, "two");
    close(window, cx, "one");
    absent(&mut visual, &[STATUS_ZONE, "yard-item-claim-two"]);
}

fn first_draw_tab_and_strip_bounds(
    window: AnyWindowHandle,
    cx: &mut TestAppContext,
    action: impl FnOnce(&mut gpui::Window, &mut App),
) -> (gpui::accesskit::Rect, gpui::accesskit::Rect, Option<usize>) {
    gpui::VisualTestContext::from_window(window, cx).simulate_accessibility_activation();
    // Ensure no pending refresh from setup triggers an extra draw before `action`.
    window
        .update(cx, |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
    let tree = window
        .update(cx, |_, window, cx| {
            action(window, cx);
            window.draw(cx).clear(cx);
            a11y::last_tree(window)
        })
        .unwrap();
    let nodes = &tree.nodes;
    let strip = nodes
        .iter()
        .find(|(_, node)| node.role() == Role::TabList && node.label() == Some("Pages"))
        .expect("Pages tab list in first draw")
        .1
        .bounds()
        .expect("Pages tab list bounds");
    let selected = nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Tab && node.is_selected() == Some(true))
        .expect("selected page tab in first draw");
    let tab = selected.1.bounds().expect("selected page tab bounds");
    (strip, tab, selected.1.position_in_set())
}

fn assert_tab_inside_strip(
    strip: gpui::accesskit::Rect,
    tab: gpui::accesskit::Rect,
    message: &str,
) {
    assert!(tab.width() > 0., "{message}: tab width must be positive");
    assert!(
        tab.x0 >= strip.x0 && tab.x1 <= strip.x1 && tab.y0 >= strip.y0 && tab.y1 <= strip.y1,
        "{message}: tab {tab:?} must be inside strip {strip:?}"
    );
}

fn settled_overflowing_strip(
    cx: &mut TestAppContext,
) -> (yard_test::TestApp, AnyWindowHandle, VisualTestContext) {
    fn fixture(cx: &mut App, ext: &Extension) {
        counted_root(cx, ext);
        for id in MANY {
            register_page(cx, ext, id, "Long document title");
        }
        register_page(cx, ext, "extra", "Long document title");
    }
    let (app, window) = app(cx, fixture);
    let mut visual = app.visual(cx);
    for id in MANY {
        open(window, cx, id);
    }
    let strip = bounds(&mut visual, "page-tabs");
    let last = bounds(&mut visual, "page-tab:t29");
    assert_eq!(strip.intersect(&last), last);
    let first = bounds(&mut visual, "page-tab:t00");
    assert!(
        first.left() < strip.left(),
        "strip must overflow to the left when settled on the last tab"
    );
    (app, window, visual)
}

#[gpui::test]
fn next_page_key_shows_wrapped_tab_inside_strip_on_first_draw(cx: &mut TestAppContext) {
    let (_app, window, _visual) = settled_overflowing_strip(cx);
    let os = cx.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os("ctrl-tab", os)
        .expect("valid keystroke")
        .with_simulated_ime();
    let (strip, first, pos) = first_draw_tab_and_strip_bounds(window, cx, move |window, cx| {
        window.dispatch_keystroke(keystroke, cx);
    });
    assert_eq!(pos, Some(0), "ctrl-tab should wrap to the first tab");
    assert_tab_inside_strip(
        strip,
        first,
        "wrapped tab must be inside the strip on the first draw",
    );
}

#[gpui::test]
fn open_page_shows_selected_tab_inside_strip_on_first_draw(cx: &mut TestAppContext) {
    let (_app, window, _visual) = settled_overflowing_strip(cx);
    let (strip, opened, pos) = first_draw_tab_and_strip_bounds(window, cx, |window, cx| {
        ext(cx).open_page(window, cx, "extra");
    });
    assert_eq!(pos, Some(MANY.len()), "newly opened tab follows last");
    assert_tab_inside_strip(
        strip,
        opened,
        "newly opened tab must be inside the strip on the first draw",
    );
}

#[gpui::test]
fn closing_selected_page_shows_next_tab_inside_strip_on_first_draw(cx: &mut TestAppContext) {
    let (_app, window, mut visual) = settled_overflowing_strip(cx);
    open(window, cx, "t00");
    open(window, cx, "t29");
    let strip_before = bounds(&mut visual, "page-tabs");
    assert!(bounds(&mut visual, "page-tab:t00").left() < strip_before.left());

    let (strip, first, pos) = first_draw_tab_and_strip_bounds(window, cx, |window, cx| {
        ext(cx).close_page(window, cx, "t29");
    });
    assert_eq!(pos, Some(0), "closing t29 should reselect t00");
    assert_tab_inside_strip(
        strip,
        first,
        "tab selected after close must be inside the strip on the first draw",
    );
}

#[gpui::test]
fn closing_tab_left_of_selected_keeps_selected_tab_inside_strip_on_first_draw(
    cx: &mut TestAppContext,
) {
    let (_app, window, _visual) = settled_overflowing_strip(cx);
    let (strip, last, pos) = first_draw_tab_and_strip_bounds(window, cx, |window, cx| {
        ext(cx).close_page(window, cx, "t00");
    });
    assert_eq!(
        pos,
        Some(MANY.len() - 2),
        "t29 stays selected after t00 closes"
    );
    assert_tab_inside_strip(
        strip,
        last,
        "selected tab must stay inside the strip on the first draw after closing a tab to its left",
    );
}

#[gpui::test]
fn leaving_via_a_side_bar_still_remembers_the_pages_last_control(cx: &mut TestAppContext) {
    fn fixture(cx: &mut App, ext: &Extension) {
        focus_pages(cx, ext);
        register(cx, ext, "explorer", yard_app::SideBar::Left, "Explorer", 0);
    }
    let app = large_app(cx, both_open(), fixture);
    let window = app.window().into();
    let mut visual = app.visual(cx);
    open(window, cx, "two");
    open(window, cx, "one");
    let second = control(cx, "one", 1);
    visual.update(|window, cx| second.focus(window, cx));
    draw(window, cx);
    let side = cx.read(|cx| cx.global::<Views>().focus["explorer"].clone());
    visual.update(|window, cx| side.focus(window, cx));
    draw(window, cx);
    select(&mut visual, "two");
    draw(window, cx);
    assert!(visual.update(|window, _| side.is_focused(window)));
    let next = control(cx, "two", 0);
    visual.update(|window, cx| next.focus(window, cx));
    draw(window, cx);
    select(&mut visual, "one");
    draw(window, cx);
    assert_focused(&mut visual, cx, "one", 1);
}

#[gpui::test]
fn resizing_a_settled_strip_reveals_the_selected_last_tab(cx: &mut TestAppContext) {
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
    let before = bounds(&mut visual, "page-tab:t29");
    assert_eq!(bounds(&mut visual, "page-tabs").intersect(&before), before);
    draw(window, cx);
    resize(window, cx, 700., 900.);
    draw(window, cx);
    let selected = bounds(&mut visual, "page-tab:t29");
    assert_eq!(
        bounds(&mut visual, "page-tabs").intersect(&selected),
        selected,
        "selected tab stays fully visible after the strip narrows without selection changing"
    );
    assert_eq!(open_ids(window, cx).last().map(String::as_str), Some("t29"));
}

type Nodes = Vec<(gpui::accesskit::NodeId, gpui::accesskit::Node)>;
fn nodes(visual: &mut VisualTestContext) -> Nodes {
    visual.simulate_accessibility_activation();
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.update(|window, _| a11y::last_tree(window).nodes)
}
fn click_named(visual: &mut VisualTestContext, role: Role, label: &str) {
    let nodes = nodes(visual);
    let matched: Vec<_> = nodes
        .iter()
        .filter(|(_, node)| node.role() == role && node.label() == Some(label))
        .collect();
    assert_eq!(matched.len(), 1, "one {role:?} named {label}");
    let rect = matched[0].1.bounds().expect("control bounds");
    let scale = visual.update(|window, _| window.scale_factor());
    visual.simulate_click(
        point(
            px((rect.x0 + rect.x1) as f32 / 2. / scale),
            px((rect.y0 + rect.y1) as f32 / 2. / scale),
        ),
        Default::default(),
    );
    visual.run_until_parked();
}

#[gpui::test]
fn a_page_with_the_same_string_id_as_the_root_opens_and_closes_independently(
    cx: &mut TestAppContext,
) {
    fn fixture(cx: &mut App, ext: &Extension) {
        counted_root(cx, ext);
        register_page(cx, ext, "document", "Collision page");
    }
    let (app, window) = app(cx, fixture);
    let mut visual = app.visual(cx);
    let tree = nodes(&mut visual);
    assert!(
        !tree.iter().any(|(_, node)| node.role() == Role::Tab),
        "no root tab before opening the page"
    );
    bounds(&mut visual, "window-title");
    bounds(&mut visual, "document");
    open(window, cx, "document");
    let tree = nodes(&mut visual);
    let tabs: Vec<_> = tree
        .iter()
        .filter(|(_, node)| node.role() == Role::Tab)
        .collect();
    assert_eq!(tabs.len(), 1, "only the registered page has a tab");
    assert_eq!(tabs[0].1.label(), Some("Collision page"));
    assert_eq!(tabs[0].1.is_selected(), Some(true));
    absent(&mut visual, &["window-title"]);
    bounds(&mut visual, "page-document");
    click_named(&mut visual, Role::Button, "Close Collision page");
    draw(window, cx);
    assert!(
        open_ids(window, cx).is_empty(),
        "the colliding page closes normally"
    );
    absent(&mut visual, &["page-document", "page-tabs"]);
    bounds(&mut visual, "window-title");
    bounds(&mut visual, "document");
    close(window, cx, "document");
    dispatch(&mut visual, "yard::ClosePage");
    draw(window, cx);
    bounds(&mut visual, "document");
    assert_eq!(cx.windows(), [window]);
}

struct InputModal(gpui::Entity<yard_ui::TextInput>);
impl Focusable for InputModal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.focus_handle(cx)
    }
}
impl gpui::EventEmitter<gpui::DismissEvent> for InputModal {}
impl yard_ui::ModalView for InputModal {}
impl gpui::Render for InputModal {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{ParentElement, Styled};
        gpui::div().w(px(320.)).child(self.0.clone())
    }
}
fn modal_keeps_key(cx: &mut TestAppContext, key: &str) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    open(window, cx, "two");
    let input = visual.update(|window, cx| {
        let input = cx.new(|cx| yard_ui::TextInput::new(window, cx).label("Modal input"));
        let view = input.clone();
        ext(cx).toggle_modal(window, cx, |_, _| InputModal(view));
        input
    });
    draw(window, cx);
    let focus = cx.read(|cx| input.focus_handle(cx));
    {
        press_key(&mut visual, key);
        draw(window, cx);
        assert_eq!(
            shown(&mut visual),
            Some("two"),
            "{key} must not change pages under the modal"
        );
        assert_eq!(open_ids(window, cx), ["one", "two"]);
        assert!(visual.update(|window, cx| yard_shell::has_modal(window, cx)));
        assert!(visual.update(|window, _| focus.is_focused(window)));
    }
}

#[gpui::test]
fn modal_keeps_next_page_key(cx: &mut TestAppContext) {
    modal_keeps_key(cx, "ctrl-tab");
}
#[gpui::test]
fn modal_keeps_previous_page_key(cx: &mut TestAppContext) {
    modal_keeps_key(cx, "ctrl-shift-tab");
}
#[gpui::test]
fn modal_keeps_close_page_key(cx: &mut TestAppContext) {
    modal_keeps_key(cx, CLOSE_KEY);
}

struct TwoFieldsPage([gpui::Entity<yard_ui::TextInput>; 2]);
#[derive(Default)]
struct SavedPageFields(Option<[gpui::Entity<yard_ui::TextInput>; 2]>);
impl gpui::Global for SavedPageFields {}

impl gpui::Render for TwoFieldsPage {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement, ParentElement, Styled};
        yard_ui::v_flex()
            .size_full()
            .p_4()
            .gap_2()
            .children(self.0.iter().enumerate().map(|(i, input)| {
                gpui::div()
                    .w(px(240.))
                    .debug_selector(move || format!("page-field-{i}"))
                    .child(input.clone())
            }))
    }
}

// Closing and reopening a page whose view stays alive must restore its last focused field.
#[gpui::test]
fn closing_and_reopening_page_restores_its_last_focused_field(cx: &mut TestAppContext) {
    fn fixture(cx: &mut App, ext: &Extension) {
        yard_ui::bind_text_input_keys(cx);
        counted_root(cx, ext);
        ext.register_page(cx, Page::new("fields").title("Fields"), |window, cx| {
            let pair = [
                cx.new(|cx| yard_ui::TextInput::new(window, cx).label("Field 0")),
                cx.new(|cx| yard_ui::TextInput::new(window, cx).label("Field 1")),
            ];
            cx.default_global::<SavedPageFields>().0 = Some(pair.clone());
            cx.new(|_| TwoFieldsPage(pair)).into()
        });
    }
    let (app, window) = app(cx, fixture);
    let mut visual = app.visual(cx);
    open(window, cx, "fields");
    let pair = cx.read(|cx| {
        cx.global::<SavedPageFields>()
            .0
            .clone()
            .expect("page fields created")
    });

    click(&mut visual, "page-field-1");
    draw(window, cx);
    visual.simulate_input("1");
    draw(window, cx);
    assert_eq!(cx.read(|cx| pair[1].read(cx).text().to_owned()), "1");

    close(window, cx, "fields");
    open(window, cx, "fields");
    visual.simulate_input("2");
    draw(window, cx);
    assert_eq!(
        cx.read(|cx| pair[1].read(cx).text().to_owned()),
        "12",
        "reopening a closed page must return typing to its second field"
    );
    assert_eq!(cx.read(|cx| pair[0].read(cx).text().to_owned()), "");
}
