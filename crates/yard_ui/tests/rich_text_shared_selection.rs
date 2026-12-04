#![cfg(feature = "dev")]

//! Pins shared layout, selection, and word-boundary behavior across both
//! `SelectableRichText` and `TextArea` by running the exact same cases against
//! each component.

#[allow(dead_code)]
#[path = "support/rich_text_selectable.rs"]
mod rich_support;

#[allow(dead_code)]
#[path = "support/text_area.rs"]
mod area_support;

use area_support::Fixture as AreaFixture;
use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext};
use rich_support::{SelectableFixture, WORD, range_of};
use std::ops::Range;
use yard_ui::{RichText, TextArea};

fn utf16_offset(text: &str, byte: usize) -> usize {
    text[..byte].encode_utf16().count()
}

fn area_point_at_byte(area: &mut AreaFixture, text: &str, byte: usize) -> Point<Pixels> {
    let next = text[byte..]
        .chars()
        .next()
        .map(|ch| byte + ch.len_utf8())
        .unwrap_or(byte);
    let range = utf16_offset(text, byte)..utf16_offset(text, next);
    area.bounds(range).center()
}

fn area_left_edge_at_byte(area: &mut AreaFixture, text: &str, byte: usize) -> Point<Pixels> {
    let next = text[byte..]
        .chars()
        .next()
        .map(|ch| byte + ch.len_utf8())
        .unwrap_or(byte);
    let range = utf16_offset(text, byte)..utf16_offset(text, next);
    let bounds = area.bounds(range);
    gpui::point(bounds.left() + gpui::px(0.5), bounds.center().y)
}

fn area_multi_click(area: &mut AreaFixture, at: Point<Pixels>, click_count: usize) {
    area.cx.simulate_event(MouseDownEvent {
        position: at,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count,
        first_mouse: false,
    });
    area.cx.simulate_event(MouseUpEvent {
        position: at,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count,
    });
    area.draw();
}

#[gpui::test]
fn double_click_word_boundaries_match_between_selectable_rich_text_and_text_area(
    cx: &mut TestAppContext,
) {
    let sample = "alpha_1 café e\u{301} tiếng::foo??   \n   beta👩‍💻...end";

    let mut area = AreaFixture::new(cx, 560., Some(4), true);
    area.set_text(sample);

    let mut rich = SelectableFixture::open_content(cx, 560., RichText::new().text(sample));

    let cases: Vec<(&str, usize, Range<usize>)> = vec![
        (
            "alphanumeric with underscore",
            range_of(sample, "alpha_1").start + 3,
            range_of(sample, "alpha_1"),
        ),
        (
            "accented Latin word",
            range_of(sample, "café").start + 1,
            range_of(sample, "café"),
        ),
        (
            "decomposed combining grapheme word",
            range_of(sample, "e\u{301}").start,
            range_of(sample, "e\u{301}"),
        ),
        (
            "Vietnamese word",
            range_of(sample, "tiếng").start + 2,
            range_of(sample, "tiếng"),
        ),
        (
            "punctuation run ::",
            range_of(sample, "::").start,
            range_of(sample, "::"),
        ),
        (
            "punctuation run ??",
            range_of(sample, "??").start,
            range_of(sample, "??"),
        ),
        (
            "trailing spaces stop at hard break",
            range_of(sample, "   \n").start + 1,
            range_of(sample, "   \n").start..range_of(sample, "   \n").start + 3,
        ),
        (
            "leading spaces after hard break stay on second line",
            range_of(sample, "\n   beta").start + 2,
            range_of(sample, "\n   beta").start + 1..range_of(sample, "\n   beta").start + 4,
        ),
        (
            "word before emoji",
            range_of(sample, "beta").start + 1,
            range_of(sample, "beta"),
        ),
        (
            "non-word run 👩‍💻...",
            range_of(sample, "...").start + 1,
            range_of(sample, "👩‍💻..."),
        ),
        (
            "final word",
            range_of(sample, "end").start + 1,
            range_of(sample, "end"),
        ),
    ];

    for (label, probe_byte, expected_range) in cases {
        let area_pt = area_point_at_byte(&mut area, sample, probe_byte);
        area_multi_click(&mut area, area_pt, 2);
        let area_sel = area.read(TextArea::selection);

        let rich_pt = rich.point_at_byte(probe_byte);
        rich.multi_click_at(rich_pt, 2);
        let rich_sel = rich.selection();

        assert_eq!(
            area_sel,
            expected_range,
            "TextArea double-click ({label}) selected {:?} instead of {:?}",
            &sample[area_sel.clone()],
            &sample[expected_range.clone()]
        );
        assert_eq!(
            rich_sel,
            area_sel,
            "SelectableRichText double-click ({label}) must match TextArea: got {:?}, expected {:?}",
            &sample[rich_sel.clone()],
            &sample[area_sel.clone()]
        );
    }
}

#[gpui::test]
fn triple_click_line_selection_matches_between_selectable_rich_text_and_text_area(
    cx: &mut TestAppContext,
) {
    let wrapped_line = "mmmmmmmmmmmmmmmmmmmmmmmm";
    let sample = format!("first line\n{wrapped_line}\n\nlast line");
    let line0 = 0.."first line".len();
    let line1_start = line0.end + 1;
    let line1 = line1_start..line1_start + wrapped_line.len();
    let line3_start = line1.end + 2;
    let line3 = line3_start..sample.len();

    let mut area = AreaFixture::new(cx, 126., Some(8), true);
    area.set_text(&sample);
    let area_rows = area.read(TextArea::visual_rows);
    assert!(
        area_rows.len() >= 5,
        "expected wrapped logical line in TextArea: {area_rows:?}"
    );

    let mut rich = SelectableFixture::open_content(cx, 110., RichText::new().text(sample.clone()));
    let rich_rows = rich.read(yard_ui::SelectableRichText::visual_rows);
    assert!(
        rich_rows.len() >= 5,
        "expected wrapped logical line in SelectableRichText: {rich_rows:?}"
    );

    // Probe: line 0, first visual row of wrapped line 1, second visual row of wrapped line 1, and last line.
    let wrapped_row2_probe = rich_rows
        .iter()
        .find(|row| row.start > line1.start && row.end <= line1.end)
        .expect("wrapped line 1 has a continuation visual row")
        .start
        + 1;
    let cases = [
        ("first logical line", line0.start + 2, line0.clone()),
        ("wrapped line row 1", line1.start + 2, line1.clone()),
        ("wrapped line row 2", wrapped_row2_probe, line1.clone()),
        ("last logical line", line3.start + 2, line3.clone()),
    ];

    for (label, probe_byte, expected) in cases {
        let area_pt = area_point_at_byte(&mut area, &sample, probe_byte);
        area_multi_click(&mut area, area_pt, 3);
        let area_sel = area.read(TextArea::selection);

        let rich_pt = rich.point_at_byte(probe_byte);
        rich.multi_click_at(rich_pt, 3);
        let rich_sel = rich.selection();

        assert_eq!(
            area_sel, expected,
            "TextArea triple-click ({label}) must select the full logical line without LF"
        );
        assert_eq!(
            rich_sel, area_sel,
            "SelectableRichText triple-click ({label}) must match TextArea"
        );
    }
}

#[gpui::test]
fn keyboard_word_and_line_selection_match_between_selectable_rich_text_and_text_area(
    cx: &mut TestAppContext,
) {
    let sample = "aa bb\ncc dd\nee ff";
    let mut area = AreaFixture::new(cx, 320., Some(4), true);
    area.set_text(sample);
    let mut rich = SelectableFixture::open_content(cx, 320., RichText::new().text(sample));

    let word_left = format!("{WORD}-shift-left");
    let word_right = format!("{WORD}-shift-right");
    #[cfg(target_os = "macos")]
    let line_keys = [
        "cmd-shift-left",
        "cmd-shift-right",
        "ctrl-shift-a",
        "ctrl-shift-e",
        "cmd-shift-up",
        "cmd-shift-down",
    ];
    #[cfg(not(target_os = "macos"))]
    let line_keys = [
        "shift-home",
        "shift-end",
        "ctrl-shift-home",
        "ctrl-shift-end",
    ];

    let mut keys: Vec<String> = vec![
        "shift-left".into(),
        "shift-right".into(),
        "shift-up".into(),
        "shift-down".into(),
        word_left,
        word_right,
    ];
    keys.extend(line_keys.into_iter().map(str::to_owned));

    // Anchor at byte 8 (start of the space before "dd" on line 2: "cc| dd").
    let anchor = 8;
    for key in keys {
        let area_pt = area_left_edge_at_byte(&mut area, sample, anchor);
        area.cx.simulate_click(area_pt, Modifiers::default());
        area.draw();
        assert_eq!(area.caret(), anchor, "TextArea anchor setup for {key}");
        area.keys(&key);

        let rich_pt = rich.left_edge_at_byte(anchor);
        rich.click_at(rich_pt);
        rich.key(&key);

        assert_eq!(
            rich.selection(),
            area.read(TextArea::selection),
            "selection mismatch for {key}"
        );
        assert_eq!(
            rich.selection_reversed(),
            area.read(TextArea::selection_reversed),
            "selection direction mismatch for {key}"
        );
    }
}
