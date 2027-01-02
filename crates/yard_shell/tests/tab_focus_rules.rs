//! Contract tests for `c5-tab-focus` (#147), rules 3, 4, 5, and 6.

#[path = "support/tab_focus.rs"]
mod support;

use gpui::{AnyWindowHandle, AppContext, Focusable, TestAppContext, VisualTestContext};
use support::*;
use yard_shell::{self as shell, Bars, Extension, Page, SelectNextTab, SideBar, View};

fn setup_item_tabs_with_other(
    cx: &mut TestAppContext,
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
        names.later = true;
        let model = cx.new(|_| names);
        ext.provide_window(cx, model.clone());
        register_components(cx, &ext, &cards);
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "other", "tour.fields", "root", "children");
        ext.place(cx, "tabs", "yard.tabs", "root", "children");
        ext.item_tabs::<Names>(cx, "tabs");
        ext.place(cx, "name", "tour.fields", "tabs", "children");
        (ext, model)
    });
    let window = open_window(cx);
    (ext, model, cards, window)
}

// Rule 3: arrows, Home, and End on a focused tab header keep focus on the header even with fields in the content.
#[gpui::test]
fn tab_header_arrows_home_and_end_keep_focus_on_header_with_fields(cx: &mut TestAppContext) {
    let cards = Cards::default();
    cx.update(|cx| {
        init_shell(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_components(cx, &ext, &cards);
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "other", "tour.fields", "root", "children");
        ext.place(cx, "tabs", "yard.tabs", "root", "children");
        for node in ["a", "b", "c"] {
            ext.place(cx, node, "tour.fields", "tabs", "children");
        }
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    // Start in `other` and Tab into the tab list on `TAB-a`.
    click(&mut visual, window, cx, "FIELD-other-1");
    let mut entered = false;
    for _ in 0..8 {
        visual.simulate_keystrokes("tab");
        draw(window, cx);
        if ring_visible_on(&mut visual, "TAB-a") {
            entered = true;
            break;
        }
    }
    assert!(entered, "Tab must reach tab header TAB-a");

    for (key, expected_tab) in [
        ("right", "b"),
        ("right", "c"),
        ("left", "b"),
        ("home", "a"),
        ("end", "c"),
    ] {
        visual.simulate_keystrokes(key);
        draw(window, cx);
        assert_eq!(
            selected(window, cx, "tabs").as_deref(),
            Some(expected_tab),
            "{key} must select {expected_tab}"
        );
        assert!(
            ring_visible_on(&mut visual, &format!("TAB-{expected_tab}")),
            "{key} must keep focus on header TAB-{expected_tab}"
        );
        for field in [0, 1] {
            let input = cards.field(window, expected_tab, field, cx);
            let handle = cx.read(|cx| input.focus_handle(cx));
            assert!(
                !is_focused(&mut visual, &handle),
                "{key} must not move focus into {expected_tab}'s field {field}"
            );
        }
    }

    // Tab leaves the header and continues into `c`'s first field.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    type_text(&mut visual, window, cx, "ok");
    assert_eq!(
        cards.text(window, "c", 0, cx),
        "ok",
        "Tab from header TAB-c must move focus into c's first field"
    );
}

// Rule 4: a new item (or selection change) while focus is in another node leaves focus there.
#[gpui::test]
fn new_item_while_focus_is_in_another_node_leaves_focus_there(cx: &mut TestAppContext) {
    let (_ext, model, cards, window) = setup_item_tabs_with_other(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "NEW-tabs");
    click(&mut visual, window, cx, "FIELD-other-0");
    type_text(&mut visual, window, cx, "keep");

    cx.update(|cx| model.update(cx, |names, cx| names.apply(cx)));
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("name@new-1"));

    type_text(&mut visual, window, cx, "ing");
    assert_eq!(
        cards.text(window, "other", 0, cx),
        "keeping",
        "typing must stay in other node's field"
    );
    assert_eq!(cards.text(window, "name@new-1", 0, cx), "");
}

// Rule 4: a new item while focus is in a side bar view leaves focus there.
#[gpui::test]
fn new_item_while_focus_is_in_side_bar_leaves_focus_there(cx: &mut TestAppContext) {
    let cards = Cards::default();
    let side_input = std::rc::Rc::new(std::cell::RefCell::new(None));
    let side_slot = side_input.clone();
    let model = cx.update(|cx| {
        init_shell(cx);
        shell::configure_bars(cx, Bars::default().open_at_first(SideBar::Left));
        let ext = Extension::new(cx, "tour").unwrap();
        let mut names = Names::new(&["a", "b"]);
        names.later = true;
        let model = cx.new(|_| names);
        ext.provide_window(cx, model.clone());
        register_components(cx, &ext, &cards);
        ext.register_view(
            cx,
            View::new("explorer").at(SideBar::Left).title("Explorer"),
            move |window, cx| {
                let view = cx.new(|cx| InputSideView::new(window, cx));
                *side_slot.borrow_mut() = Some(view.read(cx).input.clone());
                view.into()
            },
        );
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.item_tabs::<Names>(cx, "tabs");
        ext.place(cx, "name", "tour.fields", "tabs", "children");
        model
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let side_input = side_input.borrow().clone().expect("side bar input created");

    click(&mut visual, window, cx, "NEW-tabs");
    click(&mut visual, window, cx, "SIDE-FIELD");
    type_text(&mut visual, window, cx, "side");

    cx.update(|cx| model.update(cx, |names, cx| names.apply(cx)));
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("name@new-1"));

    type_text(&mut visual, window, cx, "bar");
    assert_eq!(
        input_text(cx, &side_input),
        "sidebar",
        "typing must stay in the side bar's field"
    );
    assert_eq!(cards.text(window, "name@new-1", 0, cx), "");
}

// Rule 4: a new item while focus is in a page over the root leaves focus there.
#[gpui::test]
fn new_item_while_focus_is_in_page_over_root_leaves_focus_there(cx: &mut TestAppContext) {
    let cards = Cards::default();
    let page_input = std::rc::Rc::new(std::cell::RefCell::new(None));
    let page_slot = page_input.clone();
    let (ext, model) = cx.update(|cx| {
        init_shell(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        let mut names = Names::new(&["a", "b"]);
        names.later = true;
        let model = cx.new(|_| names);
        ext.provide_window(cx, model.clone());
        register_components(cx, &ext, &cards);
        ext.register_page(cx, Page::new("notes").title("Notes"), move |window, cx| {
            let view = cx.new(|cx| InputPageView::new(window, cx));
            *page_slot.borrow_mut() = Some(view.read(cx).input.clone());
            view.into()
        });
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.item_tabs::<Names>(cx, "tabs");
        ext.place(cx, "name", "tour.fields", "tabs", "children");
        (ext, model)
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "NEW-tabs");
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.open_page(window, cx, "notes"))
        .unwrap();
    draw(window, cx);
    let page_input = page_input.borrow().clone().expect("page input created");
    click(&mut visual, window, cx, "PAGE-FIELD");
    type_text(&mut visual, window, cx, "page");

    cx.update(|cx| model.update(cx, |names, cx| names.apply(cx)));
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("name@new-1"));

    type_text(&mut visual, window, cx, "!");
    assert_eq!(
        input_text(cx, &page_input),
        "page!",
        "typing must stay in the page's field"
    );
    assert_eq!(cards.text(window, "name@new-1", 0, cx), "");
}

// Rule 4: a new item while a modal is open keeps focus in the modal.
#[gpui::test]
fn new_item_while_modal_is_open_keeps_focus_in_modal(cx: &mut TestAppContext) {
    let cards = Cards::default();
    let (ext, model) = cx.update(|cx| {
        init_shell(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        let mut names = Names::new(&["a", "b"]);
        names.later = true;
        let model = cx.new(|_| names);
        ext.provide_window(cx, model.clone());
        register_components(cx, &ext, &cards);
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.item_tabs::<Names>(cx, "tabs");
        ext.place(cx, "name", "tour.fields", "tabs", "children");
        (ext, model)
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    // Focus the tabs container via a tab field, request a new item, then open a modal.
    click(&mut visual, window, cx, "FIELD-name@a-1");
    click(&mut visual, window, cx, "NEW-tabs");
    let modal_input = std::rc::Rc::new(std::cell::RefCell::new(None));
    let modal_slot = modal_input.clone();
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.toggle_modal::<InputModal>(window, cx, move |window, cx| {
                let modal = InputModal::new(window, cx);
                *modal_slot.borrow_mut() = Some(modal.input.clone());
                modal
            });
        })
        .unwrap();
    draw(window, cx);
    let modal_input = modal_input.borrow().clone().expect("modal input created");
    click(&mut visual, window, cx, "MODAL-FIELD");
    type_text(&mut visual, window, cx, "modal");

    cx.update(|cx| model.update(cx, |names, cx| names.apply(cx)));
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("name@new-1"));

    type_text(&mut visual, window, cx, "!");
    assert_eq!(
        input_text(cx, &modal_input),
        "modal!",
        "modal must keep focus when a tab is selected behind it"
    );
    assert_eq!(cards.text(window, "name@new-1", 0, cx), "");
}

// Rule 4: closing a modal over a tabs container whose selected tab changed applies rule 1.
#[gpui::test]
fn closing_modal_when_container_gets_focus_back_applies_rule_one(cx: &mut TestAppContext) {
    let cards = Cards::default();
    let ext = cx.update(|cx| {
        init_shell(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_components(cx, &ext, &cards);
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "plain", "tour.plain", "tabs", "children");
        ext.place(cx, "fields", "tour.fields", "tabs", "children");
        ext
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    // Leave focus directly on the `tabs` container (because `plain` has no control).
    click(&mut visual, window, cx, "TABBAR-tabs");
    assert_eq!(focused_node_id(&mut visual).as_deref(), Some("tabs"));

    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.toggle_modal::<InputModal>(window, cx, InputModal::new);
        })
        .unwrap();
    draw(window, cx);

    // Hide `plain` behind the modal so `fields` becomes selected.
    visual.update(|window, cx| ext.set_hidden(window, cx, "plain", true));
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("fields"));

    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.hide_modal(window, cx);
        })
        .unwrap();
    draw(window, cx);
    type_text(&mut visual, window, cx, "back");
    assert_eq!(
        cards.text(window, "fields", 0, cx),
        "back",
        "closing modal when container gets focus back must pass focus to fields's first control"
    );
}

// Rule 4: focus moved on purpose right after a selection and before the next draw stays where it went.
#[gpui::test]
fn focus_moved_on_purpose_after_selection_before_draw_stays_there(cx: &mut TestAppContext) {
    let (_ext, model, cards, window) = setup_item_tabs_with_other(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let other_input = cards.field(window, "other", 0, cx);

    // Via click on TAB-name@b followed immediately (before draw) by focusing `other`.
    click(&mut visual, window, cx, "FIELD-name@a-0");
    click_no_draw(&mut visual, "TAB-name@b");
    focus_input(window, cx, &other_input);
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("name@b"));
    type_text(&mut visual, window, cx, "stay1");
    assert_eq!(
        cards.text(window, "other", 0, cx),
        "stay1",
        "focus moved on purpose after tab click before draw must stay"
    );
    assert_eq!(cards.text(window, "name@b", 0, cx), "");

    // Via SelectNextTab followed immediately (before draw) by focusing `other`.
    click(&mut visual, window, cx, "FIELD-name@b-0");
    visual.dispatch_action(SelectNextTab);
    focus_input(window, cx, &other_input);
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("name@a"));
    type_text(&mut visual, window, cx, "stay2");
    assert_eq!(
        cards.text(window, "other", 0, cx),
        "stay1stay2",
        "focus moved on purpose after SelectNextTab before draw must stay"
    );
    assert_eq!(cards.text(window, "name@a", 0, cx), "");

    // Via delayed new item notification followed immediately (before draw) by focusing `other`.
    click(&mut visual, window, cx, "FIELD-name@a-0");
    click(&mut visual, window, cx, "NEW-tabs");
    cx.update(|cx| model.update(cx, |names, cx| names.apply(cx)));
    focus_input(window, cx, &other_input);
    draw(window, cx);
    assert_eq!(selected(window, cx, "tabs").as_deref(), Some("name@new-1"));
    type_text(&mut visual, window, cx, "stay3");
    assert_eq!(
        cards.text(window, "other", 0, cx),
        "stay1stay2stay3",
        "focus moved on purpose after model new item before draw must stay"
    );
    assert_eq!(cards.text(window, "name@new-1", 0, cx), "");
}

// Rule 5: a remembered field that is no longer drawn falls back to the first control.
#[gpui::test]
fn remembered_field_no_longer_drawn_falls_back_to_first_control(cx: &mut TestAppContext) {
    let cards = Cards::default();
    cx.update(|cx| {
        init_shell(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_components(cx, &ext, &cards);
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "a", "tour.fields", "tabs", "children");
        ext.place(cx, "b", "tour.fields", "tabs", "children");
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "FIELD-a-1");
    click(&mut visual, window, cx, "TAB-b");

    // Hide field 1 without dropping its entity or focus handle.
    let card_a = cards.get(window, "a");
    cx.update(|cx| card_a.update(cx, |card, cx| card.hide_field(1, cx)));
    draw(window, cx);

    click(&mut visual, window, cx, "TAB-a");
    type_text(&mut visual, window, cx, "fb");
    assert_eq!(
        cards.text(window, "a", 0, cx),
        "fb",
        "undrawn remembered field must fall back to a's first control"
    );
    assert_eq!(cards.text(window, "a", 1, cx), "");
}

// Rule 5: a remembered field whose entity was dropped falls back to the first control.
#[gpui::test]
fn remembered_field_with_dropped_entity_falls_back_to_first_control(cx: &mut TestAppContext) {
    let cards = Cards::default();
    cx.update(|cx| {
        init_shell(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_components(cx, &ext, &cards);
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "a", "tour.fields", "tabs", "children");
        ext.place(cx, "b", "tour.fields", "tabs", "children");
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "FIELD-a-1");
    let old_weak = cards.field(window, "a", 1, cx).downgrade();
    click(&mut visual, window, cx, "TAB-b");

    // Drop the remembered TextInput entity and put a new one in its slot.
    let card_a = cards.get(window, "a");
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            card_a.update(cx, |card, cx| card.replace_field(1, window, cx));
        })
        .unwrap();
    draw(window, cx);
    assert!(old_weak.upgrade().is_none(), "old field entity was dropped");

    click(&mut visual, window, cx, "TAB-a");
    type_text(&mut visual, window, cx, "drop");
    assert_eq!(
        cards.text(window, "a", 0, cx),
        "drop",
        "dropped remembered field must fall back to a's first control"
    );
    assert_eq!(cards.text(window, "a", 1, cx), "");
}

// Rule 5: a tab that leaves the container and comes back starts at its first control.
#[gpui::test]
fn tab_that_leaves_container_and_comes_back_starts_at_first_control(cx: &mut TestAppContext) {
    // Move to another container and move back.
    {
        let mut app = cx.new_app();
        let cards = Cards::default();
        let ext = app.update(|cx| {
            init_shell(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_components(cx, &ext, &cards);
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "tabs", "yard.tabs", "root", "children");
            ext.place(cx, "a", "tour.fields", "tabs", "children");
            ext.place(cx, "b", "tour.fields", "tabs", "children");
            ext.place(cx, "park", "yard.tabs", "root", "children");
            ext.place(cx, "p1", "tour.fields", "park", "children");
            ext
        });
        let window = open_window(&mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);

        click(&mut visual, window, &mut app, "FIELD-a-1");
        click(&mut visual, window, &mut app, "TAB-b");

        visual.update(|window, cx| ext.move_node(window, cx, "a", "park", "children", usize::MAX));
        draw(window, &mut app);
        visual.update(|window, cx| ext.move_node(window, cx, "a", "tabs", "children", usize::MAX));
        draw(window, &mut app);

        click(&mut visual, window, &mut app, "TAB-a");
        type_text(&mut visual, window, &mut app, "moved");
        assert_eq!(
            cards.text(window, "a", 0, &app),
            "moved",
            "a tab moved out and back must start at its first control"
        );
        assert_eq!(cards.text(window, "a", 1, &app), "");
    }

    // Hide and show.
    {
        let mut app = cx.new_app();
        let cards = Cards::default();
        let ext = app.update(|cx| {
            init_shell(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_components(cx, &ext, &cards);
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "a", "tour.fields", "tabs", "children");
            ext.place(cx, "b", "tour.fields", "tabs", "children");
            ext
        });
        let window = open_window(&mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);

        click(&mut visual, window, &mut app, "FIELD-a-1");
        click(&mut visual, window, &mut app, "TAB-b");

        visual.update(|window, cx| ext.set_hidden(window, cx, "a", true));
        draw(window, &mut app);
        visual.update(|window, cx| ext.set_hidden(window, cx, "a", false));
        draw(window, &mut app);

        click(&mut visual, window, &mut app, "TAB-a");
        type_text(&mut visual, window, &mut app, "shown");
        assert_eq!(
            cards.text(window, "a", 0, &app),
            "shown",
            "a tab hidden and shown again must start at its first control"
        );
        assert_eq!(cards.text(window, "a", 1, &app), "");
    }
}

// Rule 5: two windows with the same layout remember fields separately.
#[gpui::test]
fn two_windows_remember_tab_fields_separately(cx: &mut TestAppContext) {
    let cards = Cards::default();
    cx.update(|cx| {
        init_shell(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_components(cx, &ext, &cards);
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "a", "tour.fields", "tabs", "children");
        ext.place(cx, "b", "tour.fields", "tabs", "children");
    });
    let w1 = open_window(cx);
    let w2 = open_window(cx);
    let mut v1 = VisualTestContext::from_window(w1.into(), cx);
    let mut v2 = VisualTestContext::from_window(w2.into(), cx);

    // Window 1 remembers `a`'s field 0.
    activate(w1, cx);
    click(&mut v1, w1, cx, "FIELD-a-0");
    type_text(&mut v1, w1, cx, "w1a0");
    click(&mut v1, w1, cx, "TAB-b");

    // Window 2 remembers `a`'s field 1.
    activate(w2, cx);
    click(&mut v2, w2, cx, "FIELD-a-1");
    type_text(&mut v2, w2, cx, "w2a1");
    click(&mut v2, w2, cx, "TAB-b");

    activate(w1, cx);
    click(&mut v1, w1, cx, "TAB-a");
    type_text(&mut v1, w1, cx, "X");
    assert_eq!(cards.text(w1, "a", 0, cx), "w1a0X");
    assert_eq!(cards.text(w1, "a", 1, cx), "");

    activate(w2, cx);
    click(&mut v2, w2, cx, "TAB-a");
    type_text(&mut v2, w2, cx, "Y");
    assert_eq!(cards.text(w2, "a", 0, cx), "");
    assert_eq!(cards.text(w2, "a", 1, cx), "w2a1Y");
}

// Rule 6: nested tabs enter the first control of the inner selected tab, then return to the exact inner field.
#[gpui::test]
fn nested_tabs_first_control_and_return_to_exact_inner_field(cx: &mut TestAppContext) {
    let cards = Cards::default();
    cx.update(|cx| {
        init_shell(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_components(cx, &ext, &cards);
        ext.place_root(cx, "outer", "yard.tabs");
        ext.place(cx, "other", "tour.fields", "outer", "children");
        ext.place(cx, "inner", "yard.tabs", "outer", "children");
        ext.place(cx, "x", "tour.fields", "inner", "children");
        ext.place(cx, "y", "tour.fields", "inner", "children");
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "FIELD-other-0");

    // First entry into `inner` focuses the first control of `inner`'s selected tab (`x`).
    click(&mut visual, window, cx, "TAB-inner");
    assert_eq!(selected(window, cx, "outer").as_deref(), Some("inner"));
    assert_eq!(selected(window, cx, "inner").as_deref(), Some("x"));
    type_text(&mut visual, window, cx, "first");
    assert_eq!(
        cards.text(window, "x", 0, cx),
        "first",
        "first entry into nested tabs must focus the first control of the selected inner tab"
    );
    assert_eq!(cards.text(window, "y", 0, cx), "");

    // Switch inner tab to `y`, use its second field, leave `outer`'s `inner` tab, and return.
    click(&mut visual, window, cx, "TAB-y");
    click(&mut visual, window, cx, "FIELD-y-1");
    type_text(&mut visual, window, cx, "2");
    click(&mut visual, window, cx, "TAB-other");
    click(&mut visual, window, cx, "TAB-inner");
    assert_eq!(selected(window, cx, "inner").as_deref(), Some("y"));
    type_text(&mut visual, window, cx, "!");
    assert_eq!(
        cards.text(window, "y", 1, cx),
        "2!",
        "returning to outer tab must restore the exact field inside the inner tab"
    );
    assert_eq!(cards.text(window, "x", 0, cx), "first");
}

// Nested tabs with a plain tab selected keep focus on the inner container across outer switches.
#[gpui::test]
fn nested_tabs_with_plain_tab_keeps_focus_on_inner_container(cx: &mut TestAppContext) {
    let cards = Cards::default();
    cx.update(|cx| {
        init_shell(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_components(cx, &ext, &cards);
        ext.place_root(cx, "outer", "yard.tabs");
        ext.place(cx, "other", "tour.fields", "outer", "children");
        ext.place(cx, "inner", "yard.tabs", "outer", "children");
        ext.place(cx, "plain", "tour.plain", "inner", "children");
        ext.place(cx, "fields", "tour.fields", "inner", "children");
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "TAB-inner");
    click(&mut visual, window, cx, "TABBAR-inner");
    assert_eq!(selected(window, cx, "outer").as_deref(), Some("inner"));
    assert_eq!(selected(window, cx, "inner").as_deref(), Some("plain"));
    assert_eq!(focused_node_id(&mut visual).as_deref(), Some("inner"));

    click(&mut visual, window, cx, "TAB-other");
    assert_eq!(selected(window, cx, "outer").as_deref(), Some("other"));

    click(&mut visual, window, cx, "TAB-inner");
    assert_eq!(selected(window, cx, "outer").as_deref(), Some("inner"));
    assert_eq!(selected(window, cx, "inner").as_deref(), Some("plain"));

    visual.dispatch_action(SelectNextTab);
    draw(window, cx);
    assert_eq!(
        selected(window, cx, "outer").as_deref(),
        Some("inner"),
        "SelectNextTab must target inner, not switch outer away"
    );
    assert_eq!(
        selected(window, cx, "inner").as_deref(),
        Some("fields"),
        "SelectNextTab must switch inner from plain to fields"
    );
}
