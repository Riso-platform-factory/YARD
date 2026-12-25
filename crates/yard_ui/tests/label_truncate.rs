use gpui::{
    Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, IntoElement, LineLayout,
    NoopTextSystem, ParentElement, Pixels, PlatformTextSystem, Render, RenderGlyphParams, Result,
    Size, Styled, TestAppContext, VisualTestContext,
    accesskit::{Node, NodeId, Role},
    div, px, size,
};
use std::{
    borrow::Cow,
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Mutex},
};
use unicode_segmentation::UnicodeSegmentation;
use yard_ui::{Label, debug_enable_production_a11y, debug_take_production_a11y_updates, h_flex};

type ShapedLines = Arc<Mutex<Vec<(String, Pixels)>>>;
type ChildBounds = Rc<RefCell<Vec<Bounds<Pixels>>>>;
type A11yNodes = Vec<(NodeId, Node)>;

struct RecordingTextSystem {
    shaped: ShapedLines,
}

impl PlatformTextSystem for RecordingTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        NoopTextSystem.all_font_names()
    }

    fn font_id(&self, descriptor: &Font) -> Result<FontId> {
        NoopTextSystem.font_id(descriptor)
    }

    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        NoopTextSystem.font_metrics(font_id)
    }

    fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Bounds<f32>> {
        NoopTextSystem.typographic_bounds(font_id, glyph_id)
    }

    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Size<f32>> {
        NoopTextSystem.advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        NoopTextSystem.glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        NoopTextSystem.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        NoopTextSystem.rasterize_glyph(params, bounds)
    }

    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        let line = NoopTextSystem.layout_line(text, font_size, runs);
        self.shaped
            .lock()
            .unwrap()
            .push((text.to_owned(), line.width));
        line
    }

    fn recommended_rendering_mode(
        &self,
        font_id: FontId,
        font_size: Pixels,
    ) -> gpui::TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font_id, font_size)
    }
}

struct DrawResult {
    drawn: String,
    shaped_width: Pixels,
    bounds_width: Pixels,
    a11y_nodes: A11yNodes,
}

struct LabelFixture {
    width: f32,
    bounds: ChildBounds,
    make_label: Box<dyn Fn() -> Label>,
}

impl Render for LabelFixture {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let captured = self.bounds.clone();
        let label = (self.make_label)();
        div().w(px(self.width)).child(
            h_flex()
                .w(px(self.width))
                .on_children_prepainted(move |children, _, _| {
                    *captured.borrow_mut() = children;
                })
                .child(label),
        )
    }
}

fn draw_label(
    cx: &TestAppContext,
    width: f32,
    make_label: impl Fn() -> Label + 'static,
) -> DrawResult {
    let shaped: ShapedLines = Arc::new(Mutex::new(Vec::new()));
    let mut app = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(RecordingTextSystem {
            shaped: shaped.clone(),
        }),
    );
    app.update(yard_ui::init);

    let bounds: ChildBounds = Rc::new(RefCell::new(Vec::new()));
    let captured = bounds.clone();
    let window = app.open_window(size(px(width), px(120.)), move |_, _| LabelFixture {
        width,
        bounds: captured,
        make_label: Box::new(make_label),
    });
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    visual.update(debug_enable_production_a11y);
    visual.update(|window, cx| {
        window.refresh();
        let _ = window.draw(cx);
    });
    visual.run_until_parked();

    let a11y_nodes = visual
        .update(debug_take_production_a11y_updates)
        .pop()
        .map(|update| update.nodes)
        .unwrap_or_default();

    let (drawn, shaped_width) = shaped
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("label must shape at least one line");
    let bounds_width = bounds
        .borrow()
        .first()
        .expect("label child bounds must be captured")
        .size
        .width;

    DrawResult {
        drawn,
        shaped_width,
        bounds_width,
        a11y_nodes,
    }
}

fn is_grapheme_boundary(text: &str, byte_index: usize) -> bool {
    byte_index == text.len()
        || text
            .grapheme_indices(true)
            .any(|(idx, _)| idx == byte_index)
}

fn assert_cut_at_start(result: &DrawResult, original: &str, max_width: Pixels) {
    assert!(
        result.drawn.starts_with('…'),
        "expected start-truncated text to begin with '…', got {:?} for {original:?}",
        result.drawn
    );
    assert!(
        result.drawn.len() < original.len(),
        "expected start-truncated text to be shorter than original: {:?} vs {original:?}",
        result.drawn
    );
    let suffix = result.drawn.strip_prefix('…').unwrap();
    assert!(
        original.ends_with(suffix),
        "suffix {suffix:?} must be a suffix of {original:?}"
    );
    assert!(
        is_grapheme_boundary(original, original.len() - suffix.len()),
        "start truncation split a grapheme in {original:?}: {:?}",
        result.drawn
    );
    assert!(
        result.shaped_width <= max_width,
        "shaped width {:?} exceeds container {max_width:?} for {:?}",
        result.shaped_width,
        result.drawn
    );
    assert!(
        result.bounds_width <= max_width,
        "label bounds width {:?} exceeds container {max_width:?} for {:?}",
        result.bounds_width,
        result.drawn
    );
}

fn assert_cut_in_middle(result: &DrawResult, original: &str, max_width: Pixels) {
    assert_eq!(
        result.drawn.matches('…').count(),
        1,
        "expected middle-truncated text to contain exactly one '…', got {:?} for {original:?}",
        result.drawn
    );
    assert!(
        !result.drawn.starts_with('…') && !result.drawn.ends_with('…'),
        "expected '…' strictly inside middle-truncated text, got {:?} for {original:?}",
        result.drawn
    );
    let (prefix, suffix) = result.drawn.split_once('…').unwrap();
    assert!(
        original.starts_with(prefix),
        "prefix {prefix:?} must be a prefix of {original:?}"
    );
    assert!(
        original.ends_with(suffix),
        "suffix {suffix:?} must be a suffix of {original:?}"
    );
    assert!(
        prefix.len() + suffix.len() < original.len(),
        "expected middle truncation to drop content from {original:?}, got {:?}",
        result.drawn
    );
    assert!(
        is_grapheme_boundary(original, prefix.len()),
        "middle truncation front cut split a grapheme in {original:?}: {:?}",
        result.drawn
    );
    assert!(
        is_grapheme_boundary(original, original.len() - suffix.len()),
        "middle truncation back cut split a grapheme in {original:?}: {:?}",
        result.drawn
    );
    assert!(
        result.shaped_width <= max_width,
        "shaped width {:?} exceeds container {max_width:?} for {:?}",
        result.shaped_width,
        result.drawn
    );
    assert!(
        result.bounds_width <= max_width,
        "label bounds width {:?} exceeds container {max_width:?} for {:?}",
        result.bounds_width,
        result.drawn
    );
}

fn assert_cut_at_end(result: &DrawResult, original: &str, max_width: Pixels) {
    assert!(
        result.drawn.ends_with('…'),
        "expected end-truncated text to end with '…', got {:?} for {original:?}",
        result.drawn
    );
    let prefix = result.drawn.strip_suffix('…').unwrap();
    assert!(
        original.starts_with(prefix),
        "prefix {prefix:?} must be a prefix of {original:?}"
    );
    assert!(
        is_grapheme_boundary(original, prefix.len()),
        "end truncation split a grapheme in {original:?}: {:?}",
        result.drawn
    );
    assert!(
        result.shaped_width <= max_width,
        "shaped width {:?} exceeds container {max_width:?} for {:?}",
        result.shaped_width,
        result.drawn
    );
    assert!(
        result.bounds_width <= max_width,
        "label bounds width {:?} exceeds container {max_width:?} for {:?}",
        result.bounds_width,
        result.drawn
    );
}

#[gpui::test]
fn a_label_cut_at_its_start_keeps_its_end(cx: &mut TestAppContext) {
    let path = "/home/developer/projects/workspace/crates/yard_ui/src/main.rs";
    let result = draw_label(cx, 120., move || Label::new(path).truncate_start());
    assert_cut_at_start(&result, path, px(120.));
    assert!(
        result.drawn.ends_with("main.rs"),
        "expected file name to stay at the end, got {:?}",
        result.drawn
    );

    let underlined = draw_label(cx, 120., move || {
        Label::new(path)
            .underline_range(Some(0..6))
            .truncate_start()
    });
    assert_cut_at_start(&underlined, path, px(120.));
    assert!(
        underlined.drawn.ends_with("main.rs"),
        "expected underlined label file name to stay at the end, got {:?}",
        underlined.drawn
    );
}

#[gpui::test]
fn a_label_cut_in_its_middle_keeps_its_start_and_end(cx: &mut TestAppContext) {
    let file_name = "report-quarterly-summary-final.pdf";
    let result = draw_label(cx, 120., move || Label::new(file_name).truncate_middle());
    assert_cut_in_middle(&result, file_name, px(120.));
    assert!(
        result.drawn.starts_with("report"),
        "expected prefix to stay at the start, got {:?}",
        result.drawn
    );
    assert!(
        result.drawn.ends_with(".pdf"),
        "expected extension to stay at the end, got {:?}",
        result.drawn
    );

    let underlined = draw_label(cx, 120., move || {
        Label::new(file_name)
            .underline_range(Some(0..6))
            .truncate_middle()
    });
    assert_cut_in_middle(&underlined, file_name, px(120.));
    assert!(
        underlined.drawn.starts_with("report") && underlined.drawn.ends_with(".pdf"),
        "expected underlined label to keep start and extension, got {:?}",
        underlined.drawn
    );
}

#[gpui::test]
fn a_label_that_fits_is_not_cut(cx: &mut TestAppContext) {
    let text = "main.rs";
    let start = draw_label(cx, 240., move || Label::new(text).truncate_start());
    assert_eq!(start.drawn, text);
    assert!(!start.drawn.contains('…'));
    assert!(start.bounds_width <= px(240.));

    let middle = draw_label(cx, 240., move || Label::new(text).truncate_middle());
    assert_eq!(middle.drawn, text);
    assert!(!middle.drawn.contains('…'));
    assert!(middle.bounds_width <= px(240.));
}

#[gpui::test]
fn the_last_truncation_set_wins(cx: &mut TestAppContext) {
    let sample = "alpha-beta-gamma-delta-epsilon-zeta-eta.txt";
    let width = 120.;

    let start_wins = draw_label(cx, width, move || {
        Label::new(sample).truncate().truncate_start()
    });
    assert_cut_at_start(&start_wins, sample, px(width));

    let end_after_start = draw_label(cx, width, move || {
        Label::new(sample).truncate_start().truncate()
    });
    assert_cut_at_end(&end_after_start, sample, px(width));

    let middle_after_start = draw_label(cx, width, move || {
        Label::new(sample).truncate_start().truncate_middle()
    });
    assert_cut_in_middle(&middle_after_start, sample, px(width));

    let start_after_middle = draw_label(cx, width, move || {
        Label::new(sample).truncate_middle().truncate_start()
    });
    assert_cut_at_start(&start_after_middle, sample, px(width));

    let middle_after_end = draw_label(cx, width, move || {
        Label::new(sample).truncate().truncate_middle()
    });
    assert_cut_in_middle(&middle_after_end, sample, px(width));

    let end_after_middle = draw_label(cx, width, move || {
        Label::new(sample).truncate_middle().truncate()
    });
    assert_cut_at_end(&end_after_middle, sample, px(width));
}

#[gpui::test]
fn a_cut_label_keeps_its_full_text_as_its_accessible_name(cx: &mut TestAppContext) {
    let path = "/home/developer/projects/workspace/crates/yard_ui/src/main.rs";
    let start = draw_label(cx, 120., move || {
        Label::new(path).id("start-label").truncate_start()
    });
    assert_cut_at_start(&start, path, px(120.));
    let (_, start_node) = start
        .a11y_nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Label)
        .expect("start-truncated label with id must publish Role::Label");
    assert_eq!(start_node.label(), Some(path));
    assert_eq!(start_node.value(), Some(path));

    let file_name = "report-quarterly-summary-final.pdf";
    let middle = draw_label(cx, 120., move || {
        Label::new(file_name).id("middle-label").truncate_middle()
    });
    assert_cut_in_middle(&middle, file_name, px(120.));
    let (_, middle_node) = middle
        .a11y_nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Label)
        .expect("middle-truncated label with id must publish Role::Label");
    assert_eq!(middle_node.label(), Some(file_name));
    assert_eq!(middle_node.value(), Some(file_name));
}

#[gpui::test]
fn a_cut_never_splits_a_grapheme(cx: &mut TestAppContext) {
    // Decomposed Vietnamese combining marks and emoji ZWJ sequences.
    let samples = [
        "Tie\u{0302}\u{0301}ng Vie\u{0323}\u{0302}t co\u{0301} da\u{0302}\u{0301}u ke\u{0302}\u{0301}t ho\u{031b}\u{0323}p",
        "Deploy 👩\u{200d}💻👨\u{200d}👩\u{200d}👧\u{200d}👦👩\u{200d}💻👨\u{200d}👩\u{200d}👧\u{200d}👦 done",
    ];

    for sample in samples {
        for width in (36..=200).step_by(4).map(|w| w as f32) {
            let start = draw_label(cx, width, move || Label::new(sample).truncate_start());
            if start.drawn != sample {
                assert_cut_at_start(&start, sample, px(width));
            }

            let middle = draw_label(cx, width, move || Label::new(sample).truncate_middle());
            if middle.drawn != sample {
                assert_cut_in_middle(&middle, sample, px(width));
            }

            let end = draw_label(cx, width, move || Label::new(sample).truncate());
            if end.drawn != sample {
                assert_cut_at_end(&end, sample, px(width));
            }
        }
    }
}
