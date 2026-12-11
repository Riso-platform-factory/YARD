//! Shared helpers and `lopdf` inspection utilities for `yard_ui/print_layout`
//! tests (#79 part A).
//!
//! # Dev-dependencies the coder must add to `crates/yard_ui/Cargo.toml`
//!
//! ```toml
//! [dev-dependencies]
//! lopdf = { version = "0.44", default-features = false }
//! ```
//!
//! (Plus `krilla` and `rustybuzz` in `[dependencies]` per
//! `docs/src/development/printing.md`.)
//!
//! # Assumed public API and test seam in `yard_ui`
//!
//! Re-exported from `yard_ui` as `pub mod print_layout` (gated behind
//! `#[cfg(feature = "dev")]` via `pub use dev::print_layout;` until promotion;
//! `yard_ui/rich_text` gains an internal or read-only span snapshot consumed by
//! `PrintDocument::from_rich_text`):
//!
//! - `Paper` (`Clone`, `Copy`, `Debug`, `Default` = `A4`, `PartialEq`, `Eq`):
//!   - `Paper::A4` (210 × 297 mm ≈ 595.28 × 841.89 pt)
//!   - `Paper::Letter` (8.5 × 11 in = 612.0 × 792.0 pt)
//!   - `pub fn size_pt(self) -> (f32, f32)`
//! - `PrintOptions` (`Clone`, `Copy`, `Debug`, `Default`, `PartialEq`, `Eq`):
//!   - `pub paper: Paper` (default: `Paper::A4`)
//!   - `pub page_numbers: bool` (default: `false`)
//! - `PrintDocument` (`Clone`, `Debug`, `Send + Sync`):
//!   - `pub fn from_rich_text(rich_text: &RichText) -> Self`
//!     Snapshots all normalized spans and semantic style flags (ignoring
//!     `max_lines`, `truncate`, scroll, theme, density, and link callbacks/URLs).
//! - `Refused` (`Clone`, `Copy`, `Debug`, `PartialEq`, `Eq`, `Display`, `Error`):
//!   - `Refused::UnsupportedScript` (right-to-left text or unsupported scripts)
//!   - `Refused::UnsupportedGlyph` (characters not covered by bundled fonts, e.g. CJK/emoji)
//!   - `Refused::InvalidGeometry` (non-positive/non-finite dimensions or margins,
//!     or printable area too small for a single grapheme or line)
//!   - `Display` returns a non-empty, privacy-safe reason containing no document text.
//! - `Pages` (`Clone`, `Debug`):
//!   - `pub fn paper(&self) -> Paper`
//!   - `pub fn page_count(&self) -> usize`
//!   - `pub fn pages(&self) -> &[Page]`
//! - `Page` (`Clone`, `Debug`):
//!   - `pub fn width_pt(&self) -> f32`
//!   - `pub fn height_pt(&self) -> f32`
//!   - `pub fn margin_pt(&self) -> f32` (36.0 pt by default)
//!   - `pub fn page_number(&self) -> Option<usize>` (1-based when `page_numbers` is true)
//!   - `pub fn lines(&self) -> &[PageLine]`
//! - `PageLine` (`Clone`, `Debug`):
//!   - `pub fn text(&self) -> &str` (`""` for preserved blank lines)
//!   - `pub fn width_pt(&self) -> f32`
//!   - `pub fn baseline_y_pt(&self) -> f32` (top-down in points from top edge of page)
//!   - `pub fn runs(&self) -> &[PageRun]`
//! - `PageRun` (`Clone`, `Debug`):
//!   - `pub fn text(&self) -> &str`
//!   - `pub fn bold(&self) -> bool`
//!   - `pub fn italic(&self) -> bool`
//!   - `pub fn strikethrough(&self) -> bool`
//!   - `pub fn code(&self) -> bool`
//!   - `pub fn underlined(&self) -> bool` (true for link spans)
//!   - `pub fn width_pt(&self) -> f32`
//! - `pub fn layout(document: &PrintDocument, options: PrintOptions) -> Result<Pages, Refused>`
//! - `pub fn write_pdf(pages: &Pages) -> Vec<u8>`
//! - Test-only geometry seam (`#[doc(hidden)]`):
//!   `pub fn layout_with_geometry(document: &PrintDocument, options: PrintOptions, width_pt: f32, height_pt: f32, margin_pt: f32) -> Result<Pages, Refused>`
//!   Used to exercise impossible page widths, heights, and margins without adding
//!   custom paper sizes to the user-facing `PrintOptions`.
//!
//! # Additional behavioral seams assumed by review regressions
//!
//! - Every emitted PDF character code maps via `/ToUnicode` to its exact text,
//!   so `lopdf::Document::extract_text` (without `/ActualText`) recovers
//!   multi-glyph clusters (`x\u{0302}`), same-face NFC and NFD Vietnamese lines,
//!   and `one\u{200B}two three four` without `\u{FFFD}` or glyph-code collisions.
//! - Graphemes are shaped whole across span boundaries; when a style boundary
//!   falls inside a grapheme cluster, the cluster shapes in its base character's
//!   face so combining marks attach over the base identically to a single span.
//! - Breakable spaces at a soft wrap belong to neither the ending line nor the
//!   continuation line, while hard-break indentation and non-breaking spaces are
//!   preserved.
//! - Default-emoji-presentation characters (such as `❌`, U+274C) are refused
//!   independently of bundled font glyph coverage.
//! - `layout_with_geometry` rejects unrepresentable dimensions (`f32::MAX`,
//!   subnormals) with `Refused::InvalidGeometry`, and `write_pdf` never panics
//!   on any `Pages` returned by `layout_with_geometry`.
//! - `print_layout` tracing spans and events emit at `TRACE` only, with numeric
//!   count fields restricted to `span_count`, `page_count`, `refusal_count`, and
//!   `byte_count` (plus static `message` on events).

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, content::Operation};
use std::collections::BTreeMap;
use yard_ui::{
    RichText,
    print_layout::{Pages, Paper, PrintDocument, PrintOptions, layout},
};

pub const MARGIN_PT: f32 = 36.0;
pub const A4_WIDTH_PT: f32 = 210.0 * 72.0 / 25.4;
pub const A4_HEIGHT_PT: f32 = 297.0 * 72.0 / 25.4;
pub const LETTER_WIDTH_PT: f32 = 612.0;
pub const LETTER_HEIGHT_PT: f32 = 792.0;
pub const PT_TOLERANCE: f32 = 0.05;

/// Smallest bundled TTF is ~193 KB; a subset for a short test document must be
/// well under this threshold.
pub const MAX_SUBSET_FONT_BYTES: usize = 150_000;

pub fn expected_paper_pt(paper: Paper) -> (f32, f32) {
    match paper {
        Paper::A4 => (A4_WIDTH_PT, A4_HEIGHT_PT),
        Paper::Letter => (LETTER_WIDTH_PT, LETTER_HEIGHT_PT),
    }
}

pub fn assert_approx_eq(actual: f32, expected: f32, tolerance: f32, label: &str) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{label}: expected {expected} +/- {tolerance}, got {actual}"
    );
}

/// Builds a document of `line_count` short, uniquely labeled single-word lines
/// (`"Row-0001\nRow-0002\n..."`) that will never wrap horizontally on A4 or Letter.
pub fn numbered_lines_document(line_count: usize) -> PrintDocument {
    let body = (1..=line_count)
        .map(|i| format!("Row-{i:04}"))
        .collect::<Vec<_>>()
        .join("\n");
    PrintDocument::from_rich_text(&RichText::new().text(body))
}

/// Discovers the exact maximum number of single-row lines that fit on a single
/// page for `options`, without hardcoding font-metric-dependent leading.
pub fn exact_single_page_line_capacity(options: PrintOptions) -> usize {
    let mut low = 1usize;
    let mut high = 200usize;
    assert_eq!(
        layout(&numbered_lines_document(low), options)
            .expect("1 short line must fit on standard paper")
            .page_count(),
        1
    );
    assert!(
        layout(&numbered_lines_document(high), options)
            .expect("200 short lines must paginate cleanly")
            .page_count()
            > 1,
        "200 lines at 11 pt must overflow a single page"
    );
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        let pages = layout(&numbered_lines_document(mid), options)
            .expect("standard line count must lay out cleanly");
        if pages.page_count() == 1 {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    low
}

/// Collects all body lines across all pages in reading order.
pub fn all_line_texts(pages: &Pages) -> Vec<&str> {
    pages
        .pages()
        .iter()
        .flat_map(|page| page.lines().iter().map(|line| line.text()))
        .collect()
}

pub fn open_pdf(bytes: &[u8]) -> Document {
    assert!(
        bytes.starts_with(b"%PDF-"),
        "PDF output must begin with `%PDF-` header"
    );
    Document::load_mem(bytes).expect("written PDF must reopen cleanly with lopdf")
}

pub fn page_ids(doc: &Document) -> Vec<(u32, ObjectId)> {
    doc.get_pages().into_iter().collect()
}

fn pdf_number(obj: &Object) -> Option<f32> {
    match obj {
        Object::Real(v) => Some(*v),
        Object::Integer(v) => Some(*v as f32),
        _ => None,
    }
}

fn deref_dict<'a>(doc: &'a Document, obj: &'a Object) -> Option<&'a Dictionary> {
    doc.dereference(obj).ok()?.1.as_dict().ok()
}

fn deref_stream<'a>(doc: &'a Document, obj: &'a Object) -> Option<&'a Stream> {
    doc.dereference(obj).ok()?.1.as_stream().ok()
}

/// Reads `/MediaBox` from the page dictionary (or an ancestor `/Pages` node).
pub fn page_mediabox(doc: &Document, page_id: ObjectId) -> [f32; 4] {
    let mut current = doc
        .get_dictionary(page_id)
        .expect("page ObjectId must resolve to dictionary");
    loop {
        if let Ok(box_obj) = current.get(b"MediaBox") {
            let array = doc
                .dereference(box_obj)
                .expect("MediaBox reference must resolve")
                .1
                .as_array()
                .expect("MediaBox must be a 4-number array");
            assert_eq!(array.len(), 4, "MediaBox must have 4 coordinates");
            return [
                pdf_number(&array[0]).expect("MediaBox x0"),
                pdf_number(&array[1]).expect("MediaBox y0"),
                pdf_number(&array[2]).expect("MediaBox x1"),
                pdf_number(&array[3]).expect("MediaBox y1"),
            ];
        }
        let parent_ref = current
            .get(b"Parent")
            .expect("page without MediaBox must have a Parent node");
        current = deref_dict(doc, parent_ref).expect("Parent must resolve to dictionary");
    }
}

pub fn page_operations(doc: &Document, page_id: ObjectId) -> Vec<Operation> {
    doc.get_and_decode_page_content(page_id)
        .expect("page content stream must decode")
        .operations
}

pub fn has_text_operators(ops: &[Operation]) -> bool {
    let has_bt = ops.iter().any(|op| op.operator == "BT");
    let has_et = ops.iter().any(|op| op.operator == "ET");
    let has_tf = ops.iter().any(|op| op.operator == "Tf");
    let has_show = ops
        .iter()
        .any(|op| matches!(op.operator.as_str(), "Tj" | "TJ" | "'" | "\""));
    has_bt && has_et && has_tf && has_show
}

pub fn count_path_drawing_operators(ops: &[Operation]) -> usize {
    ops.iter()
        .filter(|op| {
            matches!(
                op.operator.as_str(),
                "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*"
            )
        })
        .count()
}

#[derive(Debug)]
pub struct FontAudit {
    pub resource_name: String,
    pub subtype: String,
    pub base_font: String,
    pub embedded_font_bytes: usize,
    pub tounicode_cmap: String,
}

fn find_font_file_stream<'a>(doc: &'a Document, descriptor: &'a Dictionary) -> Option<&'a Stream> {
    for key in [b"FontFile2".as_slice(), b"FontFile3", b"FontFile"] {
        if let Ok(obj) = descriptor.get(key)
            && let Some(stream) = deref_stream(doc, obj)
        {
            return Some(stream);
        }
    }
    None
}

/// Audits every font resource on `page_id`, verifying that each has an embedded
/// font program stream and a valid `/ToUnicode` CMap stream.
pub fn audit_page_fonts(doc: &Document, page_id: ObjectId) -> Vec<FontAudit> {
    let fonts = doc
        .get_page_fonts(page_id)
        .expect("page fonts must be readable");
    let mut audits = Vec::with_capacity(fonts.len());
    for (name, font_dict) in fonts {
        let resource_name = String::from_utf8_lossy(&name).into_owned();
        let subtype = font_dict
            .get(b"Subtype")
            .ok()
            .and_then(|o| o.as_name().ok())
            .map(|n| String::from_utf8_lossy(n).into_owned())
            .unwrap_or_default();
        let base_font = font_dict
            .get(b"BaseFont")
            .ok()
            .and_then(|o| o.as_name().ok())
            .map(|n| String::from_utf8_lossy(n).into_owned())
            .unwrap_or_default();

        // Locate FontDescriptor (directly or via Type0 DescendantFonts).
        let descriptor = if subtype == "Type0" {
            let descendants = font_dict
                .get(b"DescendantFonts")
                .expect("Type0 font must have /DescendantFonts");
            let list = doc
                .dereference(descendants)
                .expect("DescendantFonts ref")
                .1
                .as_array()
                .expect("DescendantFonts must be an array");
            let cid_font = deref_dict(doc, list.first().expect("DescendantFonts non-empty"))
                .expect("CIDFont dictionary");
            let fd = cid_font
                .get(b"FontDescriptor")
                .expect("CIDFont must have /FontDescriptor");
            deref_dict(doc, fd).expect("FontDescriptor dictionary")
        } else {
            let fd = font_dict
                .get(b"FontDescriptor")
                .expect("font must have /FontDescriptor");
            deref_dict(doc, fd).expect("FontDescriptor dictionary")
        };

        let font_stream = find_font_file_stream(doc, descriptor).unwrap_or_else(|| {
            panic!("font {resource_name} ({base_font}) has no embedded font stream")
        });
        let embedded_bytes = font_stream
            .decompressed_content()
            .unwrap_or_else(|_| font_stream.content.clone());
        assert!(
            !embedded_bytes.is_empty(),
            "embedded font stream for {resource_name} must not be empty"
        );

        let tounicode_obj = font_dict
            .get(b"ToUnicode")
            .unwrap_or_else(|_| panic!("font {resource_name} ({base_font}) missing /ToUnicode"));
        let tounicode_stream = deref_stream(doc, tounicode_obj)
            .unwrap_or_else(|| panic!("font {resource_name} /ToUnicode is not a stream"));
        let tounicode_bytes = tounicode_stream
            .decompressed_content()
            .unwrap_or_else(|_| tounicode_stream.content.clone());
        let tounicode_cmap = String::from_utf8_lossy(&tounicode_bytes).into_owned();
        assert!(
            tounicode_cmap.contains("begincmap")
                && (tounicode_cmap.contains("beginbfchar")
                    || tounicode_cmap.contains("beginbfrange")),
            "font {resource_name} /ToUnicode stream must contain a CMap mapping: {tounicode_cmap}"
        );

        audits.push(FontAudit {
            resource_name,
            subtype,
            base_font,
            embedded_font_bytes: embedded_bytes.len(),
            tounicode_cmap,
        });
    }
    audits
}

/// 2D PDF affine matrix `[a, b, c, d, e, f]`.
#[derive(Clone, Copy, Debug)]
struct Matrix([f32; 6]);

impl Matrix {
    const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    /// Concatenates `self` (inner/newer transform) before `outer` (existing CTM),
    /// matching PDF's `M_new * M_old` row-vector order.
    fn then(self, outer: Self) -> Self {
        let [a1, b1, c1, d1, e1, f1] = self.0;
        let [a2, b2, c2, d2, e2, f2] = outer.0;
        Self([
            a1 * a2 + b1 * c2,
            a1 * b2 + b1 * d2,
            c1 * a2 + d1 * c2,
            c1 * b2 + d1 * d2,
            e1 * a2 + f1 * c2 + e2,
            e1 * b2 + f1 * d2 + f2,
        ])
    }

    fn translate(tx: f32, ty: f32) -> Self {
        Self([1.0, 0.0, 0.0, 1.0, tx, ty])
    }

    fn map_origin(self) -> (f32, f32) {
        (self.0[4], self.0[5])
    }
}

/// A decoded piece of text along with its physical page origin `(x, y)` in
/// standard PDF bottom-up user space (points).
#[derive(Clone, Debug)]
pub struct PositionedText {
    pub text: String,
    pub x_pt: f32,
    pub y_pt: f32,
}

fn page_properties_dict(doc: &Document, page_id: ObjectId) -> Option<&Dictionary> {
    let page = doc.get_dictionary(page_id).ok()?;
    let resources = deref_dict(doc, page.get(b"Resources").ok()?)?;
    deref_dict(doc, resources.get(b"Properties").ok()?)
}

fn resolve_bdc_actual_text(
    doc: &Document,
    page_id: ObjectId,
    operands: &[Object],
) -> Option<String> {
    let props_obj = operands.get(1)?;
    let props_dict = match props_obj {
        Object::Dictionary(dict) => Some(dict),
        Object::Name(name) => page_properties_dict(doc, page_id)
            .and_then(|props| props.get(name).ok())
            .and_then(|entry| deref_dict(doc, entry)),
        Object::Reference(_) => deref_dict(doc, props_obj),
        _ => None,
    }?;
    let actual_text = props_dict.get(b"ActualText").ok()?;
    lopdf::decode_text_string(actual_text).ok()
}

/// Walks a page's decoded content stream in order, extracting text via both
/// `/ActualText` marked content (ISO 32000-1 §14.9.4) and the active font's
/// `/ToUnicode` encoding, while tracking true PDF bottom-up coordinates.
pub fn extract_positioned_text(doc: &Document, page_id: ObjectId) -> Vec<PositionedText> {
    let ops = page_operations(doc, page_id);
    let fonts = doc
        .get_page_fonts(page_id)
        .expect("page fonts must be readable");
    let encodings: BTreeMap<Vec<u8>, _> = fonts
        .iter()
        .map(|(name, dict)| {
            let encoding = dict
                .get_font_encoding(doc)
                .unwrap_or_else(|err| panic!("font encoding for {name:?}: {err}"));
            (name.clone(), encoding)
        })
        .collect();

    let mut ctm_stack = vec![Matrix::IDENTITY];
    let mut tm = Matrix::IDENTITY;
    let mut tlm = Matrix::IDENTITY;
    let mut leading = 0.0f32;
    let mut current_font: Option<Vec<u8>> = None;
    let mut actual_text_depth = 0usize;
    let mut mc_stack: Vec<bool> = Vec::new();
    let mut out = Vec::new();

    for op in &ops {
        let ctm = *ctm_stack.last().unwrap_or(&Matrix::IDENTITY);
        match op.operator.as_str() {
            "q" => ctm_stack.push(ctm),
            "Q" => {
                if ctm_stack.len() > 1 {
                    ctm_stack.pop();
                }
            }
            "cm" if op.operands.len() == 6 => {
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (
                    pdf_number(&op.operands[0]),
                    pdf_number(&op.operands[1]),
                    pdf_number(&op.operands[2]),
                    pdf_number(&op.operands[3]),
                    pdf_number(&op.operands[4]),
                    pdf_number(&op.operands[5]),
                ) {
                    let top = ctm_stack.last_mut().unwrap();
                    *top = Matrix([a, b, c, d, e, f]).then(*top);
                }
            }
            "BT" => {
                tm = Matrix::IDENTITY;
                tlm = Matrix::IDENTITY;
            }
            "ET" => {}
            "TL" if !op.operands.is_empty() => {
                if let Some(tl) = pdf_number(&op.operands[0]) {
                    leading = tl;
                }
            }
            "Tm" if op.operands.len() == 6 => {
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (
                    pdf_number(&op.operands[0]),
                    pdf_number(&op.operands[1]),
                    pdf_number(&op.operands[2]),
                    pdf_number(&op.operands[3]),
                    pdf_number(&op.operands[4]),
                    pdf_number(&op.operands[5]),
                ) {
                    tm = Matrix([a, b, c, d, e, f]);
                    tlm = tm;
                }
            }
            "Td" | "TD" if op.operands.len() == 2 => {
                if let (Some(tx), Some(ty)) =
                    (pdf_number(&op.operands[0]), pdf_number(&op.operands[1]))
                {
                    if op.operator == "TD" {
                        leading = -ty;
                    }
                    tlm = Matrix::translate(tx, ty).then(tlm);
                    tm = tlm;
                }
            }
            "T*" => {
                tlm = Matrix::translate(0.0, -leading).then(tlm);
                tm = tlm;
            }
            "Tf" if !op.operands.is_empty() => {
                if let Ok(name) = op.operands[0].as_name() {
                    current_font = Some(name.to_vec());
                }
            }
            "BMC" => {
                mc_stack.push(false);
            }
            "BDC" => {
                let actual = resolve_bdc_actual_text(doc, page_id, &op.operands);
                if let Some(text) = actual {
                    if actual_text_depth == 0 && !text.is_empty() {
                        let (x_pt, y_pt) = tm.then(ctm).map_origin();
                        out.push(PositionedText { text, x_pt, y_pt });
                    }
                    actual_text_depth += 1;
                    mc_stack.push(true);
                } else {
                    mc_stack.push(false);
                }
            }
            "EMC" => {
                if mc_stack.pop() == Some(true) {
                    actual_text_depth = actual_text_depth.saturating_sub(1);
                }
            }
            "Tj" | "'" | "\"" if actual_text_depth == 0 => {
                if op.operator == "'" || op.operator == "\"" {
                    tlm = Matrix::translate(0.0, -leading).then(tlm);
                    tm = tlm;
                }
                let str_operand = if op.operator == "\"" {
                    op.operands.get(2)
                } else {
                    op.operands.first()
                };
                if let (Some(Object::String(bytes, _)), Some(font)) = (str_operand, &current_font)
                    && let Some(encoding) = encodings.get(font)
                {
                    let text = Document::decode_text(encoding, bytes)
                        .expect("text string must decode via font encoding");
                    if !text.is_empty() {
                        let (x_pt, y_pt) = tm.then(ctm).map_origin();
                        out.push(PositionedText { text, x_pt, y_pt });
                    }
                }
            }
            "TJ" if actual_text_depth == 0 => {
                if let (Some(Object::Array(items)), Some(font)) =
                    (op.operands.first(), &current_font)
                    && let Some(encoding) = encodings.get(font)
                {
                    let mut piece = String::new();
                    for item in items {
                        if let Object::String(bytes, _) = item {
                            let decoded = Document::decode_text(encoding, bytes)
                                .expect("TJ string must decode via font encoding");
                            piece.push_str(&decoded);
                        }
                    }
                    if !piece.is_empty() {
                        let (x_pt, y_pt) = tm.then(ctm).map_origin();
                        out.push(PositionedText {
                            text: piece,
                            x_pt,
                            y_pt,
                        });
                    }
                }
            }
            _ => {}
        }
    }

    out
}

/// Joins positioned text items on a page in reading order, inserting newlines
/// when baseline Y moves to a different line.
pub fn extract_page_text_ordered(doc: &Document, page_id: ObjectId) -> String {
    let items = extract_positioned_text(doc, page_id);
    let mut out = String::new();
    let mut last_y: Option<f32> = None;
    for item in items {
        if let Some(prev_y) = last_y
            && (item.y_pt - prev_y).abs() > 1.0
            && !out.ends_with('\n')
        {
            out.push('\n');
        }
        out.push_str(&item.text);
        last_y = Some(item.y_pt);
    }
    out
}

/// Walks a page's decoded content stream in order, extracting text strictly via
/// each active font's `/ToUnicode` encoding (never reading `/ActualText`),
/// while tracking true PDF bottom-up coordinates.
pub fn extract_positioned_text_tounicode(doc: &Document, page_id: ObjectId) -> Vec<PositionedText> {
    let ops = page_operations(doc, page_id);
    let fonts = doc
        .get_page_fonts(page_id)
        .expect("page fonts must be readable");
    let encodings: BTreeMap<Vec<u8>, _> = fonts
        .iter()
        .map(|(name, dict)| {
            let encoding = dict
                .get_font_encoding(doc)
                .unwrap_or_else(|err| panic!("font encoding for {name:?}: {err}"));
            (name.clone(), encoding)
        })
        .collect();

    let mut ctm_stack = vec![Matrix::IDENTITY];
    let mut tm = Matrix::IDENTITY;
    let mut tlm = Matrix::IDENTITY;
    let mut leading = 0.0f32;
    let mut current_font: Option<Vec<u8>> = None;
    let mut out = Vec::new();

    for op in &ops {
        let ctm = *ctm_stack.last().unwrap_or(&Matrix::IDENTITY);
        match op.operator.as_str() {
            "q" => ctm_stack.push(ctm),
            "Q" => {
                if ctm_stack.len() > 1 {
                    ctm_stack.pop();
                }
            }
            "cm" if op.operands.len() == 6 => {
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (
                    pdf_number(&op.operands[0]),
                    pdf_number(&op.operands[1]),
                    pdf_number(&op.operands[2]),
                    pdf_number(&op.operands[3]),
                    pdf_number(&op.operands[4]),
                    pdf_number(&op.operands[5]),
                ) {
                    let top = ctm_stack.last_mut().unwrap();
                    *top = Matrix([a, b, c, d, e, f]).then(*top);
                }
            }
            "BT" => {
                tm = Matrix::IDENTITY;
                tlm = Matrix::IDENTITY;
            }
            "TL" if !op.operands.is_empty() => {
                if let Some(tl) = pdf_number(&op.operands[0]) {
                    leading = tl;
                }
            }
            "Tm" if op.operands.len() == 6 => {
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (
                    pdf_number(&op.operands[0]),
                    pdf_number(&op.operands[1]),
                    pdf_number(&op.operands[2]),
                    pdf_number(&op.operands[3]),
                    pdf_number(&op.operands[4]),
                    pdf_number(&op.operands[5]),
                ) {
                    tm = Matrix([a, b, c, d, e, f]);
                    tlm = tm;
                }
            }
            "Td" | "TD" if op.operands.len() == 2 => {
                if let (Some(tx), Some(ty)) =
                    (pdf_number(&op.operands[0]), pdf_number(&op.operands[1]))
                {
                    if op.operator == "TD" {
                        leading = -ty;
                    }
                    tlm = Matrix::translate(tx, ty).then(tlm);
                    tm = tlm;
                }
            }
            "T*" => {
                tlm = Matrix::translate(0.0, -leading).then(tlm);
                tm = tlm;
            }
            "Tf" if !op.operands.is_empty() => {
                if let Ok(name) = op.operands[0].as_name() {
                    current_font = Some(name.to_vec());
                }
            }
            "Tj" | "'" | "\"" => {
                if op.operator == "'" || op.operator == "\"" {
                    tlm = Matrix::translate(0.0, -leading).then(tlm);
                    tm = tlm;
                }
                let str_operand = if op.operator == "\"" {
                    op.operands.get(2)
                } else {
                    op.operands.first()
                };
                if let (Some(Object::String(bytes, _)), Some(font)) = (str_operand, &current_font)
                    && let Some(encoding) = encodings.get(font)
                {
                    let text = Document::decode_text(encoding, bytes)
                        .expect("text string must decode via font ToUnicode encoding");
                    if !text.is_empty() {
                        let (x_pt, y_pt) = tm.then(ctm).map_origin();
                        out.push(PositionedText { text, x_pt, y_pt });
                    }
                }
            }
            "TJ" => {
                if let (Some(Object::Array(items)), Some(font)) =
                    (op.operands.first(), &current_font)
                    && let Some(encoding) = encodings.get(font)
                {
                    let mut piece = String::new();
                    for item in items {
                        if let Object::String(bytes, _) = item {
                            let decoded = Document::decode_text(encoding, bytes)
                                .expect("TJ string must decode via font ToUnicode encoding");
                            piece.push_str(&decoded);
                        }
                    }
                    if !piece.is_empty() {
                        let (x_pt, y_pt) = tm.then(ctm).map_origin();
                        out.push(PositionedText {
                            text: piece,
                            x_pt,
                            y_pt,
                        });
                    }
                }
            }
            _ => {}
        }
    }

    out
}

/// Groups ToUnicode-only decoded text runs by physical baseline `y_pt`, never
/// reading `/ActualText` and never injecting `lopdf::extract_text`'s synthetic
/// `TJ` spaces or `ET` newlines inside a single baseline.
pub fn extract_tounicode_lines(doc: &Document, page_id: ObjectId) -> Vec<String> {
    let items = extract_positioned_text_tounicode(doc, page_id);
    let mut lines: Vec<String> = Vec::new();
    let mut last_y: Option<f32> = None;
    for item in items {
        let new_line = last_y.is_none_or(|prev_y| (item.y_pt - prev_y).abs() > 1.0);
        if new_line {
            lines.push(item.text);
        } else if let Some(current) = lines.last_mut() {
            current.push_str(&item.text);
        }
        last_y = Some(item.y_pt);
    }
    lines
}

/// Extracts text directly via `lopdf::Document::extract_text` (decoding font
/// character codes through `/ToUnicode` CMaps, without reading `/ActualText`).
pub fn extract_lopdf_text(doc: &Document, page_num: u32) -> String {
    doc.extract_text(&[page_num]).unwrap_or_else(|err| {
        panic!("lopdf::Document::extract_text failed on page {page_num}: {err}")
    })
}

/// Splits `lopdf::Document::extract_text` output for one page into lines,
/// removing only the single trailing ASCII space that `lopdf` appends after a
/// `TJ` array operator (preserving `\u{200B}`, leading spaces, and all internal
/// whitespace).
pub fn extract_lopdf_lines(doc: &Document, page_num: u32) -> Vec<String> {
    let raw = extract_lopdf_text(doc, page_num);
    let mut lines: Vec<String> = raw
        .split('\n')
        .map(|line| line.strip_suffix(' ').unwrap_or(line).to_owned())
        .collect();
    if lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

/// A single emitted PDF glyph with its physical page origin `(x_pt, y_pt)` in
/// standard PDF bottom-up user space (points), computed from CTM, text matrix,
/// `TJ` adjustments, and font glyph widths.
#[derive(Clone, Debug)]
pub struct PositionedGlyph {
    pub font: String,
    pub code: u16,
    pub x_pt: f32,
    pub y_pt: f32,
}

struct FontMetrics {
    two_byte: bool,
    default_width: f32,
    widths: BTreeMap<u16, f32>,
}

fn pdf_integer(obj: &Object) -> Option<i64> {
    match obj {
        Object::Integer(v) => Some(*v),
        _ => None,
    }
}

fn parse_cid_widths(doc: &Document, cid_font: &Dictionary) -> (f32, BTreeMap<u16, f32>) {
    let default_width = cid_font
        .get(b"DW")
        .ok()
        .and_then(|obj| doc.dereference(obj).ok().map(|(_, o)| o))
        .and_then(pdf_number)
        .unwrap_or(1000.0);
    let mut widths = BTreeMap::new();
    let Ok(w_obj) = cid_font.get(b"W") else {
        return (default_width, widths);
    };
    let Ok(w_array) = doc.dereference(w_obj).and_then(|(_, obj)| obj.as_array()) else {
        return (default_width, widths);
    };
    let mut idx = 0usize;
    while idx + 1 < w_array.len() {
        let Some(first) = pdf_integer(&w_array[idx]) else {
            break;
        };
        let next_obj = doc
            .dereference(&w_array[idx + 1])
            .map(|(_, o)| o)
            .unwrap_or(&w_array[idx + 1]);
        if let Ok(list) = next_obj.as_array() {
            for (offset, item) in list.iter().enumerate() {
                if let (Ok(cid), Some(width)) =
                    (u16::try_from(first + offset as i64), pdf_number(item))
                {
                    widths.insert(cid, width);
                }
            }
            idx += 2;
        } else if idx + 2 < w_array.len() {
            if let (Some(last), Some(width)) =
                (pdf_integer(next_obj), pdf_number(&w_array[idx + 2]))
            {
                for cid in first..=last {
                    if let Ok(cid) = u16::try_from(cid) {
                        widths.insert(cid, width);
                    }
                }
            }
            idx += 3;
        } else {
            break;
        }
    }
    (default_width, widths)
}

fn font_metrics(doc: &Document, font_dict: &Dictionary) -> FontMetrics {
    let subtype = font_dict
        .get(b"Subtype")
        .ok()
        .and_then(|o| o.as_name().ok())
        .unwrap_or_default();
    if subtype == b"Type0" {
        if let Ok(descendants) = font_dict.get(b"DescendantFonts")
            && let Ok((_, Object::Array(list))) = doc.dereference(descendants)
            && let Some(first) = list.first()
            && let Some(cid_font) = deref_dict(doc, first)
        {
            let (default_width, widths) = parse_cid_widths(doc, cid_font);
            return FontMetrics {
                two_byte: true,
                default_width,
                widths,
            };
        }
        return FontMetrics {
            two_byte: true,
            default_width: 1000.0,
            widths: BTreeMap::new(),
        };
    }

    let mut widths = BTreeMap::new();
    if let (Ok(first_obj), Ok(w_obj)) = (font_dict.get(b"FirstChar"), font_dict.get(b"Widths"))
        && let Some(first) = pdf_integer(first_obj)
        && let Ok((_, Object::Array(list))) = doc.dereference(w_obj)
    {
        for (offset, item) in list.iter().enumerate() {
            if let (Ok(code), Some(width)) =
                (u16::try_from(first + offset as i64), pdf_number(item))
            {
                widths.insert(code, width);
            }
        }
    }
    FontMetrics {
        two_byte: false,
        default_width: 0.0,
        widths,
    }
}

fn emit_positioned_glyphs(
    bytes: &[u8],
    tm: &mut Matrix,
    ctm: Matrix,
    font_name: &str,
    font_size: f32,
    metrics: &FontMetrics,
    out: &mut Vec<PositionedGlyph>,
) {
    let mut push_code = |code: u16| {
        let (x_pt, y_pt) = tm.then(ctm).map_origin();
        out.push(PositionedGlyph {
            font: font_name.to_owned(),
            code,
            x_pt,
            y_pt,
        });
        let width = metrics
            .widths
            .get(&code)
            .copied()
            .unwrap_or(metrics.default_width);
        *tm = Matrix::translate(width / 1000.0 * font_size, 0.0).then(*tm);
    };

    if metrics.two_byte {
        for &pair in bytes.as_chunks::<2>().0 {
            push_code(u16::from_be_bytes(pair));
        }
    } else {
        for &byte in bytes {
            push_code(u16::from(byte));
        }
    }
}

/// Walks a page's content stream and computes each emitted glyph's physical
/// `(x_pt, y_pt)` page origin in PDF user space (accounting for `cm`, `Tm`,
/// `Td`/`TD`/`T*`, `Tf`, `TJ` kerning/positioning adjustments, and CID widths).
pub fn extract_positioned_glyphs(doc: &Document, page_id: ObjectId) -> Vec<PositionedGlyph> {
    let ops = page_operations(doc, page_id);
    let fonts = doc
        .get_page_fonts(page_id)
        .expect("page fonts must be readable");
    let metrics_by_font: BTreeMap<Vec<u8>, FontMetrics> = fonts
        .iter()
        .map(|(name, dict)| (name.clone(), font_metrics(doc, dict)))
        .collect();

    let mut ctm_stack = vec![Matrix::IDENTITY];
    let mut tm = Matrix::IDENTITY;
    let mut tlm = Matrix::IDENTITY;
    let mut leading = 0.0f32;
    let mut current_font: Option<Vec<u8>> = None;
    let mut font_size = 0.0f32;
    let mut out = Vec::new();

    for op in &ops {
        let ctm = *ctm_stack.last().unwrap_or(&Matrix::IDENTITY);
        match op.operator.as_str() {
            "q" => ctm_stack.push(ctm),
            "Q" => {
                if ctm_stack.len() > 1 {
                    ctm_stack.pop();
                }
            }
            "cm" if op.operands.len() == 6 => {
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (
                    pdf_number(&op.operands[0]),
                    pdf_number(&op.operands[1]),
                    pdf_number(&op.operands[2]),
                    pdf_number(&op.operands[3]),
                    pdf_number(&op.operands[4]),
                    pdf_number(&op.operands[5]),
                ) {
                    let top = ctm_stack.last_mut().unwrap();
                    *top = Matrix([a, b, c, d, e, f]).then(*top);
                }
            }
            "BT" => {
                tm = Matrix::IDENTITY;
                tlm = Matrix::IDENTITY;
            }
            "TL" if !op.operands.is_empty() => {
                if let Some(tl) = pdf_number(&op.operands[0]) {
                    leading = tl;
                }
            }
            "Tm" if op.operands.len() == 6 => {
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (
                    pdf_number(&op.operands[0]),
                    pdf_number(&op.operands[1]),
                    pdf_number(&op.operands[2]),
                    pdf_number(&op.operands[3]),
                    pdf_number(&op.operands[4]),
                    pdf_number(&op.operands[5]),
                ) {
                    tm = Matrix([a, b, c, d, e, f]);
                    tlm = tm;
                }
            }
            "Td" | "TD" if op.operands.len() == 2 => {
                if let (Some(tx), Some(ty)) =
                    (pdf_number(&op.operands[0]), pdf_number(&op.operands[1]))
                {
                    if op.operator == "TD" {
                        leading = -ty;
                    }
                    tlm = Matrix::translate(tx, ty).then(tlm);
                    tm = tlm;
                }
            }
            "T*" => {
                tlm = Matrix::translate(0.0, -leading).then(tlm);
                tm = tlm;
            }
            "Tf" if op.operands.len() >= 2 => {
                if let (Ok(name), Some(size)) =
                    (op.operands[0].as_name(), pdf_number(&op.operands[1]))
                {
                    current_font = Some(name.to_vec());
                    font_size = size;
                }
            }
            "Tj" | "'" | "\"" => {
                if op.operator == "'" || op.operator == "\"" {
                    tlm = Matrix::translate(0.0, -leading).then(tlm);
                    tm = tlm;
                }
                let str_operand = if op.operator == "\"" {
                    op.operands.get(2)
                } else {
                    op.operands.first()
                };
                if let (Some(Object::String(bytes, _)), Some(font)) = (str_operand, &current_font)
                    && let Some(metrics) = metrics_by_font.get(font)
                {
                    let font_name = String::from_utf8_lossy(font);
                    emit_positioned_glyphs(
                        bytes, &mut tm, ctm, &font_name, font_size, metrics, &mut out,
                    );
                }
            }
            "TJ" => {
                if let (Some(Object::Array(items)), Some(font)) =
                    (op.operands.first(), &current_font)
                    && let Some(metrics) = metrics_by_font.get(font)
                {
                    let font_name = String::from_utf8_lossy(font);
                    for item in items {
                        match item {
                            Object::String(bytes, _) => {
                                emit_positioned_glyphs(
                                    bytes, &mut tm, ctm, &font_name, font_size, metrics, &mut out,
                                );
                            }
                            Object::Integer(_) | Object::Real(_) => {
                                if let Some(adj) = pdf_number(item) {
                                    tm = Matrix::translate(-adj / 1000.0 * font_size, 0.0).then(tm);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
    }

    out
}

/// Asserts that two positioned glyph sequences have identical counts and
/// matching `(x_pt, y_pt)` page coordinates within `tolerance_pt`.
pub fn assert_glyph_positions_match(
    actual: &[PositionedGlyph],
    expected: &[PositionedGlyph],
    tolerance_pt: f32,
    label: &str,
) {
    assert_eq!(
        actual.len(),
        expected.len(),
        "{label}: glyph count mismatch\nactual: {actual:#?}\nexpected: {expected:#?}"
    );
    for (index, (got, want)) in actual.iter().zip(expected.iter()).enumerate() {
        assert!(
            (got.x_pt - want.x_pt).abs() <= tolerance_pt
                && (got.y_pt - want.y_pt).abs() <= tolerance_pt,
            "{label}: glyph {index} position mismatch: got ({:.3}, {:.3}), expected ({:.3}, {:.3}) (+/- {tolerance_pt})\nactual: {actual:#?}\nexpected: {expected:#?}",
            got.x_pt,
            got.y_pt,
            want.x_pt,
            want.y_pt,
        );
    }
}

/// Asserts that the PDF contains neither an `/Info` trailer dictionary nor XMP
/// `/Metadata` anywhere in the catalog or object table.
pub fn assert_no_metadata(doc: &Document) {
    assert!(
        doc.trailer.get(b"Info").is_err(),
        "PDF trailer must not contain an /Info dictionary"
    );
    let catalog = doc.catalog().expect("PDF must have a valid catalog");
    assert!(
        catalog.get(b"Metadata").is_err(),
        "PDF catalog must not contain /Metadata"
    );
    for (id, obj) in &doc.objects {
        match obj {
            Object::Dictionary(dict) => {
                if let Ok(kind) = dict.get(b"Type").and_then(Object::as_name) {
                    assert_ne!(
                        kind, b"Metadata",
                        "object {id:?} must not be a /Metadata dictionary"
                    );
                }
            }
            Object::Stream(stream) => {
                if let Ok(kind) = stream.dict.get(b"Type").and_then(Object::as_name) {
                    assert_ne!(
                        kind, b"Metadata",
                        "stream object {id:?} must not be a /Metadata stream"
                    );
                }
                if let Ok(bytes) = stream.decompressed_content() {
                    let as_text = String::from_utf8_lossy(&bytes);
                    assert!(
                        !as_text.contains("x:xmpmeta")
                            && !as_text.contains("http://ns.adobe.com/xap/"),
                        "stream object {id:?} must not contain XMP metadata"
                    );
                }
            }
            _ => {}
        }
    }
}

/// Asserts that no page has link annotations and no object carries `/Subtype /Link`
/// or `/URI` actions.
pub fn assert_no_link_annotations(doc: &Document) {
    for (page_num, page_id) in page_ids(doc) {
        let page = doc
            .get_dictionary(page_id)
            .expect("page ObjectId must resolve");
        if let Ok(annots_obj) = page.get(b"Annots") {
            let annots = doc
                .dereference(annots_obj)
                .expect("Annots ref")
                .1
                .as_array()
                .expect("Annots must be an array");
            assert!(
                annots.is_empty(),
                "page {page_num} must have no annotations, found {}",
                annots.len()
            );
        }
    }
    for (id, obj) in &doc.objects {
        if let Object::Dictionary(dict) = obj {
            if let Ok(subtype) = dict.get(b"Subtype").and_then(Object::as_name) {
                assert_ne!(
                    subtype, b"Link",
                    "object {id:?} must not be a /Link annotation"
                );
            }
            assert!(
                dict.get(b"URI").is_err(),
                "object {id:?} must not contain a /URI entry"
            );
            if let Ok(action) = dict.get(b"S").and_then(Object::as_name) {
                assert_ne!(
                    action, b"URI",
                    "object {id:?} must not contain a /URI action"
                );
            }
        }
    }
}

/// Asserts that `needle` does not appear anywhere in the raw or decompressed
/// streams/strings of the PDF.
pub fn assert_pdf_contains_no_bytes(doc: &Document, raw_pdf: &[u8], needle: &str) {
    assert!(
        !raw_pdf
            .windows(needle.len())
            .any(|window| window == needle.as_bytes()),
        "raw PDF bytes must not contain `{needle}`"
    );
    for (id, obj) in &doc.objects {
        if let Object::Stream(stream) = obj {
            let bytes = stream
                .decompressed_content()
                .unwrap_or_else(|_| stream.content.clone());
            let text = String::from_utf8_lossy(&bytes);
            assert!(
                !text.contains(needle),
                "decompressed stream {id:?} must not contain `{needle}`"
            );
        } else if let Object::String(bytes, _) = obj {
            let text = String::from_utf8_lossy(bytes);
            assert!(
                !text.contains(needle),
                "PDF string object {id:?} must not contain `{needle}`"
            );
        }
    }
}
