#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[allow(dead_code)]
#[path = "support/rich_text.rs"]
mod support;

use gpui::{
    InteractiveElement, IntoElement, Modifiers, MouseButton, ParentElement, Styled, TestAppContext,
    accesskit::Role, div, point, prelude::FluentBuilder, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::Duration,
};
use support::{CodeAwareTextSystem, Fixture};
use yard_ui::{RichText, Span};

// Comfortably past GPUI's 500 ms tooltip hover delay.
const TOOLTIP_DELAY: Duration = Duration::from_millis(600);

#[gpui::test]
fn without_registered_opener_click_refuses_cleanly_and_never_calls_raw_gpui_open_url(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::open(cx, 360., |_, _| {
        RichText::new()
            .id("no-opener")
            .text("Open ")
            .link("Example", "https://example.com/docs")
            .into_any_element()
    });

    fixture.click("no-opener/link/0");
    assert_eq!(
        fixture.visual.cx.opened_url(),
        None,
        "yard_ui must never fall back to unchecked GPUI open_url"
    );
}

#[gpui::test]
fn set_link_opener_handles_default_clicks_and_on_link_overrides_it(cx: &mut TestAppContext) {
    let default_opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let custom_opened = Rc::new(RefCell::new(Vec::<String>::new()));

    let default_cb = default_opened.clone();
    let custom_cb = custom_opened.clone();
    let mut fixture = Fixture::open(cx, 400., move |_, _| {
        let custom = custom_cb.clone();
        yard_ui::v_flex()
            .gap_2()
            .child(
                RichText::new()
                    .id("default-rt")
                    .link("Default link", "https://example.com/default"),
            )
            .child(
                RichText::new()
                    .id("custom-rt")
                    .link("Custom link", "https://example.com/custom")
                    .on_link(move |url, _, _| custom.borrow_mut().push(url.to_owned())),
            )
            .into_any_element()
    });
    fixture.visual.update(|_, cx| {
        yard_ui::set_link_opener(cx, move |url, _| {
            default_cb.borrow_mut().push(url.to_owned());
            Ok(())
        });
    });

    fixture.click("default-rt/link/0");
    assert_eq!(&*default_opened.borrow(), &["https://example.com/default"]);
    assert!(custom_opened.borrow().is_empty());

    fixture.click("custom-rt/link/0");
    assert_eq!(&*custom_opened.borrow(), &["https://example.com/custom"]);
    assert_eq!(
        default_opened.borrow().len(),
        1,
        ".on_link(..) must replace the default link opener"
    );
    assert_eq!(fixture.visual.cx.opened_url(), None);
}

#[gpui::test]
fn dragging_past_threshold_or_releasing_on_another_link_does_not_open(cx: &mut TestAppContext) {
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let opened_cb = opened.clone();
    let mut fixture = Fixture::open(cx, 480., move |_, _| {
        let opened = opened_cb.clone();
        RichText::new()
            .id("drag-links")
            .link(
                "A wide clickable link label for drag tests",
                "https://example.com/wide",
            )
            .text(" and ")
            .link("Second", "https://example.com/second")
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
            .into_any_element()
    });

    let first = fixture.bounds("drag-links/link/0");
    let second = fixture.bounds("drag-links/link/1");
    assert!(
        first.size.width > px(60.),
        "wide link should have room to drag past threshold inside its own bounds: {first:?}"
    );

    // Drag past the threshold (24 px) while starting AND ending inside link 0.
    let drag_start = point(first.left() + px(4.), first.center().y);
    let drag_end = point(first.left() + px(28.), first.center().y);
    assert!(first.contains(&drag_end));
    fixture.drag(drag_start, drag_end);
    assert!(
        opened.borrow().is_empty(),
        "a press that drags past the threshold must not open the link"
    );

    // Press on link 0 and release on link 1.
    fixture.drag(first.center(), second.center());
    assert!(
        opened.borrow().is_empty(),
        "pressing one link and releasing on another must not open either link"
    );

    // A normal click still opens link 0.
    fixture.click("drag-links/link/0");
    assert_eq!(&*opened.borrow(), &["https://example.com/wide"]);
}

#[gpui::test]
fn tab_focuses_each_visible_link_with_focus_ring_and_enter_opens_it(cx: &mut TestAppContext) {
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let opened_cb = opened.clone();
    let mut fixture = Fixture::open(cx, 480., move |_, _| {
        let opened = opened_cb.clone();
        RichText::new()
            .id("kbd-links")
            .text("Visit ")
            .link("First", "https://example.com/1")
            .text(" or ")
            .link("Second", "https://example.com/2")
            .text(".")
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
            .into_any_element()
    });

    assert_eq!(fixture.focused(), Some(fixture.before.clone()));

    // Tab into link 0.
    fixture.key("tab");
    let focus_0 = fixture.focused().expect("link 0 is a tab stop");
    assert_ne!(focus_0, fixture.before);
    assert_ne!(focus_0, fixture.after);
    assert!(
        fixture.ring_visible_on("kbd-links/link/0"),
        "keyboard-focused link must draw the border_focused focus ring"
    );

    // Space does not activate a link (WAI-ARIA Link pattern).
    fixture.key("space");
    assert!(opened.borrow().is_empty(), "Space must not activate a link");

    // Enter activates focused link 0.
    fixture.key("enter");
    assert_eq!(&*opened.borrow(), &["https://example.com/1"]);

    // Tab into link 1 and activate with Enter.
    fixture.key("tab");
    let focus_1 = fixture.focused().expect("link 1 is a tab stop");
    assert_ne!(focus_1, focus_0);
    assert_ne!(focus_1, fixture.after);
    assert!(
        fixture.ring_visible_on("kbd-links/link/1"),
        "second keyboard-focused link must draw its focus ring"
    );
    fixture.key("enter");
    assert_eq!(
        &*opened.borrow(),
        &["https://example.com/1", "https://example.com/2"]
    );

    // Tab exits to `after`, and Shift-Tab returns to link 1.
    fixture.key("tab");
    assert_eq!(fixture.focused(), Some(fixture.after.clone()));
    fixture.key("shift-tab");
    assert_eq!(fixture.focused(), Some(focus_1));
}

#[gpui::test]
fn links_without_explicit_id_are_focusable_and_open_on_enter(cx: &mut TestAppContext) {
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let opened_cb = opened.clone();
    let make = move || {
        let opened = opened_cb.clone();
        RichText::new()
            .text("Run ")
            .code("cargo xtask update")
            .text(" and read the ")
            .span(
                Span::new("upgrade guide")
                    .bold()
                    .link("https://example.com/guide"),
            )
            .text(" or ")
            .link("changelog", "https://example.com/changelog")
            .text(".")
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    };

    let render = make.clone();
    let mut fixture = Fixture::open(cx, 560., move |_, _| render().into_any_element());

    // Static accessibility exposure stays conditional on an explicit id.
    let drawn = a11y::draw_tree(&mut fixture.visual);
    assert!(
        drawn
            .nodes
            .iter()
            .all(|(_, node)| !matches!(node.role(), Role::Link | Role::Group | Role::Label)),
        "RichText with links but no explicit id must stay unexposed in static accessibility: {drawn:#?}"
    );

    assert_eq!(fixture.focused(), Some(fixture.before.clone()));

    // Tab into link 0 ("upgrade guide") even though RichText has no explicit .id().
    fixture.key("tab");
    let focus_0 = fixture
        .focused()
        .expect("visible link in id-less RichText must be a tab stop");
    assert_ne!(focus_0, fixture.before);
    assert_ne!(
        focus_0, fixture.after,
        "Tab must land on the first visible link rather than skipping id-less RichText"
    );
    assert!(
        fixture.ring_visible_on("rt-container"),
        "keyboard-focused link in id-less RichText must draw the border_focused focus ring"
    );

    // Space does not activate a link; Enter opens it.
    fixture.key("space");
    assert!(opened.borrow().is_empty(), "Space must not activate a link");
    fixture.key("enter");
    assert_eq!(&*opened.borrow(), &["https://example.com/guide"]);

    // Tab into link 1 ("changelog") and open it with Enter.
    fixture.key("tab");
    let focus_1 = fixture
        .focused()
        .expect("second visible link in id-less RichText must be a tab stop");
    assert_ne!(focus_1, focus_0);
    assert_ne!(focus_1, fixture.before);
    assert_ne!(focus_1, fixture.after);
    fixture.key("enter");
    assert_eq!(
        &*opened.borrow(),
        &["https://example.com/guide", "https://example.com/changelog",]
    );

    // Focus survives a redraw, Tab exits to `after`, and Shift-Tab returns to link 1.
    fixture.draw();
    assert_eq!(fixture.focused(), Some(focus_1.clone()));
    fixture.key("tab");
    assert_eq!(fixture.focused(), Some(fixture.after.clone()));
    fixture.key("shift-tab");
    assert_eq!(fixture.focused(), Some(focus_1));
}

#[gpui::test]
fn anonymous_link_keeps_focus_and_opens_on_enter_when_layout_moves_it(cx: &mut TestAppContext) {
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let insert_above = Rc::new(Cell::new(false));

    let opened_cb = opened.clone();
    let insert_above_cb = insert_above.clone();
    let mut fixture = Fixture::open(cx, 480., move |_, _| {
        let opened = opened_cb.clone();
        yard_ui::v_flex()
            .id("anon-move-parent")
            .w_full()
            .gap_2()
            .child(
                RichText::new().text(
                    "An introductory paragraph above the link that wraps onto extra rows when the container narrows.",
                ),
            )
            .when(insert_above_cb.get(), |el| el.child(div().h(px(40.))))
            .child(
                div().debug_selector(|| "anon-move-slot".into()).child(
                    RichText::new()
                        .text("Read the ")
                        .link("upgrade guide", "https://example.com/guide")
                        .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned())),
                ),
            )
            .into_any_element()
    });

    assert_eq!(fixture.focused(), Some(fixture.before.clone()));

    // Tab to the anonymous link and verify it focuses and opens on Enter.
    fixture.key("tab");
    let link_focus = fixture
        .focused()
        .expect("anonymous link must be a tab stop");
    assert_ne!(link_focus, fixture.before);
    assert_ne!(link_focus, fixture.after);
    assert!(
        fixture.ring_visible_on("anon-move-slot"),
        "focused anonymous link must draw its focus ring"
    );
    fixture.key("enter");
    assert_eq!(&*opened.borrow(), &["https://example.com/guide"]);

    let origin_initial = fixture.bounds("anon-move-slot").origin;

    // 1. Narrow the container so the paragraph above reflows and pushes the anonymous RichText down.
    fixture.set_width(px(220.));
    let origin_after_reflow = fixture.bounds("anon-move-slot").origin;
    assert!(
        origin_after_reflow.y > origin_initial.y,
        "narrowing must reflow the paragraph above and move the anonymous RichText down: {origin_initial:?} -> {origin_after_reflow:?}"
    );
    assert_eq!(
        fixture.focused(),
        Some(link_focus.clone()),
        "anonymous link must keep the same FocusHandle after content above reflows"
    );
    assert!(
        fixture.ring_visible_on("anon-move-slot"),
        "moved anonymous link must keep drawing its focus ring after reflow"
    );
    fixture.key("enter");
    assert_eq!(
        &*opened.borrow(),
        &["https://example.com/guide", "https://example.com/guide"],
        "Enter must still open the anonymous link after reflow moves it"
    );

    // 2. Insert a block above the anonymous RichText so it moves down again.
    insert_above.set(true);
    fixture.draw();
    let origin_after_insert = fixture.bounds("anon-move-slot").origin;
    assert!(
        origin_after_insert.y > origin_after_reflow.y + px(20.),
        "inserting content above must move the anonymous RichText further down: {origin_after_reflow:?} -> {origin_after_insert:?}"
    );
    assert_eq!(
        fixture.focused(),
        Some(link_focus.clone()),
        "anonymous link must keep the same FocusHandle after content is inserted above it"
    );
    assert!(
        fixture.ring_visible_on("anon-move-slot"),
        "moved anonymous link must keep drawing its focus ring after inserting content above"
    );
    fixture.key("enter");
    assert_eq!(
        &*opened.borrow(),
        &[
            "https://example.com/guide",
            "https://example.com/guide",
            "https://example.com/guide",
        ],
        "Enter must still open the anonymous link after content is inserted above it"
    );

    // Tabbing away and Shift-Tabbing back still lands on the moved link's FocusHandle.
    fixture.key("tab");
    assert_eq!(fixture.focused(), Some(fixture.after.clone()));
    fixture.key("shift-tab");
    assert_eq!(fixture.focused(), Some(link_focus));
}

#[gpui::test]
fn second_anonymous_rich_text_at_different_call_site_under_same_parent_never_inherits_focus(
    cx: &mut TestAppContext,
) {
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let show_second = Rc::new(Cell::new(false));

    let opened_cb = opened.clone();
    let show_second_cb = show_second.clone();
    let mut fixture = Fixture::open(cx, 480., move |_, _| {
        let opened = opened_cb.clone();
        let child = if !show_second_cb.get() {
            RichText::new()
                .text("First site: ")
                .link("Alpha", "https://example.com/alpha")
                .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
                .into_any_element()
        } else {
            RichText::new()
                .text("Second site: ")
                .link("Beta", "https://example.com/beta")
                .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
                .into_any_element()
        };
        yard_ui::v_flex()
            .id("anon-sibling-parent")
            .child(
                div()
                    .debug_selector(|| "anon-call-site-slot".into())
                    .child(child),
            )
            .into_any_element()
    });

    assert_eq!(fixture.focused(), Some(fixture.before.clone()));

    // Tab to the first anonymous RichText's link and open it.
    fixture.key("tab");
    let focus_alpha = fixture
        .focused()
        .expect("first anonymous link must be a tab stop");
    assert_ne!(focus_alpha, fixture.before);
    assert_ne!(focus_alpha, fixture.after);
    assert!(fixture.ring_visible_on("anon-call-site-slot"));
    fixture.key("enter");
    assert_eq!(&*opened.borrow(), &["https://example.com/alpha"]);

    let origin_alpha = fixture.bounds("anon-call-site-slot").origin;

    // Render a second anonymous RichText built at a different call site under the same parent
    // at the exact same position.
    show_second.set(true);
    fixture.draw();
    assert_eq!(
        fixture.bounds("anon-call-site-slot").origin,
        origin_alpha,
        "second anonymous RichText occupies the same origin under the same parent"
    );

    // The second call site must NOT inherit the first call site's focus.
    assert!(
        !fixture.ring_visible_on("anon-call-site-slot"),
        "second anonymous RichText at a different call site must never inherit the first's focus ring"
    );
    fixture.key("enter");
    assert_eq!(
        &*opened.borrow(),
        &["https://example.com/alpha"],
        "second anonymous RichText at a different call site must not open on Enter by inheriting focus"
    );

    // Tabbing from `before` must give the second call site its own distinct FocusHandle.
    fixture.visual.update(|window, cx| {
        window.focus(&fixture.before, cx);
    });
    fixture.draw();
    fixture.key("tab");
    let focus_beta = fixture
        .focused()
        .expect("second anonymous link must still be focusable by Tab");
    assert_ne!(
        focus_beta, focus_alpha,
        "second anonymous RichText at a different call site must not reuse the first's FocusHandle"
    );
    assert_ne!(focus_beta, fixture.before);
    assert_ne!(focus_beta, fixture.after);
    assert!(fixture.ring_visible_on("anon-call-site-slot"));
    fixture.key("enter");
    assert_eq!(
        &*opened.borrow(),
        &["https://example.com/alpha", "https://example.com/beta"]
    );
}

#[gpui::test]
fn hovering_a_link_shows_url_tooltip_after_delay_and_hides_on_leave_or_press(
    cx: &mut TestAppContext,
) {
    // Note: GPUI's `TestPlatform::cursor_style()` is `pub(crate)` and not exposed
    // outside `gpui`, so `CursorStyle::PointingHand` cannot be asserted headless;
    // the hover tooltip is verified headless below.
    let text_system = CodeAwareTextSystem::default();
    let shaped = text_system.shaped_lines.clone();
    let mut app =
        TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, Arc::new(text_system));
    let url = "https://example.com/tooltip-destination";
    let mut fixture =
        Fixture::open_with_window(&mut app, size(px(480.), px(300.)), px(420.), move |_, _| {
            RichText::new()
                .id("hover-link")
                .text("Read ")
                .link("the manual", url)
                .into_any_element()
        });

    let link_center = fixture.bounds("hover-link/link/0").center();

    // Pointer arrives: no tooltip yet.
    fixture
        .visual
        .simulate_mouse_move(link_center, None, Modifiers::default());
    fixture.draw();
    assert!(
        fixture
            .visual
            .debug_bounds("yard-rich-text-link-tooltip")
            .is_none(),
        "tooltip must not appear immediately on hover"
    );

    // Advance past GPUI's 500 ms hover delay.
    shaped.lock().unwrap().clear();
    fixture.visual.executor().advance_clock(TOOLTIP_DELAY);
    fixture.visual.run_until_parked();
    fixture.draw();
    let tip = fixture
        .visual
        .debug_bounds("yard-rich-text-link-tooltip")
        .expect("hovering a link must show its URL tooltip after the hover delay");
    assert!(tip.size.width > px(0.) && tip.size.height > px(0.));
    assert!(
        shaped.lock().unwrap().iter().any(|line| line.contains(url)),
        "link tooltip must display the link's URL ({url:?}), shaped: {:?}",
        *shaped.lock().unwrap()
    );

    // Pressing the mouse hides the tooltip.
    fixture
        .visual
        .simulate_mouse_down(link_center, MouseButton::Left, Modifiers::default());
    fixture.draw();
    assert!(
        fixture
            .visual
            .debug_bounds("yard-rich-text-link-tooltip")
            .is_none(),
        "pressing the link must hide its tooltip"
    );
    fixture
        .visual
        .simulate_mouse_up(link_center, MouseButton::Left, Modifiers::default());

    // Hover again, then move away: tooltip hides.
    fixture
        .visual
        .simulate_mouse_move(link_center, None, Modifiers::default());
    fixture.visual.executor().advance_clock(TOOLTIP_DELAY);
    fixture.visual.run_until_parked();
    fixture.draw();
    assert!(
        fixture
            .visual
            .debug_bounds("yard-rich-text-link-tooltip")
            .is_some()
    );
    fixture
        .visual
        .simulate_mouse_move(point(px(4.), px(4.)), None, Modifiers::default());
    fixture.draw();
    assert!(
        fixture
            .visual
            .debug_bounds("yard-rich-text-link-tooltip")
            .is_none(),
        "moving off the link must hide its tooltip"
    );
}
