use gpui::{
    AnyElement, Bounds, Context, DevicePixels, FocusHandle, Font, FontId, FontMetrics, FontRun,
    FontWeight, GlyphId, InteractiveElement, IntoElement, KeyBinding, KeyUpEvent, Keystroke,
    LineLayout, Modifiers, MouseButton, NoopTextSystem, ParentElement, Pixels, PlatformTextSystem,
    Point, Render, RenderGlyphParams, Result, ShapedGlyph, ShapedRun, Size, Styled, TestAppContext,
    TextRenderingMode, VisualTestContext, Window,
    accesskit::{Node, NodeId, Role, TreeUpdate},
    div, point,
    prelude::FluentBuilder,
    px, size,
};
use std::{
    borrow::Cow,
    cell::Cell,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

gpui::actions!(rich_text_tests, [NextStop, PreviousStop]);

/// A `PlatformTextSystem` that records every font payload passed to `add_fonts`.
#[derive(Clone, Default)]
pub struct FontCaptureTextSystem {
    pub loaded_fonts: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl PlatformTextSystem for FontCaptureTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        let mut stored = self.loaded_fonts.lock().unwrap();
        for font in fonts {
            stored.push(font.into_owned());
        }
        Ok(())
    }

    fn all_font_names(&self) -> Vec<String> {
        NoopTextSystem.all_font_names()
    }

    fn font_id(&self, font: &Font) -> Result<FontId> {
        NoopTextSystem.font_id(font)
    }

    fn font_metrics(&self, font: FontId) -> FontMetrics {
        NoopTextSystem.font_metrics(font)
    }

    fn typographic_bounds(&self, font: FontId, glyph: GlyphId) -> Result<Bounds<f32>> {
        NoopTextSystem.typographic_bounds(font, glyph)
    }

    fn advance(&self, font: FontId, glyph: GlyphId) -> Result<Size<f32>> {
        NoopTextSystem.advance(font, glyph)
    }

    fn glyph_for_char(&self, font: FontId, ch: char) -> Option<GlyphId> {
        NoopTextSystem.glyph_for_char(font, ch)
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
        NoopTextSystem.layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font, size)
    }
}

/// A `PlatformTextSystem` whose shaped widths depend on the run's font:
/// - `Lilex` (`FontId(2)`) advances at `1.2 * font_size` per char,
/// - bold UI (`FontId(3)`) advances at `0.8 * font_size` per char,
/// - regular UI (`FontId(1)`) advances at `0.5 * font_size` per char.
///
/// Also records every line passed to `layout_line` for tooltip/shaping assertions.
#[derive(Clone, Default)]
pub struct CodeAwareTextSystem {
    pub shaped_lines: Arc<Mutex<Vec<String>>>,
}

impl CodeAwareTextSystem {
    const UI_FONT_ID: FontId = FontId(1);
    const CODE_FONT_ID: FontId = FontId(2);
    const BOLD_FONT_ID: FontId = FontId(3);

    fn char_advance(font_id: FontId, font_size: Pixels, ch: char) -> Pixels {
        let base = match font_id {
            Self::CODE_FONT_ID => font_size * 1.2,
            Self::BOLD_FONT_ID => font_size * 0.8,
            _ => font_size * 0.5,
        };
        if ch.len_utf16() == 2 || ('\u{3000}'..='\u{9fff}').contains(&ch) {
            base * 2.0
        } else {
            base
        }
    }
}

impl PlatformTextSystem for CodeAwareTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        vec!["IBM Plex Sans".into(), "Lilex".into()]
    }

    fn font_id(&self, font: &Font) -> Result<FontId> {
        if font.family == "Lilex" {
            Ok(Self::CODE_FONT_ID)
        } else if font.weight >= FontWeight::BOLD {
            Ok(Self::BOLD_FONT_ID)
        } else {
            Ok(Self::UI_FONT_ID)
        }
    }

    fn font_metrics(&self, font: FontId) -> FontMetrics {
        NoopTextSystem.font_metrics(font)
    }

    fn typographic_bounds(&self, font: FontId, glyph: GlyphId) -> Result<Bounds<f32>> {
        NoopTextSystem.typographic_bounds(font, glyph)
    }

    fn advance(&self, font: FontId, glyph: GlyphId) -> Result<Size<f32>> {
        let factor = match font {
            Self::CODE_FONT_ID => 1200.0,
            Self::BOLD_FONT_ID => 800.0,
            _ => 500.0,
        };
        Ok(size(factor * glyph.0.max(1) as f32, 0.0))
    }

    fn glyph_for_char(&self, font: FontId, ch: char) -> Option<GlyphId> {
        NoopTextSystem.glyph_for_char(font, ch)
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
        self.shaped_lines.lock().unwrap().push(text.to_owned());
        let metrics = self.font_metrics(Self::UI_FONT_ID);
        let mut position = px(0.);
        let mut shaped_runs = Vec::new();
        let mut offset = 0;

        let effective_runs: Vec<FontRun> = if runs.is_empty() && !text.is_empty() {
            vec![FontRun {
                len: text.len(),
                font_id: Self::UI_FONT_ID,
            }]
        } else {
            runs.to_vec()
        };

        for run in effective_runs {
            let end = (offset + run.len).min(text.len());
            if end <= offset {
                continue;
            }
            let slice = &text[offset..end];
            let mut glyphs = Vec::new();
            for (rel, ch) in slice.char_indices() {
                let id = self.glyph_for_char(run.font_id, ch).unwrap_or(GlyphId(1));
                glyphs.push(ShapedGlyph {
                    id,
                    position: point(position, px(0.)),
                    index: offset + rel,
                    is_emoji: ch.len_utf16() == 2,
                });
                position += Self::char_advance(run.font_id, font_size, ch);
            }
            if !glyphs.is_empty() {
                shaped_runs.push(ShapedRun {
                    font_id: run.font_id,
                    glyphs: gpui::ShapedGlyphs::from_vec(glyphs),
                });
            }
            offset = end;
        }

        LineLayout {
            font_size,
            width: position,
            ascent: font_size * (metrics.ascent / metrics.units_per_em as f32),
            descent: font_size * (metrics.descent / metrics.units_per_em as f32),
            runs: shaped_runs,
            len: text.len(),
        }
    }

    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font, size)
    }
}

struct Host<F> {
    content: F,
    before: FocusHandle,
    after: FocusHandle,
    width: Rc<Cell<Pixels>>,
    height: Rc<Cell<Option<Pixels>>>,
}

impl<F: Fn(&mut Window, &mut gpui::App) -> AnyElement + 'static> Render for Host<F> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        yard_ui::v_flex()
            .size_full()
            .items_start()
            .gap_3()
            .p_4()
            .key_context("RichTextTestHost")
            .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
            .child(div().id("rt-before").track_focus(&self.before).h(px(20.)))
            .child(
                div()
                    .w(self.width.get())
                    .when_some(self.height.get(), |el, height| {
                        el.h(height)
                            .flex()
                            .flex_row()
                            .items_stretch()
                            .overflow_hidden()
                    })
                    .debug_selector(|| "rt-container".into())
                    .child((self.content)(window, cx)),
            )
            .child(div().id("rt-after").track_focus(&self.after).h(px(20.)))
    }
}

pub struct Fixture {
    pub visual: VisualTestContext,
    pub before: FocusHandle,
    pub after: FocusHandle,
    width: Rc<Cell<Pixels>>,
    height: Rc<Cell<Option<Pixels>>>,
}

impl Fixture {
    pub fn open(
        cx: &mut TestAppContext,
        width: f32,
        content: impl Fn(&mut Window, &mut gpui::App) -> AnyElement + 'static,
    ) -> Self {
        Self::open_with_window(cx, size(px(width.max(480.)), px(400.)), px(width), content)
    }

    pub fn open_with_window(
        cx: &mut TestAppContext,
        window_size: Size<Pixels>,
        content_width: Pixels,
        content: impl Fn(&mut Window, &mut gpui::App) -> AnyElement + 'static,
    ) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            cx.bind_keys([
                KeyBinding::new("tab", NextStop, Some("RichTextTestHost")),
                KeyBinding::new("shift-tab", PreviousStop, Some("RichTextTestHost")),
            ]);
        });
        Self::open_already_initialized(cx, window_size, content_width, content)
    }

    pub fn open_already_initialized(
        cx: &mut TestAppContext,
        window_size: Size<Pixels>,
        content_width: Pixels,
        content: impl Fn(&mut Window, &mut gpui::App) -> AnyElement + 'static,
    ) -> Self {
        let width = Rc::new(Cell::new(content_width));
        let height = Rc::new(Cell::new(None));
        let host_width = width.clone();
        let host_height = height.clone();
        let window = cx.open_window(window_size, |_, cx| Host {
            content,
            before: cx.focus_handle().tab_stop(true),
            after: cx.focus_handle().tab_stop(true),
            width: host_width,
            height: host_height,
        });
        let (before, after) = window
            .read_with(cx, |host, _| (host.before.clone(), host.after.clone()))
            .unwrap();
        let mut fixture = Self {
            visual: VisualTestContext::from_window(window.into(), cx),
            before,
            after,
            width,
            height,
        };
        fixture.visual.update(|window, cx| {
            window.activate_window();
            window.focus(&fixture.before, cx);
        });
        fixture.draw();
        fixture
    }

    pub fn set_width(&mut self, width: Pixels) {
        self.width.set(width);
        self.draw();
    }

    pub fn set_height(&mut self, height: Option<Pixels>) {
        self.height.set(height);
        self.draw();
    }

    pub fn draw(&mut self) {
        self.visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.visual.run_until_parked();
    }

    pub fn key(&mut self, key: &str) {
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .expect("valid keystroke")
            .with_simulated_ime();
        self.visual
            .update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
        self.visual.simulate_event(KeyUpEvent { keystroke });
        self.draw();
    }

    pub fn focused(&mut self) -> Option<FocusHandle> {
        self.visual.update(|window, cx| window.focused(cx))
    }

    pub fn bounds(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("expected debug selector `{selector}` to be painted"))
    }

    pub fn click(&mut self, selector: &'static str) {
        let at = self.bounds(selector).center();
        self.click_at(at);
    }

    pub fn click_at(&mut self, at: Point<Pixels>) {
        self.visual.simulate_click(at, Modifiers::default());
        self.draw();
    }

    pub fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.visual
            .simulate_mouse_move(from, None, Modifiers::default());
        self.visual
            .simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        self.visual
            .simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
        self.visual
            .simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        self.draw();
    }

    pub fn ring_visible_on(&mut self, selector: &'static str) -> bool {
        let bounds = self.bounds(selector).dilate(px(4.));
        self.visual.update(|window, cx| {
            let color = yard_ui::palette(cx).border_focused;
            let scale = window.scale_factor();
            window.painted_quads().iter().any(|quad| {
                quad.border_color == color
                    && (quad.border_widths.top.as_f32() > 0.
                        || quad.border_widths.right.as_f32() > 0.
                        || quad.border_widths.bottom.as_f32() > 0.
                        || quad.border_widths.left.as_f32() > 0.)
                    && bounds.contains(&quad.bounds.origin.map(|v| px(v.as_f32() / scale)))
                    && bounds.contains(&quad.bounds.bottom_right().map(|v| px(v.as_f32() / scale)))
            })
        })
    }

    pub fn set_scale(&mut self, density: &str, font_size: f32) {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "yard-rich-text-{}-{}.json",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        let settings = serde_json::json!({
            "theme": { "ui_density": density, "ui_font_size": font_size, "mode": "dark" }
        });
        std::fs::write(&path, settings.to_string()).unwrap();
        self.visual.update(|window, cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, path.clone());
            yard_ui::apply_theme_setting(cx);
            assert_eq!(yard_ui::ui_font_size(cx), px(font_size));
            window.set_rem_size(px(font_size));
        });
        let _ = std::fs::remove_file(&path);
        self.draw();
    }
}

/// The node `id` of a static `RichText` tree.
pub fn a11y_node(update: &TreeUpdate, id: NodeId) -> &Node {
    &update
        .nodes
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .expect("the node is in the tree update")
        .1
}

/// The text a static `RichText` exposes to accessibility, read from its tree.
/// A `Label` root holds it as its value. A `Group` root holds it in its
/// children, in order: the value of each `Label` and the name of each `Link`.
pub fn accessible_text(update: &TreeUpdate) -> String {
    let root = a11y_node(update, update.tree.as_ref().expect("tree root").root);
    if root.role() == Role::Label {
        return root.value().unwrap_or_default().to_owned();
    }
    root.children()
        .iter()
        .map(|id| {
            let child = a11y_node(update, *id);
            match child.role() {
                Role::Label => child.value(),
                Role::Link => child.label(),
                role => panic!("a static RichText group holds labels and links, not {role:?}"),
            }
            .unwrap_or_default()
        })
        .collect()
}
