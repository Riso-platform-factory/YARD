//! #44: differential output frozen from commit 9f266e4, before batch 4a.
//! Plain spans, default options, 400 pt height, 20 pt margins; all values in pt.
//! The reference was generated with the baseline layout/PDF modules and bundled
//! fonts in a temporary worktree, never from the optimized implementation.
#[path = "support/print_layout.rs"]
#[allow(dead_code)]
mod support;

use std::fmt::Write;
use yard_ui::{
    RichText,
    print_layout::{PrintDocument, PrintOptions, layout_with_geometry, write_pdf},
};

fn snapshots() -> Vec<(String, String)> {
    let cases = [
        ("fi", "fi"),
        ("ffi", "ffi"),
        ("ffl", "ffl"),
        ("AV", "AV"),
        ("kerning", "AVA To"),
        ("ligatures", "office affluent"),
        (
            "vietnamese",
            "Tie\u{302}\u{301}ng Vie\u{302}\u{323}t: ca\u{301}c da\u{302}\u{301}u ke\u{302}\u{301}t ho\u{31b}\u{323}p pha\u{309}i o\u{31b}\u{309} cu\u{300}ng ky\u{301} tu\u{31b}\u{323}.",
        ),
        (
            "latin",
            "The quick brown fox jumps over the lazy dog. An office full of affluent visitors offers coffee and efficient service. AVA took the road to a quiet village, where a second sentence and several longer words exercise wrapping across many lines. The final sentence tests pagination on narrow pages and preserves the last word.",
        ),
        (
            "soft-hyphen",
            "of\u{ad}fice af\u{ad}fluent ef\u{ad}fi\u{ad}cient",
        ),
        (
            "mixed",
            "fi ffi ffl AV AVA To office affluent Tie\u{302}\u{301}ng Vie\u{302}\u{323}t of\u{ad}fice\n\nThe quick brown fox jumps over the lazy dog.",
        ),
        ("unsupported-glyph", "中文段落。"),
        ("unsupported-script", "Latin שלום mixed"),
    ];
    let mut snapshots = Vec::new();
    for (name, text) in cases {
        let document = PrintDocument::from_rich_text(&RichText::new().text(text));
        for width in (40..=70).chain([100, 200, 400, 595]) {
            let label = format!("{name} width={width}");
            let mut snapshot = format!("case {label} input={text:?}\n");
            match layout_with_geometry(
                &document,
                PrintOptions::default(),
                width as f32,
                400.0,
                20.0,
            ) {
                Err(refusal) => writeln!(snapshot, "refused {refusal:?}").unwrap(),
                Ok(pages) => {
                    let pdf = support::open_pdf(&write_pdf(&pages));
                    let page_ids = support::page_ids(&pdf);
                    assert_eq!(pages.page_count(), page_ids.len());
                    for (page_index, (page, (_, page_id))) in
                        pages.pages().iter().zip(page_ids).enumerate()
                    {
                        writeln!(snapshot, "page {}", page_index + 1).unwrap();
                        for line in page.lines() {
                            writeln!(
                                snapshot,
                                "line {:?} width={:.3} baseline={:.3}",
                                line.text(),
                                line.width_pt(),
                                line.baseline_y_pt(),
                            )
                            .unwrap();
                        }
                        // PDF emission order; retain every glyph, including marks.
                        // Coordinates are page origins (x rightward, y upward).
                        write!(snapshot, "glyphs").unwrap();
                        for glyph in support::extract_positioned_glyphs(&pdf, page_id) {
                            write!(snapshot, " {:.3},{:.3}", glyph.x_pt, glyph.y_pt).unwrap();
                        }
                        writeln!(snapshot).unwrap();
                    }
                }
            }
            snapshots.push((label, snapshot));
        }
    }
    snapshots
}

#[test]
fn layout_matches_pre_batch4a_golden() {
    let actual = snapshots();
    let expected: Vec<_> = include_str!("fixtures/print_layout_golden.txt")
        .trim_end()
        .split("\n\n")
        .collect();
    assert_eq!(actual.len(), expected.len(), "golden corpus case count");
    let mut differences = Vec::new();
    for ((label, actual), expected) in actual.iter().zip(expected) {
        let actual_lines: Vec<_> = actual.lines().collect();
        let expected_lines: Vec<_> = expected.lines().collect();
        for index in 0..actual_lines.len().max(expected_lines.len()) {
            let got = actual_lines.get(index).copied().unwrap_or("<missing>");
            let want = expected_lines.get(index).copied().unwrap_or("<missing>");
            if got != want {
                differences.push(format!(
                    "{label}, record line {}:\n  expected: {want}\n  actual:   {got}",
                    index + 1,
                ));
                break;
            }
        }
    }
    assert!(
        differences.is_empty(),
        "{} / {} cases differ from 9f266e4; first differing record per case:\n{}",
        differences.len(),
        actual.len(),
        differences.join("\n"),
    );
}
