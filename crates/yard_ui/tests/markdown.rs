//! Acceptance tests for `#86 markdown` (`yard_ui::Markdown`), covering contract
//! sections 1–5 (drawing, raw HTML, bare URLs, options, height, streaming append
//! work and tail states, cross-block selection and copy, context menu, links,
//! code copy button, and UI design tokens/scaling).

#![cfg(feature = "dev")]

#[path = "support/forced_colors.rs"]
mod scene_support;

use gpui::{
    AppContext, Background, Bounds, ClipboardItem, Context, DevicePixels, Entity, FocusHandle,
    Focusable, Font, FontId, FontMetrics, FontRun, FontStyle, FontWeight, GlyphId, Hsla,
    InteractiveElement, IntoElement, KeyBinding, KeyUpEvent, Keystroke, LineLayout, Modifiers,
    MouseButton, MouseDownEvent, MouseUpEvent, NoopTextSystem, ParentElement, Pixels,
    PlatformTextSystem, Point, Render, RenderGlyphParams, Result, ScrollDelta, ScrollEvent, Size,
    StatefulInteractiveElement, Styled, TestAppContext, TextRenderingMode, TouchPhase,
    VisualTestContext, Window, accesskit::Role, div, point, px, size,
};
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use theme::ActiveTheme;
use yard_ui::{Card, CardScroll, Markdown, Menu, Space, TextColor, bind_rich_text_keys, v_flex};

#[cfg(target_os = "macos")]
const PRIMARY: &str = "cmd";
#[cfg(not(target_os = "macos"))]
const PRIMARY: &str = "ctrl";

const TOOLTIP_DELAY: Duration = Duration::from_millis(600);

const MENU_ROW_SELECTORS: [&str; 16] = [
    "menu-row-0",
    "menu-row-1",
    "menu-row-2",
    "menu-row-3",
    "menu-row-4",
    "menu-row-5",
    "menu-row-6",
    "menu-row-7",
    "menu-row-8",
    "menu-row-9",
    "menu-row-10",
    "menu-row-11",
    "menu-row-12",
    "menu-row-13",
    "menu-row-14",
    "menu-row-15",
];

type StringLog = Rc<RefCell<Vec<String>>>;
type ClickCounter = Rc<Cell<u32>>;
type SharedMarkdownSlot = Rc<RefCell<Option<Entity<Markdown>>>>;
type SharedScrollCardSlot = Rc<RefCell<Option<Entity<ScrollMarkdownCard>>>>;

gpui::actions!(markdown_tests, [NextStop, PreviousStop]);

struct AppInitialized;
impl gpui::Global for AppInitialized {}

fn init_app(cx: &mut TestAppContext) {
    cx.update(|cx| {
        if !cx.has_global::<AppInitialized>() {
            cx.set_global(AppInitialized);
            yard_settings::init(cx);
            yard_i18n::init(cx);
            yard_ui::init(cx);
            yard_ui::register_text_menu_provider(cx);
            bind_rich_text_keys(cx);
            cx.bind_keys([
                KeyBinding::new("tab", NextStop, Some("MarkdownTestHost")),
                KeyBinding::new("shift-tab", PreviousStop, Some("MarkdownTestHost")),
            ]);
        }
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    });
}

/// Pumps only frames GPUI scheduled itself (executor tasks and `on_next_frame`
/// callbacks). Never calls `window.refresh()` or `window.draw(cx)`.
fn settle_scheduled(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..16 {
        let ran = visual.update(|window, cx| window.simulate_next_frame(cx));
        visual.run_until_parked();
        if ran == 0 {
            break;
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct RecordedRun {
    text: String,
    font: Font,
}

#[derive(Clone, Debug, PartialEq)]
struct RecordedLine {
    text: String,
    font_size: Pixels,
    width: Pixels,
    runs: Vec<RecordedRun>,
}

/// A `PlatformTextSystem` that assigns a distinct `FontId` per `Font` so GPUI
/// preserves font family/weight/style run boundaries, recording every shaped
/// line and its resolved runs while delegating metrics to `NoopTextSystem`.
#[derive(Default)]
struct MarkdownTextRecorder {
    fonts: Mutex<Vec<Font>>,
    lines: Mutex<Vec<RecordedLine>>,
}

impl MarkdownTextRecorder {
    fn clear(&self) {
        self.lines.lock().unwrap().clear();
    }

    fn snapshot(&self) -> Vec<RecordedLine> {
        self.lines.lock().unwrap().clone()
    }
}

impl PlatformTextSystem for MarkdownTextRecorder {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        vec!["IBM Plex Sans".into(), "Lilex".into()]
    }

    fn font_id(&self, font: &Font) -> Result<FontId> {
        let mut fonts = self.fonts.lock().unwrap();
        if let Some(index) = fonts.iter().position(|existing| existing == font) {
            return Ok(FontId(index + 1));
        }
        fonts.push(font.clone());
        Ok(FontId(fonts.len()))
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
        let layout = NoopTextSystem.layout_line(text, font_size, runs);
        let fonts = self.fonts.lock().unwrap();
        let mut offset = 0usize;
        let mut recorded_runs = Vec::with_capacity(runs.len());
        for run in runs {
            let end = (offset + run.len).min(text.len());
            if end > offset && text.is_char_boundary(offset) && text.is_char_boundary(end) {
                let font = fonts
                    .get(run.font_id.0.saturating_sub(1))
                    .cloned()
                    .unwrap_or_default();
                recorded_runs.push(RecordedRun {
                    text: text[offset..end].to_owned(),
                    font,
                });
            }
            offset = end;
        }
        drop(fonts);
        self.lines.lock().unwrap().push(RecordedLine {
            text: text.to_owned(),
            font_size,
            width: layout.width,
            runs: recorded_runs,
        });
        layout
    }

    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font, size)
    }
}

struct Host {
    root: FocusHandle,
    before: FocusHandle,
    after: FocusHandle,
    outside: FocusHandle,
    outside_clicks: ClickCounter,
    markdown: Entity<Markdown>,
    width: Pixels,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let outside = self.outside.clone();
        let clicks = self.outside_clicks.clone();
        v_flex()
            .size_full()
            .relative()
            .items_start()
            .gap_3()
            .p_4()
            .key_context("MarkdownTestHost")
            .track_focus(&self.root)
            .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
            .child(div().id("md-before").track_focus(&self.before).h(px(16.)))
            .child(
                div()
                    .w(self.width)
                    .debug_selector(|| "md-container".into())
                    .child(self.markdown.clone()),
            )
            .child(div().id("md-after").track_focus(&self.after).h(px(16.)))
            .child(
                div()
                    .absolute()
                    .bottom(px(8.))
                    .right(px(8.))
                    .w(px(80.))
                    .h(px(24.))
                    .id("md-outside")
                    .debug_selector(|| "md-outside".into())
                    .track_focus(&outside)
                    .on_click(move |_, window, cx| {
                        outside.focus(window, cx);
                        clicks.set(clicks.get() + 1);
                    })
                    .child("Outside"),
            )
            .child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

#[derive(Debug, PartialEq, Eq)]
struct MenuItemRow {
    index: usize,
    label: String,
    enabled: bool,
}

struct MarkdownFixture {
    visual: VisualTestContext,
    host: Entity<Host>,
    markdown: Entity<Markdown>,
    before: FocusHandle,
    after: FocusHandle,
    outside_clicks: ClickCounter,
}

impl MarkdownFixture {
    fn open(
        cx: &mut TestAppContext,
        width: f32,
        build: impl FnOnce(&mut Window, &mut Context<Markdown>) -> Markdown,
    ) -> Self {
        Self::open_sized(cx, size(px(width.max(720.)), px(900.)), width, build)
    }

    fn open_sized(
        cx: &mut TestAppContext,
        window_size: Size<Pixels>,
        width: f32,
        build: impl FnOnce(&mut Window, &mut Context<Markdown>) -> Markdown,
    ) -> Self {
        init_app(cx);
        let outside_clicks: ClickCounter = Rc::new(Cell::new(0));
        let host_clicks = outside_clicks.clone();
        let window = cx.open_window(window_size, move |window, cx| Host {
            root: cx.focus_handle(),
            before: cx.focus_handle().tab_stop(true),
            after: cx.focus_handle().tab_stop(true),
            outside: cx.focus_handle().tab_stop(true),
            outside_clicks: host_clicks,
            markdown: cx.new(|cx| build(window, cx)),
            width: px(width),
        });
        let host = window.root(cx).expect("markdown host root");
        let (markdown, before, after) = host.read_with(cx, |host, _| {
            (
                host.markdown.clone(),
                host.before.clone(),
                host.after.clone(),
            )
        });
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, _| window.activate_window());
        settle_scheduled(&mut visual);
        Self {
            visual,
            host,
            markdown,
            before,
            after,
            outside_clicks,
        }
    }

    fn open_text(cx: &mut TestAppContext, width: f32, text: &str) -> Self {
        let owned = text.to_owned();
        Self::open(cx, width, move |window, cx| {
            Markdown::new(owned.as_str(), window, cx).label("Document")
        })
    }

    fn settle(&mut self) {
        settle_scheduled(&mut self.visual);
    }

    fn set_width(&mut self, width: f32) {
        self.host.update(&mut self.visual, |host, cx| {
            host.width = px(width);
            cx.notify();
        });
        self.settle();
    }

    fn read<T>(&self, f: impl FnOnce(&Markdown) -> T) -> T {
        self.markdown.read_with(&self.visual, |md, _| f(md))
    }

    fn update<T>(
        &mut self,
        f: impl FnOnce(&mut Markdown, &mut Window, &mut Context<Markdown>) -> T,
    ) -> T {
        let result = self
            .visual
            .update(|window, cx| self.markdown.update(cx, |md, cx| f(md, window, cx)));
        self.settle();
        result
    }

    fn text(&self) -> String {
        self.read(|md| md.text().to_owned())
    }

    fn plain_text(&self) -> String {
        self.read(|md| md.plain_text().to_owned())
    }

    fn set_text(&mut self, text: &str) {
        self.update(|md, _, cx| md.set_text(text, cx));
    }

    fn append(&mut self, chunk: &str) {
        self.update(|md, _, cx| md.append(chunk, cx));
    }

    fn blocks_laid_out(&self) -> usize {
        self.read(Markdown::blocks_laid_out)
    }

    fn focus_markdown(&mut self) {
        let focus = self.visual.read(|cx| self.markdown.focus_handle(cx));
        self.visual.update(|window, cx| focus.focus(window, cx));
        self.settle();
    }

    fn focus_before(&mut self) {
        let before = self.before.clone();
        self.visual.update(|window, cx| before.focus(window, cx));
        self.settle();
    }

    fn focused(&mut self) -> Option<FocusHandle> {
        self.visual.update(|window, cx| window.focused(cx))
    }

    fn bounds(&mut self, selector: &str) -> Bounds<Pixels> {
        let key: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.visual
            .debug_bounds(key)
            .unwrap_or_else(|| panic!("expected debug selector `{selector}` to be drawn"))
    }

    fn maybe_bounds(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        let key: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.visual.debug_bounds(key)
    }

    fn key(&mut self, key: &str) {
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .unwrap_or_else(|err| panic!("invalid keystroke {key:?}: {err}"))
            .with_simulated_ime();
        self.visual
            .update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
        self.visual.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }

    fn shortcut(&mut self, key: &str) {
        self.key(&format!("{PRIMARY}-{key}"));
    }

    fn move_mouse(&mut self, at: Point<Pixels>) {
        self.visual
            .simulate_mouse_move(at, None, Modifiers::default());
        self.settle();
    }

    fn click_at(&mut self, at: Point<Pixels>) {
        self.visual
            .simulate_mouse_move(at, None, Modifiers::default());
        self.visual
            .simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        self.visual
            .simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        self.settle();
    }

    fn click(&mut self, selector: &str) {
        let at = self.bounds(selector).center();
        self.click_at(at);
    }

    fn shift_click_at(&mut self, at: Point<Pixels>) {
        self.visual
            .simulate_mouse_move(at, None, Modifiers::shift());
        self.visual
            .simulate_mouse_down(at, MouseButton::Left, Modifiers::shift());
        self.visual
            .simulate_mouse_up(at, MouseButton::Left, Modifiers::shift());
        self.settle();
    }

    fn multi_click_at(&mut self, at: Point<Pixels>, click_count: usize) {
        self.visual
            .simulate_mouse_move(at, None, Modifiers::default());
        self.visual.simulate_event(MouseDownEvent {
            position: at,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count,
            first_mouse: false,
        });
        self.visual.simulate_event(MouseUpEvent {
            position: at,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count,
        });
        self.settle();
    }

    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.visual
            .simulate_mouse_move(from, None, Modifiers::default());
        self.visual
            .simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        self.visual
            .simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
        self.visual
            .simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        self.settle();
    }

    fn right_click_at(&mut self, at: Point<Pixels>) {
        self.visual
            .simulate_mouse_move(at, None, Modifiers::default());
        self.visual
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        self.visual
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        self.settle();
    }

    fn scroll_at(&mut self, at: Point<Pixels>, delta_x: f32, delta_y: f32) {
        self.visual.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(delta_x), px(delta_y))),
            touch_phase: TouchPhase::Moved,
            ..ScrollEvent::default()
        });
        self.settle();
    }

    fn clipboard(&self) -> Option<String> {
        self.visual
            .read_from_clipboard()
            .and_then(|item| item.text())
    }

    fn write_clipboard(&self, text: &str) {
        self.visual
            .write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
    }

    fn copy_selected(&mut self) -> Option<String> {
        self.write_clipboard("__SENTINEL_EMPTY__");
        self.shortcut("c");
        self.clipboard()
            .filter(|value| value != "__SENTINEL_EMPTY__")
    }

    fn menu_items(&mut self) -> Vec<MenuItemRow> {
        let (_, root, rows) = self
            .visual
            .update(|window, cx| Menu::a11y_nodes(window, cx))
            .expect("expected a context menu to be open");
        assert_eq!(root.role(), Role::Menu);
        let mut items = Vec::new();
        for (index, (_, node)) in rows.into_iter().enumerate() {
            match node.role() {
                Role::Splitter => continue,
                Role::MenuItem => items.push(MenuItemRow {
                    index,
                    label: node.label().expect("menu item has a label").to_owned(),
                    enabled: !node.is_disabled(),
                }),
                other => panic!("unexpected menu row role {other:?} at index {index}"),
            }
        }
        items
    }

    fn assert_menu_closed(&mut self) {
        assert!(
            self.visual.debug_bounds("menu-surface").is_none(),
            "expected menu surface to be closed"
        );
        assert!(
            self.visual
                .update(|window, cx| Menu::a11y_nodes(window, cx))
                .is_none(),
            "expected Menu::a11y_nodes to be None"
        );
    }

    fn click_menu_item(&mut self, label: &str) {
        let items = self.menu_items();
        let row = items
            .iter()
            .find(|item| item.label == label)
            .unwrap_or_else(|| panic!("menu item {label:?} not found in {items:?}"));
        self.click(MENU_ROW_SELECTORS[row.index]);
    }
}

struct ThemeFixture(PathBuf);

impl ThemeFixture {
    fn apply(
        visual: &mut VisualTestContext,
        host: &Entity<Host>,
        density: &str,
        font: f32,
    ) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "yard-markdown-scale-{}-{}.json",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        let settings = serde_json::json!({
            "theme": { "ui_density": density, "ui_font_size": font, "mode": "dark" }
        });
        std::fs::write(&path, settings.to_string()).unwrap();
        visual.update(|window, cx| {
            yard_settings::load(cx, path.clone());
            yard_ui::apply_theme_setting(cx);
            let font_size = yard_ui::ui_font_size(cx);
            assert_eq!(font_size, px(font));
            window.set_rem_size(font_size);
            host.update(cx, |_, cx| cx.notify());
        });
        settle_scheduled(visual);
        Self(path)
    }
}

impl Drop for ThemeFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn find_run<'a>(lines: &'a [RecordedLine], needle: &str) -> (&'a RecordedLine, &'a RecordedRun) {
    for line in lines {
        for run in &line.runs {
            if run.text.contains(needle) {
                return (line, run);
            }
        }
    }
    panic!("missing shaped run containing {needle:?} in {lines:#?}");
}

fn find_line<'a>(lines: &'a [RecordedLine], needle: &str) -> &'a RecordedLine {
    lines
        .iter()
        .find(|line| line.text.contains(needle))
        .unwrap_or_else(|| panic!("missing shaped line containing {needle:?} in {lines:#?}"))
}

fn open_with_recorder(
    cx: &TestAppContext,
    width: f32,
    text: &str,
) -> (MarkdownFixture, Arc<MarkdownTextRecorder>) {
    let recorder = Arc::new(MarkdownTextRecorder::default());
    let mut app =
        TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, recorder.clone());
    let fixture = MarkdownFixture::open_text(&mut app, width, text);
    (fixture, recorder)
}

fn open_markdown_scene(
    mode: &str,
    width: f32,
    markdown: &str,
) -> (scene_support::SceneHarness, scene_support::SceneSnapshot) {
    let source = markdown.to_owned();
    let slot: SharedMarkdownSlot = Rc::default();
    let mut harness = scene_support::SceneHarness::open(
        mode,
        size(px(width.max(640.)), px(900.)),
        move |bounds, window, cx| {
            let md = slot
                .borrow_mut()
                .get_or_insert_with(|| {
                    cx.new(|cx| Markdown::new(source.as_str(), window, cx).label("Scene doc"))
                })
                .clone();
            scene_support::probe_box(bounds, "scene-md", div().w(px(width)).child(md))
                .into_any_element()
        },
    );
    let scene = harness.draw();
    (harness, scene)
}

fn has_quad_with_fill(
    scene: &scene_support::SceneSnapshot,
    region: Bounds<Pixels>,
    color: Hsla,
) -> bool {
    let expected = scene_support::hsla_bytes(color);
    scene
        .fills_in(region)
        .into_iter()
        .any(|fill| scene_support::hsla_bytes(fill) == expected)
}

fn has_quad_with_border(
    scene: &scene_support::SceneSnapshot,
    region: Bounds<Pixels>,
    color: Hsla,
) -> bool {
    let expected = scene_support::hsla_bytes(color);
    scene
        .border_quads_in(region)
        .into_iter()
        .any(|quad| scene_support::hsla_bytes(quad.border_color) == expected)
}

fn has_glyph_color(scene: &scene_support::SceneSnapshot, needle: &str, color: Hsla) -> bool {
    let expected = scene_support::hsla_bytes(color);
    scene.glyphs.iter().any(|glyph| {
        glyph.text.contains(needle) && scene_support::hsla_bytes(glyph.color) == expected
    })
}

// =========================================================================
// 1. Drawing: every row of contract section 2
// =========================================================================

#[gpui::test]
fn drawing_paragraphs_inline_spans_and_hard_line_breaks(cx: &mut TestAppContext) {
    let source = "Plain *italic_tok* **bold_tok** ***both_tok*** ~~strike_tok~~ `code_tok` [link_tok](https://example.com/inline).\n\nSecond paragraph line one  \nSecond paragraph line two.";
    // 64 chars * 8.4 px/char in NoopTextSystem = 537.6 px, so block 0 stays single-line at 640 px.
    let (mut fixture, recorder) = open_with_recorder(cx, 640., source);
    let lines = recorder.snapshot();

    let (ui_font, code_font, block_gap) = fixture.visual.update(|window, cx| {
        (
            yard_ui::ui_font(cx),
            yard_ui::code_font(cx),
            Space::S8.px(window, cx),
        )
    });

    let (plain_line, plain_run) = find_run(&lines, "Plain");
    assert_eq!(plain_run.font.family, ui_font.family);
    assert_eq!(plain_run.font.weight, FontWeight::NORMAL);
    assert_eq!(plain_run.font.style, FontStyle::Normal);
    assert!(
        (f32::from(plain_line.font_size) - 14.0).abs() <= 0.5,
        "body text must be 14 px at default 16 px rem, got {:?}",
        plain_line.font_size
    );

    let (_, italic_run) = find_run(&lines, "italic_tok");
    assert_eq!(italic_run.font.style, FontStyle::Italic);
    assert_eq!(italic_run.font.weight, FontWeight::NORMAL);

    let (_, bold_run) = find_run(&lines, "bold_tok");
    assert_eq!(bold_run.font.weight, FontWeight::BOLD);
    assert_eq!(bold_run.font.style, FontStyle::Normal);

    let (_, both_run) = find_run(&lines, "both_tok");
    assert_eq!(both_run.font.weight, FontWeight::BOLD);
    assert_eq!(both_run.font.style, FontStyle::Italic);

    let (_, code_run) = find_run(&lines, "code_tok");
    assert_eq!(
        code_run.font.family, code_font.family,
        "inline code must use the bundled code font (Lilex)"
    );

    // Hard line break keeps both lines in the same top-level block (block 1; no block 2).
    let b0 = fixture.bounds("markdown-block-0");
    let b1 = fixture.bounds("markdown-block-1");
    assert!(
        fixture.maybe_bounds("markdown-block-2").is_none(),
        "hard line break must stay in the same block"
    );
    let gap = b1.top() - b0.bottom();
    assert!(
        (gap - block_gap).abs() <= px(1.5),
        "expected ~{block_gap:?} between paragraphs, got {gap:?}"
    );
    assert!(
        b1.size.height > b0.size.height * 1.4,
        "hard line break must make block 1 taller than single-line block 0: b0={b0:?}, b1={b1:?}"
    );
    assert_eq!(
        fixture.plain_text(),
        "Plain italic_tok bold_tok both_tok strike_tok code_tok link_tok.\n\nSecond paragraph line one\nSecond paragraph line two."
    );

    // Verify link color uses text_accent and inline code draws its quiet chip in SceneHarness.
    let (mut harness, scene) = open_markdown_scene("dark", 520., source);
    let (accent, chip_bg) = harness.update_window(|_, cx| {
        (
            TextColor::Accent.hsla(cx),
            cx.theme().colors().element_background,
        )
    });
    assert!(
        has_glyph_color(&scene, "link_tok", accent),
        "inline link glyphs must use text_accent"
    );
    let root_bounds = *harness.bounds.borrow().get("scene-md").unwrap();
    assert!(
        has_quad_with_fill(&scene, root_bounds, chip_bg)
            || fixture.visual.update(|window, cx| {
                let expected = Background::from(cx.theme().colors().element_background);
                window
                    .painted_quads()
                    .iter()
                    .any(|q| q.background == expected)
            }),
        "inline code span must paint a quiet chip background from element_background"
    );
}

#[gpui::test]
fn drawing_headings_levels_1_through_6_sizes_weights_and_h6_muted(cx: &mut TestAppContext) {
    let source = "\
# HeadingOne

## HeadingTwo

### HeadingThree

#### HeadingFour

##### HeadingFive

###### HeadingSix

BodyParagraph";
    let (_fixture, recorder) = open_with_recorder(cx, 560., source);
    let lines = recorder.snapshot();

    let h1 = find_line(&lines, "HeadingOne");
    let h2 = find_line(&lines, "HeadingTwo");
    let h3 = find_line(&lines, "HeadingThree");
    let h4 = find_line(&lines, "HeadingFour");
    let (h5_line, h5_run) = find_run(&lines, "HeadingFive");
    let (h6_line, h6_run) = find_run(&lines, "HeadingSix");
    let body = find_line(&lines, "BodyParagraph");

    assert!(
        h1.font_size > h2.font_size
            && h2.font_size > h3.font_size
            && h3.font_size > h4.font_size
            && h4.font_size >= h5_line.font_size,
        "heading sizes must decrease from H1 to H5: H1={:?}, H2={:?}, H3={:?}, H4={:?}, H5={:?}",
        h1.font_size,
        h2.font_size,
        h3.font_size,
        h4.font_size,
        h5_line.font_size,
    );
    assert!(
        (h5_line.font_size - body.font_size).abs() <= px(0.5),
        "H5 must be body size ({:?}), got {:?}",
        body.font_size,
        h5_line.font_size,
    );
    assert!(
        (h6_line.font_size - body.font_size).abs() <= px(0.5),
        "H6 must be body size ({:?}), got {:?}",
        body.font_size,
        h6_line.font_size,
    );
    assert!(
        h5_run.font.weight >= FontWeight::SEMIBOLD,
        "H5 must be bold, got {:?}",
        h5_run.font.weight
    );
    assert!(
        h6_run.font.weight >= FontWeight::SEMIBOLD,
        "H6 must be bold, got {:?}",
        h6_run.font.weight
    );

    // H6 text color is text_muted in both dark and light appearances.
    for mode in ["dark", "light"] {
        let (mut harness, scene) = open_markdown_scene(mode, 560., source);
        let (muted, default_text) =
            harness.update_window(|_, cx| (TextColor::Muted.hsla(cx), TextColor::Default.hsla(cx)));
        assert!(
            has_glyph_color(&scene, "HeadingSix", muted),
            "{mode}: H6 must use text_muted"
        );
        assert!(
            has_glyph_color(&scene, "HeadingFive", default_text),
            "{mode}: H5 must use default text color"
        );
    }
}

#[gpui::test]
fn drawing_nested_lists_markers_start_number_and_no_markers_copied(cx: &mut TestAppContext) {
    let source = "\
- Outer item
  - Middle item
    - Inner item

5. Fifth item
6. Sixth item";
    let (mut fixture, recorder) = open_with_recorder(cx, 520., source);
    let lines = recorder.snapshot();

    // Unordered depth markers (•, ◦, ▪) and ordered start number (5., 6.) are drawn.
    for marker in ["•", "◦", "▪", "5.", "6."] {
        assert!(
            lines.iter().any(|line| line.text.contains(marker)),
            "expected list marker {marker:?} in shaped lines: {lines:#?}"
        );
    }

    // Nested items indent further to the right; markers sit in a column of their own.
    let item0 = fixture.bounds("markdown-list-item-0");
    let item1 = fixture.bounds("markdown-list-item-1");
    let item2 = fixture.bounds("markdown-list-item-2");
    let marker0 = fixture.bounds("markdown-list-marker-0");
    assert!(
        item1.left() > item0.left() + px(8.),
        "depth-1 list item must indent past depth-0: item0={item0:?}, item1={item1:?}"
    );
    assert!(
        item2.left() > item1.left() + px(8.),
        "depth-2 list item must indent past depth-1: item1={item1:?}, item2={item2:?}"
    );
    assert!(
        marker0.left() <= item0.left() + px(2.) && marker0.right() < item0.right(),
        "marker must sit in a column at the start of its item: marker0={marker0:?}, item0={item0:?}"
    );

    // Markers are never included in plain_text or Copy.
    let expected = "Outer item\nMiddle item\nInner item\n\nFifth item\nSixth item";
    assert_eq!(fixture.plain_text(), expected);
    fixture.focus_markdown();
    fixture.shortcut("a");
    assert_eq!(fixture.copy_selected().as_deref(), Some(expected));
}

#[gpui::test]
fn drawing_task_list_checkboxes_checked_unchecked_and_read_only(cx: &mut TestAppContext) {
    let source = "- [x] Done task\n- [ ] Open task";
    let mut fixture = MarkdownFixture::open_text(cx, 480., source);

    let task0 = fixture.bounds("markdown-task-0");
    let task1 = fixture.bounds("markdown-task-1");
    let item0 = fixture.bounds("markdown-list-item-0");
    let item1 = fixture.bounds("markdown-list-item-1");
    assert!(
        task0.left() < item0.center().x && task1.left() < item1.center().x,
        "task checkboxes must sit in the marker column: task0={task0:?}, task1={task1:?}"
    );

    // Enable production a11y to confirm initial checked states and that clicking never toggles.
    fixture.visual.update(yard_ui::debug_enable_production_a11y);
    fixture.settle();
    let before_toggled = |f: &mut MarkdownFixture| -> Vec<Option<gpui::accesskit::Toggled>> {
        let updates = f.visual.update(yard_ui::debug_take_production_a11y_updates);
        let latest = updates.last().expect("a11y update recorded");
        latest
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::CheckBox)
            .map(|(_, node)| {
                assert!(
                    node.is_read_only(),
                    "task list checkbox must be read-only: {node:?}"
                );
                node.toggled()
            })
            .collect()
    };
    let initial_states = before_toggled(&mut fixture);
    assert_eq!(
        initial_states,
        vec![
            Some(gpui::accesskit::Toggled::True),
            Some(gpui::accesskit::Toggled::False)
        ]
    );

    // Click both checkboxes: they are read-only and must not toggle or mutate source/plain text.
    fixture.click("markdown-task-0");
    fixture.click("markdown-task-1");
    assert_eq!(fixture.text(), source);
    assert_eq!(fixture.plain_text(), "Done task\nOpen task");
    let after_states = {
        let snap = fixture
            .visual
            .update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
        snap.nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::CheckBox)
            .map(|(_, node)| node.toggled())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        after_states, initial_states,
        "clicking read-only task checkboxes must not change their toggled state"
    );
}

#[gpui::test]
fn drawing_nested_blockquote_bar_inset_and_muted_text(cx: &mut TestAppContext) {
    let source = "> OuterQuoteText\n>\n> > InnerQuoteText";
    let mut fixture = MarkdownFixture::open_text(cx, 480., source);

    let outer = fixture.bounds("markdown-quote-0");
    let inner = fixture.bounds("markdown-quote-1");
    assert!(
        inner.left() > outer.left() + px(8.),
        "nested blockquote must be inset inside outer quote: outer={outer:?}, inner={inner:?}"
    );
    assert!(
        inner.top() > outer.top(),
        "nested blockquote sits below outer quote line: outer={outer:?}, inner={inner:?}"
    );

    for mode in ["dark", "light"] {
        let (mut harness, scene) = open_markdown_scene(mode, 480., source);
        let (border_color, muted_color) =
            harness.update_window(|_, cx| (cx.theme().colors().border, TextColor::Muted.hsla(cx)));
        let root = *harness.bounds.borrow().get("scene-md").unwrap();
        let has_left_bar = has_quad_with_border(&scene, root, border_color)
            || has_quad_with_fill(&scene, root, border_color);
        assert!(
            has_left_bar,
            "{mode}: blockquote must draw its left bar in the `border` theme token"
        );
        assert!(
            has_glyph_color(&scene, "OuterQuoteText", muted_color),
            "{mode}: outer blockquote text must use `text_muted`"
        );
        assert!(
            has_glyph_color(&scene, "InnerQuoteText", muted_color),
            "{mode}: inner blockquote text must use `text_muted`"
        );
    }
}

#[gpui::test]
fn drawing_code_block_font_unwrapped_scroll_language_and_copy_button(cx: &mut TestAppContext) {
    let long_code = "let very_long_identifier_for_horizontal_scroll = [100, 200, 300, 400, 500, 600, 700, 800, 900];";
    let source = format!(
        "```rust\n{long_code}\nlet second = 2;\n```\n\n```\nplain_fenced_code\n```\n\n    indented_code_block"
    );
    let (mut fixture, recorder) = open_with_recorder(cx, 260., &source);
    let lines = recorder.snapshot();
    let code_font = fixture.visual.read(yard_ui::code_font);

    // Code blocks use Lilex and keep long lines unwrapped.
    let (_, code0_run) = find_run(&lines, "very_long_identifier");
    assert_eq!(
        code0_run.font.family, code_font.family,
        "fenced code block must use code font (Lilex)"
    );
    let (_, code2_run) = find_run(&lines, "indented_code_block");
    assert_eq!(
        code2_run.font.family, code_font.family,
        "indented code block must use code font (Lilex)"
    );

    let code0 = fixture.bounds("markdown-code-0");
    let content0 = fixture.bounds("markdown-code-content-0");
    assert!(
        content0.size.width > code0.size.width + px(40.),
        "long code line must stay unwrapped and wider than its 260 px view: code={code0:?}, content={content0:?}"
    );

    // Language label appears at top-left only when a language is given.
    let lang0 = fixture.bounds("markdown-code-lang-0");
    assert!(
        lang0.left() < code0.center().x && lang0.top() < code0.center().y,
        "language label must sit near the top-left of the code block: lang={lang0:?}, code={code0:?}"
    );
    assert!(
        lines.iter().any(|line| line.text.contains("rust")),
        "language label must draw `rust`"
    );
    assert!(
        fixture.maybe_bounds("markdown-code-lang-1").is_none(),
        "fenced code block without a language must not draw a language label"
    );
    assert!(
        fixture.maybe_bounds("markdown-code-lang-2").is_none(),
        "indented code block must not draw a language label"
    );

    // Horizontal wheel scroll moves the code content left inside code0.
    let left_before = content0.left();
    fixture.scroll_at(code0.center(), -120., 0.);
    let left_after = fixture.bounds("markdown-code-content-0").left();
    assert!(
        left_after < left_before - px(10.),
        "horizontal scroll inside wide code block must scroll content left: before={left_before:?}, after={left_after:?}"
    );

    // Copy button: hidden when unhovered and unfocused.
    fixture.move_mouse(point(px(2.), px(2.)));
    assert!(
        fixture.maybe_bounds("markdown-code-copy-0").is_none(),
        "code copy button must be hidden when code block is neither hovered nor focused"
    );

    // Hovering code0 reveals the copy button at top-right; clicking it copies exact code without trailing LF.
    fixture.move_mouse(code0.center());
    let copy_btn = fixture.bounds("markdown-code-copy-0");
    assert!(
        copy_btn.center().x > code0.center().x && copy_btn.top() < code0.center().y,
        "copy button must sit at the top-right of the code block: btn={copy_btn:?}, code={code0:?}"
    );
    let expected_code0 = format!("{long_code}\nlet second = 2;");
    fixture.write_clipboard("stale");
    fixture.click("markdown-code-copy-0");
    assert_eq!(
        fixture.clipboard().as_deref(),
        Some(expected_code0.as_str()),
        "clicking the copy button must copy code verbatim with no trailing newline added"
    );

    // Moving pointer away hides the copy button again.
    fixture.move_mouse(point(px(2.), px(2.)));
    fixture.focus_before();
    assert!(
        fixture.maybe_bounds("markdown-code-copy-0").is_none(),
        "copy button must hide again once pointer leaves and focus is elsewhere"
    );

    // Keyboard Tab focuses the copy button, reveals it, and Enter copies exact code.
    let mut reached_copy_0 = false;
    for _ in 0..8 {
        fixture.key("tab");
        if fixture.maybe_bounds("markdown-code-copy-0").is_some() {
            reached_copy_0 = true;
            break;
        }
    }
    assert!(
        reached_copy_0,
        "Tab must focus code block 0's copy button and make it visible"
    );
    fixture.write_clipboard("before-kbd-copy");
    fixture.key("enter");
    assert_eq!(
        fixture.clipboard().as_deref(),
        Some(expected_code0.as_str()),
        "pressing Enter on focused copy button must copy code verbatim without trailing newline"
    );
}

#[gpui::test]
fn drawing_table_header_alignment_wrapping_cells_and_horizontal_scroll(cx: &mut TestAppContext) {
    let aligned_table = "\
| LeftHeader | CenterHeader | RightHeader |
| :--- | :---: | ---: |
| L | C | R |
| A long wrapping table cell sentence that wraps onto multiple lines inside a bounded column width | mid | 42 |";

    let (mut fixture, recorder) = open_with_recorder(cx, 380., aligned_table);
    let lines = recorder.snapshot();

    // Header row uses bold weight.
    let (_, header_run) = find_run(&lines, "LeftHeader");
    assert!(
        header_run.font.weight >= FontWeight::SEMIBOLD,
        "table header must be bold, got {:?}",
        header_run.font.weight
    );

    // Wrapping row is taller than single-line row.
    let short_cell = fixture.bounds("markdown-cell-1-0");
    let wrapped_cell = fixture.bounds("markdown-cell-2-0");
    assert!(
        wrapped_cell.size.height > short_cell.size.height * 1.4,
        "long cell must wrap taller than single-line cell: short={short_cell:?}, wrapped={wrapped_cell:?}"
    );

    // Alignment and header surface/border tokens checked in SceneHarness.
    let align_doc = "\
| LeftColumnHeader | CenterColumnHeader | RightColumnHeader |
| :--- | :---: | ---: |
| L | C | R |";
    let mut aligned_fixture = MarkdownFixture::open_text(cx, 560., align_doc);
    let c_left = aligned_fixture.bounds("markdown-cell-1-0");
    let c_center = aligned_fixture.bounds("markdown-cell-1-1");
    let c_right = aligned_fixture.bounds("markdown-cell-1-2");
    assert!(
        c_left.size.width > px(40.)
            && c_center.size.width > px(40.)
            && c_right.size.width > px(40.)
    );

    for mode in ["dark", "light"] {
        let (mut harness, scene) = open_markdown_scene(mode, 560., align_doc);
        let (surface_bg, border_variant) = harness.update_window(|_, cx| {
            (
                cx.theme().colors().surface_background,
                cx.theme().colors().border_variant,
            )
        });
        let root = *harness.bounds.borrow().get("scene-md").unwrap();
        assert!(
            has_quad_with_fill(&scene, root, surface_bg),
            "{mode}: table header must use `surface_background`"
        );
        assert!(
            has_quad_with_border(&scene, root, border_variant)
                || has_quad_with_fill(&scene, root, border_variant),
            "{mode}: table must draw `border_variant` lines"
        );

        let g_left = scene.text_bounds("L");
        let g_center = scene.text_bounds("C");
        let g_right = scene.text_bounds("R");
        let g_left_hdr = scene.text_bounds("LeftColumnHeader");
        let g_center_hdr = scene.text_bounds("CenterColumnHeader");
        let g_right_hdr = scene.text_bounds("RightColumnHeader");

        // Left-aligned cell text starts near left edge of its column; right-aligned near right edge; center near middle.
        assert!(
            (g_left.left() - g_left_hdr.left()).abs() <= px(4.),
            "{mode}: left-aligned cell 'L' ({g_left:?}) should align with left header ({g_left_hdr:?})"
        );
        assert!(
            (g_center.center().x - g_center_hdr.center().x).abs() <= px(8.),
            "{mode}: center-aligned cell 'C' ({g_center:?}) should center under center header ({g_center_hdr:?})"
        );
        assert!(
            (g_right.right() - g_right_hdr.right()).abs() <= px(4.),
            "{mode}: right-aligned cell 'R' ({g_right:?}) should align with right edge of right header ({g_right_hdr:?})"
        );
    }

    // Wide table scrolls horizontally when wider than the view.
    let wide_table = "\
| ColOne | ColTwo | ColThree | ColFour | ColFive | ColSix | ColSeven | ColEight |
| --- | --- | --- | --- | --- | --- | --- | --- |
| value_one | value_two | value_three | value_four | value_five | value_six | value_seven | value_eight |";
    let mut wide_app = cx.new_app();
    let mut wide = MarkdownFixture::open_text(&mut wide_app, 260., wide_table);
    let table = wide.bounds("markdown-table-0");
    let grid_before = wide.bounds("markdown-table-grid-0");
    assert!(
        grid_before.size.width > table.size.width + px(40.),
        "wide 8-column table must overflow a 260 px view: table={table:?}, grid={grid_before:?}"
    );
    wide.scroll_at(table.center(), -120., 0.);
    let grid_after = wide.bounds("markdown-table-grid-0");
    assert!(
        grid_after.left() < grid_before.left() - px(10.),
        "horizontal scroll over wide table must shift grid left: before={grid_before:?}, after={grid_after:?}"
    );
}

#[gpui::test]
fn drawing_thematic_break_and_image_alt_text_without_fetching(cx: &mut TestAppContext) {
    let source = "Above the rule.\n\n---\n\n![System diagram](https://example.com/diagram.png)\n\n![Alt only]()";
    let opened: StringLog = Rc::default();
    let opened_cb = opened.clone();
    let mut fixture = MarkdownFixture::open(cx, 480., move |window, cx| {
        let opened = opened_cb.clone();
        Markdown::new(source, window, cx)
            .label("Media doc")
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });

    let b0 = fixture.bounds("markdown-block-0");
    let br = fixture.bounds("markdown-break-0");
    let b2 = fixture.bounds("markdown-block-2");
    assert!(
        br.top() >= b0.bottom() - px(1.) && br.bottom() <= b2.top() + px(1.),
        "thematic break must sit between blocks 0 and 2: b0={b0:?}, break={br:?}, b2={b2:?}"
    );

    assert!(fixture.plain_text().contains("System diagram"));
    assert!(fixture.plain_text().contains("Alt only"));
    assert!(
        !fixture.plain_text().contains("---"),
        "thematic break must not appear as literal dashes in plain_text"
    );

    // Image with URL acts as a link to its URL; image with empty URL is plain text without a link.
    fixture.click("markdown-link-0");
    assert_eq!(&*opened.borrow(), &["https://example.com/diagram.png"]);
    assert!(
        fixture.maybe_bounds("markdown-link-1").is_none(),
        "image with empty URL must not create a second link"
    );

    // No raster image is fetched or painted.
    let (_harness, scene) = open_markdown_scene("dark", 480., source);
    assert!(
        scene.images.is_empty(),
        "Markdown must never fetch or paint raster images: {:?}",
        scene.images
    );
}

// =========================================================================
// 2. Raw HTML, bare URLs, and parser options
// =========================================================================

#[gpui::test]
fn raw_html_and_comments_show_as_literal_text(cx: &mut TestAppContext) {
    let source = "<div>x</div>\n\nUse Vec<String> and <!-- c --> inline.";
    let (mut fixture, recorder) = open_with_recorder(cx, 520., source);
    let lines = recorder.snapshot();

    let plain = fixture.plain_text();
    for literal in ["<div>x</div>", "Vec<String>", "<!-- c -->"] {
        assert!(
            plain.contains(literal),
            "raw HTML `{literal}` must appear verbatim in plain_text: {plain:?}"
        );
        assert!(
            lines.iter().any(|line| line.text.contains(literal)),
            "raw HTML `{literal}` must be shaped as visible text: {lines:#?}"
        );
    }

    fixture.focus_markdown();
    fixture.shortcut("a");
    let copied = fixture.copy_selected().expect("copied text");
    for literal in ["<div>x</div>", "Vec<String>", "<!-- c -->"] {
        assert!(copied.contains(literal), "copied text missing `{literal}`");
    }
}

#[gpui::test]
fn bare_urls_are_links_outside_code_and_disabled_extensions_stay_text(cx: &mut TestAppContext) {
    let opened: StringLog = Rc::default();
    let opened_cb = opened.clone();
    let source = "\
Visit https://example.com/bare, http://example.com/plain, and mailto:hi@example.com.

Not links: `https://example.com/inline-code` and [[wiki]] and Footnote[^1] with \"quotes\" -- dash.

[^1]: Footnote body

```
https://example.com/fenced-code
```";
    let mut fixture = MarkdownFixture::open(cx, 560., move |window, cx| {
        let opened = opened_cb.clone();
        Markdown::new(source, window, cx)
            .label("Links and options")
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });

    // Exactly the 3 bare URLs in prose become links (not code, not wiki, not footnote).
    fixture.click("markdown-link-0");
    fixture.click("markdown-link-1");
    fixture.click("markdown-link-2");
    assert_eq!(
        &*opened.borrow(),
        &[
            "https://example.com/bare",
            "http://example.com/plain",
            "mailto:hi@example.com",
        ]
    );
    assert!(
        fixture.maybe_bounds("markdown-link-3").is_none(),
        "URLs inside code, [[wiki]], and footnotes must not become links"
    );

    let plain = fixture.plain_text();
    assert!(
        plain.contains("[[wiki]]"),
        "[[wiki]] must stay literal text"
    );
    assert!(
        plain.contains("Footnote[^1]"),
        "footnote reference must stay literal text: {plain:?}"
    );
    assert!(
        plain.contains("\"quotes\" -- dash"),
        "smart punctuation must stay disabled: {plain:?}"
    );
    assert!(plain.contains("https://example.com/inline-code"));
    assert!(plain.contains("https://example.com/fenced-code"));
}

// =========================================================================
// 3. Height follows content and width
// =========================================================================

#[gpui::test]
fn height_tracks_content_and_grows_at_narrower_width(cx: &mut TestAppContext) {
    let source = "# Report\n\nThis paragraph has enough words that narrowing the parent container must wrap it across several extra visual rows and increase the view height.\n\nAnother paragraph that also wraps noticeably when the container becomes narrow.";
    let mut fixture = MarkdownFixture::open_text(cx, 520., source);

    let wide_view = fixture.bounds("markdown-view");
    let wide_last = fixture.bounds("markdown-block-2");
    assert!(
        wide_view.size.height > px(40.) && wide_last.bottom() <= wide_view.bottom() + px(1.),
        "view must be tall enough to contain all blocks at wide width: view={wide_view:?}, last={wide_last:?}"
    );

    fixture.set_width(180.);
    let narrow_view = fixture.bounds("markdown-view");
    let narrow_last = fixture.bounds("markdown-block-2");
    assert!(
        narrow_view.size.height > wide_view.size.height + px(30.),
        "narrower width must make the view taller: wide={wide_view:?}, narrow={narrow_view:?}"
    );
    assert!(
        narrow_last.bottom() <= narrow_view.bottom() + px(1.),
        "view must still fit all blocks after narrowing: view={narrow_view:?}, last={narrow_last:?}"
    );

    fixture.set_width(520.);
    let restored = fixture.bounds("markdown-view");
    assert!(
        (restored.size.height - wide_view.size.height).abs() <= px(1.),
        "widening back must restore height: wide={wide_view:?}, restored={restored:?}"
    );
}

// =========================================================================
// 4. Streaming append: equivalence, O(tail) work, ref definitions, tails, selection
// =========================================================================

#[gpui::test]
fn append_in_chunks_matches_set_text_in_plain_text_and_block_structure(cx: &mut TestAppContext) {
    let full = "\
# Streaming Summary

First paragraph with **bold**, *italic*, `code`, and [link](https://example.com/a).

- Alpha
- Beta
  - Nested

> A quote line.

```rust
fn demo() -> usize {
    42
}
```

| Key | Value |
| :--- | ---: |
| one | 1 |
| two | 2 |

Final paragraph.";

    let mut whole_app = cx.new_app();
    let mut whole = MarkdownFixture::open_text(&mut whole_app, 480., full);

    let mut streamed_app = cx.new_app();
    let mut streamed = MarkdownFixture::open_text(&mut streamed_app, 480., "");
    let mut offset = 0;
    let step_sizes = [5usize, 13, 9, 17, 7, 23, 11];
    let mut step_index = 0;
    while offset < full.len() {
        let mut end = (offset + step_sizes[step_index % step_sizes.len()]).min(full.len());
        while end < full.len() && !full.is_char_boundary(end) {
            end += 1;
        }
        streamed.append(&full[offset..end]);
        offset = end;
        step_index += 1;
    }

    assert_eq!(streamed.text(), whole.text());
    assert_eq!(streamed.plain_text(), whole.plain_text());

    let mut block_count = 0;
    while whole
        .maybe_bounds(&format!("markdown-block-{block_count}"))
        .is_some()
    {
        let wb = whole.bounds(&format!("markdown-block-{block_count}"));
        let sb = streamed.bounds(&format!("markdown-block-{block_count}"));
        assert!(
            (wb.size.height - sb.size.height).abs() <= px(1.),
            "block {block_count} height mismatch between set_text ({wb:?}) and chunked append ({sb:?})"
        );
        block_count += 1;
    }
    assert!(block_count >= 7, "expected at least 7 top-level blocks");
    assert!(
        streamed
            .maybe_bounds(&format!("markdown-block-{block_count}"))
            .is_none(),
        "streamed view must have exact same block count ({block_count}) as set_text"
    );
}

fn make_sized_markdown(target_bytes: usize) -> String {
    let mut doc = String::with_capacity(target_bytes + 128);
    let mut i = 0usize;
    while doc.len() + 90 < target_bytes {
        doc.push_str(&format!(
            "Paragraph {i:04}: steady body text for incremental append work budget measurement.\n\n"
        ));
        i += 1;
    }
    doc.push_str("Tail paragraph start");
    doc
}

#[gpui::test]
fn append_work_does_not_grow_with_document_size_10kb_vs_100kb(cx: &mut TestAppContext) {
    let doc_10k = make_sized_markdown(10 * 1024);
    let doc_100k = make_sized_markdown(100 * 1024);
    assert!(doc_10k.len() >= 10 * 1024 - 100);
    assert!(doc_100k.len() >= 100 * 1024 - 100);

    let mut app_10k = cx.new_app();
    let mut app_100k = cx.new_app();
    let mut f10 = MarkdownFixture::open_text(&mut app_10k, 480., &doc_10k);
    let mut f100 = MarkdownFixture::open_text(&mut app_100k, 480., &doc_100k);

    for chunk in [
        " more words",
        " still growing",
        "\n\nNew trailing paragraph",
        " with suffix.",
    ] {
        let before_10 = f10.blocks_laid_out();
        let before_100 = f100.blocks_laid_out();
        f10.append(chunk);
        f100.append(chunk);
        let delta_10 = f10.blocks_laid_out() - before_10;
        let delta_100 = f100.blocks_laid_out() - before_100;

        assert!(
            (1..=2).contains(&delta_10),
            "10 KB append {chunk:?}: expected blocks_laid_out delta in 1..=2, got {delta_10}"
        );
        assert!(
            (1..=2).contains(&delta_100),
            "100 KB append {chunk:?}: expected blocks_laid_out delta in 1..=2, got {delta_100}"
        );
        assert_eq!(
            delta_10, delta_100,
            "append {chunk:?}: 10 KB delta ({delta_10}) must equal 100 KB delta ({delta_100})"
        );
    }
}

#[gpui::test]
fn append_link_reference_definition_triggers_full_parse_and_resolves_earlier_link(
    cx: &mut TestAppContext,
) {
    let opened: StringLog = Rc::default();
    let opened_cb = opened.clone();
    let initial = "Read [the spec][spec-id].\n\nSecond paragraph.\n\nThird paragraph.";
    let mut fixture = MarkdownFixture::open(cx, 480., move |window, cx| {
        let opened = opened_cb.clone();
        Markdown::new(initial, window, cx)
            .label("Refs")
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });

    assert!(
        fixture.maybe_bounds("markdown-link-0").is_none(),
        "[the spec][spec-id] must not be a link before its reference definition arrives"
    );
    let before = fixture.blocks_laid_out();

    fixture.append("\n\n[spec-id]: https://example.com/spec");
    let delta = fixture.blocks_laid_out() - before;
    assert!(
        delta >= 1,
        "appending a link reference definition must re-shape at least the block whose link resolved (delta={delta})"
    );
    assert!(
        fixture.maybe_bounds("markdown-link-0").is_some(),
        "earlier [the spec][spec-id] must now be a link"
    );
    fixture.click("markdown-link-0");
    assert_eq!(&*opened.borrow(), &["https://example.com/spec"]);
}

#[gpui::test]
fn append_unfinished_tail_open_fence_half_table_and_unclosed_emphasis(cx: &mut TestAppContext) {
    // 1. Open code fence grows as a code block chunk by chunk.
    {
        let mut app = cx.new_app();
        let mut f = MarkdownFixture::open_text(&mut app, 480., "Intro.\n\n```rust\nlet a = 1;");
        let h1 = f.bounds("markdown-code-0").size.height;
        assert!(f.plain_text().contains("let a = 1;"));

        f.append("\nlet b = 2;\nlet c = 3;");
        let h2 = f.bounds("markdown-code-0").size.height;
        assert!(
            h2 > h1,
            "open code fence must grow inside the same code block: h1={h1:?}, h2={h2:?}"
        );
        assert!(f.maybe_bounds("markdown-code-1").is_none());

        f.append("\n```");
        assert!(f.maybe_bounds("markdown-code-0").is_some());
        assert_eq!(
            f.plain_text(),
            "Intro.\n\nlet a = 1;\nlet b = 2;\nlet c = 3;"
        );
    }

    // 2. Table shows as a paragraph until its delimiter row arrives, then as a table.
    {
        let mut app = cx.new_app();
        let mut f = MarkdownFixture::open_text(&mut app, 480., "| Name | Role |\n");
        assert!(
            f.maybe_bounds("markdown-table-0").is_none(),
            "table header without delimiter row must show as a paragraph"
        );
        assert!(f.maybe_bounds("markdown-block-0").is_some());

        f.append("| ---");
        assert!(
            f.maybe_bounds("markdown-table-0").is_none(),
            "incomplete delimiter row must still show as a paragraph"
        );

        f.append(" | --- |\n");
        assert!(
            f.maybe_bounds("markdown-table-0").is_some(),
            "complete delimiter row must turn the block into a table"
        );
        assert!(f.maybe_bounds("markdown-cell-0-0").is_some());
        assert!(f.maybe_bounds("markdown-cell-0-1").is_some());

        f.append("| Ada | Lead |\n");
        assert!(f.maybe_bounds("markdown-cell-1-0").is_some());
        assert!(f.maybe_bounds("markdown-cell-1-1").is_some());
        assert_eq!(f.plain_text(), "Name\tRole\nAda\tLead");
    }

    // 3. Unclosed `**` stays literal text until closed.
    {
        let (mut f, recorder) = open_with_recorder(cx, 480., "Hello **world");
        assert_eq!(f.plain_text(), "Hello **world");
        let before_lines = recorder.snapshot();
        let (_, run_before) = find_run(&before_lines, "**world");
        assert_eq!(
            run_before.font.weight,
            FontWeight::NORMAL,
            "unclosed `**` must not render bold"
        );

        recorder.clear();
        f.append("**!");
        assert_eq!(f.plain_text(), "Hello world!");
        let after_lines = recorder.snapshot();
        let (_, run_after) = find_run(&after_lines, "world");
        assert_eq!(
            run_after.font.weight,
            FontWeight::BOLD,
            "closing `**` must render bold"
        );
    }
}

#[gpui::test]
fn selection_survives_append_in_early_and_last_block_and_set_text_clears_it(
    cx: &mut TestAppContext,
) {
    let mut fixture = MarkdownFixture::open_text(
        cx,
        480.,
        "Early word here.\n\nMiddle block.\n\nTailstart word",
    );

    // 1. Selection in an early block survives appends.
    let b0 = fixture.bounds("markdown-block-0");
    fixture.multi_click_at(point(b0.left() + px(14.), b0.center().y), 2);
    assert_eq!(fixture.copy_selected().as_deref(), Some("Early"));

    fixture.append(" more tail\n\nFourth block");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("Early"),
        "selection in an earlier block must survive appends"
    );

    // 2. Selection in the last block survives appends.
    let b3 = fixture.bounds("markdown-block-3");
    fixture.multi_click_at(point(b3.left() + px(14.), b3.center().y), 2);
    assert_eq!(fixture.copy_selected().as_deref(), Some("Fourth"));

    fixture.append(" keeps growing");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("Fourth"),
        "selection in the last block must survive appends"
    );

    // 3. set_text clears the selection.
    fixture.set_text("Fresh document.");
    assert_eq!(
        fixture.copy_selected(),
        None,
        "set_text must clear the selection"
    );
}

// =========================================================================
// 5. Cross-block selection, keyboard motions, copy separators, drag-scroll
// =========================================================================

#[gpui::test]
fn selection_drag_across_every_block_kind_and_exact_copy_separators(cx: &mut TestAppContext) {
    let source = "\
# Report Title

Intro paragraph.

- Alpha item
- Beta item
  - Nested item

3. Third item
4. Fourth item

> Quoted line

```rust
fn main() {
    let x = 1;
}
```

| HeadA | HeadB |
| --- | --- |
| CellA1 | CellB1 |
| CellA2 | CellB2 |

Closing note.";

    let expected_all = "\
Report Title

Intro paragraph.

Alpha item
Beta item
Nested item

Third item
Fourth item

Quoted line

fn main() {
    let x = 1;
}

HeadA\tHeadB
CellA1\tCellB1
CellA2\tCellB2

Closing note.";

    let mut fixture = MarkdownFixture::open_text(cx, 560., source);
    assert_eq!(fixture.plain_text(), expected_all);

    // Select All + Copy reproduces exact separators.
    fixture.focus_markdown();
    fixture.shortcut("a");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some(expected_all),
        "Select All + Copy must match exact plain-text separator rules"
    );

    // Forward drag from heading (block 0) down to table cell (2, 1) crosses heading,
    // paragraph, nested lists, quote, code block, and table.
    let heading = fixture.bounds("markdown-block-0");
    let cell = fixture.bounds("markdown-cell-2-1");
    let from = point(heading.left() + px(2.), heading.center().y);
    let to = point(cell.right() - px(2.), cell.center().y);
    fixture.drag(from, to);
    let forward = fixture
        .copy_selected()
        .expect("cross-block forward drag selects text");
    assert!(forward.contains("Report Title"), "forward: {forward:?}");
    assert!(
        forward.contains("Alpha item\nBeta item\nNested item"),
        "list items separated by \\n without markers: {forward:?}"
    );
    assert!(
        forward.contains("Quoted line"),
        "quote included: {forward:?}"
    );
    assert!(
        forward.contains("fn main() {\n    let x = 1;\n}"),
        "code block preserved verbatim: {forward:?}"
    );
    assert!(
        forward.contains("HeadA\tHeadB\nCellA1\tCellB1\nCellA2\tCellB2"),
        "table cells separated by \\t and rows by \\n: {forward:?}"
    );
    assert!(
        !forward.contains("Closing note."),
        "drag ending in table cell must not include later closing paragraph: {forward:?}"
    );

    // Backward drag across the same endpoints copies the same text.
    fixture.drag(to, from);
    let backward = fixture
        .copy_selected()
        .expect("cross-block backward drag selects text");
    assert_eq!(backward, forward);
}

#[gpui::test]
fn selection_word_block_shift_click_escape_and_shift_arrows_across_blocks(cx: &mut TestAppContext) {
    let source = "\
# Heading One

alpha banana cherry

```
first_code_line
second_code_line
```

| Col | Val |
| --- | --- |
| RowCell | 99 |";

    let mut fixture = MarkdownFixture::open_text(cx, 520., source);

    // Double-click word in paragraph.
    let para = fixture.bounds("markdown-block-1");
    fixture.multi_click_at(point(para.left() + px(12.), para.center().y), 2);
    assert_eq!(fixture.copy_selected().as_deref(), Some("alpha"));

    // Triple-click paragraph selects whole paragraph only.
    fixture.multi_click_at(para.center(), 3);
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("alpha banana cherry")
    );

    // Triple-click heading selects whole heading only.
    let heading = fixture.bounds("markdown-block-0");
    fixture.multi_click_at(heading.center(), 3);
    assert_eq!(fixture.copy_selected().as_deref(), Some("Heading One"));

    // Triple-click first code line selects that code line only.
    let code_content = fixture.bounds("markdown-code-content-0");
    fixture.multi_click_at(
        point(code_content.left() + px(24.), code_content.top() + px(8.)),
        3,
    );
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("first_code_line"),
        "triple-click in a code block must select its code line"
    );

    // Triple-click table cell selects that cell only.
    let cell = fixture.bounds("markdown-cell-1-0");
    fixture.multi_click_at(cell.center(), 3);
    assert_eq!(fixture.copy_selected().as_deref(), Some("RowCell"));

    // Shift-click extends across blocks.
    fixture.click_at(point(heading.left() + px(1.), heading.center().y));
    fixture.shift_click_at(point(para.right() - px(1.), para.center().y));
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("Heading One\n\nalpha banana cherry")
    );

    // Escape clears the selection.
    fixture.key("escape");
    assert_eq!(fixture.copy_selected(), None);

    // Click outside also clears an active selection.
    fixture.shortcut("a");
    assert!(fixture.copy_selected().is_some());
    fixture.click("md-outside");
    assert_eq!(fixture.outside_clicks.get(), 1);
    assert_eq!(fixture.copy_selected(), None);

    // Shift + arrows cross block boundaries in both directions.
    let mut arrow_app = cx.new_app();
    let mut arrows = MarkdownFixture::open_text(&mut arrow_app, 480., "Alpha\n\nBeta");
    let b0 = arrows.bounds("markdown-block-0");
    let b1 = arrows.bounds("markdown-block-1");

    // Shift-down from start of Alpha crosses into Beta.
    arrows.click_at(point(b0.left() + px(1.), b0.center().y));
    arrows.key("shift-down");
    let down = arrows
        .copy_selected()
        .expect("shift-down across block boundary selects text");
    assert!(
        down.starts_with("Alpha\n\n"),
        "shift-down from start of block 0 must cross into block 1: {down:?}"
    );

    // Shift-right from end of Alpha crosses into Beta.
    arrows.click_at(point(b0.right() - px(1.), b0.center().y));
    for _ in 0..4 {
        arrows.key("shift-right");
    }
    let right = arrows
        .copy_selected()
        .expect("shift-right across block boundary selects text");
    assert!(
        right.contains("\n\n") && right.contains('B'),
        "shift-right from end of block 0 must cross into block 1: {right:?}"
    );

    // Shift-up from end of Beta crosses back into Alpha.
    arrows.click_at(point(b1.right() - px(1.), b1.center().y));
    arrows.key("shift-up");
    let up = arrows
        .copy_selected()
        .expect("shift-up across block boundary selects text");
    assert!(
        up.ends_with("\n\nBeta"),
        "shift-up from end of block 1 must cross back into block 0: {up:?}"
    );

    // Shift-left from start of Beta crosses back into Alpha.
    arrows.click_at(point(b1.left() + px(1.), b1.center().y));
    for _ in 0..4 {
        arrows.key("shift-left");
    }
    let left = arrows
        .copy_selected()
        .expect("shift-left across block boundary selects text");
    assert!(
        left.contains('a') && left.contains("\n\n"),
        "shift-left from start of block 1 must cross back into block 0: {left:?}"
    );
}

struct ScrollMarkdownCard {
    markdown: Entity<Markdown>,
    width: Pixels,
}

impl Render for ScrollMarkdownCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Card::new()
            .debug_selector(|| "md-parent-scroll-card".into())
            .child(div().w(self.width).child(self.markdown.clone()))
    }
}

struct ParentScrollHost {
    scroll: Entity<CardScroll>,
    viewport_height: Pixels,
}

impl Render for ParentScrollHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .child(div().h(px(40.)).flex_none())
            .child(
                div()
                    .debug_selector(|| "md-parent-scroll-viewport".into())
                    .w_full()
                    .h(self.viewport_height)
                    .flex_none()
                    .child(self.scroll.clone()),
            )
    }
}

#[gpui::test]
fn selection_drag_past_bottom_scrolls_parent_and_drag_in_wide_code_scrolls_horizontally(
    cx: &mut TestAppContext,
) {
    // 1. Drag past bottom edge scrolls a scrolling parent (CardScroll).
    {
        let mut app = cx.new_app();
        init_app(&mut app);
        let doc = (0..30)
            .map(|i| format!("Paragraph {i:02} content line."))
            .collect::<Vec<_>>()
            .join("\n\n");
        let card_slot: SharedScrollCardSlot = Rc::default();
        let card_out = card_slot.clone();
        let window = app.open_window(size(px(560.), px(320.)), move |window, cx| {
            let markdown = cx.new(|cx| Markdown::new(doc.as_str(), window, cx).label("Long"));
            let card = cx.new(|_| ScrollMarkdownCard {
                markdown,
                width: px(360.),
            });
            *card_out.borrow_mut() = Some(card.clone());
            let scroll = cx.new(|_| CardScroll::new(card));
            ParentScrollHost {
                scroll,
                viewport_height: px(160.),
            }
        });
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        visual.update(|window, _| window.activate_window());
        settle_scheduled(&mut visual);

        let viewport = visual
            .debug_bounds("md-parent-scroll-viewport")
            .expect("parent scroll viewport");
        let card_before = visual
            .debug_bounds("md-parent-scroll-card")
            .expect("scroll card");
        let b0 = visual.debug_bounds("markdown-block-0").expect("block 0");
        let start = point(b0.left() + px(2.), b0.center().y);
        let below = point(start.x, viewport.bottom() + px(18.));

        visual.simulate_mouse_move(start, None, Modifiers::default());
        visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        settle_scheduled(&mut visual);
        visual.simulate_mouse_move(below, Some(MouseButton::Left), Modifiers::default());
        settle_scheduled(&mut visual);
        for _ in 0..12 {
            visual.executor().advance_clock(Duration::from_millis(40));
            settle_scheduled(&mut visual);
        }

        let card_after = visual
            .debug_bounds("md-parent-scroll-card")
            .expect("scroll card after drag");
        let scrolled_by = card_before.top() - card_after.top();
        assert!(
            scrolled_by > px(40.),
            "dragging past CardScroll bottom must scroll parent: before={card_before:?}, after={card_after:?}"
        );

        visual.simulate_mouse_up(below, MouseButton::Left, Modifiers::default());
        settle_scheduled(&mut visual);

        let os = visual.read(|cx| cx.platform_info().os);
        let copy = Keystroke::parse_with_os(&format!("{PRIMARY}-c"), os)
            .unwrap()
            .with_simulated_ime();
        visual.update(|window, cx| window.dispatch_keystroke(copy.clone(), cx));
        visual.simulate_event(KeyUpEvent { keystroke: copy });
        settle_scheduled(&mut visual);

        let copied = visual
            .read_from_clipboard()
            .and_then(|item| item.text())
            .expect("drag-scrolled selection copies");
        assert!(copied.contains("Paragraph 00"), "copied: {copied:?}");
        assert!(
            copied.contains("Paragraph 07")
                || copied.contains("Paragraph 08")
                || copied.len() > 250,
            "drag-scroll must extend selection into initially off-screen paragraphs: {copied:?}"
        );
    }

    // 2. Drag inside a wide code block scrolls it horizontally.
    {
        let mut app = cx.new_app();
        let tokens = (0..40)
            .map(|i| format!("tok{i:02}"))
            .collect::<Vec<_>>()
            .join(" ");
        let source = format!("```text\n{tokens}\n```");
        let mut fixture = MarkdownFixture::open_text(&mut app, 240., &source);

        let code = fixture.bounds("markdown-code-0");
        let content_before = fixture.bounds("markdown-code-content-0");
        assert!(
            content_before.size.width > code.size.width + px(120.),
            "code block must be much wider than viewport: code={code:?}, content={content_before:?}"
        );

        let start = point(code.left() + px(12.), code.center().y);
        let past_right = point(code.right() + px(24.), code.center().y);
        fixture
            .visual
            .simulate_mouse_move(start, None, Modifiers::default());
        fixture
            .visual
            .simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        fixture.settle();
        fixture.visual.simulate_mouse_move(
            past_right,
            Some(MouseButton::Left),
            Modifiers::default(),
        );
        fixture.settle();
        for _ in 0..12 {
            fixture
                .visual
                .executor()
                .advance_clock(Duration::from_millis(40));
            fixture.settle();
        }

        let content_after = fixture.bounds("markdown-code-content-0");
        assert!(
            content_after.left() < content_before.left() - px(20.),
            "dragging past the right edge of a wide code block must scroll it horizontally: before={content_before:?}, after={content_after:?}"
        );

        fixture
            .visual
            .simulate_mouse_up(past_right, MouseButton::Left, Modifiers::default());
        fixture.settle();
        let copied = fixture
            .copy_selected()
            .expect("horizontal drag-scroll selects code");
        assert!(
            copied.len() > 40,
            "horizontal drag-scroll must select past the initial 240 px edge: {copied:?}"
        );
    }
}

// =========================================================================
// 6. Context menu
// =========================================================================

fn labels_and_states(items: &[MenuItemRow]) -> Vec<(&str, bool)> {
    items
        .iter()
        .map(|item| (item.label.as_str(), item.enabled))
        .collect()
}

#[gpui::test]
fn context_menu_copy_copy_link_select_all_copy_code_disable_and_extend(cx: &mut TestAppContext) {
    let url = "https://example.com/menu-target";
    let source = format!("Read [the manual]({url}) today.\n\n```rust\nlet k = 7;\nlet m = 8;\n```");
    let opened: StringLog = Rc::default();
    let opened_cb = opened.clone();
    let first_source = source.clone();
    let mut fixture = MarkdownFixture::open(cx, 520., move |window, cx| {
        let opened = opened_cb.clone();
        Markdown::new(first_source.as_str(), window, cx)
            .label("Menu doc")
            .on_link(move |u, _, _| opened.borrow_mut().push(u.to_owned()))
    });
    let expected_plain = fixture.plain_text();
    let b0 = fixture.bounds("markdown-block-0");
    let link = fixture.bounds("markdown-link-0");
    let code = fixture.bounds("markdown-code-0");

    // 1. Plain paragraph, no selection: Copy disabled, Select All enabled; no Copy Link / Copy Code.
    fixture.right_click_at(point(b0.left() + px(8.), b0.center().y));
    assert_eq!(
        labels_and_states(&fixture.menu_items()),
        [("Copy", false), ("Select All", true)]
    );
    fixture.click_menu_item("Select All");
    fixture.assert_menu_closed();

    // Right-click inside active selection keeps it and enables Copy.
    fixture.right_click_at(point(b0.left() + px(8.), b0.center().y));
    assert_eq!(
        labels_and_states(&fixture.menu_items()),
        [("Copy", true), ("Select All", true)]
    );
    fixture.click_menu_item("Copy");
    fixture.assert_menu_closed();
    assert_eq!(
        fixture.clipboard().as_deref(),
        Some(expected_plain.as_str())
    );

    // 2. Right-click on link: offers Copy Link and copies URL without opening.
    fixture.right_click_at(link.center());
    let link_menu = fixture.menu_items();
    assert!(
        link_menu
            .iter()
            .any(|item| item.label == "Copy Link" && item.enabled),
        "right-click on link must offer enabled Copy Link: {link_menu:?}"
    );
    fixture.click_menu_item("Copy Link");
    fixture.assert_menu_closed();
    assert_eq!(fixture.clipboard().as_deref(), Some(url));
    assert!(
        opened.borrow().is_empty(),
        "Copy Link must not open the link"
    );

    // 3. Right-click on code block: offers Copy Code and copies exact code without trailing LF.
    fixture.key("escape");
    fixture.right_click_at(code.center());
    let code_menu = fixture.menu_items();
    assert!(
        code_menu
            .iter()
            .any(|item| item.label == "Copy Code" && item.enabled),
        "right-click on code block must offer enabled Copy Code: {code_menu:?}"
    );
    fixture.click_menu_item("Copy Code");
    fixture.assert_menu_closed();
    assert_eq!(
        fixture.clipboard().as_deref(),
        Some("let k = 7;\nlet m = 8;")
    );

    // 4. .context_menu(false) disables pointer and keyboard context menu.
    {
        let mut app = cx.new_app();
        let src = source.clone();
        let mut disabled = MarkdownFixture::open(&mut app, 520., move |window, cx| {
            Markdown::new(src.as_str(), window, cx).context_menu(false)
        });
        let p = disabled.bounds("markdown-block-0").center();
        let l = disabled.bounds("markdown-link-0").center();
        let c = disabled.bounds("markdown-code-0").center();
        disabled.right_click_at(p);
        disabled.assert_menu_closed();
        disabled.right_click_at(l);
        disabled.assert_menu_closed();
        disabled.right_click_at(c);
        disabled.assert_menu_closed();
        disabled.focus_markdown();
        disabled.key("shift-f10");
        disabled.assert_menu_closed();
    }

    // 5. .extend_context_menu appends custom items.
    {
        let mut app = cx.new_app();
        let src = source.clone();
        let hits: ClickCounter = Rc::new(Cell::new(0));
        let hits_cb = hits.clone();
        let mut extended = MarkdownFixture::open(&mut app, 520., move |window, cx| {
            let hits = hits_cb.clone();
            Markdown::new(src.as_str(), window, cx).extend_context_menu(move |menu, _, _| {
                let hits = hits.clone();
                menu.separator().entry("Custom action", move |_, _| {
                    hits.set(hits.get() + 1);
                })
            })
        });
        let p = extended.bounds("markdown-block-0");
        extended.right_click_at(point(p.left() + px(8.), p.center().y));
        let labels: Vec<String> = extended.menu_items().into_iter().map(|i| i.label).collect();
        assert_eq!(labels, ["Copy", "Select All", "Custom action"]);
        extended.click_menu_item("Custom action");
        extended.assert_menu_closed();
        assert_eq!(hits.get(), 1);
    }
}

// =========================================================================
// 7. Links: click, drag threshold, tab order, relative & anchor links
// =========================================================================

#[gpui::test]
fn links_click_drag_threshold_tab_order_and_relative_anchor_handling(cx: &mut TestAppContext) {
    let opened: StringLog = Rc::default();
    let opened_cb = opened.clone();
    let source = "\
Read [a wide clickable guide link](https://example.com/guide).

```rust
let copied_by_tab = 99;
```

Then check [Local doc](docs/guide.md) or [Jump](#section).";

    let mut fixture = MarkdownFixture::open(cx, 520., move |window, cx| {
        let opened = opened_cb.clone();
        Markdown::new(source, window, cx)
            .label("Link test")
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });

    // 1. Drag starting on link 0 past threshold selects instead of opening.
    let link0 = fixture.bounds("markdown-link-0");
    assert!(
        link0.size.width > px(60.),
        "link 0 must be wide enough to drag past threshold inside it: {link0:?}"
    );
    fixture.drag(
        point(link0.left() + px(4.), link0.center().y),
        point(link0.left() + px(40.), link0.center().y),
    );
    assert!(
        opened.borrow().is_empty(),
        "dragging past threshold on a link must not open it"
    );
    assert!(
        fixture.copy_selected().is_some(),
        "dragging past threshold on a link must select text instead"
    );

    // 2. Click opens external, relative, and anchor links via .on_link.
    fixture.click("markdown-link-0");
    fixture.click("markdown-link-1");
    fixture.click("markdown-link-2");
    assert_eq!(
        &*opened.borrow(),
        &["https://example.com/guide", "docs/guide.md", "#section",]
    );
    opened.borrow_mut().clear();

    // 3. Hovering link 0 shows its URL tooltip after the hover delay.
    fixture.move_mouse(link0.center());
    fixture.visual.executor().advance_clock(TOOLTIP_DELAY);
    fixture.settle();
    assert!(
        fixture
            .visual
            .debug_bounds("yard-rich-text-link-tooltip")
            .is_some(),
        "hovering a Markdown link must display its URL tooltip"
    );
    fixture.move_mouse(point(px(2.), px(2.)));

    // 4. Tab reaches links and code copy buttons in document order; Space does not open a link; Enter activates.
    fixture.focus_before();
    let md_focus = fixture.visual.read(|cx| fixture.markdown.focus_handle(cx));

    // Tab -> Markdown document (or directly into link 0 if document isn't a separate tab stop).
    fixture.key("tab");
    if fixture.focused() == Some(md_focus) {
        fixture.key("tab");
    }
    // Now on link 0.
    fixture.key("space");
    assert!(opened.borrow().is_empty(), "Space must not open a link");
    fixture.key("enter");
    assert_eq!(&*opened.borrow(), &["https://example.com/guide"]);

    // Tab -> code block 0 copy button.
    fixture.key("tab");
    assert!(
        fixture.maybe_bounds("markdown-code-copy-0").is_some(),
        "Tab after link 0 must focus code block 0's copy button"
    );
    fixture.write_clipboard("before-tab-copy");
    fixture.key("enter");
    assert_eq!(
        fixture.clipboard().as_deref(),
        Some("let copied_by_tab = 99;")
    );

    // Tab -> link 1 (relative), Enter opens it.
    fixture.key("tab");
    fixture.key("enter");
    assert_eq!(
        &*opened.borrow(),
        &["https://example.com/guide", "docs/guide.md"]
    );

    // Tab -> link 2 (anchor), Enter opens it.
    fixture.key("tab");
    fixture.key("enter");
    assert_eq!(
        &*opened.borrow(),
        &["https://example.com/guide", "docs/guide.md", "#section"]
    );

    // Tab exits to `after`.
    fixture.key("tab");
    assert_eq!(fixture.focused(), Some(fixture.after.clone()));

    // 5. Without .on_link, external links use set_link_opener, while relative and anchor links are refused.
    {
        let mut app = cx.new_app();
        let default_opened: StringLog = Rc::default();
        let default_cb = default_opened.clone();
        let mut no_handler = MarkdownFixture::open_text(
            &mut app,
            520.,
            "[External](https://example.com/ext) [Relative](docs/local.md) [Anchor](#top)",
        );
        no_handler.visual.update(|_, cx| {
            yard_ui::set_link_opener(cx, move |url, _| {
                default_cb.borrow_mut().push(url.to_owned());
                Ok(())
            });
        });

        no_handler.click("markdown-link-0");
        assert_eq!(&*default_opened.borrow(), &["https://example.com/ext"]);
        no_handler.click("markdown-link-1");
        no_handler.click("markdown-link-2");
        assert_eq!(
            &*default_opened.borrow(),
            &["https://example.com/ext"],
            "relative and anchor links without .on_link must be refused and not sent to default link opener"
        );
        assert_eq!(
            no_handler.visual.cx.opened_url(),
            None,
            "Markdown must never call raw GPUI open_url"
        );
    }
}

// =========================================================================
// 8. UI rules: theme tokens, dark & light, densities, and larger UI font
// =========================================================================

#[gpui::test]
fn ui_rules_tokens_in_dark_and_light_and_scaling_across_density_and_font_size(
    cx: &mut TestAppContext,
) {
    let sample = "\
# Heading

Paragraph body.

> Quoted muted text

```rust
let token_check = 1;
```

| HeaderA | HeaderB |
| --- | --- |
| ValA | ValB |";

    // 1. Token spot checks in both One Dark and One Light.
    for mode in ["dark", "light"] {
        let (mut harness, scene) = open_markdown_scene(mode, 520., sample);
        let (editor_bg, border_variant, border, muted, surface_bg) =
            harness.update_window(|_, cx| {
                let colors = cx.theme().colors();
                (
                    colors.editor_background,
                    colors.border_variant,
                    colors.border,
                    TextColor::Muted.hsla(cx),
                    colors.surface_background,
                )
            });
        let root = *harness.bounds.borrow().get("scene-md").unwrap();
        assert!(
            has_quad_with_fill(&scene, root, editor_bg),
            "{mode}: code block must use `editor_background` surface token"
        );
        assert!(
            has_quad_with_border(&scene, root, border_variant)
                || has_quad_with_fill(&scene, root, border_variant),
            "{mode}: code block and table must use `border_variant`"
        );
        assert!(
            has_quad_with_border(&scene, root, border) || has_quad_with_fill(&scene, root, border),
            "{mode}: blockquote left bar must use `border` token"
        );
        assert!(
            has_glyph_color(&scene, "Quoted muted text", muted),
            "{mode}: blockquote text must use `text_muted` token"
        );
        assert!(
            has_quad_with_fill(&scene, root, surface_bg),
            "{mode}: table header must use `surface_background` token"
        );
    }

    // 2. Scaling across compact, default, comfortable density (16 px) and larger UI font (24 px).
    let mut metrics = Vec::new();
    for (density, font) in [
        ("compact", 16.),
        ("default", 16.),
        ("comfortable", 16.),
        ("default", 24.),
    ] {
        let mut app = cx.new_app();
        let mut f =
            MarkdownFixture::open_sized(&mut app, size(px(800.), px(1400.)), 520., |w, cx| {
                Markdown::new(sample, w, cx).label("Scale doc")
            });
        let _theme = ThemeFixture::apply(&mut f.visual, &f.host, density, font);

        let view_h = f.bounds("markdown-view").size.height;
        let b1 = f.bounds("markdown-block-1");
        let b2 = f.bounds("markdown-block-2");
        let code_h = f.bounds("markdown-code-0").size.height;
        let block_gap = b2.top() - b1.bottom();
        metrics.push((density, font, view_h, block_gap, code_h));
    }

    let [compact, default_16, comfortable, large_24] =
        [&metrics[0], &metrics[1], &metrics[2], &metrics[3]];
    assert!(
        compact.2 < default_16.2 && default_16.2 < comfortable.2,
        "document height must scale with density (compact < default < comfortable): {metrics:?}"
    );
    assert!(
        compact.3 < default_16.3 && default_16.3 < comfortable.3,
        "block gap must scale with density (compact < default < comfortable): {metrics:?}"
    );
    assert!(
        default_16.2 < large_24.2 && default_16.4 < large_24.4,
        "document and code block heights must scale up at 24 px UI font: {metrics:?}"
    );
}
