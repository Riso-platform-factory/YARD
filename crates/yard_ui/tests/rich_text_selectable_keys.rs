#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "support/rich_text_selectable.rs"]
mod support;

use gpui::TestAppContext;
use std::{cell::RefCell, rc::Rc};
use support::{SelectableFixture, range_of};
use yard_ui::{RichText, SelectableRichText, Span};

const ARROW_EXTENSIONS: &[(&str, usize, usize)] = &[
    ("shift-left", 8, 7),
    ("shift-right", 8, 9),
    ("shift-up", 8, 2),
    ("shift-down", 8, 14),
];

#[cfg(target_os = "macos")]
const PLATFORM_EXTENSIONS: &[(&str, usize, usize)] = &[
    ("alt-shift-left", 6, 3),
    ("alt-shift-right", 5, 8),
    ("cmd-shift-left", 8, 6),
    ("cmd-shift-right", 8, 11),
    ("ctrl-shift-a", 8, 6),
    ("ctrl-shift-e", 8, 11),
    ("cmd-shift-up", 8, 0),
    ("cmd-shift-down", 8, 17),
];

#[cfg(not(target_os = "macos"))]
const PLATFORM_EXTENSIONS: &[(&str, usize, usize)] = &[
    ("ctrl-shift-left", 6, 3),
    ("ctrl-shift-right", 5, 8),
    ("shift-home", 8, 6),
    ("shift-end", 8, 11),
    ("ctrl-shift-home", 8, 0),
    ("ctrl-shift-end", 8, 17),
];

#[gpui::test]
fn select_all_copy_plain_text_empty_copy_noop_and_escape_clears(cx: &mut TestAppContext) {
    let mut fixture = SelectableFixture::open_content(
        cx,
        420.,
        RichText::new()
            .text("Run ")
            .code("cargo test")
            .text(" and see ")
            .span(
                Span::new("the guide")
                    .bold()
                    .link("https://example.com/guide"),
            )
            .text("\nDone."),
    );
    let expected_plain = "Run cargo test and see the guide\nDone.";
    assert_eq!(fixture.plain_text(), expected_plain);

    // Copy when selection is empty must do nothing and leave clipboard untouched.
    fixture.write_clipboard("keep-me");
    assert!(fixture.selection().is_empty());
    fixture.shortcut("c");
    assert_eq!(
        fixture.clipboard().as_deref(),
        Some("keep-me"),
        "copy with an empty selection must leave the clipboard untouched"
    );

    // Cmd/Ctrl+A selects all plain text; Cmd/Ctrl+C copies plain text (no markup or URLs).
    fixture.shortcut("a");
    assert_eq!(fixture.selection(), 0..expected_plain.len());
    fixture.shortcut("c");
    assert_eq!(fixture.clipboard().as_deref(), Some(expected_plain));

    // Escape clears the selection, and subsequent Copy leaves clipboard untouched.
    fixture.key("escape");
    assert!(
        fixture.selection().is_empty(),
        "Escape must clear the selection"
    );
    fixture.write_clipboard("after-escape");
    fixture.shortcut("c");
    assert_eq!(
        fixture.clipboard().as_deref(),
        Some("after-escape"),
        "copy after Escape must leave clipboard untouched"
    );
}

#[gpui::test]
fn shift_selection_keys_follow_text_area_per_system_bindings(cx: &mut TestAppContext) {
    let text = "aa bb\ncc dd\nee ff";
    let mut fixture = SelectableFixture::open_content(
        cx,
        320.,
        RichText::new()
            .text("aa ")
            .bold("bb")
            .text("\n")
            .code("cc")
            .text(" ")
            .italic("dd")
            .text("\nee ff"),
    );
    assert_eq!(fixture.plain_text(), text);

    for &(key, start, end) in ARROW_EXTENSIONS.iter().chain(PLATFORM_EXTENSIONS) {
        let anchor_pt = fixture.left_edge_at_byte(start);
        fixture.click_at(anchor_pt);
        assert!(fixture.selection().is_empty(), "setup for {key}");

        fixture.key(key);
        let expected = start.min(end)..start.max(end);
        assert_eq!(fixture.selection(), expected, "selection after {key}");
        assert_eq!(
            fixture.selection_reversed(),
            end < start,
            "selection direction after {key}"
        );

        // Copying the keyboard-extended range copies exact plain text.
        fixture.shortcut("c");
        assert_eq!(
            fixture.clipboard().as_deref(),
            Some(&text[expected]),
            "clipboard after {key}"
        );
    }
}

#[gpui::test]
fn shift_row_edges_respect_wrapped_visual_rows_and_grapheme_clusters(cx: &mut TestAppContext) {
    // 1. Visual row edges on a wrapped paragraph.
    let word = "mmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmm";
    let mut fixture = SelectableFixture::open_content(cx, 110., RichText::new().text(word));
    let rows = fixture.read(SelectableRichText::visual_rows);
    assert!(
        rows.len() >= 3,
        "expected at least 3 wrapped visual rows: {rows:?}"
    );
    let middle = rows[1].clone();
    let mid_byte = middle.start + (middle.len() / 2);

    #[cfg(target_os = "macos")]
    let (row_start_key, row_end_key) = ("cmd-shift-left", "cmd-shift-right");
    #[cfg(not(target_os = "macos"))]
    let (row_start_key, row_end_key) = ("shift-home", "shift-end");

    let mid_pt = fixture.left_edge_at_byte(mid_byte);
    fixture.click_at(mid_pt);
    fixture.key(row_start_key);
    assert_eq!(
        fixture.selection(),
        middle.start..mid_byte,
        "{row_start_key} must stop at the visual row start"
    );
    assert!(fixture.selection_reversed());

    fixture.click_at(mid_pt);
    fixture.key(row_end_key);
    assert_eq!(
        fixture.selection(),
        mid_byte..middle.end,
        "{row_end_key} must stop at the visual row end"
    );
    assert!(!fixture.selection_reversed());

    // 2. Grapheme safety: shift-right / shift-left step over multi-scalar clusters whole.
    let emoji = "👩‍💻";
    let combined = "e\u{301}";
    let sample = format!("{emoji}{combined}x");
    let mut g = SelectableFixture::open_content(cx, 320., RichText::new().text(sample.clone()));
    let start_pt = g.left_edge_at_byte(0);
    g.click_at(start_pt);
    g.key("shift-right");
    assert_eq!(g.selection(), 0..emoji.len());
    g.key("shift-right");
    assert_eq!(g.selection(), 0..emoji.len() + combined.len());
    g.key("shift-left");
    assert_eq!(g.selection(), 0..emoji.len());
    g.key("shift-left");
    assert!(g.selection().is_empty());

    // 3. Preferred x survives a short middle row when extending vertically.
    let mut v =
        SelectableFixture::open_content(cx, 240., RichText::new().text("mmmmmm\nm\nmmmmmm"));
    let col4_row2 = "mmmmmm\nm\n".len() + 4;
    let pt = v.left_edge_at_byte(col4_row2);
    v.click_at(pt);
    v.key("shift-up");
    assert_eq!(v.selection(), 8..col4_row2, "short row clamps to its end");
    v.key("shift-up");
    assert_eq!(
        v.selection(),
        4..col4_row2,
        "preferred x survives the short middle row"
    );
}

#[gpui::test]
fn tab_traverses_links_in_order_and_enter_opens_focused_link(cx: &mut TestAppContext) {
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let opened_cb = opened.clone();
    let mut fixture = SelectableFixture::open(cx, 480., move |window, cx| {
        let opened = opened_cb.clone();
        SelectableRichText::new(
            RichText::new()
                .text("Visit ")
                .link("First", "https://example.com/1")
                .text(" or ")
                .span(Span::new("Second").bold().link("https://example.com/2"))
                .text("."),
            window,
            cx,
        )
        .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });

    let plain = fixture.plain_text();
    let link0_bounds = fixture.bounds_for_bytes(range_of(&plain, "First"))[0];
    let link1_bounds = fixture.bounds_for_bytes(range_of(&plain, "Second"))[0];
    let text_focus = fixture.text_focus();

    fixture.focus_before();
    assert_eq!(fixture.focused(), Some(fixture.before.clone()));

    // Tab lands on SelectableRichText first, then each visible link in reading order.
    fixture.key("tab");
    assert_eq!(fixture.focused(), Some(text_focus.clone()));

    fixture.key("tab");
    let link0_focus = fixture.focused().expect("first link is a tab stop");
    assert_ne!(link0_focus, text_focus);
    assert_ne!(link0_focus, fixture.after);
    assert!(
        fixture.ring_visible_in(link0_bounds),
        "keyboard-focused link 0 must draw border_focused ring"
    );

    // Space must not activate a link (WAI-ARIA Link pattern); Enter opens it.
    fixture.key("space");
    assert!(opened.borrow().is_empty(), "Space must not activate a link");
    fixture.key("enter");
    assert_eq!(&*opened.borrow(), &["https://example.com/1"]);

    // Cmd/Ctrl+A still selects all while a link inside SelectableRichText is focused.
    fixture.shortcut("a");
    assert_eq!(fixture.selection(), 0..plain.len());
    fixture.key("escape");
    assert!(fixture.selection().is_empty());

    // Tab moves to second link; Enter opens it.
    fixture.key("tab");
    let link1_focus = fixture.focused().expect("second link is a tab stop");
    assert_ne!(link1_focus, link0_focus);
    assert_ne!(link1_focus, fixture.after);
    assert!(
        fixture.ring_visible_in(link1_bounds),
        "keyboard-focused link 1 must draw border_focused ring"
    );
    fixture.key("enter");
    assert_eq!(
        &*opened.borrow(),
        &["https://example.com/1", "https://example.com/2"]
    );

    // Tab exits to `after`; Shift-Tab walks back in reverse order.
    fixture.key("tab");
    assert_eq!(fixture.focused(), Some(fixture.after.clone()));
    fixture.key("shift-tab");
    assert_eq!(fixture.focused(), Some(link1_focus));
    fixture.key("shift-tab");
    assert_eq!(fixture.focused(), Some(link0_focus));
    fixture.key("shift-tab");
    assert_eq!(fixture.focused(), Some(text_focus));
    fixture.key("shift-tab");
    assert_eq!(fixture.focused(), Some(fixture.before.clone()));
}
