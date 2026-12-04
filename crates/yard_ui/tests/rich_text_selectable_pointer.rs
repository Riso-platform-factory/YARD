#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "support/rich_text_selectable.rs"]
mod support;

use gpui::{
    Background, TestAppContext,
    accesskit::{Action, Role},
    point, px,
};
use std::{cell::RefCell, rc::Rc, sync::Arc};
use support::{BidiTextSystem, SelectableFixture, range_of};
use theme::ActiveTheme;
use yard_ui::{RichText, SelectableRichText, Span, TextColor};

fn styled_content(opened: Option<Rc<RefCell<Vec<String>>>>) -> RichText {
    let rt = RichText::new()
        .text("Start ")
        .bold("bold_word")
        .text(" ")
        .code("cargo test")
        .text(" ")
        .italic("italic")
        .text(" ")
        .span(
            Span::new("upgrade guide")
                .bold()
                .link("https://example.com/guide"),
        )
        .text(" and ")
        .span(Span::new("alert").color(TextColor::Error))
        .text("\nSecond line with ")
        .bold_italic("mixed")
        .text(" spans that wrap cleanly across visual rows.");
    if let Some(opened) = opened {
        rt.on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    } else {
        rt
    }
}

#[gpui::test]
fn drag_selects_across_wrapped_lines_and_mixed_styles_forward_and_backward(
    cx: &mut TestAppContext,
) {
    let mut fixture = SelectableFixture::open_content(cx, 220., styled_content(None));
    let plain = fixture.plain_text();
    let rows = fixture.read(SelectableRichText::visual_rows);
    assert!(
        rows.len() >= 3,
        "styled content should wrap across multiple visual rows: {rows:?}"
    );

    let start_byte = range_of(&plain, "bold_word").start;
    let end_byte = range_of(&plain, "mixed").end;
    let from = fixture.left_edge_at_byte(start_byte);
    let to = fixture.left_edge_at_byte(end_byte);
    assert!(
        to.y > from.y,
        "drag end {to:?} should be on a later visual row than drag start {from:?}"
    );

    // Forward drag across bold, code, italic, link, hard break, and bold-italic.
    fixture.drag(from, to);
    assert_eq!(fixture.selection(), start_byte..end_byte);
    assert!(!fixture.selection_reversed());
    assert_eq!(fixture.selected_text(), &plain[start_byte..end_byte]);

    let fragments = fixture.bounds_for_bytes(start_byte..end_byte);
    assert!(
        fragments.len() >= 2,
        "multi-row selection must produce per-row fragments: {fragments:?}"
    );
    let painted_selection_quads = fixture.visual.update(|window, cx| {
        let color = Background::from(cx.theme().players().local().selection);
        window
            .painted_quads()
            .into_iter()
            .filter(|quad| quad.background == color)
            .count()
    });
    assert!(
        painted_selection_quads >= fragments.len(),
        "expected painted selection quads for every selected row (painted {painted_selection_quads}, fragments {})",
        fragments.len()
    );

    // Backward drag across the same multi-row styled span.
    fixture.drag(to, from);
    assert_eq!(fixture.selection(), start_byte..end_byte);
    assert!(fixture.selection_reversed());
}

#[gpui::test]
fn double_click_selects_word_and_triple_click_selects_logical_line_across_styles(
    cx: &mut TestAppContext,
) {
    let content = RichText::new()
        .text("First ")
        .span(Span::new("hel").bold())
        .span(Span::new("lo").italic())
        .text(" ")
        .code("run_cmd")
        .text("   \nSecond line with ")
        .bold("wrapping")
        .text(" content across multiple rows here\nThird");

    let mut fixture = SelectableFixture::open_content(cx, 180., content);
    let plain = fixture.plain_text();

    // Double-click across a style split inside one word ("hel" + "lo").
    let hello = range_of(&plain, "hello");
    let pt = fixture.point_at_byte(hello.start + 1);
    fixture.multi_click_at(pt, 2);
    assert_eq!(fixture.selection(), hello);
    assert_eq!(fixture.selected_text(), "hello");

    // Double-click inside a code span selects the identifier whole.
    let run_cmd = range_of(&plain, "run_cmd");
    let pt = fixture.point_at_byte(run_cmd.start + 4);
    fixture.multi_click_at(pt, 2);
    assert_eq!(fixture.selection(), run_cmd);

    // Double-click on trailing spaces stops at the hard break.
    let spaces_start = range_of(&plain, "   \n").start;
    let pt = fixture.point_at_byte(spaces_start + 1);
    fixture.multi_click_at(pt, 2);
    assert_eq!(fixture.selection(), spaces_start..spaces_start + 3);

    // Triple-click on the wrapped second logical line selects all of it across its visual rows.
    let line2_start = plain.find("Second line").unwrap();
    let line2_end = plain.find("\nThird").unwrap();
    let rows = fixture.read(SelectableRichText::visual_rows);
    let line2_rows: Vec<_> = rows
        .iter()
        .filter(|row| row.start >= line2_start && row.end <= line2_end)
        .collect();
    assert!(
        line2_rows.len() >= 2,
        "second logical line must wrap for triple-click test: {rows:?}"
    );
    let pt_row2 = fixture.point_at_byte(line2_rows[1].start + 1);
    fixture.multi_click_at(pt_row2, 3);
    assert_eq!(fixture.selection(), line2_start..line2_end);
    assert_eq!(fixture.selected_text(), &plain[line2_start..line2_end]);
}

#[gpui::test]
fn shift_click_extends_reverses_and_shrinks_and_clicking_elsewhere_clears(cx: &mut TestAppContext) {
    let mut fixture = SelectableFixture::open_content(cx, 320., styled_content(None));
    let plain = fixture.plain_text();

    let anchor = range_of(&plain, "cargo").start;
    let later = range_of(&plain, "mixed").end;
    let earlier = range_of(&plain, "bold_word").start;
    let closer = range_of(&plain, "italic").end;

    // Single click sets anchor with empty selection.
    let anchor_pt = fixture.left_edge_at_byte(anchor);
    fixture.click_at(anchor_pt);
    assert!(fixture.selection().is_empty());

    // Shift-click forward extends across styles and lines.
    let later_pt = fixture.left_edge_at_byte(later);
    fixture.shift_click_at(later_pt);
    assert_eq!(fixture.selection(), anchor..later);
    assert!(!fixture.selection_reversed());

    // Shift-click closer shrinks while preserving anchor.
    let closer_pt = fixture.left_edge_at_byte(closer);
    fixture.shift_click_at(closer_pt);
    assert_eq!(fixture.selection(), anchor..closer);
    assert!(!fixture.selection_reversed());

    // Shift-click before anchor reverses the selection.
    let earlier_pt = fixture.left_edge_at_byte(earlier);
    fixture.shift_click_at(earlier_pt);
    assert_eq!(fixture.selection(), earlier..anchor);
    assert!(fixture.selection_reversed());

    // Clicking on an outside element clears the selection.
    fixture.click("srt-outside");
    assert_eq!(fixture.outside_clicks.get(), 1);
    assert!(
        fixture.selection().is_empty(),
        "clicking elsewhere must clear the selection, got {:?}",
        fixture.selection()
    );

    // Re-select and verify a plain click inside the text also clears the previous selection.
    fixture.click_at(anchor_pt);
    fixture.shift_click_at(later_pt);
    assert_eq!(fixture.selection(), anchor..later);
    fixture.click_at(earlier_pt);
    assert!(
        fixture.selection().is_empty(),
        "plain click without shift must clear the previous selection"
    );
}

#[gpui::test]
fn link_drag_selects_without_opening_and_link_click_opens(cx: &mut TestAppContext) {
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let opened_cb = opened.clone();
    let mut fixture = SelectableFixture::open(cx, 480., move |window, cx| {
        let opened = opened_cb.clone();
        SelectableRichText::new(
            RichText::new()
                .text("Read ")
                .link(
                    "the wide upgrade documentation link",
                    "https://example.com/wide",
                )
                .text(" or ")
                .link("changelog", "https://example.com/changelog")
                .text("."),
            window,
            cx,
        )
        .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });

    let plain = fixture.plain_text();
    let link0 = range_of(&plain, "the wide upgrade documentation link");
    let link1 = range_of(&plain, "changelog");
    let link0_bounds = fixture.bounds_for_bytes(link0.clone())[0];
    let link1_bounds = fixture.bounds_for_bytes(link1.clone())[0];
    assert!(
        link0_bounds.size.width > px(60.),
        "link 0 should be wide enough to drag past threshold inside it: {link0_bounds:?}"
    );

    // 1. Press on link 0 and drag past threshold inside link 0 -> selects text, does not open.
    let drag_start = point(link0_bounds.left() + px(4.), link0_bounds.center().y);
    let drag_end = point(link0_bounds.left() + px(36.), link0_bounds.center().y);
    fixture.drag(drag_start, drag_end);
    assert!(
        opened.borrow().is_empty(),
        "dragging starting on a link must not open it"
    );
    assert!(
        !fixture.selection().is_empty(),
        "dragging starting on a link must select text"
    );

    // 2. Press on link 0 and drag into link 1 -> selects across both, opens neither.
    fixture.drag(link0_bounds.center(), link1_bounds.center());
    assert!(
        opened.borrow().is_empty(),
        "dragging from one link to another must not open either link"
    );
    assert!(
        fixture.selected_text().contains(" or "),
        "expected drag across links to select text between them, got {:?}",
        fixture.selected_text()
    );

    // 3. Normal click on link 0 opens it.
    fixture.click_at(link0_bounds.center());
    assert_eq!(&*opened.borrow(), &["https://example.com/wide"]);

    // 4. Normal click on link 1 opens it too.
    fixture.click_at(link1_bounds.center());
    assert_eq!(
        &*opened.borrow(),
        &["https://example.com/wide", "https://example.com/changelog"]
    );
}

#[gpui::test]
fn link_click_uses_registered_opener_and_never_falls_back_to_raw_gpui(cx: &mut TestAppContext) {
    let mut fixture = SelectableFixture::open_content(
        cx,
        400.,
        RichText::new()
            .text("Open ")
            .link("Docs", "https://example.com/docs"),
    );
    let plain = fixture.plain_text();
    let link = range_of(&plain, "Docs");
    let at = fixture.bounds_for_bytes(link.clone())[0].center();

    // Without a registered opener, clicking refuses cleanly and never calls GPUI's unchecked open_url.
    fixture.click_at(at);
    assert_eq!(fixture.visual.cx.opened_url(), None);

    // Once set_link_opener is registered, clicking invokes it.
    let seen = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen_cb = seen.clone();
    fixture.visual.update(|_, cx| {
        yard_ui::set_link_opener(cx, move |url, _| {
            seen_cb.borrow_mut().push(url.to_owned());
            Ok(())
        });
    });
    fixture.click_at(at);
    assert_eq!(&*seen.borrow(), &["https://example.com/docs"]);
    assert_eq!(fixture.visual.cx.opened_url(), None);
}

#[gpui::test]
fn selectable_rich_text_never_truncates_even_when_built_from_truncated_rich_text(
    cx: &mut TestAppContext,
) {
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let opened_cb = opened.clone();
    let full = "This release note is intentionally long so that a narrow width must wrap across several lines before reaching the final link: ";
    let mut fixture = SelectableFixture::open(cx, 160., move |window, cx| {
        let opened = opened_cb.clone();
        SelectableRichText::new(
            RichText::new()
                .text(full)
                .link("final link", "https://example.com/final")
                .truncate(),
            window,
            cx,
        )
        .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });

    let expected = format!("{full}final link");
    assert_eq!(fixture.plain_text(), expected);
    assert!(
        !fixture.plain_text().contains('…'),
        "SelectableRichText must never truncate with an ellipsis"
    );
    assert!(
        fixture.read(SelectableRichText::visual_rows).len() >= 3,
        "SelectableRichText must wrap all rows instead of clamping to 1"
    );

    // Select all and copy gets the full text.
    fixture.shortcut("a");
    fixture.shortcut("c");
    assert_eq!(fixture.clipboard().as_deref(), Some(expected.as_str()));

    // The link at the end is still clickable.
    let end_link = full.len()..expected.len();
    let at = fixture.bounds_for_bytes(end_link)[0].center();
    fixture.click_at(at);
    assert_eq!(&*opened.borrow(), &["https://example.com/final"]);
}

#[gpui::test]
fn bidi_row_links_ignore_pointer_clicks_but_open_via_keyboard_and_a11y(cx: &mut TestAppContext) {
    let mut app = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(BidiTextSystem),
    );
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let opened_cb = opened.clone();
    let mut fixture = SelectableFixture::open(&mut app, 360., move |window, cx| {
        let opened = opened_cb.clone();
        SelectableRichText::new(
            RichText::new()
                .link("hebrew-guide", "https://example.com/hebrew")
                .text(" שלום\nمرحبًا ")
                .link("arabic-docs", "https://example.com/arabic")
                .text("\nPlain ")
                .link("ltr-link", "https://example.com/ltr"),
            window,
            cx,
        )
        .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });

    let plain = fixture.plain_text();
    let rows = fixture.read(SelectableRichText::visual_rows);
    assert_eq!(rows.len(), 3, "expected 3 visual rows: {rows:?}");

    let container = fixture.bounds("srt-container");
    let row_height = container.size.height / 3.;

    // Pointer clicks anywhere across either bidi row (Hebrew or Arabic) must never activate a link.
    for (row_index, label) in [(0usize, "hebrew-guide"), (1usize, "arabic-docs")] {
        let y = container.top() + row_height * (row_index as f32 + 0.5);
        for step in 0..=24 {
            let x =
                container.left() + px(1.) + (container.size.width - px(2.)) * (step as f32 / 24.);
            fixture.click_at(point(x, y));
            assert!(
                opened.borrow().is_empty(),
                "pointer click at ({x:?}, {y:?}) on bidi row {row_index} must not open any link, opened: {:?}",
                *opened.borrow()
            );
        }
        for fragment in fixture.bounds_for_bytes(range_of(&plain, label)) {
            fixture.click_at(fragment.center());
            assert!(
                opened.borrow().is_empty(),
                "pointer click on layout fragment {fragment:?} of bidi row {row_index} must not open any link, opened: {:?}",
                *opened.borrow()
            );
        }
    }

    // Keyboard tab + enter still activates both bidi links in order.
    fixture.focus_before();
    fixture.key("tab"); // SelectableRichText
    fixture.key("tab"); // hebrew-guide
    fixture.key("enter");
    assert_eq!(&*opened.borrow(), &["https://example.com/hebrew"]);

    fixture.key("tab"); // arabic-docs
    fixture.key("enter");
    assert_eq!(
        &*opened.borrow(),
        &["https://example.com/hebrew", "https://example.com/arabic"]
    );

    // AccessKit Action::Click still activates both bidi links.
    let update = fixture.update(|text, window, _| text.a11y_tree_update(window));
    for expected_url in ["https://example.com/hebrew", "https://example.com/arabic"] {
        let (link_id, _) = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::Link && node.url() == Some(expected_url))
            .unwrap_or_else(|| panic!("expected AccessKit Link node for {expected_url}"));
        let clicked = fixture.update(|text, window, cx| {
            text.dispatch_a11y_link_action(*link_id, Action::Click, window, cx)
        });
        assert!(
            clicked,
            "AccessKit Action::Click must still activate bidi link {expected_url}"
        );
    }
    assert_eq!(
        &*opened.borrow(),
        &[
            "https://example.com/hebrew",
            "https://example.com/arabic",
            "https://example.com/hebrew",
            "https://example.com/arabic",
        ]
    );

    // Control: a left-to-right row in the same block still activates on pointer click.
    let ltr_pt = fixture.bounds_for_bytes(range_of(&plain, "ltr-link"))[0].center();
    fixture.click_at(ltr_pt);
    assert_eq!(
        opened.borrow().last().map(String::as_str),
        Some("https://example.com/ltr")
    );
}
