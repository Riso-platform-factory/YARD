//! Shared headless fixture for `yard_ui::DateRangePicker` integration tests.
//!
//! Assumed Part C (`date-pickers` #75) seams mirrored from Parts A and B:
//! - Public `yard_ui` types (under `#[cfg(feature = "dev")]`):
//!   - `yard_ui::DateRange` (`Clone`, `Copy`, `Debug`, `PartialEq`, `Eq`):
//!     `new(start: NaiveDate, end: NaiveDate) -> Self`,
//!     `start(&self) -> NaiveDate`,
//!     `end(&self) -> NaiveDate`
//!   - `yard_ui::DateConstraints` (from Part A)
//!   - `yard_ui::DateRangePicker`:
//!     `new(id, label, value: Option<DateRange>, constraints: DateConstraints)`,
//!     `today(NaiveDate)`,
//!     `disabled(bool)`,
//!     `help(impl Into<SharedString>)`,
//!     `on_change(impl Fn(Option<DateRange>, &mut Window, &mut App) + 'static)`,
//!     `#[doc(hidden)] debug_a11y_snapshot(id, window, cx) -> Option<TreeUpdate>`,
//!     `#[doc(hidden)] dispatch_a11y_action(id, node, action, data, window, cx) -> bool`
//! - Debug selectors:
//!   `{id}/field`, `{id}/trigger`, `{id}/clear`, `{id}/error`, `{id}/help`,
//!   `{id}/calendar`, `{id}/calendar/prev-month`, `{id}/calendar/next-month`,
//!   `{id}/calendar/heading`, `{id}/calendar/grid`, `{id}/calendar/weekday/{index}`,
//!   `{id}/calendar/day/{YYYY-MM-DD}`, `{id}/calendar/apply`, `{id}/calendar/empty`,
//!   `{id}/calendar/status`.

use chrono::NaiveDate;
use gpui::{
    Bounds, Context, DevicePixels, FocusHandle, Font, FontId, FontMetrics, FontRun, GlyphId,
    InteractiveElement, IntoElement, KeyBinding, KeyUpEvent, Keystroke, LineLayout, Modifiers,
    MouseButton, NoopTextSystem, ParentElement, Pixels, PlatformTextSystem, Point, Quad, Render,
    RenderGlyphParams, Result, ScrollDelta, ScrollEvent, SharedString, Size, Styled,
    TestAppContext, TestDispatcher, TextRenderingMode, VisualTestContext, Window,
    accesskit::{Action, ActionData, Node, NodeId, Role, TreeUpdate},
    div, point, px, size,
};
use serde_json::json;
use std::{
    borrow::Cow,
    cell::RefCell,
    collections::HashSet,
    fs,
    rc::Rc,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};
use tempfile::NamedTempFile;
use yard_i18n::{DateLength, format_date_for, format_full_date_for};
use yard_settings::WriteOutcome;
use yard_ui::{DateConstraints, DateRange, DateRangePicker, v_flex};

gpui::actions!(
    date_range_picker_test,
    [NextField, PreviousField, HostEscape]
);

const PAINT_TAG_BASE: u32 = 1000;

#[derive(Clone, Debug)]
pub struct ShapedLine {
    tag: u32,
    pub text: String,
    pub font_size: Pixels,
    pub width: Pixels,
    pub height: Pixels,
}

#[derive(Clone)]
pub struct RecordingTextSystem {
    lines: Arc<Mutex<Vec<ShapedLine>>>,
    painted_tags: Arc<Mutex<HashSet<u32>>>,
    next_tag: Arc<AtomicU32>,
}

impl Default for RecordingTextSystem {
    fn default() -> Self {
        Self {
            lines: Arc::default(),
            painted_tags: Arc::default(),
            next_tag: Arc::new(AtomicU32::new(PAINT_TAG_BASE)),
        }
    }
}

impl RecordingTextSystem {
    pub fn clear_visual(&self, visual: &mut VisualTestContext) {
        self.lines.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.painted_tags
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        visual.read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
    }

    pub fn snapshot(&self) -> Vec<String> {
        self.lines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|line| line.text.clone())
            .collect()
    }

    pub fn painted_lines(&self) -> Vec<ShapedLine> {
        let painted = self.painted_tags.lock().unwrap_or_else(|e| e.into_inner());
        self.lines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|line| painted.contains(&line.tag))
            .cloned()
            .collect()
    }
}

impl PlatformTextSystem for RecordingTextSystem {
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
        let normalized = if glyph_id.0 >= PAINT_TAG_BASE {
            GlyphId(1)
        } else {
            glyph_id
        };
        NoopTextSystem.advance(font_id, normalized)
    }

    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        NoopTextSystem.glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        if params.glyph_id.0 >= PAINT_TAG_BASE {
            self.painted_tags
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(params.glyph_id.0);
        }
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
        let mut layout = NoopTextSystem.layout_line(text, font_size, runs);
        let tag = self.next_tag.fetch_add(1, Ordering::Relaxed);
        for run in &mut layout.runs {
            let mut glyphs = std::mem::take(&mut run.glyphs).into_vec();
            for glyph in &mut glyphs {
                glyph.id = GlyphId(tag);
            }
            run.glyphs = gpui::ShapedGlyphs::from_vec(glyphs);
        }
        self.lines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(ShapedLine {
                tag,
                text: text.to_owned(),
                font_size,
                width: layout.width,
                height: layout.ascent - layout.descent,
            });
        layout
    }

    fn recommended_rendering_mode(&self, font_id: FontId, font_size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font_id, font_size)
    }
}

#[derive(Clone)]
pub struct RangePickerConfig {
    pub id: SharedString,
    pub label: SharedString,
    pub value: Option<DateRange>,
    pub constraints: DateConstraints,
    pub today: Option<NaiveDate>,
    pub disabled: bool,
    pub help: Option<SharedString>,
    pub apply_changes: bool,
    pub show_before: bool,
    pub show_after: bool,
}

impl Default for RangePickerConfig {
    fn default() -> Self {
        Self {
            id: "trip".into(),
            label: "Trip dates".into(),
            value: None,
            constraints: DateConstraints::default(),
            today: None,
            disabled: false,
            help: None,
            apply_changes: true,
            show_before: true,
            show_after: true,
        }
    }
}

pub struct SharedState {
    pub config: RangePickerConfig,
    pub changes: Vec<Option<DateRange>>,
    pub host_escapes: usize,
}

struct Host {
    root: FocusHandle,
    state: Rc<RefCell<SharedState>>,
    before: FocusHandle,
    after: FocusHandle,
    outside: FocusHandle,
    window_width: Pixels,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.clone();
        let config = state.borrow().config.clone();
        let on_change_state = state.clone();
        let mut picker = DateRangePicker::new(
            config.id.clone(),
            config.label.clone(),
            config.value,
            config.constraints.clone(),
        )
        .disabled(config.disabled)
        .on_change(move |next, window, _| {
            let mut state = on_change_state.borrow_mut();
            state.changes.push(next);
            if state.config.apply_changes {
                state.config.value = next;
            }
            window.refresh();
        });
        if let Some(today) = config.today {
            picker = picker.today(today);
        }
        if let Some(help) = config.help {
            picker = picker.help(help);
        }
        let escape_state = state.clone();
        let mut root = v_flex()
            .id("date-range-picker-test-root")
            .track_focus(&self.root)
            .size_full()
            .max_w(self.window_width)
            .items_start()
            .gap_3()
            .p_4()
            .key_context("DateRangePickerTestHost")
            .on_action(|_: &NextField, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousField, window, cx| window.focus_prev(cx))
            .on_action(move |_: &HostEscape, _, _| {
                escape_state.borrow_mut().host_escapes += 1;
            });
        if config.show_before {
            root = root.child(
                div()
                    .id("before")
                    .debug_selector(|| "before".into())
                    .track_focus(&self.before)
                    .w(px(60.))
                    .h(px(20.)),
            );
        }
        root = root.child(picker);
        if config.show_after {
            root = root.child(
                div()
                    .id("after")
                    .debug_selector(|| "after".into())
                    .track_focus(&self.after)
                    .w(px(60.))
                    .h(px(20.)),
            );
        }
        root.child(
            div()
                .id("outside")
                .debug_selector(|| "outside".into())
                .track_focus(&self.outside)
                .w(px(80.))
                .h(px(24.)),
        )
        .child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

pub struct Fixture {
    pub visual: VisualTestContext,
    pub before: FocusHandle,
    pub after: FocusHandle,
    pub outside: FocusHandle,
    pub state: Rc<RefCell<SharedState>>,
    _settings_file: NamedTempFile,
}

impl Fixture {
    pub fn open(cx: &mut TestAppContext, config: RangePickerConfig) -> Self {
        Self::open_sized(cx, size(px(800.), px(640.)), config)
    }

    pub fn open_sized(
        cx: &mut TestAppContext,
        viewport: Size<Pixels>,
        config: RangePickerConfig,
    ) -> Self {
        Self::open_themed(cx, viewport, config, None)
    }

    pub fn open_themed(
        cx: &mut TestAppContext,
        viewport: Size<Pixels>,
        config: RangePickerConfig,
        theme: Option<(&str, f32)>,
    ) -> Self {
        let settings_file = NamedTempFile::new().expect("temp settings file");
        let settings = theme.map_or_else(
            || json!({}),
            |(mode, size)| json!({ "theme": { "mode": mode, "ui_font_size": size } }),
        );
        fs::write(settings_file.path(), settings.to_string()).expect("write initial settings");
        let path = settings_file.path().to_path_buf();
        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, path);
            yard_i18n::init(cx);
            yard_i18n::set_system_locale_for_tests(cx, None);
            for tag in ["en", "vi", "fa-IR", "ar-EG"] {
                let _ = yard_i18n::register(cx, "app", tag, r#"{"hello": "ok"}"#);
            }
            yard_ui::init(cx);
            if theme.is_some() {
                yard_ui::apply_theme_setting(cx);
            }
            cx.bind_keys([
                KeyBinding::new("tab", NextField, Some("DateRangePickerTestHost")),
                KeyBinding::new("shift-tab", PreviousField, Some("DateRangePickerTestHost")),
                KeyBinding::new("escape", HostEscape, Some("DateRangePickerTestHost")),
            ]);
        });
        let state = Rc::new(RefCell::new(SharedState {
            config,
            changes: Vec::new(),
            host_escapes: 0,
        }));
        let host_state = state.clone();
        let window = cx.open_window(viewport, move |_, cx| Host {
            root: cx.focus_handle(),
            state: host_state,
            before: cx.focus_handle().tab_stop(true),
            after: cx.focus_handle().tab_stop(true),
            outside: cx.focus_handle(),
            window_width: viewport.width,
        });
        let (before, after, outside) = window
            .read_with(cx, |host, _| {
                (
                    host.before.clone(),
                    host.after.clone(),
                    host.outside.clone(),
                )
            })
            .unwrap();
        let mut fixture = Self {
            visual: VisualTestContext::from_window(window.into(), cx),
            before,
            after,
            outside,
            state,
            _settings_file: settings_file,
        };
        let show_before = fixture.state.borrow().config.show_before;
        let show_after = fixture.state.borrow().config.show_after;
        fixture.visual.update(|window, cx| {
            window.activate_window();
            window.set_rem_size(yard_ui::ui_font_size(cx));
            if show_before {
                window.focus(&fixture.before, cx);
            } else if show_after {
                window.focus(&fixture.after, cx);
            }
        });
        fixture.step_frames(2);
        fixture
    }

    pub fn open_with_recording(
        viewport: Size<Pixels>,
        config: RangePickerConfig,
    ) -> (Self, RecordingTextSystem) {
        Self::open_themed_with_recording(viewport, config, None)
    }

    pub fn open_themed_with_recording(
        viewport: Size<Pixels>,
        config: RangePickerConfig,
        theme: Option<(&str, f32)>,
    ) -> (Self, RecordingTextSystem) {
        let recorder = RecordingTextSystem::default();
        let mut app = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(recorder.clone()),
        );
        let fixture = Self::open_themed(&mut app, viewport, config, theme);
        (fixture, recorder)
    }

    pub fn id(&self) -> String {
        self.state.borrow().config.id.to_string()
    }

    pub fn selector(&self, suffix: &str) -> String {
        format!("{}/{suffix}", self.id())
    }

    pub fn day_selector(&self, date: NaiveDate) -> String {
        format!("{}/calendar/day/{}", self.id(), date.format("%Y-%m-%d"))
    }

    pub fn draw(&mut self) {
        self.visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }

    pub fn step_frames(&mut self, frames: usize) {
        for _ in 0..frames {
            self.visual.run_until_parked();
            self.visual.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
                window.draw(cx).clear(cx);
            });
            self.visual.run_until_parked();
        }
    }

    pub fn set_locale(&mut self, tag: &str) {
        let task = self
            .visual
            .update(|_, cx| yard_settings::write_value(cx, "language", "locale", json!(tag)));
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        self.visual.update(|_, cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        self.visual.run_until_parked();
        let outcome = slot.borrow_mut().take().expect("task did not complete");
        assert_eq!(outcome, WriteOutcome::Written);
        self.step_frames(3);
        self.visual.read(|cx| {
            assert_eq!(yard_i18n::locale(cx).as_str(), tag);
        });
    }

    pub fn key(&mut self, key: &str) {
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .unwrap_or_else(|err| panic!("valid keystroke {key:?}: {err}"))
            .with_simulated_ime();
        self.visual
            .update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
        self.visual.simulate_event(KeyUpEvent { keystroke });
        self.step_frames(2);
    }

    pub fn try_bounds(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        static SELECTORS: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Mutex::default);
        let static_selector = {
            let mut set = SELECTORS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(&existing) = set.get(selector) {
                existing
            } else {
                let leaked: &'static str = Box::leak(selector.to_owned().into_boxed_str());
                set.insert(leaked);
                leaked
            }
        };
        self.visual.debug_bounds(static_selector)
    }

    pub fn bounds(&mut self, selector: &str) -> Bounds<Pixels> {
        self.try_bounds(selector)
            .unwrap_or_else(|| panic!("expected debug selector {selector:?} to be drawn"))
    }

    pub fn click_raw(&mut self, selector: &str) {
        let at = self.bounds(selector).center();
        self.visual.simulate_click(at, Modifiers::default());
        self.step_frames(3);
    }

    pub fn click(&mut self, suffix: &str) {
        let selector = self.selector(suffix);
        self.click_raw(&selector);
    }

    pub fn click_day(&mut self, date: NaiveDate) {
        let selector = self.day_selector(date);
        self.click_raw(&selector);
    }

    pub fn hover(&mut self, selector: &str) {
        let at = self.bounds(selector).center();
        self.visual
            .simulate_mouse_move(at, None::<MouseButton>, Modifiers::default());
        self.step_frames(2);
    }

    pub fn hover_day(&mut self, date: NaiveDate) {
        let selector = self.day_selector(date);
        self.hover(&selector);
    }

    pub fn hover_past_tooltip_delay(&mut self, selector: &str) {
        let at = self.bounds(selector).center();
        self.visual
            .simulate_mouse_move(at, None::<MouseButton>, Modifiers::default());
        self.visual
            .executor()
            .advance_clock(Duration::from_millis(600));
        self.visual.run_until_parked();
        self.draw();
    }

    pub fn leave_hover(&mut self) {
        let at = self.bounds("outside").center();
        self.visual
            .simulate_mouse_move(at, None::<MouseButton>, Modifiers::default());
        self.draw();
    }

    pub fn mouse_down(&mut self, selector: &str) {
        let at = self.bounds(selector).center();
        self.visual
            .simulate_mouse_move(at, None::<MouseButton>, Modifiers::default());
        self.visual
            .simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        self.draw();
    }

    pub fn mouse_up_at(&mut self, at: Point<Pixels>) {
        self.visual
            .simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        self.step_frames(2);
    }

    pub fn scroll_y_at(&mut self, at: Point<Pixels>, delta_y: Pixels) {
        self.visual.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), delta_y)),
            ..Default::default()
        });
        self.step_frames(2);
    }

    pub fn open_calendar(&mut self) {
        self.click("trigger");
        assert!(
            self.calendar_is_open(),
            "range calendar should be open after clicking trigger"
        );
    }

    pub fn calendar_is_open(&mut self) -> bool {
        let selector = self.selector("calendar");
        self.try_bounds(&selector).is_some()
    }

    pub fn focused(&mut self) -> Option<FocusHandle> {
        self.visual.update(|window, cx| window.focused(cx))
    }

    pub fn focus_before(&mut self) {
        self.visual
            .update(|window, cx| window.focus(&self.before, cx));
        self.draw();
    }

    pub fn is_focused(&mut self, handle: &FocusHandle) -> bool {
        self.visual.update(|window, _| handle.is_focused(window))
    }

    pub fn value(&self) -> Option<DateRange> {
        self.state.borrow().config.value
    }

    pub fn set_value(&mut self, value: Option<DateRange>) {
        self.state.borrow_mut().config.value = value;
        self.step_frames(2);
    }

    pub fn set_constraints(&mut self, constraints: DateConstraints) {
        self.state.borrow_mut().config.constraints = constraints;
        self.step_frames(2);
    }

    pub fn set_disabled(&mut self, disabled: bool) {
        self.state.borrow_mut().config.disabled = disabled;
        self.step_frames(2);
    }

    pub fn changes(&self) -> Vec<Option<DateRange>> {
        self.state.borrow().changes.clone()
    }

    pub fn clear_changes(&self) {
        self.state.borrow_mut().changes.clear();
    }

    pub fn host_escapes(&self) -> usize {
        self.state.borrow().host_escapes
    }

    pub fn a11y_snapshot(&mut self) -> TreeUpdate {
        let id = self.id();
        self.visual
            .update(|window, cx| DateRangePicker::debug_a11y_snapshot(id, window, cx))
            .expect("DateRangePicker accessibility snapshot")
    }

    pub fn dispatch_a11y(
        &mut self,
        node: NodeId,
        action: Action,
        data: Option<ActionData>,
    ) -> bool {
        let id = self.id();
        let handled = self.visual.update(|window, cx| {
            DateRangePicker::dispatch_a11y_action(id, node, action, data, window, cx)
        });
        self.step_frames(2);
        handled
    }

    pub fn painted_quads_in(&mut self, selector: &str) -> Vec<Quad> {
        let bounds = self.bounds(selector).dilate(px(3.));
        self.visual.update(|window, _| {
            let scale = window.scale_factor();
            window
                .painted_quads()
                .into_iter()
                .filter(|quad| {
                    let origin = quad.bounds.origin.map(|v| px(v.as_f32() / scale));
                    let br = quad.bounds.bottom_right().map(|v| px(v.as_f32() / scale));
                    bounds.contains(&origin) && bounds.contains(&br)
                })
                .collect()
        })
    }

    pub fn has_focus_ring_on(&mut self, selector: &str) -> bool {
        let quads = self.painted_quads_in(selector);
        let border_focused = self.visual.read(|cx| yard_ui::palette(cx).border_focused);
        quads.iter().any(|quad| {
            quad.border_color == border_focused
                && (quad.border_widths.top.as_f32() > 0.
                    || quad.border_widths.right.as_f32() > 0.
                    || quad.border_widths.bottom.as_f32() > 0.
                    || quad.border_widths.left.as_f32() > 0.)
        })
    }
}

pub fn ymd(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day)
        .unwrap_or_else(|| panic!("valid date {year:04}-{month:02}-{day:02}"))
}

pub fn range(start: NaiveDate, end: NaiveDate) -> DateRange {
    DateRange::new(start, end)
}

pub fn node_by_id(tree: &TreeUpdate, id: NodeId) -> &Node {
    &tree
        .nodes
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .unwrap_or_else(|| panic!("missing node {id:?} in TreeUpdate"))
        .1
}

pub fn focused_node(tree: &TreeUpdate) -> Option<(NodeId, &Node)> {
    tree.nodes
        .iter()
        .find(|(id, _)| *id == tree.focus)
        .map(|(id, node)| (*id, node))
}

pub fn nodes_with_role(tree: &TreeUpdate, role: Role) -> Vec<(NodeId, &Node)> {
    tree.nodes
        .iter()
        .filter(|(_, node)| node.role() == role)
        .map(|(id, node)| (*id, node))
        .collect()
}

pub fn dialog_node(tree: &TreeUpdate) -> Option<(NodeId, &Node)> {
    nodes_with_role(tree, Role::Dialog).into_iter().next()
}

pub fn grid_node(tree: &TreeUpdate) -> Option<(NodeId, &Node)> {
    nodes_with_role(tree, Role::Grid).into_iter().next()
}

pub fn column_headers(tree: &TreeUpdate) -> Vec<(NodeId, &Node)> {
    let Some((_, grid)) = grid_node(tree) else {
        return Vec::new();
    };
    grid.children()
        .iter()
        .flat_map(|row_id| node_by_id(tree, *row_id).children().iter().copied())
        .filter_map(|child_id| {
            let child = node_by_id(tree, child_id);
            (child.role() == Role::ColumnHeader).then_some((child_id, child))
        })
        .collect()
}

pub fn grid_cells(tree: &TreeUpdate) -> Vec<(NodeId, &Node)> {
    let Some((_, grid)) = grid_node(tree) else {
        return Vec::new();
    };
    grid.children()
        .iter()
        .flat_map(|row_id| node_by_id(tree, *row_id).children().iter().copied())
        .filter_map(|child_id| {
            let child = node_by_id(tree, child_id);
            (child.role() == Role::GridCell).then_some((child_id, child))
        })
        .collect()
}

pub fn status_nodes(tree: &TreeUpdate) -> Vec<(NodeId, &Node)> {
    nodes_with_role(tree, Role::Status)
}

pub fn button_by_label_fragment<'a>(
    tree: &'a TreeUpdate,
    fragment: &str,
) -> Option<(NodeId, &'a Node)> {
    let needle = fragment.to_lowercase();
    nodes_with_role(tree, Role::Button)
        .into_iter()
        .find(|(_, node)| {
            node.label()
                .is_some_and(|label| label.to_lowercase().contains(&needle))
        })
}

pub fn apply_button(tree: &TreeUpdate) -> Option<(NodeId, &Node)> {
    button_by_label_fragment(tree, "apply")
}

fn label_matches_full_date(label: &str, full: &str) -> bool {
    if label == full {
        return true;
    }
    if let Some(rest) = label.strip_prefix(full) {
        return rest.chars().next().is_none_or(|ch| !ch.is_alphanumeric());
    }
    if let Some(index) = label.find(full) {
        let before_ok = label[..index]
            .chars()
            .next_back()
            .is_none_or(|ch| !ch.is_alphanumeric());
        let after_ok = label[index + full.len()..]
            .chars()
            .next()
            .is_none_or(|ch| !ch.is_alphanumeric());
        return before_ok && after_ok;
    }
    false
}

pub fn day_cell_for<'a>(
    tree: &'a TreeUpdate,
    locale: &str,
    date: NaiveDate,
) -> Option<(NodeId, &'a Node)> {
    let full = format_full_date_for(locale, date);
    grid_cells(tree).into_iter().find(|(_, node)| {
        node.label()
            .is_some_and(|label| label_matches_full_date(label, full.as_str()))
    })
}

pub fn active_day_matches(tree: &TreeUpdate, locale: &str, date: NaiveDate) -> bool {
    let full = format_full_date_for(locale, date);
    focused_node(tree)
        .filter(|(_, node)| node.role() == Role::GridCell)
        .and_then(|(_, node)| node.label())
        .is_some_and(|label| label_matches_full_date(label, full.as_str()))
}

pub fn active_day_label(tree: &TreeUpdate) -> Option<String> {
    focused_node(tree)
        .filter(|(_, node)| node.role() == Role::GridCell)
        .and_then(|(_, node)| node.label().map(str::to_owned))
}

pub fn date_role_marker(locale: &str, date: NaiveDate, label: &str) -> String {
    let full = format_full_date_for(locale, date);
    label
        .replace(full.as_str(), "")
        .trim_matches(|ch: char| {
            ch.is_whitespace() || matches!(ch, ',' | '—' | '–' | '-' | ':' | '(' | ')')
        })
        .to_lowercase()
}

pub fn mentions_date(locale: &str, text: &str, date: NaiveDate) -> bool {
    [
        format_date_for(locale, date, DateLength::Short),
        format_date_for(locale, date, DateLength::Medium),
        format_date_for(locale, date, DateLength::Long),
        format_full_date_for(locale, date),
    ]
    .iter()
    .any(|formatted| text.contains(formatted.as_str()))
}
