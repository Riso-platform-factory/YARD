//! Contract tests for `c5-tab-focus` (#147), rules 1 and 2.

#[path = "support/tab_focus.rs"]
mod support;

use gpui::{AppContext, TestAppContext, VisualTestContext};
use support::*;
use yard_shell::{self as shell, Extension, Hide, SelectNextTab, SelectPreviousTab, ToggleZoom};
use yard_test::press_key;

fn setup_two_tabs(cx: &mut TestAppContext) -> (Extension, Cards, gpui::WindowHandle<shell::Shell>) {
    let cards = Cards::default();
    let ext = cx.update(|cx| {
        init_shell(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_components(cx, &ext, &cards);
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "a", "tour.fields", "tabs", "children");
        ext.place(cx, "b", "tour.fields", "tabs", "children");
        ext
    });
    let window = open_window(cx);
    (ext, cards, window)
}

fn setup_three_tabs_with_park(
    cx: &mut TestAppContext,
) -> (Extension, Cards, gpui::WindowHandle<shell::Shell>) {
    let cards = Cards::default();
    let ext = cx.update(|cx| {
        init_shell(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_components(cx, &ext, &cards);
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "tabs", "yard.tabs", "root", "children");
        for node in ["a", "b", "c"] {
            ext.place(cx, node, "tour.fields", "tabs", "children");
        }
        ext.place(cx, "park", "yard.tabs", "root", "children");
        ext.place(cx, "p1", "tour.fields", "park", "children");
        ext
    });
    let window = open_window(cx);
    (ext, cards, window)
}

fn setup_item_tabs(
    cx: &mut TestAppContext,
    later: bool,
) -> (
    Extension,
    gpui::Entity<Names>,
    Cards,
    gpui::WindowHandle<shell::Shell>,
) {
    let cards = Cards::default();
    let (ext, model) = cx.update(|cx| {
        init_shell(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        let mut names = Names::new(&["a", "b"]);
        names.later = later;
        let model = cx.new(|_| names);
        ext.provide_window(cx, model.clone());
        register_components(cx, &ext, &cards);
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.item_tabs::<Names>(cx, "tabs");
        ext.place(cx, "name", "tour.fields", "tabs", "children");
        (ext, model)
    });
    let window = open_window(cx);
    (ext, model, cards, window)
}

// Rule 1: clicking a tab enters its first control, and returning restores the last control used.
#[gpui::test]
fn clicking_tabs_focuses_first_then_remembered_field(cx: &mut TestAppContext) {
    let (_ext, cards, window) = setup_two_tabs(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "FIELD-a-1");
    type_text(&mut visual, window, cx, "1");
    assert_eq!(cards.text(window, "a", 1, cx), "1");

    click(&mut visual, window, cx, "TAB-b");
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("b"));
    type_text(&mut visual, window, cx, "hello");
    assert_eq!(
        cards.text(window, "b", 0, cx),
        "hello",
        "selecting b by click must put typing in b's first field"
    );
    assert_eq!(cards.text(window, "b", 1, cx), "");
    assert_eq!(cards.text(window, "a", 1, cx), "1");

    click(&mut visual, window, cx, "TAB-a");
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("a"));
    type_text(&mut visual, window, cx, "2");
    assert_eq!(
        cards.text(window, "a", 1, cx),
        "12",
        "returning to a by click must put typing in a's second field"
    );
    assert_eq!(cards.text(window, "a", 0, cx), "");
}

// Rule 1 & 2: SelectNextTab and SelectPreviousTab from a field pass focus to the new tab's control.
#[gpui::test]
fn next_and_previous_tab_from_field_focus_first_then_remembered_field(cx: &mut TestAppContext) {
    let (_ext, cards, window) = setup_two_tabs(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "FIELD-a-1");
    type_text(&mut visual, window, cx, "A");

    visual.dispatch_action(SelectNextTab);
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("b"));
    type_text(&mut visual, window, cx, "B");
    assert_eq!(
        cards.text(window, "b", 0, cx),
        "B",
        "SelectNextTab must put typing in b's first field"
    );

    click(&mut visual, window, cx, "FIELD-b-1");
    type_text(&mut visual, window, cx, "2");

    visual.dispatch_action(SelectPreviousTab);
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("a"));
    type_text(&mut visual, window, cx, "!");
    assert_eq!(
        cards.text(window, "a", 1, cx),
        "A!",
        "SelectPreviousTab must return typing to a's second field"
    );

    visual.dispatch_action(SelectNextTab);
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("b"));
    type_text(&mut visual, window, cx, "?");
    assert_eq!(
        cards.text(window, "b", 1, cx),
        "2?",
        "SelectNextTab must return typing to b's second field"
    );
}

// Rule 1 & 2: SelectNextTab and SelectPreviousTab dispatched while the container holds focus.
#[gpui::test]
fn next_and_previous_tab_from_focused_container_focus_target_field(cx: &mut TestAppContext) {
    let (_ext, cards, window) = setup_two_tabs(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "FIELD-a-1");
    type_text(&mut visual, window, cx, "a");

    // Focus the container directly and switch before a frame passes focus into `a`.
    focus_container(window, cx, "tabs");
    visual.dispatch_action(SelectNextTab);
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("b"));
    type_text(&mut visual, window, cx, "b0");
    assert_eq!(
        cards.text(window, "b", 0, cx),
        "b0",
        "SelectNextTab from focused container must focus b's first field"
    );

    focus_container(window, cx, "tabs");
    visual.dispatch_action(SelectPreviousTab);
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("a"));
    type_text(&mut visual, window, cx, "!");
    assert_eq!(
        cards.text(window, "a", 1, cx),
        "a!",
        "SelectPreviousTab from focused container must focus a's remembered field"
    );
}

// Rule 1: focusing the tabs container directly passes focus to the selected tab's control.
#[gpui::test]
fn focusing_container_directly_passes_focus_to_selected_tabs_control(cx: &mut TestAppContext) {
    let cards = Cards::default();
    cx.update(|cx| {
        init_shell(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_components(cx, &ext, &cards);
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "tabs", "yard.tabs", "root", "children");
        ext.place(cx, "a", "tour.fields", "tabs", "children");
        ext.place(cx, "b", "tour.fields", "tabs", "children");
        ext.place(cx, "other", "tour.fields", "root", "children");
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    focus_container(window, cx, "tabs");
    draw(window, cx);
    type_text(&mut visual, window, cx, "first");
    assert_eq!(
        cards.text(window, "a", 0, cx),
        "first",
        "focusing container with nothing remembered must pass focus to first field"
    );

    click(&mut visual, window, cx, "FIELD-a-1");
    type_text(&mut visual, window, cx, "1");
    click(&mut visual, window, cx, "FIELD-other-0");
    focus_container(window, cx, "tabs");
    draw(window, cx);
    type_text(&mut visual, window, cx, "2");
    assert_eq!(
        cards.text(window, "a", 1, cx),
        "12",
        "focusing container again must restore a's remembered second field"
    );
    assert_eq!(cards.text(window, "other", 0, cx), "");
}

// Rule 1 (and Hide consequence): clicking the empty part of the tab bar passes focus into the tab.
#[gpui::test]
fn clicking_empty_tab_bar_passes_focus_to_selected_tabs_control(cx: &mut TestAppContext) {
    let cards = Cards::default();
    cx.update(|cx| {
        init_shell(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_components(cx, &ext, &cards);
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "tabs", "yard.tabs", "root", "children");
        ext.place(cx, "a", "tour.fields", "tabs", "children");
        ext.place(cx, "b", "tour.fields", "tabs", "children");
        ext.place(cx, "other", "tour.fields", "root", "children");
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "TABBAR-tabs");
    type_text(&mut visual, window, cx, "fresh");
    assert_eq!(
        cards.text(window, "a", 0, cx),
        "fresh",
        "clicking empty tab bar must focus the selected tab's first field"
    );

    click(&mut visual, window, cx, "FIELD-a-1");
    type_text(&mut visual, window, cx, "1");
    click(&mut visual, window, cx, "FIELD-other-0");
    click(&mut visual, window, cx, "TABBAR-tabs");
    assert_eq!(focused_node_id(&mut visual).as_deref(), Some("a"));
    type_text(&mut visual, window, cx, "2");
    assert_eq!(
        cards.text(window, "a", 1, cx),
        "12",
        "clicking empty tab bar must restore a's remembered field"
    );

    // Consequence: Hide after clicking the empty tab bar hides tab `a`, not the `tabs` container.
    visual.dispatch_action(Hide);
    draw(window, cx);
    assert!(visual.update(|window, cx| shell::is_hidden(window, cx, "a")));
    assert!(!visual.update(|window, cx| shell::is_hidden(window, cx, "tabs")));
}

// Rule 1 protection: a tab whose content has no focusable control leaves focus on the container.
#[gpui::test]
fn tab_without_control_keeps_focus_on_container_and_next_tab_works(cx: &mut TestAppContext) {
    let cards = Cards::default();
    cx.update(|cx| {
        init_shell(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_components(cx, &ext, &cards);
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "plain", "tour.plain", "tabs", "children");
        ext.place(cx, "fields", "tour.fields", "tabs", "children");
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "TABBAR-tabs");
    assert_eq!(focused_node_id(&mut visual).as_deref(), Some("tabs"));

    visual.dispatch_action(SelectNextTab);
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("fields"));

    click(&mut visual, window, cx, "TAB-plain");
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("plain"));
    assert_eq!(
        focused_node_id(&mut visual).as_deref(),
        Some("tabs"),
        "a tab with no control must leave focus on the container"
    );

    visual.dispatch_action(SelectNextTab);
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("fields"));
}

// Rule 2: a new item added by its model after clicking `+` (or pressing Space on `+`) gets typing.
#[gpui::test]
fn new_item_after_new_button_focuses_its_field(cx: &mut TestAppContext) {
    let (_ext, _model, cards, window) = setup_item_tabs(cx, false);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    // Focus in old tab's content, then click `+`.
    click(&mut visual, window, cx, "FIELD-name@a-0");
    click(&mut visual, window, cx, "NEW-tabs");
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("name@new-1"));
    type_text(&mut visual, window, cx, "first");
    assert_eq!(
        cards.text(window, "name@new-1", 0, cx),
        "first",
        "clicking + while focused in old tab must focus the new item's field"
    );

    // Move keyboard focus onto the `+` button itself, then press Space.
    let mut on_new_button = false;
    for _ in 0..10 {
        visual.simulate_keystrokes("tab");
        draw(window, cx);
        if ring_visible_on(&mut visual, "NEW-tabs") {
            on_new_button = true;
            break;
        }
    }
    assert!(on_new_button, "Tab must reach the new-item button");
    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("name@new-2"));
    type_text(&mut visual, window, cx, "second");
    assert_eq!(
        cards.text(window, "name@new-2", 0, cx),
        "second",
        "activating + while it holds focus must focus the new item's field"
    );
}

// Rule 2: a new item whose model notifies later while focus is still in the container gets typing.
#[gpui::test]
fn delayed_new_item_while_focus_is_in_container_focuses_its_field(cx: &mut TestAppContext) {
    let (_ext, model, cards, window) = setup_item_tabs(cx, true);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "FIELD-name@a-1");
    click(&mut visual, window, cx, "NEW-tabs");
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("name@a"));

    cx.update(|cx| model.update(cx, |names, cx| names.apply(cx)));
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("name@new-1"));
    type_text(&mut visual, window, cx, "later");
    assert_eq!(
        cards.text(window, "name@new-1", 0, cx),
        "later",
        "delayed new item added while focus is in container must get typing"
    );
}

// Rule 2: closing, hiding, removing, moving, or emptying the focused tab focuses the takeover tab's remembered field.
#[gpui::test]
fn closing_selected_tab_focuses_takeover_tabs_remembered_field(cx: &mut TestAppContext) {
    let (_ext, cards, window) = setup_three_tabs_with_park(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "TAB-b");
    click(&mut visual, window, cx, "FIELD-b-1");
    type_text(&mut visual, window, cx, "b");
    click(&mut visual, window, cx, "TAB-c");
    click(&mut visual, window, cx, "FIELD-c-0");

    click_close_tab(&mut visual, window, cx, "c");
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("b"));
    type_text(&mut visual, window, cx, "!");
    assert_eq!(
        cards.text(window, "b", 1, cx),
        "b!",
        "closing focused tab c must restore b's remembered second field"
    );
}

#[gpui::test]
fn hiding_selected_tab_focuses_takeover_tabs_remembered_field(cx: &mut TestAppContext) {
    let (ext, cards, window) = setup_three_tabs_with_park(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "TAB-b");
    click(&mut visual, window, cx, "FIELD-b-1");
    type_text(&mut visual, window, cx, "b");
    click(&mut visual, window, cx, "TAB-c");
    click(&mut visual, window, cx, "FIELD-c-0");

    visual.update(|window, cx| ext.set_hidden(window, cx, "c", true));
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("b"));
    type_text(&mut visual, window, cx, "h");
    assert_eq!(
        cards.text(window, "b", 1, cx),
        "bh",
        "hiding focused tab c must restore b's remembered second field"
    );
}

#[gpui::test]
fn removing_selected_tab_focuses_takeover_tabs_remembered_field(cx: &mut TestAppContext) {
    let (ext, cards, window) = setup_three_tabs_with_park(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "TAB-b");
    click(&mut visual, window, cx, "FIELD-b-1");
    type_text(&mut visual, window, cx, "b");
    click(&mut visual, window, cx, "TAB-c");
    click(&mut visual, window, cx, "FIELD-c-0");

    visual.update(|window, cx| ext.remove(window, cx, "c"));
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("b"));
    type_text(&mut visual, window, cx, "r");
    assert_eq!(
        cards.text(window, "b", 1, cx),
        "br",
        "removing focused tab c must restore b's remembered second field"
    );
}

#[gpui::test]
fn moving_selected_tab_away_focuses_takeover_tabs_remembered_field(cx: &mut TestAppContext) {
    let (ext, cards, window) = setup_three_tabs_with_park(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "TAB-b");
    click(&mut visual, window, cx, "FIELD-b-1");
    type_text(&mut visual, window, cx, "b");
    click(&mut visual, window, cx, "TAB-c");
    click(&mut visual, window, cx, "FIELD-c-0");

    visual.update(|window, cx| ext.move_node(window, cx, "c", "park", "children", usize::MAX));
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("b"));
    type_text(&mut visual, window, cx, "m");
    assert_eq!(
        cards.text(window, "b", 1, cx),
        "bm",
        "moving focused tab c away must restore b's remembered second field"
    );
}

#[gpui::test]
fn emptying_selected_tab_focuses_takeover_tabs_remembered_field(cx: &mut TestAppContext) {
    let (_ext, cards, window) = setup_three_tabs_with_park(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "TAB-b");
    click(&mut visual, window, cx, "FIELD-b-1");
    type_text(&mut visual, window, cx, "b");
    click(&mut visual, window, cx, "TAB-c");
    click(&mut visual, window, cx, "FIELD-c-0");

    let card_c = cards.get(window, "c");
    cx.update(|cx| card_c.update(cx, |card, cx| card.set_empty(true, cx)));
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("b"));
    type_text(&mut visual, window, cx, "e");
    assert_eq!(
        cards.text(window, "b", 1, cx),
        "be",
        "emptying focused tab c must restore b's remembered second field"
    );
}

// Rule 2: switching away from a zoomed node inside the container zooms out and focuses the new tab's field.
#[gpui::test]
fn zoomed_node_inside_tabs_zooms_out_and_focuses_new_tabs_field(cx: &mut TestAppContext) {
    let cards = Cards::default();
    cx.update(|cx| {
        init_shell(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_components(cx, &ext, &cards);
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "row", "yard.row", "tabs", "children");
        ext.place(cx, "nested", "tour.fields", "row", "children");
        ext.place(cx, "other", "tour.fields", "tabs", "children");
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "FIELD-nested-1");
    type_text(&mut visual, window, cx, "n");
    visual.dispatch_action(ToggleZoom);
    draw(window, cx);
    assert_eq!(
        visual
            .update(|window, cx| shell::zoomed(window, cx))
            .as_deref(),
        Some("nested")
    );

    visual.dispatch_action(SelectNextTab);
    draw(window, cx);
    assert_eq!(visual.update(|window, cx| shell::zoomed(window, cx)), None);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("other"));
    type_text(&mut visual, window, cx, "next");
    assert_eq!(
        cards.text(window, "other", 0, cx),
        "next",
        "SelectNextTab from zoomed node must zoom out and focus other's first field"
    );

    click(&mut visual, window, cx, "FIELD-other-1");
    visual.dispatch_action(ToggleZoom);
    draw(window, cx);
    assert_eq!(
        visual
            .update(|window, cx| shell::zoomed(window, cx))
            .as_deref(),
        Some("other")
    );

    visual.dispatch_action(SelectPreviousTab);
    draw(window, cx);
    assert_eq!(visual.update(|window, cx| shell::zoomed(window, cx)), None);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("row"));
    type_text(&mut visual, window, cx, "!");
    assert_eq!(
        cards.text(window, "nested", 1, cx),
        "n!",
        "SelectPreviousTab from zoomed node must zoom out and restore nested's second field"
    );
}

fn press_and_draw_mouse(
    visual: &mut VisualTestContext,
    window: gpui::WindowHandle<shell::Shell>,
    cx: &mut TestAppContext,
    sel: &str,
    button: gpui::MouseButton,
) {
    let sel = selector(sel);
    let at = visual
        .debug_bounds(sel)
        .unwrap_or_else(|| panic!("missing {sel}"))
        .center();
    visual.simulate_mouse_move(at, None, gpui::Modifiers::default());
    draw(window, cx);
    visual.simulate_mouse_down(at, button, gpui::Modifiers::default());
    draw(window, cx);
    visual.simulate_mouse_up(at, button, gpui::Modifiers::default());
    draw(window, cx);
}

fn drag_tab_with_draws(
    visual: &mut VisualTestContext,
    window: gpui::WindowHandle<shell::Shell>,
    cx: &mut TestAppContext,
    from_sel: &str,
    to: gpui::Point<gpui::Pixels>,
    cancel_escape: bool,
) {
    let from_sel = selector(from_sel);
    let start = visual
        .debug_bounds(from_sel)
        .unwrap_or_else(|| panic!("missing {from_sel}"))
        .center();
    visual.simulate_mouse_move(start, None, gpui::Modifiers::default());
    draw(window, cx);
    visual.simulate_mouse_down(start, gpui::MouseButton::Left, gpui::Modifiers::default());
    draw(window, cx);
    visual.simulate_mouse_move(
        gpui::point(start.x + gpui::px(5.), start.y),
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    draw(window, cx);
    visual.simulate_mouse_move(to, gpui::MouseButton::Left, gpui::Modifiers::default());
    draw(window, cx);
    if cancel_escape {
        visual.simulate_keystrokes("escape");
        draw(window, cx);
    }
    visual.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::default());
    draw(window, cx);
}

// Closing unselected tab `b` via its close button keeps focus in `a`'s second field.
#[gpui::test]
fn closing_unselected_tab_with_close_button_keeps_focus_in_selected_field(cx: &mut TestAppContext) {
    let (_ext, cards, window) = setup_two_tabs(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "FIELD-a-1");
    type_text(&mut visual, window, cx, "a");

    let tab_b = visual.debug_bounds("TAB-b").expect("TAB-b bounds").center();
    visual.simulate_mouse_move(tab_b, None, gpui::Modifiers::default());
    draw(window, cx);
    press_and_draw_mouse(&mut visual, window, cx, "CLOSE-b", gpui::MouseButton::Left);

    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("a"));
    assert!(visual.debug_bounds("TAB-b").is_none());
    type_text(&mut visual, window, cx, "!");
    assert_eq!(
        cards.text(window, "a", 1, cx),
        "a!",
        "closing unselected tab b with close button must leave typing in a's second field"
    );
}

// Middle-clicking unselected tab `b` to close it keeps focus in `a`'s second field.
#[gpui::test]
fn closing_unselected_tab_with_middle_click_keeps_focus_in_selected_field(cx: &mut TestAppContext) {
    let (_ext, cards, window) = setup_two_tabs(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "FIELD-a-1");
    type_text(&mut visual, window, cx, "a");

    press_and_draw_mouse(&mut visual, window, cx, "TAB-b", gpui::MouseButton::Middle);

    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("a"));
    assert!(visual.debug_bounds("TAB-b").is_none());
    type_text(&mut visual, window, cx, "!");
    assert_eq!(
        cards.text(window, "a", 1, cx),
        "a!",
        "closing unselected tab b with middle click must leave typing in a's second field"
    );
}

// Middle-clicking a required unselected tab keeps focus in `a`'s second field.
#[gpui::test]
fn middle_clicking_required_tab_keeps_focus_in_selected_field(cx: &mut TestAppContext) {
    let cards = Cards::default();
    cx.update(|cx| {
        init_shell(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_components(cx, &ext, &cards);
        ext.register(cx, "tour.req", &[], |node, _, _, cx| {
            let node_name = node.to_string();
            cx.new(|_| PlainCard {
                node: node_name.clone(),
                title: node_name.into(),
            })
            .into()
        });
        ext.register_title::<PlainCard>(cx, "tour.req");
        ext.require(cx, "tour.req");
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "a", "tour.fields", "tabs", "children");
        ext.place(cx, "req", "tour.req", "tabs", "children");
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "FIELD-a-1");
    type_text(&mut visual, window, cx, "a");

    press_and_draw_mouse(
        &mut visual,
        window,
        cx,
        "TAB-req",
        gpui::MouseButton::Middle,
    );

    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("a"));
    assert!(visual.debug_bounds("TAB-req").is_some());
    type_text(&mut visual, window, cx, "!");
    assert_eq!(
        cards.text(window, "a", 1, cx),
        "a!",
        "middle-clicking required tab req must leave typing in a's second field"
    );
}

// Right-clicking a tab header opens its menu without changing the selection; dismissing the menu
// with Escape returns keyboard focus to `a`'s second field.
#[gpui::test]
fn right_clicking_tab_header_keeps_focus_in_selected_field(cx: &mut TestAppContext) {
    let (_ext, cards, window) = setup_two_tabs(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "FIELD-a-1");
    type_text(&mut visual, window, cx, "a");

    press_and_draw_mouse(&mut visual, window, cx, "TAB-b", gpui::MouseButton::Right);

    assert!(
        visual.update(|window, cx| yard_ui::Menu::a11y_nodes(window, cx).is_some()),
        "right-clicking tab header b must open its context menu"
    );
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("a"));
    press_key(&mut visual, "escape");
    draw(window, cx);
    type_text(&mut visual, window, cx, "!");
    assert_eq!(
        cards.text(window, "a", 1, cx),
        "a!",
        "dismissing tab header b's context menu must return typing to a's second field"
    );
}

#[gpui::test]
fn right_clicking_empty_tab_bar_keeps_focus_in_selected_field(cx: &mut TestAppContext) {
    let (_ext, cards, window) = setup_two_tabs(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "FIELD-a-1");
    type_text(&mut visual, window, cx, "a");

    press_and_draw_mouse(
        &mut visual,
        window,
        cx,
        "TABBAR-tabs",
        gpui::MouseButton::Right,
    );

    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("a"));
    type_text(&mut visual, window, cx, "!");
    assert_eq!(
        cards.text(window, "a", 1, cx),
        "a!",
        "right-clicking empty tab bar must leave typing in a's second field"
    );
}

// Dragging tab `b` and dropping on `a`'s header, the empty bar, outside, or cancelling with Escape.
#[gpui::test]
fn drag_drop_on_tab_header_keeps_focus_in_selected_field(cx: &mut TestAppContext) {
    let (_ext, cards, window) = setup_two_tabs(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "FIELD-a-1");
    type_text(&mut visual, window, cx, "a");

    let target = visual.debug_bounds("TAB-a").expect("TAB-a bounds").center();
    drag_tab_with_draws(&mut visual, window, cx, "TAB-b", target, false);

    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("a"));
    type_text(&mut visual, window, cx, "!");
    assert_eq!(
        cards.text(window, "a", 1, cx),
        "a!",
        "dropping dragged tab b on tab a's header must leave typing in a's second field"
    );
}

#[gpui::test]
fn drag_drop_on_empty_tab_bar_keeps_focus_in_selected_field(cx: &mut TestAppContext) {
    let (_ext, cards, window) = setup_two_tabs(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "FIELD-a-1");
    type_text(&mut visual, window, cx, "a");

    let target = visual
        .debug_bounds("TABBAR-tabs")
        .expect("TABBAR-tabs bounds")
        .center();
    drag_tab_with_draws(&mut visual, window, cx, "TAB-b", target, false);

    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("a"));
    type_text(&mut visual, window, cx, "!");
    assert_eq!(
        cards.text(window, "a", 1, cx),
        "a!",
        "dropping dragged tab b on empty bar must leave typing in a's second field"
    );
}

#[gpui::test]
fn drag_drop_outside_targets_keeps_focus_in_selected_field(cx: &mut TestAppContext) {
    let (_ext, cards, window) = setup_two_tabs(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "FIELD-a-1");
    type_text(&mut visual, window, cx, "a");

    let outside = gpui::point(gpui::px(2000.), gpui::px(2000.));
    drag_tab_with_draws(&mut visual, window, cx, "TAB-b", outside, false);

    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("a"));
    assert!(visual.debug_bounds("TAB-b").is_some());
    type_text(&mut visual, window, cx, "!");
    assert_eq!(
        cards.text(window, "a", 1, cx),
        "a!",
        "releasing dragged tab b outside every target must leave typing in a's second field"
    );
}

#[gpui::test]
fn drag_cancelled_with_escape_keeps_focus_in_selected_field(cx: &mut TestAppContext) {
    let (_ext, cards, window) = setup_two_tabs(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "FIELD-a-1");
    type_text(&mut visual, window, cx, "a");

    let outside = gpui::point(gpui::px(500.), gpui::px(500.));
    drag_tab_with_draws(&mut visual, window, cx, "TAB-b", outside, true);

    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("a"));
    assert!(visual.debug_bounds("TAB-b").is_some());
    type_text(&mut visual, window, cx, "!");
    assert_eq!(
        cards.text(window, "a", 1, cx),
        "a!",
        "cancelling drag of tab b with escape must leave typing in a's second field"
    );
}

// Pressing tab `b` and releasing outside the bar without starting a drag.
#[gpui::test]
fn press_tab_released_outside_bar_without_drag_keeps_focus_in_selected_field(
    cx: &mut TestAppContext,
) {
    let (_ext, cards, window) = setup_two_tabs(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "FIELD-a-1");
    type_text(&mut visual, window, cx, "a");

    let start = visual.debug_bounds("TAB-b").expect("TAB-b bounds").center();
    let outside = gpui::point(gpui::px(500.), gpui::px(500.));
    visual.simulate_mouse_move(start, None, gpui::Modifiers::default());
    draw(window, cx);
    visual.simulate_mouse_down(start, gpui::MouseButton::Left, gpui::Modifiers::default());
    draw(window, cx);
    visual.simulate_mouse_up(outside, gpui::MouseButton::Left, gpui::Modifiers::default());
    draw(window, cx);

    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("a"));
    assert!(visual.debug_bounds("TAB-b").is_some());
    type_text(&mut visual, window, cx, "!");
    assert_eq!(
        cards.text(window, "a", 1, cx),
        "a!",
        "releasing a press on tab b outside the bar without drag must leave typing in a's second field"
    );
}

// Ordinary press-and-draw click on tab `b` moves typing to `b`'s first field, and back to `a`'s second.
#[gpui::test]
fn press_and_draw_click_switches_to_b_first_and_back_to_a_second(cx: &mut TestAppContext) {
    let (_ext, cards, window) = setup_two_tabs(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "FIELD-a-1");
    type_text(&mut visual, window, cx, "a");

    press_and_draw_mouse(&mut visual, window, cx, "TAB-b", gpui::MouseButton::Left);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("b"));
    type_text(&mut visual, window, cx, "b0");
    assert_eq!(
        cards.text(window, "b", 0, cx),
        "b0",
        "press-and-draw click on tab b must put typing in b's first field"
    );
    assert_eq!(cards.text(window, "b", 1, cx), "");

    press_and_draw_mouse(&mut visual, window, cx, "TAB-a", gpui::MouseButton::Left);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("a"));
    type_text(&mut visual, window, cx, "!");
    assert_eq!(
        cards.text(window, "a", 1, cx),
        "a!",
        "press-and-draw click back on tab a must put typing in a's second field"
    );
}
