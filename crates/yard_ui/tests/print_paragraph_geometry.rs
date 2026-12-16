//! #44: frozen pre-cache line breaks and PDF glyph coordinates.
#[path = "support/print_layout.rs"]
#[allow(dead_code)]
mod support;

use std::fmt::Write;
use yard_ui::{
    RichText,
    print_layout::{PrintDocument, PrintOptions, Refused, layout_with_geometry, write_pdf},
};

#[test]
fn paragraph_cache_preserves_line_breaks_and_pdf_glyph_positions() {
    let cases = [
        (
            "latin",
            "The quick brown fox jumps over the lazy dog. A second sentence wraps too.",
        ),
        (
            "vietnamese",
            "Tie\u{302}\u{301}ng Vie\u{302}\u{323}t: ca\u{301}c da\u{302}\u{301}u ke\u{302}\u{301}t ho\u{31b}\u{323}p pha\u{309}i o\u{31b}\u{309} cu\u{300}ng ky\u{301} tu\u{31b}\u{323}.",
        ),
        (
            "ligature",
            "office affinity efficient affine difficult office affinity efficient",
        ),
    ];
    let mut snapshot = String::new();
    for (name, text) in cases {
        let doc = PrintDocument::from_rich_text(&RichText::new().text(text));
        for width in [150.0, 215.0] {
            let pages =
                layout_with_geometry(&doc, PrintOptions::default(), width, 400.0, 20.0).unwrap();
            writeln!(snapshot, "{name} width={width}").unwrap();
            for page in pages.pages() {
                for line in page.lines() {
                    writeln!(
                        snapshot,
                        "line {:?} {:.4} {:.4}",
                        line.text(),
                        line.width_pt(),
                        line.baseline_y_pt()
                    )
                    .unwrap();
                }
            }
            let pdf = support::open_pdf(&write_pdf(&pages));
            for (_, page_id) in support::page_ids(&pdf) {
                for glyph in support::extract_positioned_glyphs(&pdf, page_id) {
                    writeln!(
                        snapshot,
                        "glyph {} {} {:.4} {:.4}",
                        glyph.font, glyph.code, glyph.x_pt, glyph.y_pt
                    )
                    .unwrap();
                }
            }
        }
    }
    // Reference records were captured on the pre-cache implementation. Never
    // derive expectations from the optimized implementation during a test.
    assert_eq!(
        snapshot,
        include_str!("fixtures/print_paragraph_geometry.txt")
    );
}

#[test]
fn unsupported_cjk_and_mixed_bidi_keep_their_existing_refusals() {
    for (text, expected) in [
        ("中文段落。下一行。", Refused::UnsupportedGlyph),
        ("Latin שלום mixed", Refused::UnsupportedScript),
    ] {
        let doc = PrintDocument::from_rich_text(&RichText::new().text(text));
        assert_eq!(
            layout_with_geometry(&doc, PrintOptions::default(), 150.0, 400.0, 20.0).unwrap_err(),
            expected
        );
    }
}

#[test]
fn kerning_boundary_that_does_not_fit_is_refused() {
    let doc = PrintDocument::from_rich_text(&RichText::new().text("AV"));
    assert_eq!(
        layout_with_geometry(&doc, PrintOptions::default(), 46.7, 400.0, 20.0).unwrap_err(),
        Refused::InvalidGeometry
    );
}

#[test]
fn emitted_lines_fit_after_boundary_reshaping() {
    for text in [
        "AV",
        "AVA",
        "To",
        "WA",
        "office",
        "ffi",
        "affinity",
        "AV office To affinity",
    ] {
        let doc = PrintDocument::from_rich_text(&RichText::new().text(text));
        let mut accepted = 0;
        for tenths in 1..=500 {
            let page_width = 40.0 + tenths as f32 / 10.0;
            let content_width = page_width - 40.0;
            match layout_with_geometry(&doc, PrintOptions::default(), page_width, 400.0, 20.0) {
                Ok(pages) => {
                    accepted += 1;
                    for page in pages.pages() {
                        for line in page.lines() {
                            assert!(
                                line.width_pt() <= content_width,
                                "text={text:?}, content={content_width}, line={:?}, final width={}",
                                line.text(),
                                line.width_pt()
                            );
                        }
                    }
                }
                Err(error) => assert_eq!(
                    error,
                    Refused::InvalidGeometry,
                    "text={text:?}, content={content_width}"
                ),
            }
        }
        assert!(
            accepted > 0,
            "{text:?}: must exercise successful layouts too"
        );
    }
}
