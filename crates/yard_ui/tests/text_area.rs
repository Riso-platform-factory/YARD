#[path = "support/text_area.rs"]
mod support;

#[allow(dead_code)]
#[path = "support/text_area_text_system.rs"]
mod text_system;

use gpui::{
    EntityInputHandler, Focusable, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels,
    ScrollHandle, TestAppContext, point, px,
};
use support::{Fixture, NORMALIZED, RAW, WORD, shortcut};
use yard_ui::TextArea;

fn hebrew_fixture(cx: &TestAppContext) -> Fixture {
    let mut headless = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        std::sync::Arc::new(text_system::TestTextSystem::BackwardHebrew),
    );
    Fixture::new(&mut headless, 80., Some(12), false)
}

#[gpui::test]
fn backward_hebrew_rows_accept_clicks_movement_and_selection(cx: &mut TestAppContext) {
    let mut f = hebrew_fixture(cx);
    let text = "שלום".repeat(12);
    f.set_text(&text);
    let rows = f.read(TextArea::visual_rows);
    assert!(!rows.is_empty());
    document_start(&mut f);
    f.draw();
    let viewport = f.viewport();
    let height = f.bounds(0..0).size.height;
    for index in 0..rows.len() {
        let at = point(
            viewport.center().x,
            viewport.top() + height * (index as f32 + 0.5),
        );
        assert!(f.index_at(at).is_some(), "visual row {index} is hittable");
        f.cx.simulate_click(at, Modifiers::default());
        f.keys("left right up down shift-left shift-right");
        assert!(text.is_char_boundary(f.caret()));
        let selection = f.read(TextArea::selection);
        assert!(text.get(selection).is_some());
    }
    f.shortcut("a");
    f.draw();
    assert_eq!(f.read(TextArea::selection), 0..text.len());
    assert!(rows.iter().all(|row| text.get(row.clone()).is_some()));
}

#[gpui::test]
fn select_all_paints_and_reports_a_fragment_for_every_wrapped_hebrew_row(cx: &mut TestAppContext) {
    use theme::ActiveTheme;

    let mut f = hebrew_fixture(cx);
    let text = "שלום".repeat(12);
    f.set_text(&text);
    let rows = f.read(TextArea::visual_rows);
    assert!(
        (3..=12).contains(&rows.len()),
        "several fully visible wraps"
    );
    f.shortcut("a");
    f.draw();

    let fragments = f.fragments(0..text.encode_utf16().count());
    let painted = f.cx.update(|window, cx| {
        let selection = gpui::Background::from(cx.theme().players().local().selection);
        window
            .painted_quads()
            .into_iter()
            .filter(|quad| quad.background == selection)
            .count()
    });
    assert_eq!(
        (fragments.len(), painted),
        (rows.len(), rows.len()),
        "IME fragments and painted quads"
    );
    assert!(
        fragments
            .windows(2)
            .all(|pair| pair[0].top() < pair[1].top())
    );
    assert!(fragments.iter().all(|rect| rect.size.width > px(1.)));
}

#[gpui::test]
fn first_hebrew_character_bounds_land_on_the_visual_row_containing_byte_zero(
    cx: &mut TestAppContext,
) {
    let mut f = hebrew_fixture(cx);
    f.set_text(&"שלום".repeat(12));
    let rows = f.read(TextArea::visual_rows);
    let row = rows.iter().position(|row| row.contains(&0)).unwrap();
    assert!(
        row > 0,
        "the shaper places byte zero below the first visual row"
    );
    let first = f.bounds(0..1);
    let paragraph_top = f.viewport().top();
    let actual = ((first.center().y - paragraph_top) / first.size.height).floor() as usize;
    assert_eq!(actual, row);
}

#[gpui::test]
fn a_wrapped_hebrew_line_reports_and_paints_its_lf_on_the_last_visual_row(cx: &mut TestAppContext) {
    use theme::ActiveTheme;

    let mut f = hebrew_fixture(cx);
    let hebrew = "שלום".repeat(12);
    let lf = hebrew.encode_utf16().count();
    f.set_text(&format!("{hebrew}\nnext"));
    let rows = f.read(TextArea::visual_rows);
    let final_hebrew_row = rows
        .iter()
        .position(|row| row.start > hebrew.len())
        .unwrap()
        - 1;
    assert!(final_hebrew_row > 0);
    assert!(
        rows[final_hebrew_row].end < hebrew.len(),
        "visual and logical row ends differ"
    );
    f.update(|area, window, cx| area.set_selected_text_range(lf..lf + 1, window, cx));
    f.draw();
    assert_eq!(f.read(TextArea::selection), hebrew.len()..hebrew.len() + 1);

    let painted = f.cx.update(|window, cx| {
        let color = gpui::Background::from(cx.theme().players().local().selection);
        window
            .painted_quads()
            .into_iter()
            .filter(|quad| quad.background == color)
            .count()
    });
    let fragments = f.fragments(lf..lf + 1);
    assert_eq!(
        (fragments.len(), painted),
        (1, 1),
        "one break cell in IME geometry and paint"
    );
    let cell = fragments[0];
    assert_eq!(f.bounds(lf..lf + 1), cell);
    let actual_row = ((cell.center().y - f.viewport().top()) / cell.size.height).floor() as usize;
    assert_eq!(actual_row, final_hebrew_row);
    assert!(cell.size.width > px(1.));

    let selected = f.fragments(0..lf);
    assert_eq!(selected.len(), final_hebrew_row + 1);
    assert_eq!(
        cell.left(),
        selected.last().unwrap().right(),
        "break follows the last visual row"
    );
}

#[gpui::test]
fn a_hebrew_selection_ending_before_lf_does_not_paint_a_break_cell(cx: &mut TestAppContext) {
    use theme::ActiveTheme;

    let mut f = hebrew_fixture(cx);
    let hebrew = "שלום".repeat(12);
    let end = hebrew.encode_utf16().count();
    let mut widths = Vec::new();
    for text in [hebrew.clone(), format!("{hebrew}\nnext")] {
        f.set_text(&text);
        f.update(|area, window, cx| area.set_selected_text_range(0..end, window, cx));
        f.draw();
        let fragments = f.fragments(0..end);
        let painted = f.cx.update(|window, cx| {
            let color = gpui::Background::from(cx.theme().players().local().selection);
            window
                .painted_quads()
                .into_iter()
                .filter(|quad| quad.background == color)
                .map(|quad| quad.bounds.size.width)
                .collect::<Vec<_>>()
        });
        assert!(fragments.len() > 1);
        assert_eq!(painted.len(), fragments.len());
        widths.push((
            fragments.last().unwrap().size.width,
            *painted.last().unwrap(),
        ));
    }
    assert_eq!(
        widths[0], widths[1],
        "the unselected LF adds no width to IME or painted selection"
    );
}

const ROW_END: &str = if cfg!(target_os = "macos") {
    "cmd-right"
} else {
    "end"
};

#[gpui::test]
fn normalized_preedit_maps_its_relative_utf16_selection(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., Some(4), false);
    for (raw, relative, normalized, offset) in
        [("😀\r\nXY", 4, "😀\nXY", 5), ("\tX", 1, "    X", 4)]
    {
        f.set_text("");
        f.update(|area, window, cx| {
            area.replace_and_mark_text_in_range(None, raw, Some(relative..relative), window, cx);
        });
        assert_eq!(f.text(), normalized);
        assert_eq!(f.read(TextArea::selection), offset..offset, "{raw:?}");
    }
}

#[gpui::test]
fn explicit_ime_replacement_maps_selection_inside_the_document(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., Some(4), false);
    f.set_text("😀before target after");
    f.update(|area, window, cx| {
        area.replace_and_mark_text_in_range(Some(9..15), "\tX", Some(1..1), window, cx);
    });
    assert_eq!(f.text(), "😀before     X after");
    assert_eq!(f.read(TextArea::selection), 15..15);
    assert_eq!(
        f.update(|area, window, cx| area.marked_text_range(window, cx)),
        Some(9..14)
    );
    f.commit("done");
    assert_eq!(f.text(), "😀before done after");
}

#[gpui::test]
fn undo_restores_the_upstream_caret_after_editing_a_soft_break(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 110., Some(8), false);
    let text = "mmmmmmmmmmmmmmmmmmmmmmmm";
    f.set_text(text);
    let boundary = f.read(TextArea::visual_rows)[0].end;
    document_start(&mut f);
    f.keys(ROW_END);
    f.draw();
    let caret = f.read(TextArea::caret);
    assert_eq!(caret.0, boundary);
    let row = f.bounds(boundary..boundary).top();
    f.cx.simulate_input("x");
    f.shortcut("z");
    f.draw();
    assert_eq!(f.text(), text);
    assert_eq!(f.read(TextArea::caret), caret);
    assert_eq!(f.bounds(boundary..boundary).top(), row);
}

fn document_start(f: &mut Fixture) {
    f.shortcut(if cfg!(target_os = "macos") {
        "up"
    } else {
        "home"
    });
}

#[gpui::test]
fn backspace_keeps_the_caret_on_the_row_of_the_deleted_glyph(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 110., Some(8), false);
    let original = "m".repeat(30);
    f.set_text(&original);
    let boundary = f.read(TextArea::visual_rows)[0].end;
    let text = format!("{}n{}", &original[..boundary], &original[boundary..]);
    let mut tops = Vec::new();
    for from_left in [true, false] {
        f.set_text(&text);
        if from_left {
            document_start(&mut f);
            f.keys(ROW_END);
            f.keys("right");
        } else {
            for _ in boundary + 1..text.len() {
                f.keys("left");
            }
        }
        assert_eq!(f.caret(), boundary + 1);
        f.draw();
        let deleted_row = f.bounds(boundary + 1..boundary + 1).top();
        assert!(deleted_row > f.bounds(0..0).top());
        f.keys("backspace");
        f.draw();
        assert_eq!(f.text(), original);
        assert_eq!(f.read(TextArea::selection), boundary..boundary);
        tops.push((f.bounds(boundary..boundary).top(), deleted_row));
    }
    assert!(
        tops.iter().all(|(actual, expected)| actual == expected),
        "Backspace should keep row two from both directions (actual, expected): {tops:?}"
    );
}

#[gpui::test]
fn typing_keeps_the_row_when_the_result_caret_is_at_a_wrap(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 110., Some(8), false);
    let text = "m".repeat(30);
    f.set_text(&text);
    let boundary = f.read(TextArea::visual_rows)[0].end;
    document_start(&mut f);
    f.keys(ROW_END);
    let upstream = f.read(TextArea::caret);
    f.keys("left shift-right");
    f.cx.simulate_input("n");
    f.draw();
    assert_eq!(
        f.text(),
        format!("{}n{}", &text[..boundary - 1], &text[boundary..])
    );
    assert_eq!(f.read(TextArea::visual_rows)[0].end, boundary);
    assert_eq!(
        f.read(TextArea::caret),
        upstream,
        "typing at the end of the row"
    );
}

#[gpui::test]
fn forward_delete_keeps_the_caret_on_its_row(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 110., Some(8), false);
    let text = "m".repeat(30);
    f.set_text(&text);
    let boundary = f.read(TextArea::visual_rows)[0].end;
    document_start(&mut f);
    f.keys(ROW_END);
    let upstream = f.read(TextArea::caret);
    f.keys("delete");
    f.draw();
    assert_eq!(f.text(), "m".repeat(29));
    assert_eq!(f.read(TextArea::visual_rows)[0].end, boundary);
    assert_eq!(
        f.read(TextArea::caret),
        upstream,
        "forward delete at the end of the row"
    );
}

#[gpui::test]
fn undo_of_each_deletion_restores_a_collapsed_caret(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., None, false);
    for (key, value) in [
        ("backspace".to_owned(), "ac"),
        ("delete".to_owned(), "ab"),
        (format!("{WORD}-backspace"), "c"),
    ] {
        f.set_text("abc");
        f.keys("left");
        f.keys(&key);
        assert_eq!(f.text(), value, "{key}");
        f.shortcut("z");
        assert_eq!(f.text(), "abc", "{key}");
        assert_eq!(f.read(TextArea::selection), 2..2, "undo of {key}");
        assert_eq!(f.caret(), 2, "{key}");
    }
}

#[gpui::test]
fn space_starts_the_next_word_undo_group(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., None, false);
    f.keys("a space b");
    assert_eq!(f.text(), "a b");
    assert_eq!(f.read(TextArea::undo_len), 2);
    f.shortcut("z");
    assert_eq!(f.text(), "a");
    f.shortcut("z");
    assert_eq!(f.text(), "");
}

#[gpui::test]
fn clipped_parent_height_controls_scroll_limit_page_distance_and_reveal(cx: &mut TestAppContext) {
    let mut two_rows = Fixture::new(cx, 240., Some(2), false);
    let height = two_rows.viewport().size.height;
    let mut f = Fixture::new(cx, 240., Some(6), false);
    let padding = f.bounds(0..0).top() - f.viewport().top();
    f.host.update(&mut f.cx, |host, cx| {
        host.max_height = Some(height);
        cx.notify();
    });
    let text = "abc\n".repeat(9) + "abc";
    f.set_text(&text);
    f.keys("right");
    f.draw();
    let caret = f.bounds(text.len()..text.len());
    let line_height = caret.size.height;
    let visible_bottom = f.viewport().top() + height - padding;
    let bottom = f.read(TextArea::scroll_y);
    f.wheel(-10_000.);
    let wheel_limit = f.read(TextArea::scroll_y);
    f.keys("left pageup");
    f.draw();
    assert_eq!(
        (
            caret.bottom(),
            bottom,
            wheel_limit,
            f.caret(),
            f.read(TextArea::scroll_y)
        ),
        (
            visible_bottom,
            line_height * 8.,
            line_height * 8.,
            30,
            line_height * 7.
        ),
        "final-row reveal, scroll limit, wheel limit, page caret and page reveal"
    );
}

#[gpui::test]
fn wheel_and_document_start_reveal_first_rows_when_parent_clips_the_top(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., Some(6), false);
    let viewport = f.viewport();
    let first = f.bounds(0..0);
    let padding = first.top() - viewport.top();
    let height = first.size.height;
    let offset = height * 2.;
    let parent_scroll = ScrollHandle::new();
    f.host.update(&mut f.cx, |host, cx| {
        host.scroll_parent = Some((viewport.size.height - offset, parent_scroll.clone()));
        cx.notify();
    });
    f.draw();
    parent_scroll.set_offset(point(Pixels::ZERO, -offset));
    f.draw();
    let parent = f.cx.debug_bounds("text-area-test-scroll-parent").unwrap();
    assert_eq!(parent_scroll.offset().y, -offset);
    assert!(
        f.viewport().top() < parent.top(),
        "the parent clips the area's top"
    );
    f.set_text(&("abc\n".repeat(9) + "abc"));

    let first_row_y = parent.top() + padding + height / 2.;
    let x = first.left() + px(0.25);
    let hit_rows = |f: &mut Fixture| {
        [
            f.index_at(point(x, first_row_y)),
            f.index_at(point(x, first_row_y + height)),
        ]
    };
    f.wheel_at(parent.center(), -10_000.);
    f.wheel_at(parent.center(), 10_000.);
    let after_wheel = hit_rows(&mut f);
    assert_eq!(
        parent_scroll.offset().y,
        -offset,
        "the parent stayed scrolled"
    );
    f.wheel_at(parent.center(), -10_000.);
    document_start(&mut f);
    f.draw();
    assert_eq!(f.caret(), 0);
    assert_eq!(parent_scroll.offset().y, -offset);
    let after_document_start = hit_rows(&mut f);
    assert_eq!(
        (after_wheel, after_document_start),
        ([Some(0), Some(4)], [Some(0), Some(4)]),
        "the first two document rows should be the first two visible rows"
    );
    assert!(parent.contains(&f.bounds(0..0).center()));
}

#[gpui::test]
fn selection_paint_is_clipped_away_from_padding_on_partial_rows(cx: &mut TestAppContext) {
    use theme::ActiveTheme;

    let mut f = Fixture::new(cx, 240., Some(2), false);
    let viewport = f.viewport();
    let caret = f.bounds(0..0);
    let padding = caret.top() - viewport.top();
    assert!(padding > Pixels::ZERO);
    f.set_text("abc\nabc\nabc\nabc\nabc");
    f.wheel(10_000.);
    f.shortcut("a");
    f.wheel(-f32::from(caret.size.height) / 2.);
    f.cx.update(|window, cx| {
        let selection_color = gpui::Background::from(cx.theme().players().local().selection);
        let top = (viewport.top() + padding).scale(window.scale_factor());
        let bottom = (viewport.bottom() - padding).scale(window.scale_factor());
        let selection_quads: Vec<_> = window
            .painted_quads()
            .into_iter()
            .filter(|quad| quad.background == selection_color)
            .collect();
        assert_eq!(
            selection_quads.len(),
            3,
            "two partial rows and one full row"
        );
        for quad in selection_quads {
            let painted = quad.bounds.intersect(&quad.content_mask.bounds);
            assert!(
                painted.top() >= top && painted.bottom() <= bottom,
                "{painted:?}"
            );
        }
    });
}

#[gpui::test]
fn hit_testing_splits_the_last_glyph_at_its_midpoint(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., Some(3), false);
    for (text, offset) in [("😀", 0), ("abc😀", 3)] {
        f.set_text(text);
        let glyph = f.bounds(offset..offset + 2);
        assert!(glyph.size.width > px(2.));
        for (fraction, expected) in [(0.25, offset), (0.75, text.len())] {
            let at = point(glyph.left() + glyph.size.width * fraction, glyph.center().y);
            f.cx.simulate_click(at, Modifiers::default());
            assert_eq!(f.caret(), expected, "{text:?}, glyph fraction {fraction}");
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
#[gpui::test]
fn vertical_arrows_and_page_keys_at_the_document_edges_follow_the_platform(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::new(cx, 240., None, false);
    for (position, key, mac, other) in [
        ("left", "down", 7, 6),
        ("left", "pagedown", 7, 6),
        ("left up", "up", 0, 2),
        ("left up", "pageup", 0, 2),
    ] {
        f.set_text("abc\ndef");
        f.keys(position);
        f.keys(key);
        #[cfg(target_os = "macos")]
        let expected = {
            let _ = other;
            mac
        };
        #[cfg(not(target_os = "macos"))]
        let expected = {
            let _ = mac;
            other
        };
        assert_eq!(f.caret(), expected, "{key}");
    }
}

#[gpui::test]
fn programmatic_typing_clipboard_and_ime_paths_share_normalization(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 300., Some(8), false);
    f.set_text(RAW);
    assert_eq!(f.text(), NORMALIZED, "set_text");
    assert_eq!(f.caret(), NORMALIZED.len());

    f.set_text("");
    f.type_chunk(RAW);
    assert_eq!(f.text(), NORMALIZED, "typed text");

    f.set_text("");
    f.paste(RAW);
    assert_eq!(f.text(), NORMALIZED, "clipboard text");

    f.set_text("");
    f.mark("pending");
    f.commit(RAW);
    assert_eq!(f.text(), NORMALIZED, "IME commit");
    assert_eq!(f.caret(), NORMALIZED.len());
}

#[gpui::test]
fn default_viewport_has_three_rows_and_empty_lines_keep_their_own_rows(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., None, false);
    let default_height = f.viewport().size.height;
    assert_eq!(f.read(TextArea::visual_rows), vec![0..0]);
    f.set_text("abc\n\n");
    assert_eq!(f.read(TextArea::visual_rows), [0..3, 4..4, 5..5]);
    let line_height = f.bounds(0..0).size.height;
    let mut explicit = Fixture::new(cx, 240., Some(5), false);
    explicit.set_text("abc\n\n");
    let difference = explicit.viewport().size.height - default_height;
    assert!(f32::from(difference - line_height * 2.).abs() <= 1.);
}

#[gpui::test]
fn focused_placeholder_stays_in_the_viewport_and_never_enters_the_value(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 110., Some(2), false);
    f.update(|area, _, cx| {
        area.set_placeholder("A long hint which wraps, and wraps again. ".repeat(8), cx);
    });
    f.draw();
    let viewport = f.viewport();
    let root = f.cx.debug_bounds("yard-text-area").expect("TextArea root");
    let hint =
        f.cx.debug_bounds("yard-text-area-placeholder")
            .expect("placeholder present while focused and empty");
    assert!(root.contains(&viewport.center()));
    assert!(hint.size.width <= viewport.size.width);
    assert!(hint.size.height > f.bounds(0..0).size.height);
    f.wheel(-200.);
    assert_eq!(
        f.read(TextArea::scroll_y),
        Pixels::ZERO,
        "the hint cannot scroll"
    );
    f.shortcut("a");
    assert_eq!(f.read(TextArea::selection), 0..0);
    assert_eq!(f.text(), "");
    assert_eq!(f.changed.get(), 0);

    f.cx.simulate_input("x");
    f.draw();
    assert!(f.cx.debug_bounds("yard-text-area-placeholder").is_none());
    f.set_text("");
    assert!(f.cx.debug_bounds("yard-text-area-placeholder").is_some());
}

#[gpui::test]
fn a_long_word_wraps_and_soft_boundary_preserves_the_arrival_row(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 110., Some(8), false);
    let word = "mmmmmmmmmmmmmmmmmmmmmmmmmmmmmm";
    f.set_text(word);
    let rows = f.read(TextArea::visual_rows);
    assert!(rows.len() >= 2, "a single long word must break: {rows:?}");
    assert_eq!(rows[0].start, 0);
    assert_eq!(rows.last().unwrap().end, word.len());
    assert!(rows.iter().all(|row| !row.is_empty()));
    assert!(rows.windows(2).all(|pair| pair[0].end == pair[1].start));
    let boundary = rows[0].end;
    let spans_wrap = f.fragments(boundary - 1..boundary + 1);
    assert_eq!(spans_wrap.len(), 2);
    assert!(spans_wrap[0].top() < spans_wrap[1].top());

    f.shortcut(if cfg!(target_os = "macos") {
        "up"
    } else {
        "home"
    });
    for _ in 0..boundary {
        f.keys("right");
    }
    let from_left = f.read(TextArea::caret);
    assert_eq!(from_left.0, boundary);
    f.draw();
    let first = f.bounds(boundary..boundary);
    assert_eq!(first.top(), f.bounds(0..0).top());

    f.keys("right left");
    let from_right = f.read(TextArea::caret);
    assert_eq!(from_right.0, boundary);
    assert!(
        from_left.1 != from_right.1,
        "the shared offset belongs to two rows"
    );
    f.draw();
    let second = f.bounds(boundary..boundary);
    assert!(second.top() > first.top());
    assert!(second.left() < first.left());
}

#[gpui::test]
fn character_moves_and_deletes_respect_graphemes(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 300., None, false);
    let emoji = "👩‍💻";
    let combined = "e\u{301}";
    f.set_text(&format!("{emoji}{combined}x"));
    for expected in [emoji.len() + combined.len(), emoji.len(), 0] {
        f.keys("left");
        assert_eq!(f.caret(), expected);
    }
    for expected in [emoji.len(), emoji.len() + combined.len(), f.text().len()] {
        f.keys("right");
        assert_eq!(f.caret(), expected);
    }
    f.keys("left backspace");
    assert_eq!(f.text(), format!("{emoji}x"));
    f.keys("left delete");
    assert_eq!(f.text(), "x");
}

const MOVEMENT: &[(&str, &str, usize, usize)] = &[
    ("left", "shift-left", 8, 7),
    ("right", "shift-right", 8, 9),
    ("up", "shift-up", 8, 2),
    ("down", "shift-down", 8, 14),
    ("pageup", "shift-pageup", 14, 2),
    ("pagedown", "shift-pagedown", 2, 14),
];

#[cfg(target_os = "macos")]
const PLATFORM_MOVEMENT: &[(&str, &str, usize, usize)] = &[
    ("alt-left", "alt-shift-left", 6, 3),
    ("alt-right", "alt-shift-right", 5, 8),
    ("cmd-left", "cmd-shift-left", 8, 6),
    ("cmd-right", "cmd-shift-right", 8, 11),
    ("ctrl-a", "ctrl-shift-a", 8, 6),
    ("ctrl-e", "ctrl-shift-e", 8, 11),
    ("ctrl-b", "ctrl-shift-b", 8, 7),
    ("ctrl-f", "ctrl-shift-f", 8, 9),
    ("ctrl-p", "ctrl-shift-p", 8, 2),
    ("ctrl-n", "ctrl-shift-n", 8, 14),
    ("cmd-up", "cmd-shift-up", 8, 0),
    ("cmd-down", "cmd-shift-down", 8, 17),
];

#[cfg(not(target_os = "macos"))]
const PLATFORM_MOVEMENT: &[(&str, &str, usize, usize)] = &[
    ("ctrl-left", "ctrl-shift-left", 6, 3),
    ("ctrl-right", "ctrl-shift-right", 5, 8),
    ("home", "shift-home", 8, 6),
    ("end", "shift-end", 8, 11),
    ("ctrl-home", "ctrl-shift-home", 8, 0),
    ("ctrl-end", "ctrl-shift-end", 8, 17),
];

#[gpui::test]
fn movement_bindings_move_or_extend_from_the_existing_anchor(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., Some(2), false);
    let text = "aa bb\ncc dd\nee ff";
    for &(movement, extension, start, end) in MOVEMENT.iter().chain(PLATFORM_MOVEMENT) {
        for (key, extend) in [(movement, false), (extension, true)] {
            f.set_text(text);
            for _ in start..text.len() {
                f.keys("left");
            }
            assert_eq!(f.caret(), start, "setup for {key}");
            f.keys(key);
            assert_eq!(f.caret(), end, "{key}");
            let expected = if extend {
                start.min(end)..start.max(end)
            } else {
                end..end
            };
            assert_eq!(f.read(TextArea::selection), expected, "{key}");
            if extend {
                assert_eq!(f.read(TextArea::selection_reversed), end < start, "{key}");
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        f.keys("cmd-shift-up right");
        assert_eq!(f.read(TextArea::selection), 17..17);
        f.keys("cmd-shift-up left");
        assert_eq!(f.read(TextArea::selection), 0..0);
    }
}

#[gpui::test]
fn visual_row_edges_and_preferred_x_follow_the_display(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 110., Some(8), false);
    let word = "mmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmm";
    let (start, end) = if cfg!(target_os = "macos") {
        ("cmd-left", "cmd-right")
    } else {
        ("home", "end")
    };
    f.set_text(word);
    let rows = f.read(TextArea::visual_rows);
    assert!(rows.len() >= 3);
    let last = rows.last().unwrap();
    f.keys(start);
    assert_eq!(f.caret(), last.start, "start of final visual row");
    f.keys(end);
    assert_eq!(f.caret(), last.end, "end of final visual row");

    for (up, down) in std::iter::once(("up", "down"))
        .chain(cfg!(target_os = "macos").then_some(("ctrl-p", "ctrl-n")))
    {
        f.set_text("mmmmmm\nm\nmmmmmm");
        f.keys("left left");
        f.keys(up);
        assert_eq!(f.caret(), 8, "{up} clamps to the short row's end");
        f.keys(up);
        assert_eq!(f.caret(), 4, "{up} keeps x from the third row");
        f.keys(down);
        assert_eq!(f.caret(), 8, "{down} clamps to the short row's end");
        f.keys(down);
        assert_eq!(f.caret(), 13, "{down} keeps x from the first row");
    }
    f.keys("up left up");
    assert_eq!(f.caret(), 0, "horizontal movement resets preferred x");
}

#[gpui::test]
fn page_keys_move_the_configured_number_of_rows(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., Some(3), false);
    let text = format!("{}mmmm", "mmmm\n".repeat(9));
    f.set_text(&text);
    f.keys("left pageup");
    assert_eq!(
        f.caret(),
        33,
        "row nine, column three to row six, column three"
    );
    f.keys("shift-pageup");
    assert_eq!(f.read(TextArea::selection), 18..33);
    f.keys("shift-pagedown");
    assert_eq!(f.read(TextArea::selection), 33..33);
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn macos_home_and_end_scroll_without_moving_the_caret(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., Some(2), false);
    f.set_text(&"line\n".repeat(12));
    f.keys("end");
    f.draw();
    let caret = f.read(TextArea::caret);
    let bottom = f.read(TextArea::scroll_y);
    assert!(bottom > Pixels::ZERO);
    f.keys("home");
    f.draw();
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
    assert!(f.read(TextArea::caret) == caret);
    f.keys("end");
    f.draw();
    assert_eq!(f.read(TextArea::scroll_y), bottom);
    assert!(f.read(TextArea::caret) == caret);
}

#[gpui::test]
fn tab_and_shift_tab_follow_the_hosts_focus_order(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., None, false);
    let (before, after) = f
        .host
        .read_with(&f.cx, |host, _| (host.before.clone(), host.after.clone()));
    f.keys("tab");
    f.cx.update(|window, _| assert!(after.is_focused(window)));
    f.cx.simulate_input("outside");
    f.shortcut("enter");
    assert_eq!(f.confirmed.get(), 0);
    f.keys("shift-tab");
    f.cx.update(|window, cx| assert!(f.area.focus_handle(cx).is_focused(window)));
    f.keys("shift-tab");
    f.cx.update(|window, _| assert!(before.is_focused(window)));
    f.keys("tab");
    f.cx.update(|window, cx| assert!(f.area.focus_handle(cx).is_focused(window)));
    assert_eq!(f.text(), "");
    assert_eq!(f.changed.get(), 0);
}

#[gpui::test]
fn point_selection_crosses_wraps_and_double_click_respects_a_hard_break(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 110., Some(8), false);
    f.set_text("mmmmmmmmmmmmmmmmmmmmmmmm\nalpha   \n   beta");
    let rows = f.read(TextArea::visual_rows);
    let first = f.bounds(1..2).center();
    let next = rows[1].start + 1;
    let second = f.bounds(next..next + 1).center();
    let start = f.index_at(first).expect("first point is in the viewport");
    let end = f.index_at(second).expect("second point is in the viewport");
    assert!(start < rows[0].end && end > rows[0].end);
    f.cx.simulate_click(second, Modifiers::default());
    assert_eq!(f.caret(), end);
    f.cx.simulate_click(first, Modifiers::shift());
    assert_eq!(f.read(TextArea::selection), start..end);
    assert!(f.read(TextArea::selection_reversed));

    let alpha = 25;
    let hard_break = alpha + "alpha   ".len();
    for (target, expected) in [
        (alpha + 1, alpha..alpha + 5),
        (hard_break - 2, alpha + 5..hard_break),
    ] {
        let position = f.bounds(target..target + 1).center();
        f.cx.simulate_event(MouseDownEvent {
            position,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        f.cx.simulate_event(MouseUpEvent {
            position,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 2,
        });
        assert_eq!(f.read(TextArea::selection), expected);
    }
    assert_eq!(f.changed.get(), 1, "only the initial value changed");
}

#[gpui::test]
fn dragging_past_viewport_bottom_scrolls_and_extends_selection(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., Some(2), false);
    f.set_text(&"abcd\n".repeat(120));
    f.wheel(10_000.);
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
    let viewport = f.viewport();
    let caret = f.bounds(0..0);
    let padding = caret.top() - viewport.top();
    let line_height = caret.size.height;
    let start = point(caret.left() + px(0.25), caret.center().y);
    let end = point(start.x, viewport.bottom() + px(20.));
    f.cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    assert_eq!(f.caret(), 0);
    f.cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
    let immediate = f.read(TextArea::scroll_y);
    for _ in 0..6 {
        f.cx.executor()
            .advance_clock(std::time::Duration::from_millis(40));
        f.draw();
    }
    let scroll = f.read(TextArea::scroll_y);
    let last_visible_y = viewport.bottom() - padding - px(0.01);
    let row = ((last_visible_y - caret.top() + scroll) / line_height).floor() as usize;
    assert_eq!(
        (f.read(TextArea::selection), scroll > immediate),
        (0..row * 5, true),
        "focus lands on visual row {row} and holding still continues the drag scroll"
    );
    f.cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    f.cx.executor()
        .advance_clock(std::time::Duration::from_millis(120));
    f.draw();
    assert_eq!(
        f.read(TextArea::scroll_y),
        scroll,
        "release stops autoscroll"
    );
}

fn replace_value_between_drag_ticks(cx: &mut TestAppContext, replacement: &str) {
    use std::time::Duration;

    let mut f = Fixture::new(cx, 240., Some(2), false);
    f.set_text(&"abcd\n".repeat(120));
    f.wheel(10_000.);
    let viewport = f.viewport();
    let first = f.bounds(0..0);
    let start = point(first.left() + px(0.25), first.center().y);
    let below = point(start.x, viewport.bottom() + px(20.));
    f.cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    f.cx.simulate_mouse_move(below, MouseButton::Left, Modifiers::default());
    let immediate = f.read(TextArea::scroll_y);
    f.cx.executor().advance_clock(Duration::from_millis(40));
    f.cx.run_until_parked();
    assert!(
        f.read(TextArea::scroll_y) > immediate,
        "timer already advances the drag"
    );

    // GPUI draws automatically after a test update. Replace the value at
    // the end of that frame, after TextArea has already laid out and painted.
    f.host.update(&mut f.cx, |host, cx| {
        host.replace_during_paint = Some(replacement.to_owned());
        cx.notify();
    });
    assert_eq!(f.text(), replacement);
    f.cx.executor().advance_clock(Duration::from_millis(40));
    f.cx.run_until_parked();
    f.cx.update(|window, cx| assert!(f.area.focus_handle(cx).is_focused(window)));
    let selection = f.read(TextArea::selection);
    assert!(
        replacement.get(selection.clone()).is_some(),
        "valid selection after tick: {selection:?}"
    );
    assert_eq!(f.text(), replacement);
    f.cx.simulate_mouse_up(below, MouseButton::Left, Modifiers::default());
}

#[gpui::test]
fn an_autoscroll_tick_after_replacing_text_with_a_shorter_value_is_safe(cx: &mut TestAppContext) {
    replace_value_between_drag_ticks(cx, "x");
}

#[gpui::test]
fn an_autoscroll_tick_cannot_slice_multibyte_text_at_stale_line_boundaries(
    cx: &mut TestAppContext,
) {
    // An old four-byte line cannot have both endpoints on three-byte boundaries.
    replace_value_between_drag_ticks(cx, &"界".repeat(200));
}

#[gpui::test]
fn wheel_moves_the_view_only_and_bubbles_at_the_limit_then_typing_reveals(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., Some(3), false);
    let text = "abcd\n".repeat(12);
    f.set_text(&text);
    f.keys("right");
    f.draw();
    let end = f.read(TextArea::caret);
    let bottom = f.read(TextArea::scroll_y);
    assert!(bottom > Pixels::ZERO);
    f.wheel(f32::from(bottom) / 2.);
    assert!(f.read(TextArea::scroll_y) < bottom);
    assert!(f.read(TextArea::caret) == end);
    assert_eq!(
        f.parent_wheels.get(),
        0,
        "the inner viewport consumed the wheel"
    );

    f.wheel(10_000.);
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
    let parent_before = f.parent_wheels.get();
    f.wheel(40.);
    assert_eq!(f.parent_wheels.get(), parent_before + 1);
    assert!(f.read(TextArea::caret) == end);

    f.cx.simulate_input("x");
    f.draw();
    assert_eq!(f.text(), format!("{text}x"));
    assert_eq!(
        f.read(TextArea::scroll_y),
        bottom,
        "reveals exactly the final row"
    );
    let viewport = f.viewport();
    let caret = f.bounds(text.len() + 1..text.len() + 1);
    assert!(viewport.contains(&caret.center()));
}

#[gpui::test]
fn set_text_shows_the_first_row_even_when_unfocused_or_previously_scrolled(
    cx: &mut TestAppContext,
) {
    let mut observed = Vec::new();
    for (focused, read_only) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut f = Fixture::new(cx, 240., Some(4), read_only);
        if !focused {
            f.cx.update(|window, cx| window.blur(cx));
            f.draw();
        }
        f.cx.update(|window, cx| assert_eq!(f.area.focus_handle(cx).is_focused(window), focused));

        let first = f.bounds(0..0);
        let top = point(first.left() + px(0.25), first.center().y);
        let mut loaded = Vec::new();
        for (case, text) in [
            ("initial load", "first\nsecond\nthird\nfourth\nfifth"),
            ("changed value", "new first\nsecond\nthird\nfourth\nfifth"),
            ("equal value", "new first\nsecond\nthird\nfourth\nfifth"),
        ] {
            f.set_text(text);
            assert_eq!(f.caret(), text.len(), "{case}");
            loaded.push((case, f.read(TextArea::scroll_y), f.index_at(top)));
            f.wheel(-10_000.);
            assert!(
                f.read(TextArea::scroll_y) > Pixels::ZERO,
                "fixture can scroll"
            );
        }
        observed.push((focused, read_only, loaded));
    }
    assert!(
        observed.iter().all(|(_, _, loads)| loads
            .iter()
            .all(|(_, scroll, index)| { *scroll == Pixels::ZERO && *index == Some(0) })),
        "every load shows byte zero on the first visible row: {observed:?}"
    );
}

#[gpui::test]
fn typing_and_right_reveal_the_end_caret_after_loading_at_the_top(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., Some(4), false);
    let text = "one\ntwo\nthree\nfour\nfive";
    let viewport = f.viewport();
    let mut before_reveal = Vec::new();
    for key in ["x", "right"] {
        f.set_text(text);
        assert_eq!(f.caret(), text.len());
        let end = f.bounds(text.len()..text.len());
        before_reveal.push((
            key,
            f.read(TextArea::scroll_y),
            viewport.contains(&end.center()),
        ));

        f.keys(key);
        f.draw();
        let expected = if key == "x" {
            format!("{text}x")
        } else {
            text.to_owned()
        };
        assert_eq!(f.text(), expected);
        assert_eq!(f.caret(), expected.len());
        let end = f.bounds(expected.len()..expected.len());
        assert_eq!(
            f.read(TextArea::scroll_y),
            end.size.height,
            "{key} reveals the last row"
        );
        assert!(
            viewport.contains(&end.center()),
            "caret is visible after {key}"
        );
    }
    assert_eq!(
        before_reveal,
        [("x", Pixels::ZERO, false), ("right", Pixels::ZERO, false)]
    );
}

#[gpui::test]
fn resizing_reflows_wraps_without_changing_the_caret_offset(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 110., Some(3), false);
    f.set_text(&"a long wrapped note ".repeat(12));
    f.keys("left left left");
    let offset = f.caret();
    let narrow = f.read(TextArea::visual_rows);
    assert!(narrow.len() > 3);
    f.host.update(&mut f.cx, |host, cx| {
        host.width = px(360.);
        cx.notify();
    });
    f.draw();
    assert!(f.read(TextArea::visual_rows).len() < narrow.len());
    assert_eq!(f.caret(), offset);
    let viewport = f.viewport();
    assert!(viewport.contains(&f.bounds(offset..offset).center()));
}

#[gpui::test]
fn clipboard_and_undo_restore_the_selected_multiline_edit(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., Some(8), false);
    f.set_text("before\nafter");
    f.shortcut("a");
    assert_eq!(f.read(TextArea::selection), 0..12);
    f.shortcut("c");
    assert_eq!(f.clipboard().as_deref(), Some("before\nafter"));
    assert_eq!(f.text(), "before\nafter");
    f.shortcut("x");
    assert_eq!(f.clipboard().as_deref(), Some("before\nafter"));
    assert_eq!(f.text(), "");
    f.shortcut("z");
    assert_eq!(f.text(), "before\nafter");
    assert_eq!(f.read(TextArea::selection), 0..12);

    f.paste(RAW);
    assert_eq!(f.text(), NORMALIZED);
    assert_eq!(f.read(TextArea::undo_len), 1);
    f.shortcut("z");
    assert_eq!(f.text(), "before\nafter");
    f.shortcut("shift-z");
    assert_eq!(f.text(), NORMALIZED);

    #[cfg(not(target_os = "macos"))]
    {
        f.shortcut("z");
        f.keys("ctrl-y");
        assert_eq!(f.text(), NORMALIZED);
    }
}

#[gpui::test]
fn adjacent_typing_groups_and_discrete_edits_break_it(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., Some(8), false);
    for (operation, before, after) in [
        ("enter", "ab", "ab\n"),
        ("paste", "ab", "abCD"),
        ("cut", "ab", ""),
        ("word delete", "ab", ""),
    ] {
        f.set_text("");
        f.cx.simulate_input("ab");
        assert_eq!(
            f.read(TextArea::undo_len),
            1,
            "adjacent typing before {operation}"
        );
        match operation {
            "enter" => f.keys("enter"),
            "paste" => f.paste("CD"),
            "cut" => {
                f.shortcut("a");
                f.shortcut("x");
            }
            "word delete" => f.keys(&format!("{WORD}-backspace")),
            _ => unreachable!(),
        }
        assert_eq!(f.text(), after, "{operation}");
        f.cx.simulate_input("xy");
        assert_eq!(f.text(), format!("{after}xy"));
        assert_eq!(
            f.read(TextArea::undo_len),
            3,
            "{operation} is a separate group"
        );
        for expected in [after, before, ""] {
            f.shortcut("z");
            assert_eq!(f.text(), expected, "undo after {operation}");
        }
    }

    f.cx.simulate_input("ab");
    f.keys("left right");
    f.cx.simulate_input("cd");
    f.shortcut("z");
    assert_eq!(f.text(), "ab", "movement breaks the typing group");
    f.set_text("new value");
    assert_eq!(f.read(TextArea::undo_len), 0);
    assert_eq!(f.caret(), "new value".len());
}

#[gpui::test]
fn undo_keeps_the_latest_hundred_groups(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., None, false);
    f.paste("oldest");
    for _ in 0..100 {
        f.keys("enter");
    }
    assert_eq!(f.read(TextArea::undo_len), 100);
    for _ in 0..101 {
        f.shortcut("z");
    }
    assert_eq!(f.text(), "oldest");
}

#[gpui::test]
fn composition_on_second_visual_row_is_one_edit_and_suppresses_edit_shortcuts(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::new(cx, 110., Some(8), false);
    let prefix = "mmmmmmmmmmmmmm";
    f.set_text(prefix);
    f.cx.simulate_input("x");
    f.shortcut("z");
    f.draw();
    assert_eq!(f.read(TextArea::visual_rows).len(), 2);
    let base = f.bounds(prefix.len()..prefix.len());
    assert!(base.top() > f.bounds(0..0).top());
    let before = f.changed.get();

    f.mark("◌");
    assert_eq!(f.text(), format!("{prefix}◌"));
    assert_eq!(f.changed.get(), before + 1);
    f.draw();
    assert_eq!(f.bounds(prefix.len()..prefix.len() + 1).top(), base.top());
    assert_eq!(
        f.update(|area, window, cx| area.marked_text_range(window, cx)),
        Some(prefix.len()..prefix.len() + 1)
    );
    f.shortcut("shift-z");
    f.shortcut("z");
    f.keys("enter");
    f.shortcut("enter");
    assert_eq!(f.text(), format!("{prefix}◌"));
    assert_eq!(f.confirmed.get(), 0);

    f.commit("ế");
    assert_eq!(f.text(), format!("{prefix}ế"));
    assert_eq!(
        f.update(|area, window, cx| area.marked_text_range(window, cx)),
        None
    );
    assert_eq!(f.changed.get(), before + 2);
    assert_eq!(f.confirmed.get(), 0);
    assert_eq!(f.read(TextArea::undo_len), 1);
    f.shortcut("z");
    assert_eq!(f.text(), prefix);
    f.shortcut("shift-z");
    assert_eq!(f.text(), format!("{prefix}ế"));
}

#[gpui::test]
fn ime_geometry_uses_utf16_visual_rows_and_the_scrolled_window_origin(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., Some(3), false);
    f.set_text("😀aaaa\n😀bbbb\n😀cccc\n😀dddd\n😀eeee\n😀ffff");
    f.wheel(10_000.);
    let initial = f.fragments(2..20);
    assert_eq!(initial.len(), 3);
    assert_eq!(initial[0], f.bounds(2..20));
    let height = initial[1].top() - initial[0].top();
    assert!(height > Pixels::ZERO);
    assert_eq!(initial[2].top() - initial[1].top(), height);
    for (offset, fragment) in [2, 7, 14].into_iter().zip(initial.iter()) {
        let hit = f.index_at(point(fragment.left() + px(0.5), fragment.center().y));
        assert_eq!(hit, Some(offset), "UTF-16 hit at {fragment:?}");
    }

    // Scroll by a fractional row so every fragment still intersects the viewport.
    f.wheel(-f32::from(height) / 2.);
    let displacement = f.read(TextArea::scroll_y);
    assert!(displacement > Pixels::ZERO);
    let scrolled = f.fragments(2..20);
    assert_eq!(scrolled.len(), 3);
    assert_eq!(scrolled[0], f.bounds(2..20));
    for (before, after) in initial.into_iter().zip(scrolled) {
        assert!(f32::from(before.top() - after.top() - displacement).abs() <= 1.);
    }
    let viewport = f.viewport();
    assert_eq!(
        f.index_at(point(viewport.left() - px(1.), viewport.center().y)),
        None
    );
    assert_eq!(
        f.index_at(point(viewport.center().x, viewport.bottom() + px(1.))),
        None
    );
}

#[gpui::test]
fn read_only_refuses_user_edits_but_keeps_selection_copy_and_programmatic_sets(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::new(cx, 240., Some(2), true);
    f.set_text("one\ntwo\nthree\nfour");
    let original = f.text();
    f.wheel(-10_000.);
    assert!(f.read(TextArea::scroll_y) > Pixels::ZERO);
    f.wheel(10_000.);
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
    assert!(!f.update(|area, window, cx| area.accepts_text_input(window, cx)));
    f.keys("shift-left");
    assert_eq!(
        f.read(TextArea::selection),
        original.len() - 1..original.len()
    );
    f.shortcut("c");
    assert_eq!(f.clipboard().as_deref(), Some("r"));
    f.cx.simulate_input("x");
    f.keys("enter delete backspace");
    f.paste("clipboard");
    f.shortcut("x");
    assert_eq!(f.clipboard().as_deref(), Some("clipboard"));
    f.mark("preedit");
    f.commit("commit");
    assert_eq!(
        f.update(|area, window, cx| area.marked_text_range(window, cx)),
        None
    );
    assert_eq!(f.text(), original);
    assert_eq!(f.changed.get(), 1);
    assert_eq!(f.read(TextArea::undo_len), 0);

    f.set_text("programmatic\nupdate");
    assert_eq!(f.text(), "programmatic\nupdate");
    f.update(|area, _, cx| area.set_read_only(false, cx));
    f.draw();
    assert!(f.update(|area, window, cx| area.accepts_text_input(window, cx)));
    f.cx.simulate_input("!");
    assert_eq!(f.text(), "programmatic\nupdate!");
}

#[gpui::test]
fn changed_tracks_value_changes_and_only_the_confirm_shortcut_confirms(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., Some(4), false);
    f.set_text("a\r\nb");
    f.set_text("a\nb");
    f.keys("left shift-right");
    assert_eq!(f.changed.get(), 1);
    assert_eq!(f.confirmed.get(), 0);
    f.keys("right enter shift-enter");
    assert_eq!(f.text(), "a\nb\n\n");
    assert_eq!(f.changed.get(), 3);
    assert_eq!(f.confirmed.get(), 0);
    f.keys(&shortcut("enter"));
    assert_eq!(f.text(), "a\nb\n\n");
    assert_eq!(f.changed.get(), 3);
    assert_eq!(f.confirmed.get(), 1);

    f.cx.simulate_input("z");
    f.keys("delete");
    assert_eq!(f.changed.get(), 4, "delete at EOF changes nothing");
    f.shortcut("z");
    f.shortcut("shift-z");
    assert_eq!(f.changed.get(), 6);
    f.mark("候");
    f.mark("候");
    f.commit("候");
    assert_eq!(f.changed.get(), 7, "equal preedit and commit are silent");
    assert_eq!(f.confirmed.get(), 1);
}
