#[path = "support/picker.rs"]
mod picker_support;
#[path = "support/forced_colors.rs"]
mod support;

use gpui::{
    AppContext, Bounds, DevicePixels, Focusable, Font, FontId, FontMetrics, FontRun, GlyphId,
    IntoElement, LineLayout, NoopTextSystem, ParentElement, Pixels, PlatformTextSystem,
    RenderGlyphParams, Result, Size, Styled, TestAppContext, TestDispatcher, TextRenderingMode,
    VisualTestContext, div, px, size,
};
use picker_support::PickerHost;
use std::{
    borrow::Cow,
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Mutex},
};
use support::{SceneHarness, SceneSnapshot, contrast_ratio, hsla_bytes, probe_box};
use theme::ActiveTheme;
use yard_ui::{Label, Picker, PickerItem};

fn text_bounds(scene: &SceneSnapshot, text: &str) -> Bounds<Pixels> {
    let glyphs = scene.glyphs_named(text);
    assert!(!glyphs.is_empty(), "expected painted glyphs for {text:?}");
    let left = glyphs
        .iter()
        .map(|g| g.bounds.left())
        .fold(Pixels::MAX, Pixels::min);
    let top = glyphs
        .iter()
        .map(|g| g.bounds.top())
        .fold(Pixels::MAX, Pixels::min);
    let right = glyphs
        .iter()
        .map(|g| g.bounds.right())
        .fold(Pixels::MIN, Pixels::max);
    let bottom = glyphs
        .iter()
        .map(|g| g.bounds.bottom())
        .fold(Pixels::MIN, Pixels::max);
    Bounds::from_corners(gpui::point(left, top), gpui::point(right, bottom))
}

#[derive(Clone, Default)]
struct FontSizeTextSystem {
    lines: Arc<Mutex<Vec<(String, Pixels)>>>,
}

impl FontSizeTextSystem {
    fn font_size_for(&self, expected_text: &str) -> Option<Pixels> {
        self.lines
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(text, _)| text == expected_text)
            .map(|(_, size)| *size)
    }
}

impl PlatformTextSystem for FontSizeTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        NoopTextSystem.all_font_names()
    }

    fn font_id(&self, font: &Font) -> Result<FontId> {
        NoopTextSystem.font_id(font)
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
        self.lines
            .lock()
            .unwrap()
            .push((text.to_owned(), font_size));
        NoopTextSystem.layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(&self, font_id: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font_id, size)
    }
}

#[test]
fn detail_is_drawn_at_row_end_quieter_than_label_and_before_trailing() {
    let picker_slot = Rc::new(RefCell::new(None));
    let slot = picker_slot.clone();

    let mut harness = SceneHarness::open(
        "system",
        size(px(560.), px(320.)),
        move |bounds, window, cx| {
            let picker = slot
                .borrow_mut()
                .get_or_insert_with(|| {
                    cx.new(|cx| {
                        Picker::new(
                            vec![
                                PickerItem::new("unique.note"),
                                PickerItem::new("report.note").detail("projects/work"),
                            ],
                            window,
                            cx,
                        )
                        .label("Search")
                        .trailing(|_, _, _| Label::new("TAIL").into_any_element())
                    })
                })
                .clone();
            probe_box(bounds, "picker-host", div().w(px(520.)).child(picker)).into_any_element()
        },
    );

    let scene = harness.settle();
    let host_bounds = harness.box_bounds("picker-host");

    // Row 0 has no detail: only label and trailing appear in its vertical band.
    let plain_label_bounds = text_bounds(&scene, "unique.note");
    let plain_band_texts: Vec<&str> = scene
        .glyphs
        .iter()
        .filter(|g| (g.bounds.center().y - plain_label_bounds.center().y).abs() < px(6.))
        .map(|g| g.text.as_str())
        .collect();
    assert!(
        plain_band_texts
            .iter()
            .all(|&text| text == "unique.note" || text == "TAIL"),
        "row without detail must draw only its label and trailing: {plain_band_texts:?}"
    );

    // Row 1 has detail drawn at its end, right of the label and before trailing.
    let label_bounds = text_bounds(&scene, "report.note");
    let detail_bounds = text_bounds(&scene, "projects/work");
    let detail_row_trailing: Vec<_> = scene
        .glyphs_named("TAIL")
        .into_iter()
        .filter(|g| (g.bounds.center().y - label_bounds.center().y).abs() < px(6.))
        .collect();
    assert!(
        !detail_row_trailing.is_empty(),
        "row with detail must still draw its trailing element"
    );
    let trailing_left = detail_row_trailing
        .iter()
        .map(|g| g.bounds.left())
        .fold(Pixels::MAX, Pixels::min);

    assert!(
        (detail_bounds.center().y - label_bounds.center().y).abs() < px(6.),
        "detail must share the label's row: label={label_bounds:?}, detail={detail_bounds:?}"
    );
    assert!(
        detail_bounds.left() >= label_bounds.right(),
        "detail must be drawn after the label: label={label_bounds:?}, detail={detail_bounds:?}"
    );
    assert!(
        trailing_left >= detail_bounds.right(),
        "trailing must remain after the detail: detail={detail_bounds:?}, trailing_left={trailing_left:?}"
    );
    assert!(
        detail_bounds.right() <= host_bounds.right(),
        "detail must stay inside the row: detail={detail_bounds:?}, host={host_bounds:?}"
    );

    // Detail color must be quieter (lower contrast) than the label color.
    let label_color = scene.glyphs_named("report.note")[0].color;
    let detail_color = scene.glyphs_named("projects/work")[0].color;
    let (muted_color, bg_color) = harness.cx.update(|cx| {
        let colors = cx.theme().colors();
        (colors.text_muted, colors.background)
    });
    assert_eq!(
        hsla_bytes(detail_color),
        hsla_bytes(muted_color),
        "detail must use the theme muted text color"
    );
    let label_contrast = contrast_ratio(label_color.into(), gpui::Rgba::default(), bg_color.into());
    let detail_contrast =
        contrast_ratio(detail_color.into(), gpui::Rgba::default(), bg_color.into());
    assert!(
        detail_contrast < label_contrast,
        "detail must be quieter than label: detail={detail_contrast:.2}, label={label_contrast:.2}"
    );
}

#[test]
fn detail_is_smaller_than_label() {
    let recorder = FontSizeTextSystem::default();
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(recorder.clone()),
    );
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::bind_text_input_keys(cx);
    });
    let confirmed = Rc::new(RefCell::new(Vec::new()));
    let window = cx.open_window(size(px(560.), px(320.)), move |window, cx| {
        let picker = cx.new(|cx| {
            Picker::new(
                vec![PickerItem::new("report.note").detail("projects/work")],
                window,
                cx,
            )
            .label("Search")
        });
        let focus = picker.focus_handle(cx);
        window.focus(&focus, cx);
        PickerHost::new(picker, confirmed, cx)
    });
    let mut visual = VisualTestContext::from_window(window.into(), &cx);
    visual.simulate_accessibility_activation();
    picker_support::draw_settled(&mut visual);

    let label_size = recorder
        .font_size_for("report.note")
        .expect("label was laid out");
    let detail_size = recorder
        .font_size_for("projects/work")
        .expect("detail was laid out");
    assert!(
        detail_size < label_size,
        "detail font size ({detail_size:?}) must be smaller than label font size ({label_size:?})"
    );
}

#[test]
fn long_detail_is_cut_at_start_and_does_not_push_label_out_of_row() {
    let long_detail =
        "alpha/beta/gamma/delta/epsilon/zeta/eta/theta/iota/kappa/lambda/mu/nu/final-folder";
    let picker_slot = Rc::new(RefCell::new(None));
    let slot = picker_slot.clone();

    let mut harness = SceneHarness::open(
        "system",
        size(px(300.), px(280.)),
        move |bounds, window, cx| {
            let picker = slot
                .borrow_mut()
                .get_or_insert_with(|| {
                    cx.new(|cx| {
                        Picker::new(
                            vec![PickerItem::new("report.note").detail(long_detail)],
                            window,
                            cx,
                        )
                        .label("Search")
                    })
                })
                .clone();
            probe_box(bounds, "narrow-host", div().w(px(260.)).child(picker)).into_any_element()
        },
    );

    let scene = harness.settle();
    let host_bounds = harness.box_bounds("narrow-host");
    let label_bounds = text_bounds(&scene, "report.note");

    assert!(
        label_bounds.left() >= host_bounds.left()
            && label_bounds.right() <= host_bounds.right()
            && label_bounds.size.width > px(0.),
        "long detail must not push the label out of the row: label={label_bounds:?}, host={host_bounds:?}"
    );

    let detail_glyphs: Vec<_> = scene
        .glyphs
        .iter()
        .filter(|g| {
            g.text != "report.note"
                && (g.bounds.center().y - label_bounds.center().y).abs() < px(6.)
        })
        .collect();
    assert!(
        !detail_glyphs.is_empty(),
        "truncated detail must still draw on the label's row"
    );
    let drawn_detail = &detail_glyphs[0].text;
    assert_ne!(
        drawn_detail.as_str(),
        long_detail,
        "long detail must be truncated in a narrow row"
    );
    assert!(
        drawn_detail.starts_with('…') && drawn_detail.ends_with("final-folder"),
        "long detail must be cut at its start to keep its end, got {drawn_detail:?}"
    );

    let detail_left = detail_glyphs
        .iter()
        .map(|g| g.bounds.left())
        .fold(Pixels::MAX, Pixels::min);
    let detail_right = detail_glyphs
        .iter()
        .map(|g| g.bounds.right())
        .fold(Pixels::MIN, Pixels::max);
    assert!(
        detail_left >= label_bounds.right(),
        "truncated detail must stay after the label: label={label_bounds:?}, detail_left={detail_left:?}"
    );
    assert!(
        detail_right <= host_bounds.right(),
        "truncated detail must stay inside the row: detail_right={detail_right:?}, host={host_bounds:?}"
    );
}
