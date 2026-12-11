#![cfg(feature = "dev")]
//! PDF reopening (`lopdf`) and UI-independence tests for `yard_ui/print_layout`
//! (#79 part A): page count and MediaBox, text operators, embedded font subsets
//! with ToUnicode CMaps, ordered text extraction, absence of metadata and link
//! annotations, underlined links, footer page numbers, screen clamp/scroll
//! ignored, and byte-identical PDF output across light/dark themes and densities.
//!
//! Assumed API and seams are documented in `support/print_layout.rs`.

#[allow(dead_code)]
#[path = "support/print_layout.rs"]
mod support;

use gpui::{
    Context, IntoElement, ParentElement, Render, ScrollHandle, Styled, TestAppContext,
    VisualTestContext, Window, div, point, px, size,
};
use std::{fs, time::Duration};
use support::*;
use tempfile::TempDir;
use yard_ui::{
    LabelSize, RichText, ScrollArea, Span, TextColor, active_theme, apply_theme_setting,
    print_layout::{Paper, PrintDocument, PrintOptions, layout, write_pdf},
    ui_font_size,
};

#[test]
fn pdf_reopens_with_valid_page_count_mediabox_margins_and_text_operators() {
    for paper in [Paper::A4, Paper::Letter] {
        let options = PrintOptions {
            paper,
            page_numbers: false,
        };
        let capacity = exact_single_page_line_capacity(options);
        let doc = numbered_lines_document(capacity + 4);
        let pages = layout(&doc, options).unwrap();
        assert_eq!(pages.page_count(), 2);

        let pdf_bytes = write_pdf(&pages);
        let pdf = open_pdf(&pdf_bytes);
        let pdf_pages = page_ids(&pdf);
        assert_eq!(pdf_pages.len(), 2, "{paper:?} PDF must have 2 pages");

        let (expected_w, expected_h) = expected_paper_pt(paper);
        for (page_num, page_id) in pdf_pages {
            let [x0, y0, x1, y1] = page_mediabox(&pdf, page_id);
            assert_approx_eq(x0, 0.0, PT_TOLERANCE, "MediaBox x0");
            assert_approx_eq(y0, 0.0, PT_TOLERANCE, "MediaBox y0");
            assert_approx_eq(x1, expected_w, PT_TOLERANCE, "MediaBox x1");
            assert_approx_eq(y1, expected_h, PT_TOLERANCE, "MediaBox y1");

            let ops = page_operations(&pdf, page_id);
            assert!(
                has_text_operators(&ops),
                "{paper:?} page {page_num} must contain PDF text operators (BT/ET/Tf/Tj|TJ)"
            );

            let items = extract_positioned_text(&pdf, page_id);
            assert!(
                !items.is_empty(),
                "{paper:?} page {page_num} must contain decoded positioned text"
            );
            for item in &items {
                assert!(
                    item.x_pt >= MARGIN_PT - 1.0 && item.x_pt <= expected_w - MARGIN_PT + 1.0,
                    "{paper:?} page {page_num} text {:?} x={} outside 36 pt horizontal margins",
                    item.text,
                    item.x_pt
                );
                assert!(
                    item.y_pt >= MARGIN_PT - 1.0 && item.y_pt <= expected_h - MARGIN_PT + 1.0,
                    "{paper:?} page {page_num} text {:?} y={} outside 36 pt vertical margins",
                    item.text,
                    item.y_pt
                );
            }
        }
    }
}

#[test]
fn pdf_embeds_font_subsets_with_tounicode_for_every_used_style() {
    let rich = RichText::new()
        .text("Regular text ")
        .bold("bold text ")
        .italic("italic text ")
        .bold_italic("bold italic text ")
        .code("code_symbol()");

    let doc = PrintDocument::from_rich_text(&rich);
    let pages = layout(&doc, PrintOptions::default()).unwrap();
    let pdf_bytes = write_pdf(&pages);
    let pdf = open_pdf(&pdf_bytes);
    let pdf_pages = page_ids(&pdf);
    assert_eq!(pdf_pages.len(), 1);

    let audits = audit_page_fonts(&pdf, pdf_pages[0].1);
    assert!(
        audits.len() >= 5,
        "document using Regular, Bold, Italic, BoldItalic, and Code must embed at least 5 distinct font resources, found {}: {audits:#?}",
        audits.len()
    );
    for audit in &audits {
        assert!(
            audit.embedded_font_bytes > 0 && audit.embedded_font_bytes < MAX_SUBSET_FONT_BYTES,
            "font {} ({}) should be an embedded subset (< {MAX_SUBSET_FONT_BYTES} bytes), got {} bytes",
            audit.resource_name,
            audit.base_font,
            audit.embedded_font_bytes
        );
    }
}

#[test]
fn pdf_extracts_text_in_order_across_pages_and_styles() {
    let options = PrintOptions {
        paper: Paper::A4,
        page_numbers: false,
    };
    let capacity = exact_single_page_line_capacity(options);

    let mut rich = RichText::new()
        .bold("SECTION-01-OPENING")
        .text("\n")
        .text("Office waffle offline cafe\u{0301} ")
        .italic("Tiếng Việt: Phở bò")
        .text(" ")
        .code("let ok = a -> b;")
        .text("\n");

    // Fill page 1 and overflow cleanly across page 2 into page 3.
    for i in 1..=(capacity * 2) {
        if i == capacity / 2 {
            rich = rich.text("SECTION-02-MID-PAGE-1\n");
        } else if i == capacity + 2 {
            rich = rich.bold("SECTION-03-PAGE-2\n");
        } else {
            rich = rich.text(format!("filler-line-{i:04}\n"));
        }
    }
    rich = rich
        .strikethrough("SECTION-04-STRUCK")
        .text(" ")
        .link("SECTION-05-CLOSING", "https://example.invalid/closing");

    let doc = PrintDocument::from_rich_text(&rich);
    let pages = layout(&doc, options).unwrap();
    assert!(pages.page_count() >= 3);

    let pdf_bytes = write_pdf(&pages);
    let pdf = open_pdf(&pdf_bytes);
    let pdf_pages = page_ids(&pdf);
    assert_eq!(pdf_pages.len(), pages.page_count());

    let mut per_page_text = Vec::with_capacity(pdf_pages.len());
    let mut per_page_lopdf = Vec::with_capacity(pdf_pages.len());
    for (page_num, page_id) in &pdf_pages {
        // lopdf's own high-level text extractor (ToUnicode only, no /ActualText)
        // must decode cleanly without replacement characters.
        let lopdf_text = extract_lopdf_text(&pdf, *page_num);
        assert!(
            !lopdf_text.trim().is_empty(),
            "lopdf::extract_text returned empty text on non-blank page {page_num}"
        );
        assert!(
            !lopdf_text.contains('\u{FFFD}'),
            "lopdf::extract_text produced replacement char on page {page_num}:\n{lopdf_text:?}"
        );
        per_page_lopdf.push(lopdf_text);

        let ordered = extract_page_text_ordered(&pdf, *page_id);
        per_page_text.push(ordered);
    }

    assert!(
        per_page_text[0].contains("SECTION-01-OPENING"),
        "page 1 must contain SECTION-01-OPENING:\n{}",
        per_page_text[0]
    );
    assert!(
        !per_page_text.last().unwrap().contains("SECTION-01-OPENING"),
        "page 1 marker must not repeat on the last page"
    );
    assert!(
        per_page_text.last().unwrap().contains("SECTION-05-CLOSING"),
        "last page must contain SECTION-05-CLOSING:\n{}",
        per_page_text.last().unwrap()
    );

    let markers = [
        "SECTION-01-OPENING",
        "Office waffle offline cafe\u{0301}",
        "Tiếng Việt: Phở bò",
        "let ok = a -> b;",
        "SECTION-02-MID-PAGE-1",
        "SECTION-03-PAGE-2",
        "SECTION-04-STRUCK",
        "SECTION-05-CLOSING",
    ];
    for (label, combined) in [
        ("ordered", per_page_text.join("\n")),
        ("lopdf::extract_text", per_page_lopdf.join("\n")),
    ] {
        let mut prev_pos = 0usize;
        for marker in markers {
            let pos = combined[prev_pos..]
                .find(marker)
                .map(|rel| prev_pos + rel)
                .unwrap_or_else(|| {
                    panic!(
                        "{label}: marker {marker:?} not found after byte {prev_pos} in extracted text:\n{combined:?}"
                    )
                });
            prev_pos = pos + marker.len();
        }
    }
}

#[test]
fn pdf_lopdf_extract_text_preserves_combining_marks_same_face_vietnamese_and_zwsp() {
    let extract_direct = |rich: RichText, label: &str| -> (String, Vec<String>, Vec<String>) {
        let doc = PrintDocument::from_rich_text(&rich);
        let pages = layout(&doc, PrintOptions::default())
            .unwrap_or_else(|err| panic!("{label} must lay out: {err}"));
        assert_eq!(pages.page_count(), 1, "{label} must fit on 1 page");
        let pdf = open_pdf(&write_pdf(&pages));
        let page_id = page_ids(&pdf)[0].1;
        let _ = audit_page_fonts(&pdf, page_id);
        let raw = extract_lopdf_text(&pdf, 1);
        assert!(
            !raw.contains('\u{FFFD}'),
            "{label}: lopdf::Document::extract_text produced U+FFFD: {raw:?}"
        );
        let lopdf_lines = extract_lopdf_lines(&pdf, 1);
        let tounicode_lines = extract_tounicode_lines(&pdf, page_id);
        assert!(
            tounicode_lines
                .iter()
                .all(|line| !line.contains('\u{FFFD}')),
            "{label}: ToUnicode decoding produced U+FFFD: {tounicode_lines:?}"
        );
        (raw, lopdf_lines, tounicode_lines)
    };

    // 1. Multi-glyph combining cluster (`x` + combining circumflex) must map
    // every emitted character code in ToUnicode without U+FFFD.
    let (_, combining_lopdf, combining_tounicode) =
        extract_direct(RichText::new().text("x\u{0302}"), "x-circumflex");
    assert_eq!(
        combining_lopdf,
        vec!["x\u{0302}"],
        "lopdf::Document::extract_text must return exact `x\\u{{0302}}` without /ActualText"
    );
    assert_eq!(combining_tounicode, vec!["x\u{0302}"]);

    // 2. NFC and NFD Vietnamese in the SAME face must both extract verbatim
    // without colliding on shared glyph outlines or losing decomposed marks.
    let vi_nfc = "Tiếng Việt: Phở bò";
    let vi_nfd = "Tie\u{0302}\u{0301}ng Vie\u{0323}\u{0302}t: Pho\u{031b}\u{0309} bo\u{0300}";
    let nfd_clusters = [
        "e\u{0302}\u{0301}",
        "e\u{0323}\u{0302}",
        "o\u{031b}\u{0309}",
        "o\u{0300}",
    ];

    let (nfc_first_raw, _, nfc_first_tounicode) = extract_direct(
        RichText::new().text(format!("{vi_nfc}\n{vi_nfd}")),
        "same-face-nfc-then-nfd",
    );
    assert!(
        nfc_first_raw.contains(vi_nfc),
        "lopdf::Document::extract_text missing exact NFC line: {nfc_first_raw:?}"
    );
    for cluster in nfd_clusters {
        assert!(
            nfc_first_raw.contains(cluster),
            "lopdf::Document::extract_text lost NFD cluster {cluster:?}: {nfc_first_raw:?}"
        );
    }
    assert_eq!(
        nfc_first_tounicode,
        vec![vi_nfc, vi_nfd],
        "same-face NFC then NFD Vietnamese must decode to exact lines via ToUnicode (no /ActualText)"
    );

    let (nfd_first_raw, _, nfd_first_tounicode) = extract_direct(
        RichText::new().text(format!("{vi_nfd}\n{vi_nfc}")),
        "same-face-nfd-then-nfc",
    );
    assert!(
        nfd_first_raw.contains(vi_nfd),
        "lopdf::Document::extract_text missing exact NFD line: {nfd_first_raw:?}"
    );
    for ch in ['ế', 'ệ', 'ở', 'ò'] {
        assert!(
            nfd_first_raw.contains(ch),
            "lopdf::Document::extract_text lost NFC char {ch:?}: {nfd_first_raw:?}"
        );
    }
    assert_eq!(
        nfd_first_tounicode,
        vec![vi_nfd, vi_nfc],
        "same-face NFD then NFC Vietnamese must decode to exact lines via ToUnicode (no /ActualText)"
    );

    // 3. Zero-width space (U+200B) and ordinary ASCII space (U+0020) share the
    // face's space outline; they must receive distinct PDF character codes so
    // ordinary spaces stay U+0020 and ZWSP stays U+200B in either order.
    let zwsp_first = "one\u{200B}two three four";
    let (zwsp_first_raw, _, zwsp_first_tounicode) =
        extract_direct(RichText::new().text(zwsp_first), "zwsp-first");
    assert_eq!(
        zwsp_first_raw.matches('\u{200B}').count(),
        1,
        "ordinary spaces after U+200B must not decode as U+200B in lopdf::extract_text: {zwsp_first_raw:?}"
    );
    assert!(
        zwsp_first_raw.contains("one\u{200B}two")
            && zwsp_first_raw.contains("three")
            && zwsp_first_raw.contains("four"),
        "lopdf::extract_text missing tokens for zwsp-first: {zwsp_first_raw:?}"
    );
    assert_eq!(
        zwsp_first_tounicode,
        vec![zwsp_first],
        "ordinary spaces after U+200B must stay ASCII spaces in ToUnicode decoding"
    );

    let space_first = "one two\u{200B}three four";
    let (space_first_raw, _, space_first_tounicode) =
        extract_direct(RichText::new().text(space_first), "space-first");
    assert_eq!(
        space_first_raw.matches('\u{200B}').count(),
        1,
        "U+200B after ordinary spaces must decode as exactly one U+200B in lopdf::extract_text: {space_first_raw:?}"
    );
    assert_eq!(
        space_first_tounicode,
        vec![space_first],
        "U+200B after ordinary spaces must stay U+200B in ToUnicode decoding"
    );
}

#[test]
fn pdf_split_spans_across_grapheme_and_style_boundaries_match_single_span_glyph_positions() {
    let render_glyphs_and_text =
        |rich: RichText, label: &str| -> (Vec<PositionedGlyph>, Vec<String>) {
            let doc = PrintDocument::from_rich_text(&rich);
            let pages = layout(&doc, PrintOptions::default())
                .unwrap_or_else(|err| panic!("{label} must lay out: {err}"));
            assert_eq!(pages.page_count(), 1, "{label} must fit on 1 page");
            let pdf = open_pdf(&write_pdf(&pages));
            let page_id = page_ids(&pdf)[0].1;
            let glyphs = extract_positioned_glyphs(&pdf, page_id);
            let raw = extract_lopdf_text(&pdf, 1);
            assert!(
                !raw.contains('\u{FFFD}'),
                "{label}: lopdf::extract_text produced U+FFFD: {raw:?}"
            );
            (glyphs, extract_tounicode_lines(&pdf, page_id))
        };

    // Measure plain `x` advance so we can verify `\u{0302}` is pulled left over `x`
    // rather than placed after `x`'s advance.
    let x_width_pt = layout(
        &PrintDocument::from_rich_text(&RichText::new().text("x")),
        PrintOptions::default(),
    )
    .unwrap()
    .pages()[0]
        .lines()[0]
        .width_pt();

    // 1. Same-style split `x` + `\u{0302}` vs single-span `x\u{0302}`.
    let (single_x_glyphs, single_x_text) =
        render_glyphs_and_text(RichText::new().text("x\u{0302}"), "single-x-circumflex");
    assert_eq!(
        single_x_glyphs.len(),
        2,
        "single-span x\\u{{0302}} should emit base + mark glyphs: {single_x_glyphs:#?}"
    );
    assert!(
        single_x_glyphs[1].x_pt < MARGIN_PT + x_width_pt - 1.0,
        "combining mark must be pulled left over base `x` (mark x={:.3}, x end={:.3})",
        single_x_glyphs[1].x_pt,
        MARGIN_PT + x_width_pt
    );
    assert_eq!(single_x_text, vec!["x\u{0302}"]);

    let (split_x_glyphs, split_x_text) = render_glyphs_and_text(
        RichText::new().text("x").text("\u{0302}"),
        "split-same-style-x-circumflex",
    );
    assert_glyph_positions_match(
        &split_x_glyphs,
        &single_x_glyphs,
        PT_TOLERANCE,
        "same-style split `x` + `\\u{0302}` vs single-span",
    );
    assert_eq!(split_x_text, vec!["x\u{0302}"]);

    // 2. Style-boundary split inside `x\u{0302}` (base bold + mark plain, and
    // base plain + mark italic) must shape the whole grapheme in the base's face.
    let (single_bold_x_glyphs, _) = render_glyphs_and_text(
        RichText::new().bold("x\u{0302}"),
        "single-bold-x-circumflex",
    );
    let (split_bold_x_glyphs, split_bold_x_text) = render_glyphs_and_text(
        RichText::new().bold("x").text("\u{0302}"),
        "split-bold-plain-x-circumflex",
    );
    assert_glyph_positions_match(
        &split_bold_x_glyphs,
        &single_bold_x_glyphs,
        PT_TOLERANCE,
        "style-boundary bold `x` + plain `\\u{0302}` vs single-span bold",
    );
    assert_eq!(split_bold_x_text, vec!["x\u{0302}"]);

    let (split_plain_italic_x_glyphs, split_plain_italic_x_text) = render_glyphs_and_text(
        RichText::new().text("x").italic("\u{0302}"),
        "split-plain-italic-x-circumflex",
    );
    assert_glyph_positions_match(
        &split_plain_italic_x_glyphs,
        &single_x_glyphs,
        PT_TOLERANCE,
        "style-boundary plain `x` + italic `\\u{0302}` vs single-span plain",
    );
    assert_eq!(split_plain_italic_x_text, vec!["x\u{0302}"]);

    // 3. NFD Vietnamese words across a style boundary: comparing glyph positions
    // with the single-span case verifies base + marks stay a single shaped cluster.
    let (single_pho_glyphs, single_pho_text) = render_glyphs_and_text(
        RichText::new().bold("Pho\u{031b}\u{0309}"),
        "single-bold-nfd-pho",
    );
    let (split_pho_glyphs, split_pho_text) = render_glyphs_and_text(
        RichText::new().bold("Pho").italic("\u{031b}\u{0309}"),
        "split-bold-italic-nfd-pho",
    );
    assert_glyph_positions_match(
        &split_pho_glyphs,
        &single_pho_glyphs,
        PT_TOLERANCE,
        "style-boundary NFD Vietnamese `Pho` (bold) + `\\u{031b}\\u{0309}` (italic) vs single-span",
    );
    assert_eq!(single_pho_text, vec!["Pho\u{031b}\u{0309}"]);
    assert_eq!(split_pho_text, vec!["Pho\u{031b}\u{0309}"]);

    let (single_tieng_glyphs, single_tieng_text) = render_glyphs_and_text(
        RichText::new().bold("Tie\u{0302}\u{0301}ng"),
        "single-bold-nfd-tieng",
    );
    let (split_tieng_glyphs, split_tieng_text) = render_glyphs_and_text(
        RichText::new()
            .bold("Tie")
            .italic("\u{0302}\u{0301}")
            .bold("ng"),
        "split-bold-italic-bold-nfd-tieng",
    );
    assert_glyph_positions_match(
        &split_tieng_glyphs,
        &single_tieng_glyphs,
        PT_TOLERANCE,
        "style-boundary NFD Vietnamese `Tie` (bold) + `\\u{0302}\\u{0301}` (italic) + `ng` (bold) vs single-span",
    );
    assert_eq!(single_tieng_text, vec!["Tie\u{0302}\u{0301}ng"]);
    assert_eq!(split_tieng_text, vec!["Tie\u{0302}\u{0301}ng"]);

    let (single_plain_tieng_glyphs, _) = render_glyphs_and_text(
        RichText::new().text("Tie\u{0302}\u{0301}ng"),
        "single-plain-nfd-tieng",
    );
    let (split_link_tieng_glyphs, split_link_tieng_text) = render_glyphs_and_text(
        RichText::new()
            .text("Tie")
            .span(Span::new("\u{0302}\u{0301}").link("https://example.invalid/vi"))
            .text("ng"),
        "split-link-nfd-tieng",
    );
    assert_glyph_positions_match(
        &split_link_tieng_glyphs,
        &single_plain_tieng_glyphs,
        PT_TOLERANCE,
        "decoration-boundary NFD Vietnamese `Tie` + link `\\u{0302}\\u{0301}` + `ng` vs single-span",
    );
    assert_eq!(split_link_tieng_text, vec!["Tie\u{0302}\u{0301}ng"]);
}

#[test]
fn pdf_has_no_metadata_no_link_annotations_and_draws_link_underlines() {
    const SECRET_HOST: &str = "secret-link.invalid";
    const SECRET_TOKEN: &str = "private-token-9182";
    const SECRET_URL: &str = "https://secret-link.invalid/docs?auth=private-token-9182";

    let with_link = RichText::new()
        .text("Read the ")
        .link("reference manual", SECRET_URL)
        .text(" carefully.");
    let without_link = RichText::new().text("Read the reference manual carefully.");

    let link_pages = layout(
        &PrintDocument::from_rich_text(&with_link),
        PrintOptions::default(),
    )
    .unwrap();
    let plain_pages = layout(
        &PrintDocument::from_rich_text(&without_link),
        PrintOptions::default(),
    )
    .unwrap();

    let link_bytes = write_pdf(&link_pages);
    let plain_bytes = write_pdf(&plain_pages);

    let link_pdf = open_pdf(&link_bytes);
    let plain_pdf = open_pdf(&plain_bytes);

    assert_no_metadata(&link_pdf);
    assert_no_metadata(&plain_pdf);
    assert_no_link_annotations(&link_pdf);
    assert_pdf_contains_no_bytes(&link_pdf, &link_bytes, SECRET_HOST);
    assert_pdf_contains_no_bytes(&link_pdf, &link_bytes, SECRET_TOKEN);
    assert_pdf_contains_no_bytes(&link_pdf, &link_bytes, SECRET_URL);

    let link_page_id = page_ids(&link_pdf)[0].1;
    let plain_page_id = page_ids(&plain_pdf)[0].1;

    let extracted = extract_page_text_ordered(&link_pdf, link_page_id);
    assert!(
        extracted.contains("reference manual"),
        "link label must remain selectable text in the PDF: {extracted:?}"
    );
    assert!(
        !extracted.contains(SECRET_HOST) && !extracted.contains(SECRET_TOKEN),
        "link URL must never appear in extracted text: {extracted:?}"
    );

    let link_draw_ops = count_path_drawing_operators(&page_operations(&link_pdf, link_page_id));
    let plain_draw_ops = count_path_drawing_operators(&page_operations(&plain_pdf, plain_page_id));
    assert!(
        link_draw_ops > plain_draw_ops,
        "linked text must draw an underline path ({link_draw_ops} drawing ops vs {plain_draw_ops} for plain text)"
    );
}

#[test]
fn pdf_renders_page_numbers_at_the_foot_only_when_enabled() {
    let opts_off = PrintOptions {
        paper: Paper::A4,
        page_numbers: false,
    };
    let opts_on = PrintOptions {
        paper: Paper::A4,
        page_numbers: true,
    };
    let cap_on = exact_single_page_line_capacity(opts_on);
    let doc = numbered_lines_document(cap_on * 2 + 2);

    let pdf_off = open_pdf(&write_pdf(&layout(&doc, opts_off).unwrap()));
    let pdf_on = open_pdf(&write_pdf(&layout(&doc, opts_on).unwrap()));

    let pages_on = page_ids(&pdf_on);
    assert_eq!(pages_on.len(), 3);

    for (page_num, page_id) in pages_on {
        let items = extract_positioned_text(&pdf_on, page_id);
        let expected_num = page_num.to_string();

        let body_items: Vec<_> = items
            .iter()
            .filter(|item| item.text.contains("Row-"))
            .collect();
        assert!(
            !body_items.is_empty(),
            "page {page_num} must have body rows"
        );
        let lowest_body_y = body_items
            .iter()
            .map(|item| item.y_pt)
            .fold(f32::INFINITY, f32::min);

        let footer_item = items
            .iter()
            .find(|item| {
                !item.text.contains("Row-")
                    && item
                        .text
                        .split(|c: char| !c.is_ascii_digit())
                        .any(|tok| tok == expected_num)
            })
            .unwrap_or_else(|| {
                panic!(
                    "page {page_num} with page_numbers=true must draw footer `{expected_num}`: {items:#?}"
                )
            });

        assert!(
            footer_item.y_pt < lowest_body_y,
            "page {page_num} footer (PDF y={}) must sit below all body text (lowest body y={lowest_body_y})",
            footer_item.y_pt
        );
        assert!(
            footer_item.y_pt >= 0.0 && footer_item.y_pt < A4_HEIGHT_PT * 0.25,
            "page {page_num} footer (PDF y={}) must sit near the foot of the page",
            footer_item.y_pt
        );
    }

    // With page_numbers=false, every text item on every page belongs to body rows.
    for (page_num, page_id) in page_ids(&pdf_off) {
        let items = extract_positioned_text(&pdf_off, page_id);
        assert!(
            items.iter().all(|item| item.text.contains("Row-")),
            "page {page_num} with page_numbers=false must not emit footer numbers: {items:#?}"
        );
    }
}

struct ScrolledRichTextView {
    scroll: ScrollHandle,
    rich: RichText,
}

impl Render for ScrolledRichTextView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(220.)).h(px(90.)).child(
            ScrollArea::new("print-scroll-test", &self.scroll)
                .w(px(220.))
                .h(px(90.))
                .child(self.rich.clone()),
        )
    }
}

#[gpui::test]
fn on_screen_clamp_and_scroll_are_ignored_in_printed_pdf(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);

    let make_body = || {
        let mut rich = RichText::new()
            .bold("DOC-START-01 ")
            .text("Opening paragraph with enough words to overflow a narrow screen box.\n");
        for i in 1..=25 {
            if i == 12 {
                rich = rich.italic("DOC-MID-02 middle marker line.\n");
            } else {
                rich = rich.text(format!(
                    "Body paragraph line number {i:02} for clamp and scroll check.\n"
                ));
            }
        }
        rich.bold("DOC-END-03")
    };

    let plain = make_body();
    let clamped_one = make_body().truncate();
    let clamped_two = make_body().max_lines(2);

    let scroll = ScrollHandle::new();
    let scroll_for_view = scroll.clone();
    let rich_for_view = make_body();
    let window = cx.open_window(size(px(260.), px(120.)), |_, _| ScrolledRichTextView {
        scroll: scroll_for_view,
        rich: rich_for_view,
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    // Confirm the on-screen clamp actually truncates and drops DOC-END-03,
    // and scroll the ScrollArea away from the top.
    visual.update(|window, cx| {
        let layout_one = clamped_one.layout(px(140.), window, cx);
        assert!(layout_one.truncated, "truncate() must clamp on screen");
        assert!(
            !layout_one.text.contains("DOC-END-03"),
            "screen clamp must have hidden DOC-END-03"
        );

        let layout_two = clamped_two.layout(px(140.), window, cx);
        assert!(layout_two.truncated, "max_lines(2) must clamp on screen");
        assert!(
            !layout_two.text.contains("DOC-END-03"),
            "max_lines(2) must have hidden DOC-END-03"
        );
    });
    let draw = |visual: &mut VisualTestContext| {
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    };
    draw(&mut visual);
    scroll.set_offset(point(px(0.), px(-400.)));
    draw(&mut visual);

    let scrolled_rich = window
        .read_with(&visual, |view, _| view.rich.clone())
        .unwrap();

    let options = PrintOptions::default();
    let plain_pdf = write_pdf(&layout(&PrintDocument::from_rich_text(&plain), options).unwrap());
    let clamp1_pdf =
        write_pdf(&layout(&PrintDocument::from_rich_text(&clamped_one), options).unwrap());
    let clamp2_pdf =
        write_pdf(&layout(&PrintDocument::from_rich_text(&clamped_two), options).unwrap());
    let scrolled_pdf =
        write_pdf(&layout(&PrintDocument::from_rich_text(&scrolled_rich), options).unwrap());

    assert_eq!(
        clamp1_pdf, plain_pdf,
        "truncate() on RichText must not change the printed PDF"
    );
    assert_eq!(
        clamp2_pdf, plain_pdf,
        "max_lines() on RichText must not change the printed PDF"
    );
    assert_eq!(
        scrolled_pdf, plain_pdf,
        "scrolling a view on screen must not change the printed PDF"
    );

    let reopened = open_pdf(&clamp1_pdf);
    let extracted: String = page_ids(&reopened)
        .into_iter()
        .map(|(_, id)| extract_page_text_ordered(&reopened, id))
        .collect::<Vec<_>>()
        .join("\n");
    for marker in ["DOC-START-01", "DOC-MID-02", "DOC-END-03"] {
        assert!(
            extracted.contains(marker),
            "printed PDF must include full document text including {marker:?}:\n{extracted}"
        );
    }
    assert!(
        !extracted.contains('…'),
        "printed PDF must not include on-screen truncation ellipsis"
    );
}

#[gpui::test]
fn theme_and_density_do_not_matter_and_produce_byte_identical_pdfs(cx: &mut TestAppContext) {
    let temp = TempDir::new().unwrap();
    let settings_path = temp.path().join("settings.json");

    fs::write(
        &settings_path,
        r#"{"theme": {"mode": "dark", "ui_density": "compact", "ui_font_size": 22}}"#,
    )
    .unwrap();

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path.clone());
        yard_settings::watch(cx);
        yard_ui::init(cx);
        apply_theme_setting(cx);
    });

    let build_rich = || {
        RichText::new()
            .size(LabelSize::Large)
            .color(TextColor::Muted)
            .text("Theme-independent report:\n")
            .bold("Bold heading ")
            .italic("italic note ")
            .strikethrough("old value ")
            .code("cargo test --workspace")
            .text(" ")
            .span(Span::new("warning text").color(TextColor::Warning))
            .text(" ")
            .span(Span::new("error text").color(TextColor::Error))
            .text(" ")
            .link("docs", "https://example.invalid/docs")
            .text("\nTiếng Việt: Phở bò Hà Nội.")
    };

    let options = PrintOptions {
        paper: Paper::A4,
        page_numbers: true,
    };

    let dark_pdf = cx.read(|cx| {
        assert_eq!(active_theme(cx), "One Dark");
        assert_eq!(ui_font_size(cx), px(22.));
        let doc = PrintDocument::from_rich_text(&build_rich());
        write_pdf(&layout(&doc, options).unwrap())
    });

    // Switch to One Light, comfortable density, and a different UI font size.
    fs::write(
        &settings_path,
        r#"{"theme": {"mode": "light", "ui_density": "comfortable", "ui_font_size": 11}}"#,
    )
    .unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();

    let light_pdf = cx.read(|cx| {
        assert_eq!(active_theme(cx), "One Light");
        assert_eq!(ui_font_size(cx), px(11.));
        let doc = PrintDocument::from_rich_text(&build_rich());
        write_pdf(&layout(&doc, options).unwrap())
    });

    assert_eq!(
        dark_pdf, light_pdf,
        "PDF output must be byte-identical under One Dark/compact/22px and One Light/comfortable/11px"
    );
}
