#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "support/text_area.rs"]
mod support;

#[allow(dead_code)]
#[path = "support/text_area_text_system.rs"]
mod text_system;

use gpui::{EntityInputHandler, Modifiers, TestAppContext, point, px};
use support::Fixture;
use yard_ui::TextArea;

const HISTORY_LIMIT: usize = 4 * 1024 * 1024;

fn assert_bounded_history(f: &mut Fixture) {
    // Both stacks contribute, including entries evicted during undo or redo.
    let bytes = f.read(TextArea::history_bytes);
    assert!(bytes <= HISTORY_LIMIT, "undo and redo retain {bytes} bytes");
}

#[gpui::test]
fn oversized_paste_can_be_undone_without_overfilling_redo(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., None, false);
    let payload = "x".repeat(5 * 1024 * 1024);
    // Avoid drawing a 5 MiB paragraph that is immediately undone.
    f.paste(&payload);
    assert_eq!(f.read(|area| area.text().len()), payload.len());
    assert_bounded_history(&mut f);
    f.shortcut("z");
    assert_eq!(f.text(), "");
    assert_bounded_history(&mut f);
    f.shortcut("shift-z");
    assert_bounded_history(&mut f);

    f.set_text("");
    let small = "bytes owned by redo";
    f.paste(small);
    f.shortcut("z");
    assert_eq!(f.read(TextArea::undo_len), 0);
    assert_eq!(f.text(), "");
    assert!(
        f.read(TextArea::history_bytes) >= small.len(),
        "a redo-only entry contributes to the byte total"
    );
    f.shortcut("shift-z");
    assert_eq!(f.text(), small);
}

#[gpui::test]
fn history_evicts_old_large_groups_and_counts_bytes_in_both_stacks(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 600., None, false);
    // Every replacement changes 256 KiB. Short lines avoid a giant shaped run.
    let document = |ch: char| format!("{}\n", ch.to_string().repeat(64)).repeat(4096);
    f.set_text(&document('a'));
    for ch in 'b'..='t' {
        f.shortcut("a");
        f.paste(&document(ch));
        assert_bounded_history(&mut f);
    }
    let retained = f.read(TextArea::undo_len);
    assert!(retained > 0);
    assert!(f.read(TextArea::history_bytes) > 0);
    f.shortcut("z");
    assert!(f.text().starts_with('s'), "the latest undo group survives");
    assert_bounded_history(&mut f);
    f.shortcut("shift-z");
    assert!(f.text().starts_with('t'), "replacement can be redone");
    assert_bounded_history(&mut f);

    let mut newest = 't';
    for _ in 0..retained {
        f.shortcut("z");
        assert_bounded_history(&mut f);
        let restored = f.read(|area| area.text().chars().next().unwrap());
        if restored == newest {
            break;
        }
        assert_eq!(restored as u32 + 1, newest as u32);
        newest = restored;
    }
    let oldest_retained = f.text();
    f.shortcut("z");
    assert_eq!(f.text(), oldest_retained);
    assert!(
        !oldest_retained.starts_with('a'),
        "the oldest history was evicted"
    );
}

#[gpui::test]
fn scrolling_a_selected_100_kib_paragraph_computes_only_visible_selection_fragments(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::new(cx, 96., Some(3), false);
    let paragraph = "some text ".repeat(10_240);
    assert_eq!(paragraph.len(), 100 * 1024);
    f.set_text(&paragraph);
    f.wheel(-1_000_000.);
    assert!(f.read(TextArea::visual_rows).len() > 100);
    f.shortcut("a");
    assert_eq!(f.read(TextArea::selection), 0..paragraph.len());
    let end = paragraph.len();
    let line_height = f.bounds(end..end).size.height;
    f.wheel(f32::from(line_height) / 2.);
    // A partially visible first and last row gives at most four fragments.
    let fragments = f.read(TextArea::selection_fragments_computed_in_last_paint);
    assert!(
        (1..=4).contains(&fragments),
        "computed {fragments} fragments"
    );
}

#[gpui::test]
fn near_end_ime_queries_scan_the_document_at_most_once_per_revision(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 100., Some(3), false);
    let prefix = "😀abc\n".repeat(4096);
    for suffix in ["first", "second"] {
        let text = format!("{prefix}{suffix}");
        let scan_before = f.read(TextArea::utf16_bytes_scanned);
        f.set_text(&text);
        let end = text.encode_utf16().count();
        for _ in 0..8 {
            f.update(|area, window, cx| {
                let mut adjusted = None;
                let range = end - suffix.len()..end;
                assert_eq!(
                    area.text_for_range(range.clone(), &mut adjusted, window, cx)
                        .as_deref(),
                    Some(suffix)
                );
                assert_eq!(adjusted, Some(range));
            });
        }
        let scanned = f.read(TextArea::utf16_bytes_scanned) - scan_before;
        assert!(
            scanned <= text.len() + 1024,
            "scanned {scanned} bytes for a {}-byte revision",
            text.len()
        );
    }
}

#[gpui::test]
fn wrapping_many_fallback_runs_visits_boundaries_in_linear_work(cx: &mut TestAppContext) {
    let mut headless = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        std::sync::Arc::new(text_system::TestTextSystem::AlternatingFallback),
    );
    let mut f = Fixture::new(&mut headless, 56., Some(3), false);
    let paragraph = "a界".repeat(1024);
    f.set_text(&paragraph);
    let runs = paragraph.chars().count();
    let rows = f.read(TextArea::visual_rows);
    assert!(rows.len() > 100, "the fallback runs must wrap many times");
    assert_eq!(rows.last().unwrap().end, paragraph.len());
    let wraps = rows.len() - 1;
    // Count each boundary inspected during row construction, including
    // inspections that reject a boundary because it belongs to another run.
    let visits = f.read(TextArea::wrap_boundaries_visited_in_last_layout);
    assert!(
        (wraps..=4 * (runs + wraps)).contains(&visits),
        "{visits} boundary visits for {runs} shaped runs and {wraps} wraps"
    );
}

#[gpui::test]
fn near_end_point_queries_do_not_scan_graphemes_from_document_start(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., Some(3), false);
    let prefix = "😀e\u{301}abc\n".repeat(12_288);
    let document = format!("{prefix}target");
    assert!(document.len() >= 100 * 1024);
    f.set_text(&document);
    f.wheel(-1_000_000.);
    let start = prefix.encode_utf16().count();
    let queries = [start + 1, start + 3, start + 5].map(|index| {
        let caret = f.bounds(index..index);
        (point(caret.left() + px(0.25), caret.center().y), index)
    });
    // An index may be built per revision as part of layout. Measure just
    // the grapheme work actually done by the point lookups after layout.
    let before = f.read(TextArea::grapheme_bytes_scanned);
    for (position, index) in queries {
        assert_eq!(f.index_at(position), Some(index));
    }
    let scanned = f.read(TextArea::grapheme_bytes_scanned) - before;
    assert!(scanned <= 256, "point lookups scanned {scanned} bytes");
}

#[gpui::test]
fn grapheme_work_near_the_end_of_a_long_wrapped_paragraph_stays_local(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 170., Some(4), false);
    let paragraph = "abcd ".repeat(20_480);
    assert_eq!(paragraph.len(), 100 * 1024);
    f.set_text(&paragraph);
    f.wheel(-1_000_000.);
    let rows = f.read(TextArea::visual_rows);
    let last = rows.last().unwrap();
    assert!(
        last.len() > 3,
        "need interior caret positions on the last row: {last:?}"
    );
    let near_end = last.start + 2;
    let caret = f.bounds(near_end..near_end);
    let at = point(caret.left() + px(0.25), caret.center().y);
    let next = f.bounds(near_end + 1..near_end + 1);
    let after = point(next.left() + px(0.25), next.center().y);

    // Measure the boundary work during each operation, excluding setup and
    // any per-revision indexing performed during the preceding draw.
    let mut scanned = Vec::new();
    let mut measure = |f: &mut Fixture, name, action: &mut dyn FnMut(&mut Fixture)| {
        let before = f.read(TextArea::grapheme_bytes_scanned);
        action(f);
        scanned.push((name, f.read(TextArea::grapheme_bytes_scanned) - before));
    };
    measure(&mut f, "point lookup", &mut |f| {
        assert_eq!(f.index_at(at), Some(near_end))
    });
    measure(&mut f, "click", &mut |f| {
        f.cx.simulate_click(at, Modifiers::default());
        assert_eq!(f.caret(), near_end);
    });
    measure(&mut f, "shift-click", &mut |f| {
        f.cx.simulate_click(after, Modifiers::shift());
        assert_eq!(f.read(TextArea::selection), near_end..near_end + 1);
    });

    let place = |f: &mut Fixture| {
        f.update(|area, window, cx| area.set_selected_text_range(near_end..near_end, window, cx));
    };
    place(&mut f);
    measure(&mut f, "up", &mut |f| {
        f.keys("up");
        assert!(rows[rows.len() - 2].contains(&f.caret()));
    });
    measure(&mut f, "down to last row", &mut |f| {
        f.keys("down");
        assert_eq!(f.caret(), near_end);
    });
    measure(&mut f, "down at last row", &mut |f| {
        f.keys("down");
        let expected = if cfg!(target_os = "macos") {
            paragraph.len()
        } else {
            near_end
        };
        assert_eq!(f.caret(), expected);
    });
    place(&mut f);
    measure(&mut f, "left", &mut |f| {
        f.keys("left");
        assert_eq!(f.caret(), near_end - 1);
    });
    measure(&mut f, "right", &mut |f| {
        f.keys("right");
        assert_eq!(f.caret(), near_end);
    });
    for (key, removed) in [("backspace", near_end - 1), ("delete", near_end)] {
        f.set_text(&paragraph);
        place(&mut f);
        measure(&mut f, key, &mut |f| {
            f.keys(key);
            assert_eq!(f.caret(), removed);
            let expected = format!("{}{}", &paragraph[..removed], &paragraph[removed + 1..]);
            assert_eq!(f.text(), expected);
        });
    }
    assert!(
        scanned.iter().all(|(_, bytes)| *bytes <= 512),
        "near-end operations scanned these grapheme bytes: {scanned:?}"
    );
}
