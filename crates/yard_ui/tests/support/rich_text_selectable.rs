use gpui::{
    AppContext, Bounds, ClipboardItem, Context, DevicePixels, Entity, FocusHandle, Focusable, Font,
    FontId, FontMetrics, FontRun, GlyphId, InteractiveElement, IntoElement, KeyBinding, KeyUpEvent,
    Keystroke, LineLayout, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, NoopTextSystem,
    ParentElement, Pixels, PlatformTextSystem, Point, Render, RenderGlyphParams, Result, Size,
    StatefulInteractiveElement, Styled, TestAppContext, TextRenderingMode, VisualTestContext,
    Window, accesskit::Role, div, point, prelude::FluentBuilder, px, size,
};
use std::{borrow::Cow, cell::Cell, ops::Range, rc::Rc};
use yard_ui::{Menu, RichText, SelectableRichText, bind_rich_text_keys, v_flex};

/// A `PlatformTextSystem` that models visual RTL glyph ordering for Hebrew and
/// Arabic runs while keeping Latin/ASCII runs left-to-right.
#[derive(Clone, Default)]
pub struct BidiTextSystem;

fn is_rtl_char(ch: char) -> bool {
    matches!(ch, '\u{0590}'..='\u{05ff}' | '\u{0600}'..='\u{06ff}')
}

impl PlatformTextSystem for BidiTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        NoopTextSystem.add_fonts(fonts)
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
        let mut line = NoopTextSystem.layout_line(text, font_size, runs);
        for run in &mut line.runs {
            let mut i = 0;
            while i < run.glyphs.len() {
                let is_rtl = text[run.glyphs[i].index..]
                    .chars()
                    .next()
                    .is_some_and(is_rtl_char);
                if !is_rtl {
                    i += 1;
                    continue;
                }
                let start = i;
                while i < run.glyphs.len()
                    && text[run.glyphs[i].index..]
                        .chars()
                        .next()
                        .is_some_and(is_rtl_char)
                {
                    i += 1;
                }
                let mut glyphs = std::mem::take(&mut run.glyphs).into_vec();
                let indices: Vec<usize> = glyphs[start..i]
                    .iter()
                    .rev()
                    .map(|glyph| glyph.index)
                    .collect();
                for (glyph, index) in glyphs[start..i].iter_mut().zip(indices) {
                    glyph.index = index;
                }
                run.glyphs = gpui::ShapedGlyphs::from_vec(glyphs);
            }
        }
        line
    }

    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font, size)
    }
}

#[cfg(target_os = "macos")]
pub const PRIMARY: &str = "cmd";
#[cfg(not(target_os = "macos"))]
pub const PRIMARY: &str = "ctrl";

#[cfg(target_os = "macos")]
pub const WORD: &str = "alt";
#[cfg(not(target_os = "macos"))]
pub const WORD: &str = "ctrl";

pub const MENU_ROW_SELECTORS: [&str; 16] = [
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

gpui::actions!(rich_text_selectable_tests, [NextStop, PreviousStop]);

struct AppInitialized;
impl gpui::Global for AppInitialized {}

pub fn init_app(cx: &mut TestAppContext) {
    cx.update(|cx| {
        if !cx.has_global::<AppInitialized>() {
            cx.set_global(AppInitialized);
            yard_settings::init(cx);
            yard_i18n::init(cx);
            yard_ui::init(cx);
            yard_ui::register_text_menu_provider(cx);
            bind_rich_text_keys(cx);
            cx.bind_keys([
                KeyBinding::new("tab", NextStop, Some("SelectableRichTextTestHost")),
                KeyBinding::new(
                    "shift-tab",
                    PreviousStop,
                    Some("SelectableRichTextTestHost"),
                ),
            ]);
        }
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    });
}

struct Host {
    root: FocusHandle,
    before: FocusHandle,
    after: FocusHandle,
    outside: FocusHandle,
    outside_clicks: Rc<Cell<u32>>,
    text: Entity<SelectableRichText>,
    width: Rc<Cell<Pixels>>,
    height: Rc<Cell<Option<Pixels>>>,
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
            .key_context("SelectableRichTextTestHost")
            .track_focus(&self.root)
            .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
            .child(div().id("srt-before").track_focus(&self.before).h(px(20.)))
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
                    .debug_selector(|| "srt-container".into())
                    .child(self.text.clone()),
            )
            .child(div().id("srt-after").track_focus(&self.after).h(px(20.)))
            .child(
                div()
                    .absolute()
                    .bottom(px(12.))
                    .right(px(12.))
                    .w(px(90.))
                    .h(px(28.))
                    .id("srt-outside")
                    .debug_selector(|| "srt-outside".into())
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
pub struct MenuItemRow {
    pub index: usize,
    pub label: String,
    pub enabled: bool,
}

pub struct SelectableFixture {
    pub visual: VisualTestContext,
    pub text: Entity<SelectableRichText>,
    pub before: FocusHandle,
    pub after: FocusHandle,
    pub outside: FocusHandle,
    pub outside_clicks: Rc<Cell<u32>>,
    width: Rc<Cell<Pixels>>,
    height: Rc<Cell<Option<Pixels>>>,
}

impl SelectableFixture {
    pub fn open(
        cx: &mut TestAppContext,
        width: f32,
        build: impl FnOnce(&mut Window, &mut Context<SelectableRichText>) -> SelectableRichText,
    ) -> Self {
        init_app(cx);
        Self::open_initialized(cx, width, build)
    }

    pub fn open_initialized(
        cx: &mut TestAppContext,
        width: f32,
        build: impl FnOnce(&mut Window, &mut Context<SelectableRichText>) -> SelectableRichText,
    ) -> Self {
        let width_cell = Rc::new(Cell::new(px(width)));
        let host_width = width_cell.clone();
        let height_cell = Rc::new(Cell::new(None));
        let host_height = height_cell.clone();
        let outside_clicks = Rc::new(Cell::new(0u32));
        let host_clicks = outside_clicks.clone();
        let window = cx.open_window(size(px(width.max(640.)), px(480.)), move |window, cx| {
            Host {
                root: cx.focus_handle(),
                before: cx.focus_handle().tab_stop(true),
                after: cx.focus_handle().tab_stop(true),
                outside: cx.focus_handle().tab_stop(true),
                outside_clicks: host_clicks,
                text: cx.new(|cx| build(window, cx)),
                width: host_width,
                height: host_height,
            }
        });
        let (text, before, after, outside) = window
            .read_with(cx, |host, _| {
                (
                    host.text.clone(),
                    host.before.clone(),
                    host.after.clone(),
                    host.outside.clone(),
                )
            })
            .unwrap();
        let mut fixture = Self {
            visual: VisualTestContext::from_window(window.into(), cx),
            text,
            before,
            after,
            outside,
            outside_clicks,
            width: width_cell,
            height: height_cell,
        };
        fixture.visual.update(|window, _| window.activate_window());
        fixture.focus_text();
        fixture
    }

    pub fn open_content(cx: &mut TestAppContext, width: f32, content: RichText) -> Self {
        Self::open(cx, width, move |window, cx| {
            SelectableRichText::new(content, window, cx)
        })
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
        self.visual.run_until_parked();
        self.visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.visual.run_until_parked();
    }

    pub fn read<T>(&self, read: impl FnOnce(&SelectableRichText) -> T) -> T {
        self.text.read_with(&self.visual, |text, _| read(text))
    }

    pub fn update<T>(
        &mut self,
        update: impl FnOnce(&mut SelectableRichText, &mut Window, &mut Context<SelectableRichText>) -> T,
    ) -> T {
        self.visual
            .update(|window, cx| self.text.update(cx, |text, cx| update(text, window, cx)))
    }

    pub fn plain_text(&self) -> String {
        self.read(|text| text.plain_text().to_owned())
    }

    pub fn selection(&self) -> Range<usize> {
        self.read(SelectableRichText::selection)
    }

    pub fn selection_reversed(&self) -> bool {
        self.read(SelectableRichText::selection_reversed)
    }

    pub fn selected_text(&self) -> String {
        self.read(|text| text.plain_text()[text.selection()].to_owned())
    }

    pub fn text_focus(&self) -> FocusHandle {
        self.visual.read(|cx| self.text.focus_handle(cx))
    }

    pub fn focus_text(&mut self) {
        let focus = self.text_focus();
        self.visual.update(|window, cx| focus.focus(window, cx));
        self.draw();
    }

    pub fn focus_before(&mut self) {
        let before = self.before.clone();
        self.visual.update(|window, cx| before.focus(window, cx));
        self.draw();
    }

    pub fn focused(&mut self) -> Option<FocusHandle> {
        self.visual.update(|window, cx| window.focused(cx))
    }

    pub fn bounds_for_bytes(&mut self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        self.update(|text, window, _| text.bounds_for_bytes(range, window))
    }

    pub fn point_at_byte(&mut self, byte: usize) -> Point<Pixels> {
        let plain = self.plain_text();
        let next = plain[byte..]
            .chars()
            .next()
            .map(|ch| byte + ch.len_utf8())
            .unwrap_or(byte);
        let boxes = self.bounds_for_bytes(byte..next);
        assert!(
            !boxes.is_empty(),
            "expected layout bounds for byte range {byte}..{next} in {plain:?}"
        );
        boxes[0].center()
    }

    pub fn left_edge_at_byte(&mut self, byte: usize) -> Point<Pixels> {
        let plain = self.plain_text();
        let next = plain[byte..]
            .chars()
            .next()
            .map(|ch| byte + ch.len_utf8())
            .unwrap_or(byte);
        let boxes = self.bounds_for_bytes(byte..next);
        assert!(
            !boxes.is_empty(),
            "expected layout bounds for byte range {byte}..{next} in {plain:?}"
        );
        point(boxes[0].left() + px(0.5), boxes[0].center().y)
    }

    pub fn bounds(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("expected debug selector `{selector}` to be painted"))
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

    pub fn shortcut(&mut self, key: &str) {
        self.key(&format!("{PRIMARY}-{key}"));
    }

    pub fn click_at(&mut self, at: Point<Pixels>) {
        self.visual.simulate_click(at, Modifiers::default());
        self.draw();
    }

    pub fn click(&mut self, selector: &'static str) {
        let at = self.bounds(selector).center();
        self.click_at(at);
    }

    pub fn shift_click_at(&mut self, at: Point<Pixels>) {
        self.visual.simulate_click(at, Modifiers::shift());
        self.draw();
    }

    pub fn multi_click_at(&mut self, at: Point<Pixels>, click_count: usize) {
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

    pub fn right_click_at(&mut self, at: Point<Pixels>) {
        self.visual
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        self.visual
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        self.draw();
    }

    pub fn control_click_at(&mut self, at: Point<Pixels>) {
        self.visual
            .simulate_mouse_down(at, MouseButton::Left, Modifiers::control());
        self.visual
            .simulate_mouse_up(at, MouseButton::Left, Modifiers::control());
        self.draw();
    }

    pub fn clipboard(&self) -> Option<String> {
        self.visual
            .read_from_clipboard()
            .and_then(|item| item.text())
    }

    pub fn write_clipboard(&self, text: &str) {
        self.visual
            .write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
    }

    pub fn menu_items(&mut self) -> Vec<MenuItemRow> {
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

    pub fn assert_menu_closed(&mut self) {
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

    pub fn click_menu_item(&mut self, label: &str) {
        let items = self.menu_items();
        let row = items
            .iter()
            .find(|item| item.label == label)
            .unwrap_or_else(|| panic!("menu item {label:?} not found in {items:?}"));
        self.click(MENU_ROW_SELECTORS[row.index]);
    }

    pub fn ring_visible_in(&mut self, target: Bounds<Pixels>) -> bool {
        let bounds = target.dilate(px(4.));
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
}

pub fn range_of(haystack: &str, needle: &str) -> Range<usize> {
    let start = haystack
        .find(needle)
        .unwrap_or_else(|| panic!("{needle:?} not found in {haystack:?}"));
    start..start + needle.len()
}
