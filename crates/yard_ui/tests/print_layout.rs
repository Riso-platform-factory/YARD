//! Layout and pagination tests for `yard_ui/print_layout` (#79 part A):
//! span styles, line breaks and blank lines, blank/exact-fit/overflowing pages,
//! A4 and Letter sizes with 36 pt margins, page numbers, grapheme-boundary
//! breaking of long words, ligatures and combining marks, Vietnamese (composed
//! and decomposed), refused scripts, and impossible sizes.
//!
//! Assumed API and seams are documented in `support/print_layout.rs`.

#[allow(dead_code)]
#[path = "support/print_layout.rs"]
mod support;

use std::cell::Cell;
use support::*;
use unicode_segmentation::UnicodeSegmentation;
use yard_ui::{
    RichText, Span, TextColor,
    print_layout::{
        Paper, PrintDocument, PrintOptions, Refused, layout, layout_until, layout_with_geometry,
        write_pdf,
    },
};

#[test]
fn span_styles_are_preserved_across_runs_wraps_and_page_breaks() {
    let rich = RichText::new()
        .text("Plain ")
        .bold("bold ")
        .italic("italic ")
        .bold_italic("both ")
        .strikethrough("removed ")
        .code("fn main()")
        .text(" and ")
        .link("handbook", "https://example.invalid/handbook")
        .text(" plus ")
        .span(
            Span::new("bold-link")
                .bold()
                .link("https://example.invalid/bold-link"),
        )
        .text(" ")
        .span(
            Span::new("alert-code")
                .code()
                .italic()
                .color(TextColor::Error),
        );

    let doc = PrintDocument::from_rich_text(&rich);
    let pages = layout(&doc, PrintOptions::default()).expect("styled document must lay out");
    assert_eq!(pages.page_count(), 1);

    let runs: Vec<_> = pages.pages()[0]
        .lines()
        .iter()
        .flat_map(|line| line.runs().iter())
        .collect();

    let find = |needle: &str| {
        runs.iter()
            .copied()
            .find(|run| run.text().contains(needle))
            .unwrap_or_else(|| panic!("missing run containing {needle:?}: {runs:#?}"))
    };

    let plain = find("Plain");
    assert!(!plain.bold() && !plain.italic() && !plain.strikethrough() && !plain.code());
    assert!(!plain.underlined());

    let bold = find("bold ");
    assert!(bold.bold() && !bold.italic() && !bold.code() && !bold.underlined());

    let italic = find("italic");
    assert!(!italic.bold() && italic.italic() && !italic.code() && !italic.underlined());

    let both = find("both");
    assert!(both.bold() && both.italic() && !both.code() && !both.underlined());

    let strike = find("removed");
    assert!(strike.strikethrough());

    let code = find("fn main()");
    assert!(code.code() && !code.bold() && !code.italic());

    let link = find("handbook");
    assert!(link.underlined(), "link spans must be underlined on paper");
    assert!(!link.bold() && !link.code());

    let bold_link = find("bold-link");
    assert!(bold_link.bold() && bold_link.underlined());

    let italic_code = find("alert-code");
    assert!(italic_code.code() && italic_code.italic());

    // Wrapping a single long bold-italic link span across multiple lines must
    // keep its styles on every wrapped fragment.
    let repeated_link = "wrapping-styled-link-phrase ".repeat(24);
    let wrapped_rich = RichText::new().span(
        Span::new(repeated_link.clone())
            .bold()
            .italic()
            .link("https://example.invalid/long"),
    );
    let wrapped_pages = layout(
        &PrintDocument::from_rich_text(&wrapped_rich),
        PrintOptions::default(),
    )
    .expect("long styled span must wrap cleanly");
    let wrapped_lines = wrapped_pages.pages()[0].lines();
    assert!(
        wrapped_lines.len() >= 2,
        "long repeated link phrase must wrap across multiple lines"
    );
    for line in wrapped_lines {
        assert!(!line.runs().is_empty());
        for run in line.runs() {
            assert!(
                run.bold() && run.italic() && run.underlined(),
                "wrapped fragment {:?} lost bold/italic/underline style",
                run.text()
            );
        }
    }

    // Code spans use monospace Lilex while plain spans use proportional IBM Plex Sans,
    // so narrow characters like `i` and `l` advance differently.
    let narrow_plain = PrintDocument::from_rich_text(&RichText::new().text("iiiiiiiiii"));
    let narrow_code = PrintDocument::from_rich_text(&RichText::new().code("iiiiiiiiii"));
    let plain_w = layout(&narrow_plain, PrintOptions::default())
        .unwrap()
        .pages()[0]
        .lines()[0]
        .width_pt();
    let code_w = layout(&narrow_code, PrintOptions::default())
        .unwrap()
        .pages()[0]
        .lines()[0]
        .width_pt();
    assert!(
        code_w > plain_w * 1.2,
        "monospace code span ({code_w} pt) must be wider than proportional `iiiiiiiiii` ({plain_w} pt)"
    );
}

#[test]
fn line_breaks_and_blank_lines_are_kept_with_monotonic_baselines() {
    // RichText normalizes CRLF, CR, NEL, LS, and PS into LF.
    let rich = RichText::new()
        .text("alpha\r\nbeta\rgamma\u{85}delta\u{2028}epsilon\u{2029}zeta")
        .text("\n\n\nafter-two-blanks\n");
    let doc = PrintDocument::from_rich_text(&rich);
    let pages = layout(&doc, PrintOptions::default()).expect("line breaks must lay out");
    assert_eq!(pages.page_count(), 1);

    let lines = pages.pages()[0].lines();
    let texts: Vec<&str> = lines.iter().map(|line| line.text()).collect();
    assert_eq!(
        texts,
        vec![
            "alpha",
            "beta",
            "gamma",
            "delta",
            "epsilon",
            "zeta",
            "",
            "",
            "after-two-blanks",
            "",
        ],
        "every hard break and blank line must be preserved in order"
    );

    // Every line (including blank lines) must advance the vertical baseline cleanly.
    for pair in lines.windows(2) {
        assert!(
            pair[1].baseline_y_pt() > pair[0].baseline_y_pt(),
            "baseline must advance across every line including blanks: {} -> {}",
            pair[0].baseline_y_pt(),
            pair[1].baseline_y_pt()
        );
    }

    // Leading blank lines are kept too.
    let leading = PrintDocument::from_rich_text(&RichText::new().text("\n\nfirst-visible"));
    let leading_pages = layout(&leading, PrintOptions::default()).unwrap();
    let leading_texts = all_line_texts(&leading_pages);
    assert_eq!(leading_texts, vec!["", "", "first-visible"]);
}

#[test]
fn blank_document_lays_out_as_one_blank_page() {
    for (label, rich) in [
        ("empty", RichText::new()),
        (
            "empty-spans",
            RichText::new()
                .text("")
                .bold("")
                .code("")
                .link("", "https://example.invalid/empty"),
        ),
    ] {
        let doc = PrintDocument::from_rich_text(&rich);
        let pages = layout(&doc, PrintOptions::default())
            .unwrap_or_else(|err| panic!("{label} document must lay out: {err}"));
        assert_eq!(
            pages.page_count(),
            1,
            "{label} document must produce 1 blank page"
        );
        let page = &pages.pages()[0];
        assert!(
            page.lines().iter().all(|line| line.text().is_empty()),
            "{label} page must contain no body text"
        );
        assert_eq!(page.page_number(), None);

        // Must also write a valid single-page PDF with no extracted body text.
        let pdf_bytes = write_pdf(&pages);
        let pdf = open_pdf(&pdf_bytes);
        let pdf_pages = page_ids(&pdf);
        assert_eq!(pdf_pages.len(), 1);
        let extracted = extract_page_text_ordered(&pdf, pdf_pages[0].1);
        assert!(
            extracted.trim().is_empty(),
            "{label} PDF without page numbers must extract no text, got {extracted:?}"
        );

        // With page numbers enabled, blank page shows page number 1.
        let numbered = layout(
            &doc,
            PrintOptions {
                paper: Paper::A4,
                page_numbers: true,
            },
        )
        .unwrap();
        assert_eq!(numbered.page_count(), 1);
        assert_eq!(numbered.pages()[0].page_number(), Some(1));
    }
}

#[test]
fn exact_fit_and_overflowing_pages_paginate_without_loss_or_duplication() {
    for paper in [Paper::A4, Paper::Letter] {
        let options = PrintOptions {
            paper,
            page_numbers: false,
        };
        let capacity = exact_single_page_line_capacity(options);
        assert!(
            (20..=80).contains(&capacity),
            "{paper:?} single-page line capacity at 11 pt should be reasonable, got {capacity}"
        );

        // Exact 1-page fit.
        let exact_one = layout(&numbered_lines_document(capacity), options).unwrap();
        assert_eq!(exact_one.page_count(), 1);
        assert_eq!(exact_one.pages()[0].lines().len(), capacity);
        let (_, expected_h) = expected_paper_pt(paper);
        for line in exact_one.pages()[0].lines() {
            assert!(
                line.baseline_y_pt() > MARGIN_PT && line.baseline_y_pt() <= expected_h - MARGIN_PT,
                "{paper:?} line baseline {} must stay inside 36 pt vertical margins (height {expected_h})",
                line.baseline_y_pt()
            );
        }

        // Overflow by a single line -> 2 pages, with `capacity` on page 1 and 1 on page 2.
        let overflow_one = layout(&numbered_lines_document(capacity + 1), options).unwrap();
        assert_eq!(overflow_one.page_count(), 2);
        assert_eq!(overflow_one.pages()[0].lines().len(), capacity);
        assert_eq!(overflow_one.pages()[1].lines().len(), 1);
        assert_eq!(
            overflow_one.pages()[1].lines()[0].text(),
            format!("Row-{:04}", capacity + 1)
        );

        // Exact 2-page fit.
        let exact_two = layout(&numbered_lines_document(capacity * 2), options).unwrap();
        assert_eq!(exact_two.page_count(), 2);
        assert_eq!(exact_two.pages()[0].lines().len(), capacity);
        assert_eq!(exact_two.pages()[1].lines().len(), capacity);

        // Overflow onto page 3 by 1 line.
        let overflow_two = layout(&numbered_lines_document(capacity * 2 + 1), options).unwrap();
        assert_eq!(overflow_two.page_count(), 3);
        let all = all_line_texts(&overflow_two);
        let expected: Vec<String> = (1..=capacity * 2 + 1)
            .map(|i| format!("Row-{i:04}"))
            .collect();
        let expected_refs: Vec<&str> = expected.iter().map(String::as_str).collect();
        assert_eq!(
            all, expected_refs,
            "{paper:?} multi-page pagination must keep every line in order with no drops or duplicates"
        );
    }
}

#[test]
fn a4_default_and_letter_dimensions_and_36_pt_margins_govern_wrapping_and_height() {
    let default_opts = PrintOptions::default();
    assert_eq!(
        default_opts.paper,
        Paper::A4,
        "A4 must be the default paper"
    );
    assert!(
        !default_opts.page_numbers,
        "page numbers are optional and off by default"
    );

    let (a4_w, a4_h) = Paper::A4.size_pt();
    assert_approx_eq(a4_w, A4_WIDTH_PT, PT_TOLERANCE, "A4 width");
    assert_approx_eq(a4_h, A4_HEIGHT_PT, PT_TOLERANCE, "A4 height");

    let (letter_w, letter_h) = Paper::Letter.size_pt();
    assert_approx_eq(letter_w, LETTER_WIDTH_PT, PT_TOLERANCE, "Letter width");
    assert_approx_eq(letter_h, LETTER_HEIGHT_PT, PT_TOLERANCE, "Letter height");

    let simple = PrintDocument::from_rich_text(&RichText::new().text("Margin check"));
    for paper in [Paper::A4, Paper::Letter] {
        let pages = layout(
            &simple,
            PrintOptions {
                paper,
                page_numbers: false,
            },
        )
        .unwrap();
        assert_eq!(pages.paper(), paper);
        let page = &pages.pages()[0];
        let (exp_w, exp_h) = expected_paper_pt(paper);
        assert_approx_eq(page.width_pt(), exp_w, PT_TOLERANCE, "page width");
        assert_approx_eq(page.height_pt(), exp_h, PT_TOLERANCE, "page height");
        assert_approx_eq(page.margin_pt(), MARGIN_PT, 0.001, "page margin");
    }

    // A4 is ~50 pt taller than Letter, so A4 fits more vertical lines per page.
    let a4_cap = exact_single_page_line_capacity(PrintOptions {
        paper: Paper::A4,
        page_numbers: false,
    });
    let letter_cap = exact_single_page_line_capacity(PrintOptions {
        paper: Paper::Letter,
        page_numbers: false,
    });
    assert!(
        a4_cap > letter_cap,
        "A4 ({a4_cap} lines) must fit more lines vertically than Letter ({letter_cap} lines)"
    );

    // Letter is ~16.7 pt wider than A4 (printable width 540 pt vs ~523.3 pt).
    // Build a line of short words that fits within Letter's printable width but
    // wraps on A4's narrower printable width.
    let mut words = Vec::new();
    let mut found_split = false;
    for i in 1..=120 {
        words.push(format!("w{i:02}"));
        let candidate = PrintDocument::from_rich_text(&RichText::new().text(words.join(" ")));
        let a4_lines = layout(
            &candidate,
            PrintOptions {
                paper: Paper::A4,
                page_numbers: false,
            },
        )
        .unwrap()
        .pages()[0]
            .lines()
            .len();
        let letter_lines = layout(
            &candidate,
            PrintOptions {
                paper: Paper::Letter,
                page_numbers: false,
            },
        )
        .unwrap()
        .pages()[0]
            .lines()
            .len();
        if a4_lines == 2 && letter_lines == 1 {
            found_split = true;
            break;
        }
    }
    assert!(
        found_split,
        "Letter's wider printable width (540 pt vs A4's ~523.3 pt) must fit a line that wraps on A4"
    );
}

#[test]
fn page_numbers_are_assigned_per_page_and_reserve_foot_space() {
    let opts_off = PrintOptions {
        paper: Paper::A4,
        page_numbers: false,
    };
    let opts_on = PrintOptions {
        paper: Paper::A4,
        page_numbers: true,
    };

    let cap_off = exact_single_page_line_capacity(opts_off);
    let cap_on = exact_single_page_line_capacity(opts_on);
    assert!(
        cap_on <= cap_off,
        "enabling page numbers must not increase body line capacity ({cap_on} vs {cap_off})"
    );

    let multi = numbered_lines_document(cap_on * 2 + 3);
    let pages_off = layout(&multi, opts_off).unwrap();
    for page in pages_off.pages() {
        assert_eq!(page.page_number(), None);
    }

    let pages_on = layout(&multi, opts_on).unwrap();
    assert_eq!(pages_on.page_count(), 3);
    for (idx, page) in pages_on.pages().iter().enumerate() {
        assert_eq!(page.page_number(), Some(idx + 1));
    }
}

#[test]
fn long_words_break_at_grapheme_boundaries_without_splitting_combining_marks() {
    let printable_w = A4_WIDTH_PT - 2.0 * MARGIN_PT;

    // 1. Long unbroken ASCII token.
    let long_ascii = "abcdefghij".repeat(20);
    let ascii_doc = PrintDocument::from_rich_text(&RichText::new().text(long_ascii.clone()));
    let ascii_pages = layout(&ascii_doc, PrintOptions::default()).unwrap();
    let ascii_lines = all_line_texts(&ascii_pages);
    assert!(
        ascii_lines.len() >= 2,
        "200-char unbroken ASCII token must wrap across multiple lines"
    );
    assert_eq!(
        ascii_lines.concat(),
        long_ascii,
        "breaking a long ASCII word must not drop or alter characters"
    );
    for page in ascii_pages.pages() {
        for line in page.lines() {
            assert!(
                line.width_pt() <= printable_w + 0.5,
                "wrapped ASCII line width {} exceeded printable width {printable_w}",
                line.width_pt()
            );
        }
    }

    // 2. Long unbroken token made of multi-codepoint decomposed graphemes (base + combining marks).
    let cluster_token = "e\u{0301}a\u{0302}\u{0301}o\u{031b}\u{0309}".repeat(60);
    let valid_boundaries: Vec<usize> = cluster_token
        .grapheme_indices(true)
        .map(|(byte, _)| byte)
        .chain(std::iter::once(cluster_token.len()))
        .collect();

    let cluster_doc = PrintDocument::from_rich_text(&RichText::new().text(cluster_token.clone()));
    let cluster_pages = layout(&cluster_doc, PrintOptions::default()).unwrap();
    let cluster_lines = all_line_texts(&cluster_pages);
    assert!(
        cluster_lines.len() >= 2,
        "long combining-mark token must wrap across multiple lines"
    );
    assert_eq!(
        cluster_lines.concat(),
        cluster_token,
        "breaking a combining-mark word must preserve every code point"
    );

    let mut offset = 0usize;
    for line_text in &cluster_lines {
        offset += line_text.len();
        assert!(
            valid_boundaries.contains(&offset),
            "line break at byte offset {offset} split a grapheme cluster inside {line_text:?}"
        );
        // No wrapped continuation line may start with a lone combining mark.
        if let Some(first) = line_text.chars().next() {
            assert!(
                !('\u{0300}'..='\u{036F}').contains(&first),
                "wrapped line must never begin with an orphaned combining mark: {line_text:?}"
            );
        }
    }
    for page in cluster_pages.pages() {
        for line in page.lines() {
            assert!(
                line.width_pt() <= printable_w + 0.5,
                "wrapped cluster line width {} exceeded printable width {printable_w}",
                line.width_pt()
            );
        }
    }
}

#[test]
fn soft_wrap_near_edge_consumes_breakable_space_without_extra_line_or_continuation_indent() {
    let printable_w = A4_WIDTH_PT - 2.0 * MARGIN_PT;

    // Near-edge A4 Lilex code span: `p ` + 77 × `a` fits on line 1 (~521.4 pt
    // in ~523.28 pt printable width); the breakable space before `end` falls
    // just past the right margin and must be consumed rather than backing up to
    // the space after `p` (3 lines) or indenting `end`.
    let word_77 = "a".repeat(77);
    let near_edge_doc =
        PrintDocument::from_rich_text(&RichText::new().code(format!("p {word_77} end")));
    let near_edge_pages =
        layout(&near_edge_doc, PrintOptions::default()).expect("near-edge code span must lay out");
    assert_eq!(near_edge_pages.page_count(), 1);
    let near_edge_lines = all_line_texts(&near_edge_pages);
    let expected_first = format!("p {word_77}");
    assert_eq!(
        near_edge_lines,
        vec![expected_first.as_str(), "end"],
        "near-edge A4 Lilex code span (`p `, 77 x `a`, ` end`) must stay on 2 lines with no leading space on continuation"
    );
    for line in near_edge_pages.pages()[0].lines() {
        assert!(
            line.width_pt() <= printable_w + PT_TOLERANCE,
            "wrapped line {:?} width {} exceeded A4 printable width {printable_w}",
            line.text(),
            line.width_pt()
        );
    }

    // Long 79-cell token followed by a breakable space at the exact right edge:
    // the space must be consumed, never left as a leading space on line 2.
    let word_79 = "a".repeat(79);
    let long_token_doc =
        PrintDocument::from_rich_text(&RichText::new().code(format!("{word_79} end")));
    let long_token_pages =
        layout(&long_token_doc, PrintOptions::default()).expect("79-cell token must lay out");
    let long_token_lines = all_line_texts(&long_token_pages);
    assert_eq!(
        long_token_lines,
        vec![word_79.as_str(), "end"],
        "space following a full-width token must not appear as a leading space on the continuation line"
    );

    // Proportional soft-wrapped paragraph: no soft-wrapped line ends with a
    // breakable ASCII space, and no continuation line begins with one.
    let paragraph = "word ".repeat(40) + "final";
    let para_pages = layout(
        &PrintDocument::from_rich_text(&RichText::new().text(paragraph)),
        PrintOptions::default(),
    )
    .unwrap();
    let para_lines = all_line_texts(&para_pages);
    assert!(para_lines.len() >= 2, "paragraph must soft-wrap");
    for (idx, line) in para_lines.iter().enumerate() {
        assert!(
            !line.ends_with(' '),
            "soft-wrapped line {idx} must not keep trailing breakable space: {line:?}"
        );
        if idx > 0 {
            assert!(
                !line.starts_with(' '),
                "soft-wrapped continuation line {idx} must not start with breakable space: {line:?}"
            );
        }
    }

    // Real indentation after hard breaks and non-breaking spaces must be kept.
    let preserved_doc = PrintDocument::from_rich_text(
        &RichText::new().text("first\n  indented\n\u{00A0}nonbreaking keep\u{00A0}pair"),
    );
    let preserved_pages = layout(&preserved_doc, PrintOptions::default()).unwrap();
    assert_eq!(
        all_line_texts(&preserved_pages),
        vec![
            "first",
            "  indented",
            "\u{00A0}nonbreaking keep\u{00A0}pair"
        ]
    );
}

#[test]
fn ligatures_combining_marks_and_vietnamese_composed_and_decomposed_lay_out_and_extract() {
    let ligature_ui = "office waffle offline affluent difficult figure flower";
    let ligature_code = "a -> b => c != d <= e >= f === g";
    let combining = "cafe\u{0301} re\u{0301}sume\u{0301} an\u{0303}o a\u{0300} o\u{0308}";
    let vi_nfc = "Tiếng Việt: Phở bò Hà Nội, đường phố cổ, ă â đ ê ô ơ ư ệ ữ ỹ ỷ.";
    let vi_nfd = "Tie\u{0302}\u{0301}ng Vie\u{0323}\u{0302}t: Pho\u{031b}\u{0309} bo\u{0300} Ha\u{0300} No\u{0323}\u{0302}i, \u{0111}u\u{031b}o\u{031b}\u{0300}ng pho\u{0302}\u{0301} co\u{0302}\u{0309}, a\u{0306} a\u{0302} \u{0111} e\u{0302} o\u{0302} o\u{031b} u\u{031b} e\u{0323}\u{0302} u\u{031b}\u{0303} y\u{0303} y\u{0309}.";

    let rich = RichText::new()
        .text(ligature_ui)
        .text("\n")
        .code(ligature_code)
        .text("\n")
        .text(combining)
        .text("\n")
        .text(vi_nfc)
        .text("\n")
        .text(vi_nfd)
        .text("\n")
        .bold(vi_nfc)
        .text("\n")
        .italic(vi_nfd)
        .text("\n")
        .code(vi_nfc);

    let doc = PrintDocument::from_rich_text(&rich);
    let pages = layout(&doc, PrintOptions::default())
        .expect("ligatures, combining marks, and Vietnamese (NFC & NFD) must lay out");
    assert_eq!(pages.page_count(), 1);

    let pdf_bytes = write_pdf(&pages);
    let pdf = open_pdf(&pdf_bytes);
    let pdf_pages = page_ids(&pdf);
    assert_eq!(pdf_pages.len(), 1);

    let ordered = extract_page_text_ordered(&pdf, pdf_pages[0].1);
    let lopdf_direct = extract_lopdf_text(&pdf, 1);
    let tounicode_lines = extract_tounicode_lines(&pdf, pdf_pages[0].1);
    let tounicode_joined = tounicode_lines.join("\n");

    for (label, extracted) in [
        ("ordered", ordered.as_str()),
        ("lopdf::extract_text", lopdf_direct.as_str()),
        ("tounicode-only", tounicode_joined.as_str()),
    ] {
        assert!(
            !extracted.contains('\u{FFFD}'),
            "{label}: extracted text must never contain replacement characters: {extracted:?}"
        );
        for expected in [
            "office",
            "waffle",
            "offline",
            "affluent",
            "difficult",
            "figure",
            "flower",
            "a -> b => c != d <= e >= f === g",
            "cafe\u{0301}",
            "re\u{0301}sume\u{0301}",
            "Tiếng Việt: Phở bò Hà Nội",
            "đường phố cổ",
            "ă â đ ê ô ơ ư ệ ữ ỹ ỷ",
            "Tie\u{0302}\u{0301}ng Vie\u{0323}\u{0302}t: Pho\u{031b}\u{0309} bo\u{0300}",
        ] {
            assert!(
                extracted.contains(expected),
                "{label}: extracted PDF text missing {expected:?}:\n{extracted:?}"
            );
        }
    }
    assert!(
        tounicode_lines
            .iter()
            .filter(|line| line.as_str() == vi_nfc)
            .count()
            >= 3,
        "same-face and styled NFC Vietnamese lines must all decode verbatim via ToUnicode: {tounicode_lines:#?}"
    );
    assert!(
        tounicode_lines
            .iter()
            .filter(|line| line.as_str() == vi_nfd)
            .count()
            >= 2,
        "same-face and italic NFD Vietnamese lines must both decode verbatim via ToUnicode: {tounicode_lines:#?}"
    );
}

#[test]
fn cjk_emoji_and_right_to_left_are_refused_with_a_reason_never_boxes() {
    let refused_cases: &[(&str, &str, bool)] = &[
        ("chinese", "Release notes 漢字 summary", false),
        ("japanese", "日本語テスト", false),
        ("korean", "한국어 문서", false),
        ("emoji-rocket", "Deployment 🚀 complete", false),
        ("emoji-smile", "Hello 😀", false),
        ("emoji-zwj", "Engineer 👩\u{200D}💻 ready", false),
        ("emoji-cross-mark", "Build ❌", false),
        ("arabic", "مرحبا بالعالم", true),
        ("hebrew", "שלום עולם", true),
        ("mixed-rtl", "Prefix مرحبا suffix", true),
        ("bidi-rlo", "normal \u{202E}reversed", true),
        ("bidi-rlm", "normal \u{200F}mark", true),
    ];

    for &(label, text, is_rtl) in refused_cases {
        // Test in both UI font (IBM Plex Sans) and code font (Lilex).
        for (style, rich) in [
            ("plain", RichText::new().text(text)),
            ("code", RichText::new().code(text)),
        ] {
            let doc = PrintDocument::from_rich_text(&rich);
            let err = layout(&doc, PrintOptions::default()).expect_err(&format!(
                "{label} ({style}) must be refused, never printed as missing-glyph boxes"
            ));
            assert_ne!(
                err,
                Refused::InvalidGeometry,
                "{label} ({style}) refusal must be script/glyph refusal, not InvalidGeometry"
            );
            if is_rtl {
                assert!(
                    matches!(err, Refused::UnsupportedScript | Refused::UnsupportedGlyph),
                    "{label} ({style}) returned unexpected refusal: {err:?}"
                );
            }
            if label == "bidi-rlo" || label == "bidi-rlm" {
                assert_eq!(
                    err,
                    Refused::UnsupportedScript,
                    "{label} ({style}) bidi control must be refused as UnsupportedScript"
                );
            }
            let reason = err.to_string();
            assert!(
                !reason.trim().is_empty(),
                "{label} ({style}) refusal must carry a human-readable reason"
            );
            assert!(
                !reason.contains(text),
                "{label} ({style}) refusal Display must not echo document text: {reason:?}"
            );
        }
    }
}

#[test]
fn covered_emoji_is_refused_in_ibm_plex_sans_and_lilex() {
    // U+274C (CROSS MARK) has a bundled glyph outline in both IBM Plex Sans and
    // Lilex, but has default emoji presentation and must still be refused.
    let sample = "Build ❌";
    let faces = [
        ("ibm-plex-sans-regular", RichText::new().text(sample)),
        ("ibm-plex-sans-bold", RichText::new().bold(sample)),
        ("ibm-plex-sans-italic", RichText::new().italic(sample)),
        (
            "ibm-plex-sans-bold-italic",
            RichText::new().bold_italic(sample),
        ),
        ("lilex-regular", RichText::new().code(sample)),
        (
            "lilex-bold",
            RichText::new().span(Span::new(sample).code().bold()),
        ),
        (
            "lilex-italic",
            RichText::new().span(Span::new(sample).code().italic()),
        ),
        (
            "lilex-bold-italic",
            RichText::new().span(Span::new(sample).code().bold().italic()),
        ),
    ];

    for (face_label, rich) in faces {
        let doc = PrintDocument::from_rich_text(&rich);
        let err = layout(&doc, PrintOptions::default()).expect_err(&format!(
            "`{sample}` in {face_label} must be refused by emoji property even though a bundled outline exists"
        ));
        assert_ne!(
            err,
            Refused::InvalidGeometry,
            "`{sample}` in {face_label} must not fail as InvalidGeometry"
        );
        let reason = err.to_string();
        assert!(!reason.trim().is_empty());
        assert!(
            !reason.contains(sample) && !reason.contains('❌'),
            "`{sample}` in {face_label} refusal Display must not echo input text: {reason:?}"
        );
    }
}

#[test]
fn impossible_sizes_are_refused_as_invalid_geometry() {
    let doc = PrintDocument::from_rich_text(&RichText::new().text("Hello printable world"));
    let base_off = PrintOptions {
        paper: Paper::A4,
        page_numbers: false,
    };
    let base_on = PrintOptions {
        paper: Paper::A4,
        page_numbers: true,
    };

    let bad_geometries: &[(&str, f32, f32, f32, PrintOptions)] = &[
        ("zero-width", 0.0, A4_HEIGHT_PT, MARGIN_PT, base_off),
        ("zero-height", A4_WIDTH_PT, 0.0, MARGIN_PT, base_off),
        ("negative-width", -100.0, A4_HEIGHT_PT, MARGIN_PT, base_off),
        ("negative-height", A4_WIDTH_PT, -100.0, MARGIN_PT, base_off),
        ("nan-width", f32::NAN, A4_HEIGHT_PT, MARGIN_PT, base_off),
        (
            "inf-height",
            A4_WIDTH_PT,
            f32::INFINITY,
            MARGIN_PT,
            base_off,
        ),
        ("negative-margin", A4_WIDTH_PT, A4_HEIGHT_PT, -1.0, base_off),
        ("nan-margin", A4_WIDTH_PT, A4_HEIGHT_PT, f32::NAN, base_off),
        (
            "margins-fill-width",
            72.0,
            A4_HEIGHT_PT,
            MARGIN_PT,
            base_off,
        ),
        (
            "margins-exceed-width",
            50.0,
            A4_HEIGHT_PT,
            MARGIN_PT,
            base_off,
        ),
        (
            "margins-fill-height",
            A4_WIDTH_PT,
            72.0,
            MARGIN_PT,
            base_off,
        ),
        (
            "too-narrow-for-one-grapheme",
            MARGIN_PT * 2.0 + 1.0,
            A4_HEIGHT_PT,
            MARGIN_PT,
            base_off,
        ),
        (
            "too-short-for-one-line",
            A4_WIDTH_PT,
            MARGIN_PT * 2.0 + 4.0,
            MARGIN_PT,
            base_off,
        ),
        (
            "too-short-for-line-and-footer",
            A4_WIDTH_PT,
            MARGIN_PT * 2.0 + 4.0,
            MARGIN_PT,
            base_on,
        ),
    ];

    for &(label, width_pt, height_pt, margin_pt, opts) in bad_geometries {
        let err = layout_with_geometry(&doc, opts, width_pt, height_pt, margin_pt)
            .expect_err(&format!("{label} geometry must be refused"));
        assert_eq!(
            err,
            Refused::InvalidGeometry,
            "{label} must return Refused::InvalidGeometry, got {err:?}"
        );
        assert!(
            !err.to_string().trim().is_empty(),
            "{label} refusal must have a non-empty reason"
        );
    }
}

#[test]
fn extreme_and_subnormal_geometries_are_refused_and_write_pdf_never_panics() {
    let empty_doc = PrintDocument::from_rich_text(&RichText::new());
    let text_doc = PrintDocument::from_rich_text(&RichText::new().text("Hello printable world"));
    let opts = PrintOptions {
        paper: Paper::A4,
        page_numbers: false,
    };

    let unrepresentable: &[(&str, f32, f32, f32)] = &[
        ("max-f32-width-zero-margin", f32::MAX, 100.0, 0.0),
        (
            "max-f32-width-standard-margin",
            f32::MAX,
            A4_HEIGHT_PT,
            MARGIN_PT,
        ),
        ("max-f32-height-zero-margin", A4_WIDTH_PT, f32::MAX, 0.0),
        ("subnormal-min-width", f32::from_bits(1), 100.0, 0.0),
        (
            "subnormal-half-min-positive-width",
            f32::MIN_POSITIVE / 2.0,
            100.0,
            0.0,
        ),
        ("subnormal-min-height", A4_WIDTH_PT, f32::from_bits(1), 0.0),
        ("overflow-margin-twice", f32::MAX, 100.0, f32::MAX * 0.6),
    ];

    for (doc_label, doc) in [("empty", &empty_doc), ("text", &text_doc)] {
        for &(case_label, width_pt, height_pt, margin_pt) in unrepresentable {
            let err = layout_with_geometry(doc, opts, width_pt, height_pt, margin_pt).expect_err(
                &format!("{doc_label}/{case_label} ({width_pt}x{height_pt}, m={margin_pt}) must be refused as InvalidGeometry"),
            );
            assert_eq!(
                err,
                Refused::InvalidGeometry,
                "{doc_label}/{case_label} must return Refused::InvalidGeometry, got {err:?}"
            );
        }

        // Invariant: for any geometry `layout_with_geometry` accepts, `write_pdf`
        // must never panic and must emit a PDF that `lopdf` can reopen cleanly.
        let probe_geometries: &[(f32, f32, f32)] = &[
            (1.0, 16.0, 0.0),
            (16.0, 16.0, 0.0),
            (1e-6, 100.0, 0.0),
            (f32::MIN_POSITIVE, 100.0, 0.0),
            (14_400.0, 14_400.0, 0.0),
            (14_401.0, 100.0, 0.0),
            (1e10, 100.0, 0.0),
            (1e20, 100.0, 0.0),
            (1e30, 100.0, 0.0),
            (f32::MAX / 2.0, 100.0, 0.0),
        ];
        for &(width_pt, height_pt, margin_pt) in probe_geometries {
            match layout_with_geometry(doc, opts, width_pt, height_pt, margin_pt) {
                Ok(pages) => {
                    let pdf_bytes = write_pdf(&pages);
                    let pdf = open_pdf(&pdf_bytes);
                    assert_eq!(
                        page_ids(&pdf).len(),
                        pages.page_count(),
                        "{doc_label} ({width_pt}x{height_pt}, m={margin_pt}) PDF page count mismatch"
                    );
                }
                Err(err) => {
                    assert_eq!(
                        err,
                        Refused::InvalidGeometry,
                        "{doc_label} ({width_pt}x{height_pt}, m={margin_pt}) refusal must be InvalidGeometry, got {err:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn layout_until_never_stopping_matches_layout_for_multi_paragraph_document() {
    let mut rich = RichText::new();
    let paragraph_count = 80usize;
    for idx in 1..=paragraph_count {
        if idx > 1 {
            rich = rich.text("\n");
        }
        match idx % 5 {
            0 => {
                // Blank paragraph.
            }
            1 => {
                rich = rich
                    .bold(format!("Section {idx:03}: "))
                    .text("Cooperative pagination checks cancellation between paragraphs while preserving every line and style across page breaks.");
            }
            2 => {
                rich = rich
                    .italic(format!("Note {idx:03}: "))
                    .text("Tiếng Việt phở bò Hà Nội and regular Latin text.");
            }
            3 => {
                rich = rich.code(format!("paragraph_{idx:03}(a -> b != c)"));
            }
            _ => {
                rich = rich.text(format!("Paragraph-{idx:03} short line"));
            }
        }
    }
    let doc = PrintDocument::from_rich_text(&rich);

    for options in [
        PrintOptions {
            paper: Paper::A4,
            page_numbers: true,
        },
        PrintOptions {
            paper: Paper::Letter,
            page_numbers: false,
        },
    ] {
        let expected = layout(&doc, options).expect("multi-paragraph document must lay out");
        assert!(
            expected.page_count() >= 2,
            "fixture must span multiple pages for {options:?}"
        );

        let calls = Cell::new(0usize);
        let actual = layout_until(&doc, options, &|| {
            calls.set(calls.get() + 1);
            false
        })
        .expect("layout_until must not refuse a valid document")
        .expect("layout_until with a never-stopping predicate must return Some(Pages)");

        assert_eq!(actual.paper(), expected.paper());
        assert_eq!(actual.page_count(), expected.page_count());
        assert_eq!(all_line_texts(&actual), all_line_texts(&expected));
        for (page_idx, (actual_page, expected_page)) in
            actual.pages().iter().zip(expected.pages()).enumerate()
        {
            assert_eq!(
                actual_page.page_number(),
                expected_page.page_number(),
                "page {page_idx} number mismatch for {options:?}"
            );
            let actual_lines: Vec<&str> = actual_page.lines().iter().map(|l| l.text()).collect();
            let expected_lines: Vec<&str> =
                expected_page.lines().iter().map(|l| l.text()).collect();
            assert_eq!(
                actual_lines, expected_lines,
                "page {page_idx} line text mismatch for {options:?}"
            );
        }
        assert!(
            calls.get() >= paragraph_count,
            "should_stop must be checked at least once per paragraph ({paragraph_count}), got {} calls",
            calls.get()
        );
    }
}

#[test]
fn layout_until_stops_at_once_when_should_stop_returns_true() {
    let doc = numbered_lines_document(40);
    let calls = Cell::new(0usize);
    let result = layout_until(&doc, PrintOptions::default(), &|| {
        calls.set(calls.get() + 1);
        true
    })
    .expect("stopping immediately must return Ok(None), not Err");

    assert!(
        result.is_none(),
        "layout_until must return Ok(None) when should_stop returns true on the first call"
    );
    assert_eq!(
        calls.get(),
        1,
        "layout_until must stop immediately and not call should_stop again after true"
    );
}

#[test]
fn layout_until_stops_after_n_calls_once_per_paragraph() {
    for (paragraphs, stop_after) in [(40usize, 5usize), (120usize, 12usize)] {
        let doc = numbered_lines_document(paragraphs);
        let calls = Cell::new(0usize);
        let result = layout_until(&doc, PrintOptions::default(), &|| {
            let n = calls.get() + 1;
            calls.set(n);
            n > stop_after
        })
        .expect("stopping mid-document must return Ok(None), not Err");

        assert!(
            result.is_none(),
            "layout_until must return Ok(None) when should_stop returns true after {stop_after} calls"
        );
        assert!(
            calls.get() > stop_after,
            "should_stop must be called at least {} times before stopping, got {}",
            stop_after + 1,
            calls.get()
        );
        assert_eq!(
            calls.get(),
            stop_after + 1,
            "layout_until must stop immediately once should_stop returns true on call {}, without further calls",
            stop_after + 1
        );
    }

    // Verify per-paragraph (not per-wrapped-line) check cadence on wrapped paragraphs.
    let wrapped_paragraphs = 20usize;
    let body = (1..=wrapped_paragraphs)
        .map(|idx| format!("Para-{idx:02} {}", "wrapping-word ".repeat(35)))
        .collect::<Vec<_>>()
        .join("\n");
    let wrapped_doc = PrintDocument::from_rich_text(&RichText::new().text(body));
    let full = layout(&wrapped_doc, PrintOptions::default()).unwrap();
    let total_lines = all_line_texts(&full).len();
    assert!(
        total_lines >= wrapped_paragraphs * 3,
        "each paragraph should wrap across at least 3 lines (got {total_lines} lines)"
    );

    let never_stop_calls = Cell::new(0usize);
    let completed = layout_until(&wrapped_doc, PrintOptions::default(), &|| {
        never_stop_calls.set(never_stop_calls.get() + 1);
        false
    })
    .unwrap()
    .expect("must lay out when never stopping");
    assert_eq!(completed.page_count(), full.page_count());
    assert!(
        never_stop_calls.get() >= wrapped_paragraphs && never_stop_calls.get() < total_lines,
        "should_stop should be called about once per paragraph ({wrapped_paragraphs}), not per line ({total_lines}); got {}",
        never_stop_calls.get()
    );

    let stop_after = 4usize;
    let stop_calls = Cell::new(0usize);
    let stopped = layout_until(&wrapped_doc, PrintOptions::default(), &|| {
        let n = stop_calls.get() + 1;
        stop_calls.set(n);
        n > stop_after
    })
    .unwrap();
    assert!(stopped.is_none());
    assert_eq!(stop_calls.get(), stop_after + 1);
}

#[test]
fn layout_until_refuses_documents_the_same_way_as_layout() {
    let cases = [
        ("arabic", "Prefix مرحبا suffix"),
        ("bidi-rlo", "normal \u{202E}reversed"),
        ("cjk", "Release notes 漢字 summary"),
        ("emoji", "Deployment 🚀 complete"),
        ("covered-emoji", "Build ❌"),
    ];

    for (label, text) in cases {
        let doc = PrintDocument::from_rich_text(&RichText::new().text(text));
        let expected = layout(&doc, PrintOptions::default())
            .expect_err(&format!("{label}: layout must refuse"));
        let actual = layout_until(&doc, PrintOptions::default(), &|| false)
            .expect_err(&format!("{label}: layout_until must refuse like layout"));
        assert_eq!(
            actual, expected,
            "{label}: layout_until refusal must match layout refusal"
        );
    }
}

#[test]
fn layout_until_refuses_pre_layout_errors_before_stopping() {
    let cases = [
        (
            "emoji",
            "Paragraph 1\nParagraph 2\nDeployment 🚀 complete",
            Refused::UnsupportedGlyph,
        ),
        (
            "covered-emoji",
            "Paragraph 1\nParagraph 2\nBuild ❌",
            Refused::UnsupportedGlyph,
        ),
        (
            "control-bel",
            "Paragraph 1\nParagraph 2\nAlert \u{0007} bell",
            Refused::UnsupportedGlyph,
        ),
        (
            "control-tab",
            "Paragraph 1\nTabbed\ttext",
            Refused::UnsupportedGlyph,
        ),
        (
            "control-nul",
            "Paragraph 1\nNull \u{0000} byte",
            Refused::UnsupportedGlyph,
        ),
        (
            "arabic",
            "Paragraph 1\nParagraph 2\nPrefix مرحبا suffix",
            Refused::UnsupportedScript,
        ),
        (
            "hebrew",
            "Paragraph 1\nשלום עולם",
            Refused::UnsupportedScript,
        ),
        (
            "bidi-rlo",
            "Paragraph 1\nnormal \u{202E}reversed",
            Refused::UnsupportedScript,
        ),
    ];

    let options = PrintOptions::default();
    for (label, text, expected_kind) in cases {
        let doc = PrintDocument::from_rich_text(&RichText::new().text(text));
        let expected = layout(&doc, options).expect_err(&format!("{label}: layout must refuse"));
        assert_eq!(
            expected, expected_kind,
            "{label}: unexpected refusal kind from layout"
        );

        let calls = Cell::new(0usize);
        let actual = layout_until(&doc, options, &|| {
            calls.set(calls.get() + 1);
            true
        })
        .expect_err(&format!(
            "{label}: pre-layout refusal must still return Err even when should_stop stops at once"
        ));
        assert_eq!(
            actual, expected,
            "{label}: layout_until must return the same pre-layout refusal as layout"
        );
        assert_eq!(
            calls.get(),
            0,
            "{label}: pre-layout validation must run before paragraph stop checks"
        );
    }
}

#[test]
fn layout_until_interleaves_paragraph_work_with_stop_checks_and_missing_glyph_refusal() {
    fn document_with_missing_glyph_at(
        total_paragraphs: usize,
        bad_paragraph_1based: usize,
    ) -> PrintDocument {
        assert!((1..=total_paragraphs).contains(&bad_paragraph_1based));
        let body = (1..=total_paragraphs)
            .map(|idx| {
                if idx == bad_paragraph_1based {
                    format!("Paragraph {idx:02} missing glyph 漢字 here")
                } else {
                    format!(
                        "Paragraph {idx:02} valid Latin text that wraps cleanly across lines {}",
                        "word ".repeat(20)
                    )
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        PrintDocument::from_rich_text(&RichText::new().text(body))
    }

    let options = PrintOptions::default();

    // Paragraph N = 5 is the only paragraph with a glyph missing from the bundled fonts.
    let doc_at_5 = document_with_missing_glyph_at(10, 5);
    assert_eq!(
        layout(&doc_at_5, options).expect_err("layout must refuse missing CJK glyph"),
        Refused::UnsupportedGlyph
    );

    // Stopping at once returns Ok(None) on call 1 (missing glyph is found only during layout).
    let calls = Cell::new(0usize);
    let stopped_immediate = layout_until(&doc_at_5, options, &|| {
        calls.set(calls.get() + 1);
        true
    })
    .expect("stopping before missing glyph must return Ok(None)");
    assert!(stopped_immediate.is_none());
    assert_eq!(calls.get(), 1);

    // Stopping at N - 1 (call 4, after laying out paragraphs 1..=3) returns Ok(None).
    let calls = Cell::new(0usize);
    let stopped_before_prev = layout_until(&doc_at_5, options, &|| {
        let n = calls.get() + 1;
        calls.set(n);
        n >= 4
    })
    .expect("stopping at N-1 must return Ok(None)");
    assert!(stopped_before_prev.is_none());
    assert_eq!(calls.get(), 4);

    // Stopping right before paragraph N (call 5, after laying out paragraphs 1..=4) returns Ok(None).
    let calls = Cell::new(0usize);
    let stopped_before_n = layout_until(&doc_at_5, options, &|| {
        let n = calls.get() + 1;
        calls.set(n);
        n >= 5
    })
    .expect("stopping right before paragraph N must return Ok(None)");
    assert!(stopped_before_n.is_none());
    assert_eq!(calls.get(), 5);

    // Allowing paragraph N to run and stopping at N + 1 (call 6) hits paragraph 5's refusal
    // before call 6 is ever reached, proving paragraph 5 ran strictly between call 5 and call 6.
    let calls = Cell::new(0usize);
    let err_at_n_plus_1 = layout_until(&doc_at_5, options, &|| {
        let n = calls.get() + 1;
        calls.set(n);
        n >= 6
    })
    .expect_err("allowing paragraph N to run must return UnsupportedGlyph before call N+1");
    assert_eq!(err_at_n_plus_1, Refused::UnsupportedGlyph);
    assert_eq!(
        calls.get(),
        5,
        "paragraph 5 must be shaped and refused immediately after call 5, before call 6"
    );

    // Never stopping returns the same refusal after 5 checks, skipping paragraphs 6..=10.
    let calls = Cell::new(0usize);
    let err_never_stop = layout_until(&doc_at_5, options, &|| {
        calls.set(calls.get() + 1);
        false
    })
    .expect_err("never stopping must return UnsupportedGlyph");
    assert_eq!(err_never_stop, Refused::UnsupportedGlyph);
    assert_eq!(calls.get(), 5);

    // Moving the missing glyph to paragraph 2 proves paragraphs before a stop at call 4
    // were genuinely processed before reaching call 4.
    let doc_at_2 = document_with_missing_glyph_at(10, 2);
    let calls = Cell::new(0usize);
    assert!(
        layout_until(&doc_at_2, options, &|| {
            let n = calls.get() + 1;
            calls.set(n);
            n >= 2
        })
        .expect("stopping right before paragraph 2 must return Ok(None)")
        .is_none()
    );
    assert_eq!(calls.get(), 2);

    let calls = Cell::new(0usize);
    let err_at_2 = layout_until(&doc_at_2, options, &|| {
        let n = calls.get() + 1;
        calls.set(n);
        n >= 4
    })
    .expect_err("paragraph 2 must be laid out and refused before a stop planned for call 4");
    assert_eq!(err_at_2, Refused::UnsupportedGlyph);
    assert_eq!(calls.get(), 2);

    // Missing glyph in paragraph 1: stopping on call 1 returns Ok(None), while stopping on call 2
    // lays out paragraph 1 and returns UnsupportedGlyph.
    let doc_at_1 = document_with_missing_glyph_at(6, 1);
    let calls = Cell::new(0usize);
    assert!(
        layout_until(&doc_at_1, options, &|| {
            calls.set(calls.get() + 1);
            true
        })
        .expect("stopping before paragraph 1 must return Ok(None)")
        .is_none()
    );
    assert_eq!(calls.get(), 1);

    let calls = Cell::new(0usize);
    let err_at_1 = layout_until(&doc_at_1, options, &|| {
        let n = calls.get() + 1;
        calls.set(n);
        n >= 2
    })
    .expect_err("allowing paragraph 1 must return UnsupportedGlyph before call 2");
    assert_eq!(err_at_1, Refused::UnsupportedGlyph);
    assert_eq!(calls.get(), 1);
}
