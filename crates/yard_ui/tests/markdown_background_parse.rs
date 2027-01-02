//! Round-14 tests for `#86 markdown` full background parsing on `append`
//! (contract section 3):
//! - `append` updates `text()` immediately and parses the full source in the
//!   background, keeping the last finished parse drawn, selectable, copyable,
//!   and published to accessibility until the parse finishes;
//! - appends while a parse runs coalesce into at most one follow-up parse
//!   (measured via `Markdown::parses_run(&self) -> usize`);
//! - `set_text` parses synchronously and drops any pending background parse;
//! - selections made while a parse is pending remap by source position when the
//!   parse lands;
//! - thirteenth-review reproductions match `set_text` across every split and
//!   one-character streaming;
//! - unchanged blocks before the tail keep both their shaping (`blocks_laid_out`)
//!   and their accessibility node ids across appends.
//!
//! Expected not to compile until `Markdown::parses_run(&self) -> usize` is added.

#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;

#[path = "support/timing.rs"]
mod timing;

use gpui::{
    AnyWindowHandle, AppContext, Bounds, ClipboardItem, Context, DevicePixels, Entity, FocusHandle,
    Focusable, Font, FontId, FontMetrics, FontRun, FontWeight, GlyphId, InputEvent,
    InteractiveElement, IntoElement, KeyUpEvent, Keystroke, LineLayout, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, NoopTextSystem, ParentElement, Pixels,
    PlatformTextSystem, Point, Render, RenderGlyphParams, Result, ScrollDelta, ScrollEvent, Size,
    Styled, TestAppContext, TextRenderingMode, TouchPhase, VisualTestContext, Window, WindowHandle,
    accesskit::{Node, NodeId, Role, TextPosition, TextSelection, Toggled, TreeUpdate},
    div, point, px, size,
};
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap, HashSet},
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use yard_ui::{Markdown, Menu, bind_rich_text_keys, v_flex};

#[cfg(target_os = "macos")]
const PRIMARY: &str = "cmd";
#[cfg(not(target_os = "macos"))]
const PRIMARY: &str = "ctrl";

type NodeMap<'a> = HashMap<NodeId, &'a Node>;
type LinkList = Vec<(Option<String>, Option<String>)>;
type TextRunNodes<'a> = Vec<(NodeId, &'a Node)>;
type DescendantRunIds = BTreeMap<NodeId, Vec<NodeId>>;
type RenderCounter = Rc<Cell<usize>>;
type UrlLog = Rc<RefCell<Vec<String>>>;
type ObservedResult<T> = Rc<RefCell<Option<T>>>;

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
        }
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    });
}

/// Pumps background/foreground tasks and any GPUI-scheduled frames until idle.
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

struct BgHost {
    root: FocusHandle,
    markdown: Entity<Markdown>,
    width: Pixels,
    mounted: bool,
    render_count: RenderCounter,
}

impl Render for BgHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count.set(self.render_count.get() + 1);
        let mut body = v_flex()
            .size_full()
            .relative()
            .p_4()
            .track_focus(&self.root);
        if self.mounted {
            body = body.child(div().w(self.width).child(self.markdown.clone()));
        }
        body.child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

struct BgFixture {
    visual: VisualTestContext,
    window: AnyWindowHandle,
    host: Entity<BgHost>,
    markdown: Entity<Markdown>,
    render_count: RenderCounter,
}

impl BgFixture {
    fn open(cx: &mut TestAppContext, width: f32, text: &str) -> Self {
        let owned = text.to_owned();
        Self::open_with(cx, width, move |window, cx| {
            Markdown::new(owned.as_str(), window, cx).label("Doc")
        })
    }

    fn open_with_noop_link(cx: &mut TestAppContext, width: f32, text: &str) -> Self {
        let owned = text.to_owned();
        Self::open_with(cx, width, move |window, cx| {
            Markdown::new(owned.as_str(), window, cx)
                .label("Doc")
                .on_link(|_, _, _| {})
        })
    }

    fn open_with(
        cx: &mut TestAppContext,
        width: f32,
        build: impl FnOnce(&mut Window, &mut Context<Markdown>) -> Markdown + 'static,
    ) -> Self {
        init_app(cx);
        let render_count: RenderCounter = Rc::new(Cell::new(0));
        let host_renders = render_count.clone();
        let window: WindowHandle<BgHost> =
            cx.open_window(size(px(width.max(640.)), px(900.)), move |window, cx| {
                let markdown = cx.new(|cx| build(window, cx));
                BgHost {
                    root: cx.focus_handle(),
                    markdown,
                    width: px(width),
                    mounted: true,
                    render_count: host_renders,
                }
            });
        let host = window.root(cx).expect("bg host root");
        let markdown = host.read_with(cx, |host, _| host.markdown.clone());
        let any_window: AnyWindowHandle = window.into();
        let mut visual = VisualTestContext::from_window(any_window, cx);
        visual.simulate_accessibility_activation();
        visual.update(|window, cx| {
            window.activate_window();
            markdown.focus_handle(cx).focus(window, cx);
        });
        settle_scheduled(&mut visual);
        Self {
            visual,
            window: any_window,
            host,
            markdown,
            render_count,
        }
    }

    fn set_mounted(&mut self, mounted: bool) {
        let markdown = self.markdown.clone();
        self.visual.update(|window, cx| {
            self.host.update(cx, |host, cx| {
                host.mounted = mounted;
                cx.notify();
            });
            if mounted {
                markdown.focus_handle(cx).focus(window, cx);
            }
        });
        self.settle();
    }

    fn render_count(&self) -> usize {
        self.render_count.get()
    }

    fn park_without_simulate_next_frame(&self) {
        self.visual.run_until_parked();
    }

    fn settle(&mut self) {
        settle_scheduled(&mut self.visual);
    }

    fn draw_without_parking(&mut self) {
        self.visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }

    fn text(&self) -> String {
        self.markdown
            .read_with(&self.visual, |md, _| md.text().to_owned())
    }

    fn plain_text(&self) -> String {
        self.markdown
            .read_with(&self.visual, |md, _| md.plain_text().to_owned())
    }

    fn parses_run(&self) -> usize {
        self.markdown
            .read_with(&self.visual, |md, _| md.parses_run())
    }

    fn blocks_laid_out(&self) -> usize {
        self.markdown
            .read_with(&self.visual, |md, _| md.blocks_laid_out())
    }

    fn set_text_unparked(&mut self, text: &str) {
        self.visual
            .update(|_, cx| self.markdown.update(cx, |md, cx| md.set_text(text, cx)));
    }

    fn set_text(&mut self, text: &str) {
        self.set_text_unparked(text);
        self.settle();
    }

    fn append_unparked(&mut self, chunk: &str) {
        self.visual
            .update(|_, cx| self.markdown.update(cx, |md, cx| md.append(chunk, cx)));
    }

    fn append(&mut self, chunk: &str) {
        self.append_unparked(chunk);
        self.settle();
    }

    fn tick_background_only(&self) -> bool {
        self.visual.cx.dispatcher.tick(true)
    }

    fn tick_one(&self) -> bool {
        self.visual.cx.dispatcher.tick(false)
    }

    /// Drives the spawned background parse task to completion without letting
    /// the UI-thread swap-in run yet. Works whether `background_spawn` is
    /// queued eagerly in `append` (as Zed does) or after one local poll.
    fn drive_background_parse_without_swap(&self, parses_before: usize) {
        if self.tick_background_only() {
            return;
        }
        for _ in 0..8 {
            if self.tick_background_only() {
                return;
            }
            if !self.tick_one() {
                return;
            }
            if self.parses_run() > parses_before {
                return;
            }
        }
    }

    fn snapshot(&mut self) -> TreeUpdate {
        a11y::draw_active_tree(&mut self.visual)
    }

    fn bounds(&mut self, selector: &str) -> Bounds<Pixels> {
        let key: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.visual
            .debug_bounds(key)
            .unwrap_or_else(|| panic!("expected debug selector `{selector}`"))
    }

    fn maybe_bounds(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        let key: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.visual.debug_bounds(key)
    }

    fn key_without_parking(&mut self, key: &str) {
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .unwrap_or_else(|err| panic!("invalid keystroke {key:?}: {err}"))
            .with_simulated_ime();
        self.visual.update(|window, cx| {
            window.dispatch_keystroke(keystroke.clone(), cx);
            window.dispatch_event(KeyUpEvent { keystroke }.to_platform_input(), cx);
        });
    }

    fn double_click_without_parking(&mut self, at: Point<Pixels>) {
        let move_ev = MouseMoveEvent {
            position: at,
            modifiers: Modifiers::default(),
            pressed_button: None,
        };
        let down_ev = MouseDownEvent {
            position: at,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        };
        let up_ev = MouseUpEvent {
            position: at,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 2,
        };
        self.visual.update(|window, cx| {
            window.dispatch_event(move_ev.to_platform_input(), cx);
            window.dispatch_event(down_ev.to_platform_input(), cx);
            window.dispatch_event(up_ev.to_platform_input(), cx);
        });
    }

    fn set_a11y_selection_without_parking(&mut self, selection: TextSelection) -> bool {
        self.visual.update(|window, cx| {
            self.markdown.update(cx, |md, cx| {
                md.set_a11y_selection_by_id(selection, window, cx)
            })
        })
    }

    fn copy_selected_without_parking(&mut self) -> Option<String> {
        self.visual
            .write_to_clipboard(ClipboardItem::new_string("__BG_PARSE_SENTINEL__".into()));
        self.key_without_parking(&format!("{PRIMARY}-c"));
        self.visual
            .read_from_clipboard()
            .and_then(|item| item.text())
            .filter(|text| text != "__BG_PARSE_SENTINEL__")
    }

    fn select_all_and_copy_without_parking(&mut self) -> Option<String> {
        self.key_without_parking(&format!("{PRIMARY}-a"));
        self.copy_selected_without_parking()
    }

    fn key(&mut self, key: &str) {
        self.key_without_parking(key);
        self.settle();
    }

    fn move_mouse(&mut self, at: Point<Pixels>) {
        self.visual
            .simulate_mouse_move(at, None, Modifiers::default());
        self.settle();
    }

    fn scroll_horizontal_at(&mut self, at: Point<Pixels>, delta_x: f32) {
        self.visual.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(delta_x), px(0.))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            ..ScrollEvent::default()
        });
        self.settle();
    }

    fn focus_next(&mut self) {
        self.visual.update(|window, cx| window.focus_next(cx));
        self.settle();
    }

    fn focused(&mut self) -> Option<FocusHandle> {
        self.visual.update(|window, cx| window.focused(cx))
    }

    fn clipboard_text(&self) -> Option<String> {
        self.visual
            .read_from_clipboard()
            .and_then(|item| item.text())
    }

    fn press_down_without_parking(&mut self, at: Point<Pixels>) {
        let move_ev = MouseMoveEvent {
            position: at,
            modifiers: Modifiers::default(),
            pressed_button: None,
        };
        let down_ev = MouseDownEvent {
            position: at,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 1,
            first_mouse: false,
        };
        self.visual.update(|window, cx| {
            window.dispatch_event(move_ev.to_platform_input(), cx);
            window.dispatch_event(down_ev.to_platform_input(), cx);
        });
    }

    fn release_up_without_parking(&mut self, at: Point<Pixels>) {
        let up_ev = MouseUpEvent {
            position: at,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 1,
        };
        self.visual.update(|window, cx| {
            window.dispatch_event(up_ev.to_platform_input(), cx);
        });
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct A11yShape {
    role: Role,
    label: Option<String>,
    value: Option<String>,
    url: Option<String>,
    level: Option<usize>,
    toggled: Option<Toggled>,
    read_only: bool,
    position_in_set: Option<usize>,
    size_of_set: Option<usize>,
    row_count: Option<usize>,
    column_count: Option<usize>,
    row_index: Option<usize>,
    column_index: Option<usize>,
    children: Vec<A11yShape>,
}

impl A11yShape {
    fn collect_links(&self, out: &mut LinkList) {
        if self.role == Role::Link {
            out.push((self.label.clone(), self.url.clone()));
        }
        for child in &self.children {
            child.collect_links(out);
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct ViewSnapshot {
    text: String,
    plain_text: String,
    links: LinkList,
    a11y: A11yShape,
}

fn build_shape(
    map: &NodeMap<'_>,
    id: NodeId,
    visited: &mut HashSet<NodeId>,
    context: &str,
) -> A11yShape {
    assert!(
        visited.insert(id),
        "{context}: cycle or duplicate parent at {id:?}"
    );
    let node = *map
        .get(&id)
        .unwrap_or_else(|| panic!("{context}: missing node {id:?}"));
    let children = node
        .children()
        .iter()
        .map(|&child| build_shape(map, child, visited, context))
        .collect();
    A11yShape {
        role: node.role(),
        label: node.label().map(ToOwned::to_owned),
        value: node.value().map(ToOwned::to_owned),
        url: node.url().map(ToOwned::to_owned),
        level: node.level(),
        toggled: node.toggled(),
        read_only: node.is_read_only(),
        position_in_set: node.position_in_set(),
        size_of_set: node.size_of_set(),
        row_count: node.row_count(),
        column_count: node.column_count(),
        row_index: node.row_index(),
        column_index: node.column_index(),
        children,
    }
}

fn capture_snapshot(fixture: &mut BgFixture, context: &str) -> ViewSnapshot {
    let update = fixture.snapshot();
    assert!(
        !update.nodes.is_empty(),
        "{context}: drawn TreeUpdate must not be empty"
    );
    let mut map: NodeMap<'_> = HashMap::with_capacity(update.nodes.len());
    for (id, node) in &update.nodes {
        let prev = map.insert(*id, node);
        assert!(
            prev.is_none(),
            "{context}: duplicate NodeId {id:?} (role={:?})",
            node.role()
        );
    }
    let docs: Vec<NodeId> = update
        .nodes
        .iter()
        .filter_map(|(id, node)| (node.role() == Role::Document).then_some(*id))
        .collect();
    assert_eq!(
        docs.len(),
        1,
        "{context}: expected 1 Role::Document, got {docs:?}"
    );
    let mut visited = HashSet::new();
    let a11y = build_shape(&map, docs[0], &mut visited, context);
    let mut links = Vec::new();
    a11y.collect_links(&mut links);
    ViewSnapshot {
        text: fixture.text(),
        plain_text: fixture.plain_text(),
        links,
        a11y,
    }
}

fn block_text_run_nodes<'a>(
    snap: &'a TreeUpdate,
    non_empty_block_index: usize,
) -> TextRunNodes<'a> {
    let map: NodeMap<'_> = snap.nodes.iter().map(|(id, node)| (*id, node)).collect();
    let doc_id = snap
        .nodes
        .iter()
        .find_map(|(id, node)| (node.role() == Role::Document).then_some(*id))
        .expect("expected Role::Document node");
    let mut non_empty_blocks = Vec::new();
    let mut stack = vec![doc_id];
    while let Some(id) = stack.pop() {
        let node = map[&id];
        let mut runs = Vec::new();
        let mut non_runs = Vec::new();
        for &child in node.children() {
            let child_node = map[&child];
            if child_node.role() == Role::TextRun {
                runs.push((child, child_node));
            } else {
                non_runs.push(child);
            }
        }
        if runs
            .iter()
            .any(|(_, run)| !run.value().unwrap_or_default().is_empty())
        {
            non_empty_blocks.push(runs);
        }
        for child in non_runs.into_iter().rev() {
            stack.push(child);
        }
    }
    non_empty_blocks
        .into_iter()
        .nth(non_empty_block_index)
        .unwrap_or_else(|| panic!("missing non-empty block[{non_empty_block_index}]"))
}

fn text_position_at_byte(
    runs: &[(NodeId, &Node)],
    target_byte: usize,
    context: &str,
) -> TextPosition {
    let mut byte = 0usize;
    for &(id, node) in runs {
        let lengths = node.character_lengths();
        for (slot, &len) in lengths.iter().enumerate() {
            if byte == target_byte {
                return TextPosition {
                    node: id,
                    character_index: slot,
                };
            }
            byte += usize::from(len);
        }
        if byte == target_byte {
            return TextPosition {
                node: id,
                character_index: lengths.len(),
            };
        }
    }
    panic!(
        "{context}: byte offset {target_byte} did not land on a TextRun boundary (total bytes={byte})"
    );
}

fn collect_descendant_ids_by_role(
    map: &NodeMap<'_>,
    root: NodeId,
    role: Role,
    out: &mut Vec<NodeId>,
) {
    let node = map[&root];
    if node.role() == role {
        out.push(root);
    }
    for &child in node.children() {
        collect_descendant_ids_by_role(map, child, role, out);
    }
}

fn compare_snapshots(
    actual: &ViewSnapshot,
    expected: &ViewSnapshot,
    label: &str,
    failures: &mut Vec<String>,
) {
    if actual.text != expected.text {
        failures.push(format!(
            "{label}: text() mismatch\n  actual:   {:?}\n  expected: {:?}",
            actual.text, expected.text
        ));
    }
    if actual.plain_text != expected.plain_text {
        failures.push(format!(
            "{label}: plain_text() mismatch\n  actual:   {:?}\n  expected: {:?}",
            actual.plain_text, expected.plain_text
        ));
    }
    if actual.links != expected.links {
        failures.push(format!(
            "{label}: links mismatch\n  actual:   {:?}\n  expected: {:?}",
            actual.links, expected.links
        ));
    }
    if actual.a11y != expected.a11y {
        failures.push(format!(
            "{label}: accessibility tree mismatch\n  actual:   {:?}\n  expected: {:?}",
            actual.a11y, expected.a11y
        ));
    }
}

struct ReproCase {
    name: &'static str,
    prefix: &'static str,
    suffix: &'static str,
}

fn assert_repro_cases_match_set_text(cx: &mut TestAppContext, suite: &str, cases: &[ReproCase]) {
    let mut ref_app = cx.new_app();
    let mut reference = BgFixture::open_with_noop_link(&mut ref_app, 640., "");
    let mut actual_app = cx.new_app();
    let mut actual = BgFixture::open_with_noop_link(&mut actual_app, 640., "");
    let mut failures = Vec::new();

    for case in cases {
        let full = format!("{}{}", case.prefix, case.suffix);
        reference.set_text(&full);
        let expected_full = capture_snapshot(&mut reference, &format!("{}: set_text", case.name));

        // 1. Exact reproduction: set_text(prefix) then append(suffix).
        actual.set_text(case.prefix);
        actual.append(case.suffix);
        let actual_repro = capture_snapshot(&mut actual, &format!("{}: repro", case.name));
        compare_snapshots(
            &actual_repro,
            &expected_full,
            &format!("{} (set_text+append repro)", case.name),
            &mut failures,
        );

        // 2. Every 2-way character split (both set_text+append and append+append).
        let mut split_failures = 0usize;
        for (split, _) in full.char_indices().skip(1) {
            let left = &full[..split];
            let right = &full[split..];

            actual.set_text(left);
            actual.append(right);
            let sa = capture_snapshot(&mut actual, &format!("{}: split sa @{split}", case.name));
            let before = failures.len();
            compare_snapshots(
                &sa,
                &expected_full,
                &format!(
                    "{} (set_text({left:?})+append({right:?}) @{split})",
                    case.name
                ),
                &mut failures,
            );
            if failures.len() > before {
                split_failures += 1;
                if split_failures >= 2 {
                    break;
                }
            }

            actual.set_text("");
            actual.append(left);
            actual.append(right);
            let aa = capture_snapshot(&mut actual, &format!("{}: split aa @{split}", case.name));
            let before = failures.len();
            compare_snapshots(
                &aa,
                &expected_full,
                &format!(
                    "{} (append({left:?})+append({right:?}) @{split})",
                    case.name
                ),
                &mut failures,
            );
            if failures.len() > before {
                split_failures += 1;
                if split_failures >= 2 {
                    break;
                }
            }
        }

        // 3. One-character streaming from "", compared against set_text at every step.
        actual.set_text("");
        for (idx, ch) in full.char_indices() {
            let end = idx + ch.len_utf8();
            let piece = &full[idx..end];
            let prefix = &full[..end];
            actual.append(piece);
            reference.set_text(prefix);
            let actual_step =
                capture_snapshot(&mut actual, &format!("{}: stream @{end}", case.name));
            let expected_step =
                capture_snapshot(&mut reference, &format!("{}: stream ref @{end}", case.name));
            let before = failures.len();
            compare_snapshots(
                &actual_step,
                &expected_step,
                &format!("{} (1-char stream @{end}, chunk {piece:?})", case.name),
                &mut failures,
            );
            if failures.len() > before {
                break;
            }
        }
    }

    assert!(
        failures.is_empty(),
        "{suite}: {} failure(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[derive(Default)]
struct LineCountRecorder {
    lines: Mutex<Vec<String>>,
}

impl LineCountRecorder {
    fn clear(&self) {
        self.lines.lock().unwrap().clear();
    }

    fn snapshot(&self) -> Vec<String> {
        self.lines.lock().unwrap().clone()
    }
}

impl PlatformTextSystem for LineCountRecorder {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        vec!["IBM Plex Sans".into(), "Lilex".into()]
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
        self.lines.lock().unwrap().push(text.to_owned());
        NoopTextSystem.layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font, size)
    }
}

// =========================================================================
// 1. Background parse deferral: before vs after parking
// =========================================================================

#[gpui::test]
fn append_is_deferred_to_background_and_view_keeps_last_parse_until_parked(
    cx: &mut TestAppContext,
) {
    let initial = "# Heading\n\nFirst paragraph.";
    let chunk = "\n\nSecond **appended** paragraph.\n\n```rust\nlet x = 1;\n```";
    let full = format!("{initial}{chunk}");

    let mut fixture = BgFixture::open(cx, 480., initial);
    let parses_before = fixture.parses_run();
    assert!(
        parses_before >= 1,
        "Markdown::new must count its initial parse in parses_run(), got {parses_before}"
    );
    let before_snap = capture_snapshot(&mut fixture, "before append");
    assert!(fixture.maybe_bounds("markdown-block-0").is_some());
    assert!(fixture.maybe_bounds("markdown-block-1").is_some());
    assert!(fixture.maybe_bounds("markdown-block-2").is_none());
    assert!(fixture.maybe_bounds("markdown-code-0").is_none());

    // Append without parking: source text updates at once, everything drawn /
    // copied / published to accessibility stays on the last finished parse.
    fixture.append_unparked(chunk);

    assert_eq!(
        fixture.text(),
        full,
        "text() must include appended text right after append returns"
    );
    assert_eq!(
        fixture.parses_run(),
        parses_before,
        "append must not parse on the UI thread (parses_run changed before parking)"
    );
    assert_eq!(
        fixture.plain_text(),
        before_snap.plain_text,
        "plain_text() must stay at the last finished parse until the background parse lands"
    );

    // Draw a frame without parking: drawn blocks and accessibility tree remain the last parse's.
    fixture.draw_without_parking();
    assert!(fixture.maybe_bounds("markdown-block-0").is_some());
    assert!(fixture.maybe_bounds("markdown-block-1").is_some());
    assert!(
        fixture.maybe_bounds("markdown-block-2").is_none(),
        "drawn blocks must stay on the last parse before parking"
    );
    assert!(
        fixture.maybe_bounds("markdown-code-0").is_none(),
        "appended code block must not draw before the background parse finishes"
    );
    let pending_snap = capture_snapshot(&mut fixture, "while parse pending");
    assert_eq!(
        pending_snap.a11y, before_snap.a11y,
        "accessibility tree must stay on the last parse while append parse is pending"
    );

    // Copy without parking copies only the last parse's text.
    assert_eq!(
        fixture.select_all_and_copy_without_parking().as_deref(),
        Some(before_snap.plain_text.as_str()),
        "Select All + Copy while parse is pending must copy the last finished parse"
    );
    assert_eq!(
        fixture.parses_run(),
        parses_before,
        "drawing, a11y inspection, and copy must not have parked or swapped the pending parse"
    );

    // Now park: the background parse finishes and equals set_text of the whole source.
    fixture.settle();
    assert_eq!(
        fixture.parses_run(),
        parses_before + 1,
        "parking after one append must run and swap in exactly one background parse"
    );
    assert!(fixture.maybe_bounds("markdown-block-2").is_some());
    assert!(fixture.maybe_bounds("markdown-block-3").is_some());
    assert!(fixture.maybe_bounds("markdown-code-0").is_some());

    let after_snap = capture_snapshot(&mut fixture, "after parking");
    let mut ref_app = cx.new_app();
    let mut reference = BgFixture::open(&mut ref_app, 480., &full);
    let expected_snap = capture_snapshot(&mut reference, "reference set_text");
    assert_eq!(
        after_snap, expected_snap,
        "settled view after append must equal set_text of the whole source"
    );
    assert_eq!(
        fixture.select_all_and_copy_without_parking().as_deref(),
        Some(expected_snap.plain_text.as_str()),
        "Select All + Copy after parking must copy the newly parsed full document"
    );
}

// =========================================================================
// 2. Coalescing: 50 unparked appends -> at most 2 parses
// =========================================================================

#[gpui::test]
fn fifty_unparked_appends_coalesce_to_at_most_two_parses_and_match_set_text(
    cx: &mut TestAppContext,
) {
    let initial = "Intro with [late ref][k].";
    let mut fixture = BgFixture::open_with_noop_link(cx, 480., initial);
    let parses_before = fixture.parses_run();

    let mut chunks = Vec::with_capacity(50);
    for i in 0..40 {
        chunks.push(format!(" word{i}"));
    }
    chunks.push("\n\n## Streamed Heading\n\n".to_owned());
    chunks.push("- item **one**\n".to_owned());
    chunks.push("- item *two*\n\n".to_owned());
    chunks.push("```text\nline 1\n".to_owned());
    chunks.push("line 2\n```\n\n".to_owned());
    chunks.push("| A | B |\n".to_owned());
    chunks.push("| --- | --- |\n".to_owned());
    chunks.push("| 1 | 2 |\n\n".to_owned());
    chunks.push("[k]: https://example.com/coalesced".to_owned());
    chunks.push("\n\nClosing line.".to_owned());
    assert_eq!(chunks.len(), 50);

    let mut full = initial.to_owned();
    for chunk in &chunks {
        fixture.append_unparked(chunk);
        full.push_str(chunk);
    }

    assert_eq!(fixture.text(), full);
    assert_eq!(
        fixture.plain_text(),
        initial,
        "50 unparked appends must not parse synchronously on the UI thread"
    );
    assert_eq!(fixture.parses_run(), parses_before);

    fixture.settle();
    let delta = fixture.parses_run() - parses_before;
    assert!(
        (1..=2).contains(&delta),
        "50 appends without parking must coalesce into at most 2 parses (1 started + 1 for the rest), got {delta}"
    );

    let actual_snap = capture_snapshot(&mut fixture, "after 50 coalesced appends");
    let mut ref_app = cx.new_app();
    let mut reference = BgFixture::open_with_noop_link(&mut ref_app, 480., &full);
    let expected_snap = capture_snapshot(&mut reference, "reference set_text for 50 appends");
    assert_eq!(
        actual_snap, expected_snap,
        "view after 50 coalesced appends must equal set_text of the whole source"
    );
    assert_eq!(
        actual_snap.links,
        vec![(
            Some("late ref".to_owned()),
            Some("https://example.com/coalesced".to_owned()),
        )]
    );
}

// =========================================================================
// 3. Append while a parse is already running -> one more parse with late text
// =========================================================================

#[gpui::test]
fn append_while_parse_runs_triggers_one_more_parse_including_late_text(cx: &mut TestAppContext) {
    let initial = "First paragraph.";
    let first_chunk = "\n\nMiddle paragraph.";
    let late_chunk = "\n\nLate **arriving** paragraph.";
    let full = format!("{initial}{first_chunk}{late_chunk}");

    let mut fixture = BgFixture::open(cx, 480., initial);
    let parses_before = fixture.parses_run();

    // Start parse #1 and run its background computation before the UI swap-in.
    fixture.append_unparked(first_chunk);
    assert_eq!(fixture.parses_run(), parses_before);
    fixture.drive_background_parse_without_swap(parses_before);
    assert_eq!(
        fixture.parses_run(),
        parses_before,
        "background parse completion must not swap in before the UI task runs"
    );
    assert_eq!(fixture.plain_text(), initial);

    // Append late text while parse #1 is still in flight.
    fixture.append_unparked(late_chunk);
    assert_eq!(fixture.text(), full);
    assert_eq!(fixture.plain_text(), initial);
    assert_eq!(fixture.parses_run(), parses_before);

    // Park: parse #1 swaps in, then one more parse runs for the late text.
    fixture.settle();
    let delta = fixture.parses_run() - parses_before;
    assert_eq!(
        delta, 2,
        "an append while a parse runs must complete the running parse and run exactly one more parse (expected delta=2, got {delta})"
    );
    let actual_snap = capture_snapshot(&mut fixture, "after late append");
    let mut ref_app = cx.new_app();
    let mut reference = BgFixture::open(&mut ref_app, 480., &full);
    let expected_snap = capture_snapshot(&mut reference, "reference set_text after late append");
    assert_eq!(actual_snap, expected_snap);

    // Several late appends while a parse runs still trigger only one follow-up parse.
    let p2 = fixture.parses_run();
    fixture.append_unparked("\n\nRound two first.");
    fixture.drive_background_parse_without_swap(p2);
    assert_eq!(fixture.parses_run(), p2);
    for extra in [" alpha", " beta", " gamma"] {
        fixture.append_unparked(extra);
    }
    fixture.settle();
    assert_eq!(
        fixture.parses_run() - p2,
        2,
        "multiple late appends while a parse runs must coalesce into one follow-up parse"
    );
    let full2 = format!("{full}\n\nRound two first. alpha beta gamma");
    reference.set_text(&full2);
    assert_eq!(
        capture_snapshot(&mut fixture, "round two late appends"),
        capture_snapshot(&mut reference, "round two reference")
    );
}

// =========================================================================
// 4. set_text while an append parse is pending: old doc stays, drops append
// =========================================================================

#[gpui::test]
fn set_text_keeps_old_document_until_parse_and_drops_pending_append_parse(cx: &mut TestAppContext) {
    // Sub-case A: set_text called right after append before background task runs.
    {
        let mut app = cx.new_app();
        let mut fixture = BgFixture::open(&mut app, 480., "Initial.");
        let p0 = fixture.parses_run();

        fixture.append_unparked(" STALE_APPEND_A");
        assert_eq!(fixture.parses_run(), p0);

        let replacement = "# Fresh\n\nReplacement text.";
        fixture.set_text_unparked(replacement);

        // Source updates at once; old document (before the dropped append) stays drawn until parsed.
        assert_eq!(fixture.text(), replacement);
        assert_eq!(
            fixture.plain_text(),
            "Initial.",
            "set_text must keep the old document (before the dropped append) until its parse finishes"
        );
        assert_eq!(
            fixture.parses_run(),
            p0,
            "non-empty set_text must not parse synchronously on the calling thread"
        );
        fixture.draw_without_parking();
        assert!(fixture.maybe_bounds("markdown-block-0").is_some());
        assert!(
            fixture.maybe_bounds("markdown-block-1").is_none(),
            "new blocks must not draw before the set_text background parse finishes"
        );

        // After parking, the replacement shows and the dropped append parse is never counted.
        fixture.settle();
        assert_eq!(fixture.text(), replacement);
        assert_eq!(fixture.plain_text(), "Fresh\n\nReplacement text.");
        assert_eq!(
            fixture.parses_run(),
            p0 + 1,
            "dropped append parse must not show or increment parses_run() after set_text"
        );
        let mut ref_app = cx.new_app();
        let mut reference = BgFixture::open(&mut ref_app, 480., replacement);
        assert_eq!(
            capture_snapshot(&mut fixture, "sub-case A settled"),
            capture_snapshot(&mut reference, "sub-case A reference")
        );
    }

    // Sub-case B: background parse already computed its stale result before set_text runs.
    {
        let mut app = cx.new_app();
        let mut fixture = BgFixture::open(&mut app, 480., "Initial.");
        let p0 = fixture.parses_run();

        fixture.append_unparked(" STALE_APPEND_COMPLETED_IN_BG");
        fixture.drive_background_parse_without_swap(p0);
        assert_eq!(fixture.parses_run(), p0);

        let replacement = "Brand new content.";
        fixture.set_text_unparked(replacement);
        assert_eq!(fixture.text(), replacement);
        assert_eq!(fixture.plain_text(), "Initial.");
        assert_eq!(fixture.parses_run(), p0);

        while fixture.tick_one() {
            let shown = fixture.plain_text();
            assert!(
                shown == "Initial." || shown == replacement,
                "dropped append parse must never flash while waiting for set_text, saw {shown:?}"
            );
        }
        fixture.settle();
        assert_eq!(fixture.text(), replacement);
        assert_eq!(
            fixture.plain_text(),
            replacement,
            "an already-computed background parse from an older append must never overwrite set_text"
        );
        assert_eq!(fixture.parses_run(), p0 + 1);
    }

    // Sub-case C: set_text("") takes effect at once while a background append parse is pending.
    {
        let mut app = cx.new_app();
        let mut fixture = BgFixture::open(&mut app, 480., "Non-empty.");
        let p0 = fixture.parses_run();

        fixture.append_unparked(" STALE_BEFORE_CLEAR");
        fixture.drive_background_parse_without_swap(p0);

        fixture.set_text_unparked("");
        assert_eq!(fixture.text(), "");
        assert_eq!(
            fixture.plain_text(),
            "",
            "set_text(\"\") must take effect immediately on the calling thread"
        );
        assert_eq!(fixture.parses_run(), p0 + 1);

        fixture.settle();
        assert_eq!(fixture.text(), "");
        assert_eq!(fixture.plain_text(), "");
        assert_eq!(fixture.parses_run(), p0 + 1);
    }
}

// =========================================================================
// 4b. Background parse deferral for set_text and new
// =========================================================================

#[gpui::test]
fn set_text_is_deferred_to_background_and_view_keeps_old_document_until_parked(
    cx: &mut TestAppContext,
) {
    let initial = "# Old Heading\n\nOld body paragraph.";
    let replacement = "New one\n\nNew two\n\nNew three";

    let mut fixture = BgFixture::open(cx, 480., initial);
    let parses_before = fixture.parses_run();
    let before_snap = capture_snapshot(&mut fixture, "before set_text");
    assert!(fixture.maybe_bounds("markdown-block-0").is_some());
    assert!(fixture.maybe_bounds("markdown-block-1").is_some());
    assert!(fixture.maybe_bounds("markdown-block-2").is_none());

    fixture.set_text_unparked(replacement);

    assert_eq!(
        fixture.text(),
        replacement,
        "text() must have the new source immediately after set_text returns"
    );
    assert_eq!(
        fixture.parses_run(),
        parses_before,
        "non-empty set_text must not parse on the UI thread"
    );
    assert_eq!(
        fixture.plain_text(),
        before_snap.plain_text,
        "plain_text() must stay on the old document until the background parse finishes"
    );

    // Drawing before the parse finishes still shows the old blocks, never an empty frame.
    fixture.draw_without_parking();
    assert!(fixture.maybe_bounds("markdown-block-0").is_some());
    assert!(fixture.maybe_bounds("markdown-block-1").is_some());
    assert!(fixture.maybe_bounds("markdown-block-2").is_none());

    let pending_snap = capture_snapshot(&mut fixture, "while set_text parse pending");
    assert_eq!(
        pending_snap.a11y, before_snap.a11y,
        "accessibility must keep publishing the old document while set_text parses"
    );
    assert_eq!(
        fixture.select_all_and_copy_without_parking().as_deref(),
        Some(before_snap.plain_text.as_str()),
        "Select All + Copy before the swap must copy the old document"
    );
    assert_eq!(fixture.parses_run(), parses_before);

    fixture.settle();
    assert_eq!(fixture.parses_run(), parses_before + 1);
    assert_eq!(fixture.plain_text(), replacement);
    assert!(fixture.maybe_bounds("markdown-block-2").is_some());

    let after_snap = capture_snapshot(&mut fixture, "after set_text settled");
    let mut ref_app = cx.new_app();
    let mut reference = BgFixture::open(&mut ref_app, 480., replacement);
    let expected_snap = capture_snapshot(&mut reference, "reference replacement");
    assert_eq!(after_snap, expected_snap);
    assert_eq!(
        fixture.select_all_and_copy_without_parking().as_deref(),
        Some(expected_snap.plain_text.as_str())
    );
}

#[gpui::test]
fn new_sets_source_at_once_and_draws_document_after_background_parse(cx: &mut TestAppContext) {
    init_app(cx);
    let source = "# Created\n\nParagraph text.";
    let window: WindowHandle<BgHost> =
        cx.open_window(size(px(640.), px(900.)), move |window, cx| {
            let markdown = cx.new(|cx| Markdown::new(source, window, cx).label("Doc"));
            BgHost {
                root: cx.focus_handle(),
                markdown,
                width: px(480.),
                mounted: true,
                render_count: Rc::new(Cell::new(0)),
            }
        });
    let host = window.root(cx).expect("bg host root");
    let markdown = host.read_with(cx, |host, _| host.markdown.clone());

    // Without parking: source is set at once, plain_text is empty, no parse has completed.
    let (text_before, plain_before, parses_before) = markdown.read_with(cx, |md, _| {
        (
            md.text().to_owned(),
            md.plain_text().to_owned(),
            md.parses_run(),
        )
    });
    assert_eq!(
        text_before, source,
        "Markdown::new must set text() immediately"
    );
    assert_eq!(
        plain_before, "",
        "Markdown::new must leave plain_text() empty until its background parse finishes"
    );
    assert_eq!(
        parses_before, 0,
        "Markdown::new must not parse synchronously on the calling thread"
    );

    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_accessibility_activation();
    settle_scheduled(&mut visual);

    let (plain_after, parses_after) = markdown.read_with(&visual, |md, _| {
        (md.plain_text().to_owned(), md.parses_run())
    });
    assert_eq!(plain_after, "Created\n\nParagraph text.");
    assert_eq!(
        parses_after, 1,
        "Markdown::new must count one parse after it finishes"
    );
    assert!(visual.debug_bounds("markdown-block-0").is_some());
    assert!(visual.debug_bounds("markdown-block-1").is_some());
}

#[gpui::test]
fn multiple_unparked_set_text_calls_show_only_the_last_document(cx: &mut TestAppContext) {
    let initial = "Original doc.";
    let first = "First draft.";
    let second = "Second draft.\n\nExtra paragraph.";
    let final_doc = "Final document.";

    let mut fixture = BgFixture::open(cx, 480., initial);
    let p0 = fixture.parses_run();

    for (draft, drive_bg) in [(first, true), (second, true), (final_doc, false)] {
        fixture.set_text_unparked(draft);
        assert_eq!(fixture.text(), draft);
        assert_eq!(
            fixture.plain_text(),
            initial,
            "intermediate set_text({draft:?}) must keep showing the original document before parking"
        );
        assert_eq!(fixture.parses_run(), p0);
        fixture.draw_without_parking();
        assert!(
            fixture.maybe_bounds("markdown-block-0").is_some(),
            "drawing between unparked set_text calls must never draw an empty frame"
        );
        assert!(fixture.maybe_bounds("markdown-block-1").is_none());
        if drive_bg {
            fixture.drive_background_parse_without_swap(p0);
        }
    }

    while fixture.tick_one() {
        let shown = fixture.plain_text();
        assert!(
            shown == initial || shown == final_doc,
            "only the original or final document may ever show, saw {shown:?}"
        );
    }

    fixture.settle();
    assert_eq!(fixture.text(), final_doc);
    assert_eq!(fixture.plain_text(), final_doc);
    assert_eq!(
        fixture.parses_run(),
        p0 + 1,
        "dropped intermediate set_text parses must not show or be counted"
    );

    let mut ref_app = cx.new_app();
    let mut reference = BgFixture::open(&mut ref_app, 480., final_doc);
    assert_eq!(
        capture_snapshot(&mut fixture, "after multiple set_text"),
        capture_snapshot(&mut reference, "reference final doc")
    );
}

#[gpui::test]
fn append_right_after_set_text_runs_at_most_one_more_parse_and_matches_set_text(
    cx: &mut TestAppContext,
) {
    let base = "# New\n\nBody";
    let tail_a = " with **more**";
    let tail_b = " text.";
    let full = format!("{base}{tail_a}{tail_b}");

    let mut fixture = BgFixture::open(cx, 480., "Old doc.");
    let p0 = fixture.parses_run();

    fixture.set_text_unparked(base);
    fixture.append_unparked(tail_a);
    fixture.append_unparked(tail_b);
    assert_eq!(fixture.text(), full);

    fixture.settle();
    let delta = fixture.parses_run() - p0;
    assert!(
        (1..=2).contains(&delta),
        "append right after set_text without parking must run at most one more parse (1..=2), got {delta}"
    );

    let mut ref_app = cx.new_app();
    let mut reference = BgFixture::open(&mut ref_app, 480., &full);
    assert_eq!(
        capture_snapshot(&mut fixture, "set_text then append"),
        capture_snapshot(&mut reference, "reference set_text of whole")
    );
}

#[gpui::test]
fn selection_made_between_set_text_and_swap_is_cleared_after_swap(cx: &mut TestAppContext) {
    let initial = "Alpha beta gamma";
    let replacement = "One two three four";

    for (label, reversed) in [("forward", false), ("backward", true)] {
        let mut app = cx.new_app();
        let mut fixture = BgFixture::open(&mut app, 480., initial);
        fixture.set_text_unparked(replacement);

        assert_eq!(
            fixture.plain_text(),
            initial,
            "{label}: old document must still be active between set_text and swap"
        );
        let snap = fixture.snapshot();
        let runs0 = block_text_run_nodes(&snap, 0);
        let start = text_position_at_byte(&runs0, 0, "selection start");
        let end = text_position_at_byte(&runs0, "Alpha beta".len(), "selection end");
        let (anchor, focus) = if reversed { (end, start) } else { (start, end) };
        assert!(fixture.set_a11y_selection_without_parking(TextSelection { anchor, focus }));
        assert_eq!(
            fixture.copy_selected_without_parking().as_deref(),
            Some("Alpha beta"),
            "{label}: setup selection in old document must copy before swap"
        );

        fixture.settle();
        assert_eq!(fixture.plain_text(), replacement);
        assert_eq!(
            fixture.copy_selected_without_parking(),
            None,
            "{label}: selection made before swap must be cleared after swap so copy copies nothing"
        );
        if let Some(sel) = a11y_document_selection(&fixture.snapshot()) {
            assert_eq!(
                sel.anchor, sel.focus,
                "{label}: published accessibility selection must be collapsed after swap"
            );
        }
    }
}

#[gpui::test]
fn old_document_state_and_block_node_ids_do_not_carry_to_same_shape_set_text(
    cx: &mut TestAppContext,
) {
    let collect_block_ids = |snap: &TreeUpdate| -> HashSet<NodeId> {
        let map: NodeMap<'_> = snap.nodes.iter().map(|(id, node)| (*id, node)).collect();
        let doc_id = snap
            .nodes
            .iter()
            .find_map(|(id, node)| (node.role() == Role::Document).then_some(*id))
            .expect("expected Role::Document");
        let mut ids: HashSet<NodeId> = map[&doc_id].children().iter().copied().collect();
        let mut stack = vec![doc_id];
        while let Some(id) = stack.pop() {
            let node = map[&id];
            if matches!(node.role(), Role::Code | Role::Paragraph | Role::Link) {
                ids.insert(id);
            }
            for &child in node.children() {
                stack.push(child);
            }
        }
        ids
    };

    // 1. Wide code block scroll offset, hover-shown copy button, and block accessibility node ids.
    {
        let mut app = cx.new_app();
        let old_doc = "Paragraph one.\n\n```rust\nlet old_wide = [100, 200, 300, 400, 500, 600, 700, 800, 900, 1000, 1100, 1200];\n```";
        let new_doc = "Paragraph two.\n\n```rust\nlet new_wide = [100, 200, 300, 400, 500, 600, 700, 800, 900, 1000, 1100, 1200];\n```";
        let mut fixture = BgFixture::open(&mut app, 320., old_doc);
        let old_ids = collect_block_ids(&fixture.snapshot());
        assert!(!old_ids.is_empty());

        let code_before = fixture.bounds("markdown-code-0");
        let content_before = fixture.bounds("markdown-code-content-0");
        assert!(
            content_before.size.width > code_before.size.width,
            "setup: code block must be wider than the view"
        );

        fixture.move_mouse(code_before.center());
        assert!(
            fixture.maybe_bounds("markdown-code-copy-0").is_some(),
            "setup: hovering code block must show copy button"
        );
        fixture.scroll_horizontal_at(code_before.center(), -160.);
        let content_scrolled = fixture.bounds("markdown-code-content-0");
        assert!(
            content_scrolled.left() < content_before.left(),
            "setup: wide code block must scroll sideways"
        );

        fixture.set_text(new_doc);
        let content_after = fixture.bounds("markdown-code-content-0");
        assert_eq!(
            content_after.left(),
            content_before.left(),
            "new code block after set_text must start at its horizontal scroll origin"
        );

        fixture.move_mouse(point(px(2.), px(2.)));
        assert!(
            fixture.maybe_bounds("markdown-code-copy-0").is_none(),
            "copy button must be hidden after set_text when the pointer has left"
        );

        let new_ids = collect_block_ids(&fixture.snapshot());
        let shared: Vec<NodeId> = old_ids.intersection(&new_ids).copied().collect();
        assert!(
            shared.is_empty(),
            "block accessibility NodeIds must differ after set_text of same shape, shared: {shared:?}"
        );
    }

    // 2. Focused copy button.
    {
        let mut app = cx.new_app();
        let old_doc = "```rust\nlet old_copy_value = 1;\n```";
        let new_doc = "```rust\nlet new_copy_value = 2;\n```";
        let mut fixture = BgFixture::open(&mut app, 480., old_doc);
        let md_focus = fixture.visual.read(|cx| fixture.markdown.focus_handle(cx));
        fixture.move_mouse(point(px(2.), px(2.)));
        fixture.focus_next();
        let old_copy_focus = fixture.focused();
        assert!(old_copy_focus.is_some() && old_copy_focus != Some(md_focus.clone()));
        assert!(
            fixture.maybe_bounds("markdown-code-copy-0").is_some(),
            "setup: focused copy button must be visible"
        );
        // Release the test's clone so only Markdown holds the old handle.
        drop(old_copy_focus);

        fixture.set_text(new_doc);
        let focused_after = fixture.focused();
        assert!(
            focused_after.is_none() || focused_after == Some(md_focus),
            "focus must not be on the new code block's copy button, got {focused_after:?}"
        );
        assert!(
            fixture.maybe_bounds("markdown-code-copy-0").is_none(),
            "new code block's copy button must stay hidden when neither hovered nor focused"
        );

        fixture
            .visual
            .write_to_clipboard(ClipboardItem::new_string("__NO_COPY_SENTINEL__".into()));
        fixture.key("enter");
        assert_eq!(
            fixture.clipboard_text().as_deref(),
            Some("__NO_COPY_SENTINEL__"),
            "pressing enter after set_text must not activate the new code block's copy button"
        );
    }

    // 3. Focused link.
    {
        let mut app = cx.new_app();
        let opened: UrlLog = Rc::default();
        let opened_cb = opened.clone();
        let mut fixture = BgFixture::open_with(&mut app, 480., move |window, cx| {
            let opened = opened_cb.clone();
            Markdown::new("Visit [Old](https://old.example.com).", window, cx)
                .label("Doc")
                .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
        });
        let md_focus = fixture.visual.read(|cx| fixture.markdown.focus_handle(cx));
        fixture.move_mouse(point(px(2.), px(2.)));
        fixture.focus_next();
        let old_link_focus = fixture.focused();
        assert!(old_link_focus.is_some() && old_link_focus != Some(md_focus.clone()));
        // Release the test's clone so only Markdown holds the old handle.
        drop(old_link_focus);

        fixture.set_text("Visit [New](https://new.example.com).");
        let focused_after = fixture.focused();
        assert!(
            focused_after.is_none() || focused_after == Some(md_focus),
            "focus must not be on the new document's link, got {focused_after:?}"
        );

        opened.borrow_mut().clear();
        fixture.key("enter");
        assert!(
            opened.borrow().is_empty(),
            "pressing enter after set_text must not open the new document's link: {:?}",
            *opened.borrow()
        );
    }
}

#[gpui::test]
fn press_in_old_document_released_after_set_text_swap_opens_no_new_link(cx: &mut TestAppContext) {
    let opened: UrlLog = Rc::default();
    let opened_cb = opened.clone();
    let mut fixture = BgFixture::open_with(cx, 480., move |window, cx| {
        let opened = opened_cb.clone();
        Markdown::new("[Old link](https://old.example.com)", window, cx)
            .label("Doc")
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });
    let p0 = fixture.parses_run();
    let link_pos = fixture.bounds("markdown-link-0").center();

    fixture.set_text_unparked("[New link](https://new.example.com)");
    assert_eq!(
        fixture.parses_run(),
        p0,
        "setup: old document must still be active when pressing down"
    );
    assert_eq!(fixture.plain_text(), "Old link");

    // Press in the old document, let the swap complete while held, then release on the new link.
    fixture.press_down_without_parking(link_pos);
    fixture.settle();
    assert_eq!(fixture.plain_text(), "New link");
    assert_eq!(fixture.parses_run(), p0 + 1);

    fixture.release_up_without_parking(link_pos);
    fixture.settle();
    assert!(
        opened.borrow().is_empty(),
        "a press begun in the old document and released after the swap must open no link, got {:?}",
        *opened.borrow()
    );
}

// =========================================================================
// 5. Selection made while a parse is pending remaps when the parse lands
// =========================================================================

#[gpui::test]
fn selection_made_while_parse_is_pending_is_remapped_when_parse_lands(cx: &mut TestAppContext) {
    // Case 1: Pointer double-click selection on last parse's text while completing `**` is pending.
    {
        let mut app = cx.new_app();
        let mut fixture = BgFixture::open(&mut app, 480., "First block.\n\nHello **word");
        let p0 = fixture.parses_run();

        fixture.append_unparked("**!");
        assert_eq!(fixture.parses_run(), p0);
        assert_eq!(fixture.plain_text(), "First block.\n\nHello **word");

        let b1 = fixture.bounds("markdown-block-1");
        // `Hello **` is 8 chars (67.2px at NoopTextSystem's 8.4px/char); `word` starts at 67.2px.
        fixture.double_click_without_parking(point(b1.left() + px(80.), b1.center().y));
        assert_eq!(
            fixture.copy_selected_without_parking().as_deref(),
            Some("word"),
            "setup: double-click while parse is pending must select `word`"
        );
        assert_eq!(
            fixture.parses_run(),
            p0,
            "pointer selection and copy must not have parked the pending parse"
        );

        fixture.settle();
        assert_eq!(fixture.parses_run(), p0 + 1);
        assert_eq!(fixture.plain_text(), "First block.\n\nHello word!");
        assert_eq!(
            fixture.copy_selected_without_parking().as_deref(),
            Some("word"),
            "selection made while parse was pending must stay on `word` after completing `**` lands"
        );
    }

    // Case 2: Selection on `&eacute` made while appending `;` is pending remaps to `é`.
    {
        let mut app = cx.new_app();
        let mut fixture = BgFixture::open(&mut app, 480., "Alpha &eacute");
        let p0 = fixture.parses_run();

        fixture.append_unparked(";");
        assert_eq!(fixture.parses_run(), p0);

        let snap = fixture.snapshot();
        let runs0 = block_text_run_nodes(&snap, 0);
        let start = text_position_at_byte(&runs0, "Alpha &".len(), "eacute start");
        let end = text_position_at_byte(&runs0, "Alpha &eacute".len(), "eacute end");
        assert!(fixture.set_a11y_selection_without_parking(TextSelection {
            anchor: start,
            focus: end,
        }));
        assert_eq!(
            fixture.copy_selected_without_parking().as_deref(),
            Some("eacute"),
            "setup: pending selection must copy `eacute`"
        );
        assert_eq!(fixture.parses_run(), p0);

        fixture.settle();
        assert_eq!(fixture.plain_text(), "Alpha é");
        assert_eq!(
            fixture.copy_selected_without_parking().as_deref(),
            Some("é"),
            "pending selection on `eacute` must remap to `é` when `;` parse lands"
        );
    }

    // Case 3: Cross-block selection made while an append adding a new block and closing `**` is pending.
    {
        let mut app = cx.new_app();
        let mut fixture = BgFixture::open(&mut app, 480., "Early word.\n\nMid block.\n\n**tail");
        let p0 = fixture.parses_run();

        fixture.append_unparked("** and\n\nFourth.");
        assert_eq!(fixture.parses_run(), p0);

        let snap = fixture.snapshot();
        let runs0 = block_text_run_nodes(&snap, 0);
        let runs2 = block_text_run_nodes(&snap, 2);
        let anchor = text_position_at_byte(&runs0, "Early ".len(), "cross anchor");
        let focus = text_position_at_byte(&runs2, "**tail".len(), "cross focus");
        assert!(fixture.set_a11y_selection_without_parking(TextSelection { anchor, focus }));
        assert_eq!(
            fixture.copy_selected_without_parking().as_deref(),
            Some("word.\n\nMid block.\n\n**tail")
        );
        assert_eq!(fixture.parses_run(), p0);

        fixture.settle();
        assert_eq!(
            fixture.plain_text(),
            "Early word.\n\nMid block.\n\ntail and\n\nFourth."
        );
        assert_eq!(
            fixture.copy_selected_without_parking().as_deref(),
            Some("word.\n\nMid block.\n\ntail"),
            "cross-block selection made while parse was pending must remap by source position"
        );
    }

    // Case 4: Selection made between two unparked coalesced appends.
    {
        let mut app = cx.new_app();
        let mut fixture = BgFixture::open(&mut app, 480., "Start **word");
        let p0 = fixture.parses_run();

        fixture.append_unparked(" more");
        let snap = fixture.snapshot();
        let runs0 = block_text_run_nodes(&snap, 0);
        let start = text_position_at_byte(&runs0, "Start **".len(), "coalesced start");
        let end = text_position_at_byte(&runs0, "Start **word".len(), "coalesced end");
        assert!(fixture.set_a11y_selection_without_parking(TextSelection {
            anchor: start,
            focus: end,
        }));
        assert_eq!(
            fixture.copy_selected_without_parking().as_deref(),
            Some("word")
        );
        fixture.append_unparked("** end");
        assert_eq!(fixture.parses_run(), p0);

        fixture.settle();
        assert_eq!(fixture.plain_text(), "Start word more end");
        assert_eq!(
            fixture.copy_selected_without_parking().as_deref(),
            Some("word"),
            "selection made between two coalesced appends must survive both parses"
        );
    }
}

// =========================================================================
// 6. Thirteenth-review reproductions (every split + 1-char streaming)
// =========================================================================

#[gpui::test]
fn thirteenth_review_indented_ref_def_continuation_matches_set_text(cx: &mut TestAppContext) {
    let cases = [
        ReproCase {
            name: "tab_indented_label_after_ref_def",
            prefix: "[r]: old\n\t[a]",
            suffix: ": u\n\n[x][a]",
        },
        ReproCase {
            name: "four_spaces_indented_label_after_ref_def",
            prefix: "[r]: old\n    [a]",
            suffix: ": u\n\n[x][a]",
        },
        ReproCase {
            name: "space_tab_indented_label_after_ref_def",
            prefix: "[r]: old\n \t[a]",
            suffix: ": u\n\n[x][a]",
        },
        ReproCase {
            name: "three_spaces_tab_indented_label_after_ref_def",
            prefix: "[r]: old\n   \t[a]",
            suffix: ": u\n\n[x][a]",
        },
        ReproCase {
            name: "tab_indented_dest_next_line",
            prefix: "[r]: old\n[a]:\n\t",
            suffix: "u\n\n[x][a]",
        },
        ReproCase {
            name: "four_spaces_indented_dest_next_line",
            prefix: "[r]: old\n[a]:\n    ",
            suffix: "u\n\n[x][a]",
        },
        ReproCase {
            name: "space_tab_indented_dest_next_line",
            prefix: "[r]: old\n[a]:\n \t",
            suffix: "u\n\n[x][a]",
        },
        ReproCase {
            name: "tab_indented_label_and_dest_next_line",
            prefix: "[r]: old\n\t[a]:\n\t",
            suffix: "u\n\n[x][a]",
        },
        ReproCase {
            name: "four_spaces_indented_label_and_dest_next_line",
            prefix: "[r]: old\n    [a]:\n    ",
            suffix: "u\n\n[x][a]",
        },
    ];

    assert_repro_cases_match_set_text(cx, "thirteenth-review indented ref def", &cases);
}

#[gpui::test]
fn thirteenth_review_bare_dest_trailing_backslash_matches_set_text(cx: &mut TestAppContext) {
    let cases = [
        ReproCase {
            name: "bare_dest_backslash_space_double_quote_title",
            prefix: "[a]: u\\",
            suffix: " \"title\"\n\n[x][a]",
        },
        ReproCase {
            name: "bare_dest_backslash_space_single_quote_title",
            prefix: "[a]: u\\",
            suffix: " 'title'\n\n[x][a]",
        },
        ReproCase {
            name: "bare_dest_backslash_space_paren_title",
            prefix: "[a]: u\\",
            suffix: " (title)\n\n[x][a]",
        },
        ReproCase {
            name: "bare_dest_backslash_tab_title",
            prefix: "[a]: u\\",
            suffix: "\t\"title\"\n\n[x][a]",
        },
        ReproCase {
            name: "bare_dest_backslash_newline_title",
            prefix: "[a]: u\\",
            suffix: "\n\"title\"\n\n[x][a]",
        },
        ReproCase {
            name: "bare_dest_backslash_newline_next_def",
            prefix: "[a]: u\\",
            suffix: "\n[b]: v\n\n[x][a] [y][b]",
        },
        ReproCase {
            name: "bare_dest_backslash_space_newline_next_def",
            prefix: "[a]: u\\",
            suffix: " \n[b]: v \"t\"\n\n[x][a] [y][b]",
        },
        ReproCase {
            name: "bare_dest_backslash_tab_newline_next_def",
            prefix: "[a]: u\\",
            suffix: "\t\n[b]: v\n\n[x][a] [y][b]",
        },
    ];

    assert_repro_cases_match_set_text(
        cx,
        "thirteenth-review bare destination trailing backslash",
        &cases,
    );
}

#[gpui::test]
fn thirteenth_review_unclosed_title_cut_by_block_and_paren_title_matches_set_text(
    cx: &mut TestAppContext,
) {
    let cases = [
        ReproCase {
            name: "unclosed_title_cut_by_heading",
            prefix: "[r]: u\n\"unclosed",
            suffix: "\n# Heading\nend\"\n\n[x][r]",
        },
        ReproCase {
            name: "unclosed_title_cut_by_thematic_break",
            prefix: "[r]: u\n\"unclosed",
            suffix: "\n---\nend\"\n\n[x][r]",
        },
        ReproCase {
            name: "unclosed_title_cut_by_backtick_fence",
            prefix: "[r]: u\n\"unclosed",
            suffix: "\n```\ncode\"\n```\n\n[x][r]",
        },
        ReproCase {
            name: "unclosed_title_cut_by_tilde_fence",
            prefix: "[r]: u\n'unclosed",
            suffix: "\n~~~\ncode'\n~~~\n\n[x][r]",
        },
        ReproCase {
            name: "unclosed_title_cut_by_blockquote",
            prefix: "[r]: u\n\"unclosed",
            suffix: "\n> quoted\"\n\n[x][r]",
        },
        ReproCase {
            name: "unclosed_title_cut_by_bullet_list",
            prefix: "[r]: u\n\"unclosed",
            suffix: "\n- item\"\n\n[x][r]",
        },
        ReproCase {
            name: "unclosed_title_cut_by_ordered_list",
            prefix: "[r]: u\n'unclosed",
            suffix: "\n1. item'\n\n[x][r]",
        },
        ReproCase {
            name: "unclosed_title_cut_by_html_tag",
            prefix: "[r]: u\n\"unclosed",
            suffix: "\n<div>html\"</div>\n\n[x][r]",
        },
        ReproCase {
            name: "unclosed_title_cut_by_html_comment",
            prefix: "[r]: u\n\"unclosed",
            suffix: "\n<!-- c\" -->\n\n[x][r]",
        },
        ReproCase {
            name: "paren_title_invalidated_by_unescaped_open_paren_same_line",
            prefix: "[r]: u\n(title ",
            suffix: "(bad)\n\n[x][r]",
        },
        ReproCase {
            name: "paren_title_invalidated_by_unescaped_open_paren_next_line",
            prefix: "[r]: u\n(line 1\n",
            suffix: "(line 2)\n\n[x][r]",
        },
        ReproCase {
            name: "paren_title_with_escaped_open_paren_valid",
            prefix: "[r]: u\n(a \\",
            suffix: "(ok)\n\n[x][r]",
        },
    ];

    assert_repro_cases_match_set_text(
        cx,
        "thirteenth-review unclosed title cut by block / paren title",
        &cases,
    );
}

// =========================================================================
// 7. Unchanged prefix blocks keep shaping and accessibility node ids
// =========================================================================

#[gpui::test]
fn blocks_before_changed_tail_keep_shaping_and_a11y_node_ids_across_appends(
    cx: &mut TestAppContext,
) {
    let recorder = Arc::new(LineCountRecorder::default());
    let mut app =
        TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, recorder.clone());

    let unchanged_markers = [
        "StableHeadingSentinel",
        "StableParagraphSentinel",
        "StableListItemOne",
        "StableListItemTwo",
        "StableQuoteSentinel",
        "let stable_code = 42;",
        "StableColHeaderA",
        "StableCellValueB",
    ];
    let doc = format!(
        "# {}\n\n\
         {} with [link](https://example.com).\n\n\
         - {}\n\
         - {}\n\n\
         > {}\n\n\
         ```rust\n{}\n```\n\n\
         | {} | ColB |\n\
         | --- | --- |\n\
         | CellA | {} |\n\n\
         Tail start",
        unchanged_markers[0],
        unchanged_markers[1],
        unchanged_markers[2],
        unchanged_markers[3],
        unchanged_markers[4],
        unchanged_markers[5],
        unchanged_markers[6],
        unchanged_markers[7],
    );

    let mut fixture = BgFixture::open(&mut app, 480., &doc);
    let initial_laid_out = fixture.blocks_laid_out();
    assert!(
        initial_laid_out >= 10,
        "setup: expected initial document to shape all blocks and cells (>= 10), got {initial_laid_out}"
    );

    let snap_before = fixture.snapshot();
    let before_map: NodeMap<'_> = snap_before
        .nodes
        .iter()
        .map(|(id, node)| (*id, node))
        .collect();
    let (doc_id_before, doc_before) = snap_before
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Document)
        .expect("expected Role::Document");
    let top_before = doc_before.children().to_vec();
    assert_eq!(
        top_before.len(),
        7,
        "expected 7 top-level blocks (heading, para, list, quote, code, table, tail)"
    );
    let prefix_blocks = &top_before[..6];

    let mut list_items_before = Vec::new();
    collect_descendant_ids_by_role(
        &before_map,
        prefix_blocks[2],
        Role::ListItem,
        &mut list_items_before,
    );
    assert_eq!(list_items_before.len(), 2);

    let mut table_headers_before = Vec::new();
    collect_descendant_ids_by_role(
        &before_map,
        prefix_blocks[5],
        Role::ColumnHeader,
        &mut table_headers_before,
    );
    let mut table_cells_before = Vec::new();
    collect_descendant_ids_by_role(
        &before_map,
        prefix_blocks[5],
        Role::Cell,
        &mut table_cells_before,
    );
    assert_eq!(table_headers_before.len(), 2);
    assert_eq!(table_cells_before.len(), 2);

    let prefix_runs_before: DescendantRunIds = prefix_blocks
        .iter()
        .map(|&block_id| {
            let mut runs = Vec::new();
            collect_descendant_ids_by_role(&before_map, block_id, Role::TextRun, &mut runs);
            assert!(
                !runs.is_empty(),
                "prefix block {block_id:?} must have TextRuns"
            );
            (block_id, runs)
        })
        .collect();

    let assert_prefix_preserved =
        |fixture: &mut BgFixture, shaped_lines: &[String], label: &str| {
            for marker in unchanged_markers {
                assert!(
                    !shaped_lines.iter().any(|line| line.contains(marker)),
                    "{label}: unchanged prefix block containing {marker:?} was shaped again"
                );
            }

            let snap = fixture.snapshot();
            let map: NodeMap<'_> = snap.nodes.iter().map(|(id, node)| (*id, node)).collect();
            let (doc_id_now, doc_now) = snap
                .nodes
                .iter()
                .find(|(_, node)| node.role() == Role::Document)
                .expect("expected Role::Document");
            assert_eq!(
                doc_id_now, doc_id_before,
                "{label}: Document NodeId must stay stable across appends"
            );
            assert_eq!(
                &doc_now.children()[..6],
                prefix_blocks,
                "{label}: top-level prefix block NodeIds must stay identical across appends"
            );
            for &item_id in &list_items_before {
                assert!(
                    map.get(&item_id)
                        .is_some_and(|n| n.role() == Role::ListItem),
                    "{label}: prefix ListItem NodeId {item_id:?} changed"
                );
            }
            for &header_id in &table_headers_before {
                assert!(
                    map.get(&header_id)
                        .is_some_and(|n| n.role() == Role::ColumnHeader),
                    "{label}: prefix ColumnHeader NodeId {header_id:?} changed"
                );
            }
            for &cell_id in &table_cells_before {
                assert!(
                    map.get(&cell_id).is_some_and(|n| n.role() == Role::Cell),
                    "{label}: prefix table Cell NodeId {cell_id:?} changed"
                );
            }
            for (block_id, expected_runs) in &prefix_runs_before {
                let mut actual_runs = Vec::new();
                collect_descendant_ids_by_role(&map, *block_id, Role::TextRun, &mut actual_runs);
                assert_eq!(
                    &actual_runs, expected_runs,
                    "{label}: descendant TextRun NodeIds under prefix block {block_id:?} changed"
                );
            }
        };

    // 1. Single settled append modifying only the trailing paragraph.
    recorder.clear();
    let laid_before_1 = fixture.blocks_laid_out();
    let parses_before_1 = fixture.parses_run();
    fixture.append(" growing tail");
    assert_eq!(fixture.parses_run(), parses_before_1 + 1);
    let delta_1 = fixture.blocks_laid_out() - laid_before_1;
    assert!(
        (1..=2).contains(&delta_1),
        "tail append must shape only the changed tail block (1..=2), got blocks_laid_out delta={delta_1}"
    );
    assert_prefix_preserved(&mut fixture, &recorder.snapshot(), "tail append");

    // 2. Settled append adding a new trailing paragraph.
    recorder.clear();
    let laid_before_2 = fixture.blocks_laid_out();
    let parses_before_2 = fixture.parses_run();
    fixture.append("\n\nNew trailing block.");
    assert_eq!(fixture.parses_run(), parses_before_2 + 1);
    let delta_2 = fixture.blocks_laid_out() - laid_before_2;
    assert!(
        (1..=2).contains(&delta_2),
        "adding one new paragraph must shape only the new/changed tail block (1..=2), got delta={delta_2}"
    );
    assert_prefix_preserved(&mut fixture, &recorder.snapshot(), "new block append");

    // 3. Burst of 5 unparked appends coalescing into at most 2 parses: still shapes only changed tail.
    recorder.clear();
    let laid_before_3 = fixture.blocks_laid_out();
    let parses_before_3 = fixture.parses_run();
    for chunk in [" one", " two", "\n\nAnother block", " three", " four"] {
        fixture.append_unparked(chunk);
    }
    fixture.settle();
    let parse_delta_3 = fixture.parses_run() - parses_before_3;
    assert!(
        (1..=2).contains(&parse_delta_3),
        "5 unparked appends must coalesce into 1..=2 parses, got {parse_delta_3}"
    );
    let delta_3 = fixture.blocks_laid_out() - laid_before_3;
    assert!(
        (1..=4).contains(&delta_3),
        "coalesced burst append must shape only the changed tail blocks (1..=4), got delta={delta_3}"
    );
    assert_prefix_preserved(&mut fixture, &recorder.snapshot(), "coalesced burst append");
}

// =========================================================================
// Round-15 tests: fourteenth-review findings
// =========================================================================

#[derive(Clone, Debug, PartialEq)]
struct StyledRecordedRun {
    text: String,
    font: Font,
}

#[derive(Clone, Debug, PartialEq)]
struct StyledRecordedLine {
    text: String,
    runs: Vec<StyledRecordedRun>,
}

#[derive(Default)]
struct StyledTextRecorder {
    fonts: Mutex<Vec<Font>>,
    lines: Mutex<Vec<StyledRecordedLine>>,
}

impl StyledTextRecorder {
    fn clear(&self) {
        self.lines.lock().unwrap().clear();
    }

    fn snapshot(&self) -> Vec<StyledRecordedLine> {
        self.lines.lock().unwrap().clone()
    }
}

impl PlatformTextSystem for StyledTextRecorder {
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
                recorded_runs.push(StyledRecordedRun {
                    text: text[offset..end].to_owned(),
                    font,
                });
            }
            offset = end;
        }
        drop(fonts);
        self.lines.lock().unwrap().push(StyledRecordedLine {
            text: text.to_owned(),
            runs: recorded_runs,
        });
        layout
    }

    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font, size)
    }
}

fn a11y_text_runs(snap: &TreeUpdate) -> Vec<String> {
    let map: NodeMap<'_> = snap.nodes.iter().map(|(id, node)| (*id, node)).collect();
    let Some(doc_id) = snap
        .nodes
        .iter()
        .find_map(|(id, node)| (node.role() == Role::Document).then_some(*id))
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut stack = vec![doc_id];
    while let Some(id) = stack.pop() {
        let node = map[&id];
        if node.role() == Role::TextRun
            && let Some(value) = node.value()
        {
            out.push(value.to_owned());
        }
        for &child in node.children().iter().rev() {
            stack.push(child);
        }
    }
    out
}

fn a11y_document_selection(snap: &TreeUpdate) -> Option<TextSelection> {
    snap.nodes
        .iter()
        .find_map(|(_, node)| (node.role() == Role::Document).then(|| node.text_selection()))
        .flatten()
        .copied()
}

fn dispatch_mouse_click_in_window(
    window: &mut Window,
    cx: &mut gpui::App,
    at: Point<Pixels>,
    modifiers: Modifiers,
    click_count: usize,
    button: MouseButton,
) {
    let move_ev = MouseMoveEvent {
        position: at,
        modifiers,
        pressed_button: None,
    };
    let down_ev = MouseDownEvent {
        position: at,
        modifiers,
        button,
        click_count,
        first_mouse: false,
    };
    let up_ev = MouseUpEvent {
        position: at,
        modifiers,
        button,
        click_count,
    };
    window.dispatch_event(move_ev.to_platform_input(), cx);
    window.dispatch_event(down_ev.to_platform_input(), cx);
    window.dispatch_event(up_ev.to_platform_input(), cx);
}

fn dispatch_drag_in_window(
    window: &mut Window,
    cx: &mut gpui::App,
    from: Point<Pixels>,
    to: Point<Pixels>,
) {
    let modifiers = Modifiers::default();
    window.dispatch_event(
        MouseMoveEvent {
            position: from,
            modifiers,
            pressed_button: None,
        }
        .to_platform_input(),
        cx,
    );
    window.dispatch_event(
        MouseDownEvent {
            position: from,
            modifiers,
            button: MouseButton::Left,
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
        cx,
    );
    window.dispatch_event(
        MouseMoveEvent {
            position: to,
            modifiers,
            pressed_button: Some(MouseButton::Left),
        }
        .to_platform_input(),
        cx,
    );
    window.dispatch_event(
        MouseUpEvent {
            position: to,
            modifiers,
            button: MouseButton::Left,
            click_count: 1,
        }
        .to_platform_input(),
        cx,
    );
}

fn copy_in_window(window: &mut Window, cx: &mut gpui::App) -> Option<String> {
    const SENTINEL: &str = "__PRE_FRAME_COPY_SENTINEL__";
    cx.write_to_clipboard(ClipboardItem::new_string(SENTINEL.into()));
    let os = cx.platform_info().os;
    let keystroke = Keystroke::parse_with_os(&format!("{PRIMARY}-c"), os)
        .expect("valid copy shortcut")
        .with_simulated_ime();
    window.dispatch_keystroke(keystroke.clone(), cx);
    window.dispatch_event(KeyUpEvent { keystroke }.to_platform_input(), cx);
    cx.read_from_clipboard()
        .and_then(|item| item.text())
        .filter(|text| text != SENTINEL)
}

// =========================================================================
// 8. Item 1: Two parses without a frame between them
// =========================================================================

#[gpui::test]
fn two_parses_while_unmounted_without_frame_match_set_text(cx: &mut TestAppContext) {
    let initial = "before";
    let first_chunk = " changed\n\nsecond";
    let second_chunk = " extended";
    let full = format!("{initial}{first_chunk}{second_chunk}");

    let recorder = Arc::new(StyledTextRecorder::default());
    let mut app =
        TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, recorder.clone());
    let mut fixture = BgFixture::open(&mut app, 480., initial);
    assert_eq!(a11y_text_runs(&fixture.snapshot()), vec!["before"]);
    assert_eq!(fixture.plain_text(), "before");

    // Unmount (entity stays alive in BgHost), then let two parses land with no
    // frame drawn between them.
    fixture.set_mounted(false);
    recorder.clear();
    let p0 = fixture.parses_run();
    let laid0 = fixture.blocks_laid_out();

    fixture.append_unparked(first_chunk);
    fixture.park_without_simulate_next_frame();
    assert_eq!(
        fixture.parses_run(),
        p0 + 1,
        "first parse must land while unmounted"
    );
    assert_eq!(
        fixture.blocks_laid_out(),
        laid0,
        "no blocks should be laid out while unmounted"
    );

    fixture.append_unparked(second_chunk);
    fixture.park_without_simulate_next_frame();
    assert_eq!(
        fixture.parses_run(),
        p0 + 2,
        "second parse must land while unmounted"
    );
    assert_eq!(
        fixture.blocks_laid_out(),
        laid0,
        "still no blocks should be laid out while unmounted"
    );

    // Remount and draw.
    fixture.set_mounted(true);
    let drawn_lines: Vec<String> = recorder
        .snapshot()
        .into_iter()
        .map(|line| line.text)
        .collect();
    let actual_snap = capture_snapshot(&mut fixture, "unmounted two parses");
    let actual_runs = a11y_text_runs(&fixture.snapshot());
    let actual_copy = fixture.select_all_and_copy_without_parking();

    let ref_recorder = Arc::new(StyledTextRecorder::default());
    let mut ref_app =
        TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, ref_recorder.clone());
    let mut reference = BgFixture::open(&mut ref_app, 480., &full);
    let expected_lines: Vec<String> = ref_recorder
        .snapshot()
        .into_iter()
        .map(|line| line.text)
        .collect();
    let expected_snap = capture_snapshot(&mut reference, "reference set_text");
    let expected_runs = a11y_text_runs(&reference.snapshot());
    let expected_copy = reference.select_all_and_copy_without_parking();

    assert!(
        !actual_runs.iter().any(|run| run == "before"),
        "no accessibility text run may still show stale `before`: {actual_runs:?}"
    );
    assert!(
        !drawn_lines.iter().any(|line| line == "before"),
        "no drawn text run may show stale `before`: {drawn_lines:?}"
    );
    assert_eq!(
        drawn_lines, expected_lines,
        "drawn text runs after two unmounted parses must equal set_text of the whole source"
    );
    assert_eq!(fixture.plain_text(), expected_snap.plain_text);
    assert_eq!(actual_copy, expected_copy);
    assert_eq!(actual_runs, expected_runs);
    assert_eq!(actual_snap, expected_snap);
}

#[gpui::test]
fn two_parses_without_frame_variants_bold_link_code_and_table_match_set_text(
    cx: &mut TestAppContext,
) {
    struct Variant {
        name: &'static str,
        initial: &'static str,
        first_chunk: &'static str,
        second_chunk: &'static str,
        stale_run: &'static str,
        expected_shaped_line: &'static str,
    }

    let variants = [
        Variant {
            name: "bold_run",
            initial: "Intro **bold",
            first_chunk: "**",
            second_chunk: "\n\nSecond block.",
            stale_run: "Intro **bold",
            expected_shaped_line: "Intro bold",
        },
        Variant {
            name: "link",
            initial: "See [docs](https://example.com/a",
            first_chunk: ")",
            second_chunk: "\n\nSecond block.",
            stale_run: "See [docs](https://example.com/a",
            expected_shaped_line: "See docs",
        },
        Variant {
            name: "inline_code",
            initial: "Use `code_fn",
            first_chunk: "`",
            second_chunk: "\n\nSecond block.",
            stale_run: "Use `code_fn",
            expected_shaped_line: "Use code_fn",
        },
        Variant {
            name: "table_cell",
            initial: "| A | B |\n| --- | --- |\n| 1 | 2",
            first_chunk: "0 |",
            second_chunk: "\n\nAfter table.",
            stale_run: "2",
            expected_shaped_line: "20",
        },
        Variant {
            name: "shifted_start_ref_def",
            initial: "[ref][k]\n\nMiddle\n\nTail",
            first_chunk: " ext",
            second_chunk: "\n\n[k]: https://example.com/ref",
            stale_run: "Tail",
            expected_shaped_line: "Tail ext",
        },
    ];

    for variant in variants {
        let full = format!(
            "{}{}{}",
            variant.initial, variant.first_chunk, variant.second_chunk
        );
        let recorder = Arc::new(StyledTextRecorder::default());
        let mut app =
            TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, recorder.clone());
        let opened: UrlLog = Rc::default();
        let opened_cb = opened.clone();
        let initial_owned = variant.initial.to_owned();
        let mut fixture = BgFixture::open_with(&mut app, 480., move |window, cx| {
            let opened = opened_cb.clone();
            Markdown::new(initial_owned.as_str(), window, cx)
                .label("Doc")
                .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
        });
        let code_font_family = fixture.visual.read(yard_ui::code_font).family;

        fixture.set_mounted(false);
        recorder.clear();
        let p0 = fixture.parses_run();

        fixture.append_unparked(variant.first_chunk);
        fixture.park_without_simulate_next_frame();
        assert_eq!(fixture.parses_run(), p0 + 1, "{}: parse 1", variant.name);

        fixture.append_unparked(variant.second_chunk);
        fixture.park_without_simulate_next_frame();
        assert_eq!(fixture.parses_run(), p0 + 2, "{}: parse 2", variant.name);

        fixture.set_mounted(true);
        let shaped = recorder.snapshot();
        let actual_snap = capture_snapshot(&mut fixture, variant.name);
        let actual_runs = a11y_text_runs(&fixture.snapshot());
        let actual_copy = fixture.select_all_and_copy_without_parking();

        let mut ref_app = cx.new_app();
        let mut reference = BgFixture::open_with_noop_link(&mut ref_app, 480., &full);
        let expected_snap = capture_snapshot(&mut reference, &format!("{} ref", variant.name));
        let expected_runs = a11y_text_runs(&reference.snapshot());
        let expected_copy = reference.select_all_and_copy_without_parking();

        assert!(
            !actual_runs.iter().any(|run| run == variant.stale_run),
            "{}: stale run {:?} survived two parses without a frame: {actual_runs:?}",
            variant.name,
            variant.stale_run
        );
        assert_eq!(
            actual_runs, expected_runs,
            "{}: accessibility text runs must equal set_text",
            variant.name
        );
        assert_eq!(
            fixture.plain_text(),
            expected_snap.plain_text,
            "{}: plain_text mismatch",
            variant.name
        );
        assert_eq!(
            actual_copy, expected_copy,
            "{}: copy mismatch",
            variant.name
        );
        assert_eq!(
            actual_snap, expected_snap,
            "{}: full snapshot mismatch",
            variant.name
        );

        let shaped_line = shaped
            .iter()
            .find(|line| line.text == variant.expected_shaped_line)
            .unwrap_or_else(|| {
                panic!(
                    "{}: expected drawn line {:?} to be shaped after remount; shaped={shaped:?}",
                    variant.name, variant.expected_shaped_line
                )
            });

        match variant.name {
            "bold_run" => {
                assert!(
                    shaped_line
                        .runs
                        .iter()
                        .any(|run| run.text == "bold" && run.font.weight == FontWeight::BOLD),
                    "bold_run: expected BOLD run for `bold`, got {:?}",
                    shaped_line.runs
                );
            }
            "inline_code" => {
                assert!(
                    shaped_line
                        .runs
                        .iter()
                        .any(|run| run.text == "code_fn" && run.font.family == code_font_family),
                    "inline_code: expected code font run for `code_fn`, got {:?}",
                    shaped_line.runs
                );
            }
            "link" => {
                let link_center = fixture.bounds("markdown-link-0").center();
                fixture.visual.update(|window, cx| {
                    dispatch_mouse_click_in_window(
                        window,
                        cx,
                        link_center,
                        Modifiers::default(),
                        1,
                        MouseButton::Left,
                    );
                });
                fixture.settle();
                assert_eq!(
                    opened.borrow().as_slice(),
                    &["https://example.com/a"],
                    "link: clicking the completed link after remount must open its URL"
                );
            }
            _ => {}
        }
    }
}

// =========================================================================
// 9. Item 2: Input between a swap-in and the next frame
// =========================================================================

#[gpui::test]
fn set_text_without_links_keeps_old_link_before_swap_and_ignores_pre_frame_click_after_swap(
    cx: &mut TestAppContext,
) {
    let opened: UrlLog = Rc::default();
    let opened_cb = opened.clone();
    let mut fixture = BgFixture::open_with(cx, 480., move |window, cx| {
        let opened = opened_cb.clone();
        Markdown::new("[Old link](https://old.example.com)", window, cx)
            .label("Doc")
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });

    let p0 = fixture.parses_run();
    let old_link_pos = fixture.bounds("markdown-link-0").center();

    fixture.set_text_unparked("Plain text without any links");

    // Before the swap, the old link is what the user sees and clicking it opens the old URL.
    assert_eq!(
        fixture.parses_run(),
        p0,
        "non-empty set_text must not swap in synchronously before parking"
    );
    fixture.visual.update(|window, cx| {
        dispatch_mouse_click_in_window(
            window,
            cx,
            old_link_pos,
            Modifiers::default(),
            1,
            MouseButton::Left,
        );
    });
    assert_eq!(
        opened.borrow().as_slice(),
        &["https://old.example.com"],
        "clicking the old link before the swap must still open the old URL"
    );
    opened.borrow_mut().clear();

    // After the swap and before the next frame, clicking the old link's coordinates does nothing.
    let target_parses = p0 + 1;
    let renders_before = fixture.render_count();
    let render_count = fixture.render_count.clone();
    let window = fixture.window;
    let md = fixture.markdown.clone();
    let ran = Rc::new(Cell::new(false));
    let ran_check = ran.clone();

    let _sub = fixture.visual.update(|_, cx| {
        cx.observe(&md, move |md, cx| {
            if md.read(cx).parses_run() != target_parses || ran.replace(true) {
                return;
            }
            assert_eq!(
                render_count.get(),
                renders_before,
                "click observer must fire between swap-in and next frame"
            );
            window
                .update(cx, |_, window, cx| {
                    dispatch_mouse_click_in_window(
                        window,
                        cx,
                        old_link_pos,
                        Modifiers::default(),
                        1,
                        MouseButton::Left,
                    );
                    assert_eq!(
                        render_count.get(),
                        renders_before,
                        "pre-frame click must complete before any frame renders"
                    );
                })
                .unwrap();
        })
    });

    fixture.settle();
    assert!(ran_check.get(), "swap-in observer must have fired");
    assert!(
        opened.borrow().is_empty(),
        "pre-frame click after set_text swap without links must not invoke on_link with old URL, got {:?}",
        *opened.borrow()
    );
}

#[gpui::test]
fn click_after_append_swap_in_before_frame_acts_on_swapped_in_parse(cx: &mut TestAppContext) {
    const INITIAL_REF_DOC: &str =
        "[Click here][k]\n\nAlpha beta gamma\n\n[k]: https://old.example.com";
    const BREAK_REF_CHUNK: &str = " invalid";

    let opened: UrlLog = Rc::default();
    let opened_cb = opened.clone();
    let mut fixture = BgFixture::open_with(cx, 480., move |window, cx| {
        let opened = opened_cb.clone();
        Markdown::new(INITIAL_REF_DOC, window, cx)
            .label("Doc")
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });

    let old_link_pos = fixture.bounds("markdown-link-0").center();
    let b1 = fixture.bounds("markdown-block-1");
    let target_parses = fixture.parses_run() + 1;
    let renders_before = fixture.render_count();
    let render_count = fixture.render_count.clone();
    let window = fixture.window;
    let md = fixture.markdown.clone();
    let ran = Rc::new(Cell::new(false));
    let ran_check = ran.clone();
    let copied_result: ObservedResult<Option<String>> = Rc::default();
    let copied_slot = copied_result.clone();

    let _sub = fixture.visual.update(|_, cx| {
        cx.observe(&md, move |md, cx| {
            if md.read(cx).parses_run() != target_parses || ran.replace(true) {
                return;
            }
            assert_eq!(
                render_count.get(),
                renders_before,
                "click observer must fire between swap-in and next frame"
            );
            window
                .update(cx, |_, window, cx| {
                    // Click at the vanished link's old position.
                    dispatch_mouse_click_in_window(
                        window,
                        cx,
                        old_link_pos,
                        Modifiers::default(),
                        1,
                        MouseButton::Left,
                    );
                    // Double-click "beta" inside unchanged shifted block 1.
                    dispatch_mouse_click_in_window(
                        window,
                        cx,
                        point(b1.left() + px(60.), b1.center().y),
                        Modifiers::default(),
                        2,
                        MouseButton::Left,
                    );
                    assert_eq!(
                        render_count.get(),
                        renders_before,
                        "mouse clicks must complete before any frame renders"
                    );
                    *copied_slot.borrow_mut() = Some(copy_in_window(window, cx));
                })
                .unwrap();
        })
    });

    fixture.append(BREAK_REF_CHUNK);
    assert!(ran_check.get(), "swap-in observer must have fired");
    assert!(
        opened.borrow().is_empty(),
        "click at vanished link before next frame must not open old URL: {:?}",
        *opened.borrow()
    );
    assert_eq!(
        copied_result.borrow().clone().flatten().as_deref(),
        Some("beta"),
        "pre-frame double-click on unchanged shifted block must select `beta` in swapped-in parse"
    );
}

#[gpui::test]
fn drag_after_append_swap_in_before_frame_acts_on_swapped_in_parse(cx: &mut TestAppContext) {
    const INITIAL_REF_DOC: &str =
        "[Click here][k]\n\nAlpha beta gamma\n\n[k]: https://old.example.com";
    const BREAK_REF_CHUNK: &str = " invalid";

    let mut fixture = BgFixture::open_with_noop_link(cx, 480., INITIAL_REF_DOC);
    let b1 = fixture.bounds("markdown-block-1");
    let target_parses = fixture.parses_run() + 1;
    let renders_before = fixture.render_count();
    let render_count = fixture.render_count.clone();
    let window = fixture.window;
    let md = fixture.markdown.clone();
    let ran = Rc::new(Cell::new(false));
    let ran_check = ran.clone();
    let copied_result: ObservedResult<Option<String>> = Rc::default();
    let copied_slot = copied_result.clone();

    let _sub = fixture.visual.update(|_, cx| {
        cx.observe(&md, move |md, cx| {
            if md.read(cx).parses_run() != target_parses || ran.replace(true) {
                return;
            }
            assert_eq!(render_count.get(), renders_before);
            window
                .update(cx, |_, window, cx| {
                    // "Alpha beta" is 10 chars (~84 px at NoopTextSystem 8.4 px/char).
                    dispatch_drag_in_window(
                        window,
                        cx,
                        point(b1.left() + px(1.), b1.center().y),
                        point(b1.left() + px(84.), b1.center().y),
                    );
                    assert_eq!(
                        render_count.get(),
                        renders_before,
                        "drag must complete before any frame renders"
                    );
                    *copied_slot.borrow_mut() = Some(copy_in_window(window, cx));
                })
                .unwrap();
        })
    });

    fixture.append(BREAK_REF_CHUNK);
    assert!(ran_check.get(), "drag observer must have fired");
    assert_eq!(
        copied_result.borrow().clone().flatten().as_deref(),
        Some("Alpha beta"),
        "pre-frame drag on unchanged shifted block must select `Alpha beta` in swapped-in parse"
    );
}

#[gpui::test]
fn shift_click_after_append_swap_in_before_frame_acts_on_swapped_in_parse(cx: &mut TestAppContext) {
    const INITIAL_REF_DOC: &str =
        "[Click here][k]\n\nAlpha beta gamma\n\n[k]: https://old.example.com";
    const BREAK_REF_CHUNK: &str = " invalid";

    let mut fixture = BgFixture::open_with_noop_link(cx, 480., INITIAL_REF_DOC);
    let b1 = fixture.bounds("markdown-block-1");
    // Place caret at the start of "Alpha" in block 1 before appending.
    fixture.visual.update(|window, cx| {
        dispatch_mouse_click_in_window(
            window,
            cx,
            point(b1.left() + px(1.), b1.center().y),
            Modifiers::default(),
            1,
            MouseButton::Left,
        );
    });
    fixture.settle();

    let target_parses = fixture.parses_run() + 1;
    let renders_before = fixture.render_count();
    let render_count = fixture.render_count.clone();
    let window = fixture.window;
    let md = fixture.markdown.clone();
    let ran = Rc::new(Cell::new(false));
    let ran_check = ran.clone();
    let copied_result: ObservedResult<Option<String>> = Rc::default();
    let copied_slot = copied_result.clone();

    let _sub = fixture.visual.update(|_, cx| {
        cx.observe(&md, move |md, cx| {
            if md.read(cx).parses_run() != target_parses || ran.replace(true) {
                return;
            }
            assert_eq!(render_count.get(), renders_before);
            window
                .update(cx, |_, window, cx| {
                    dispatch_mouse_click_in_window(
                        window,
                        cx,
                        point(b1.left() + px(84.), b1.center().y),
                        Modifiers::shift(),
                        1,
                        MouseButton::Left,
                    );
                    assert_eq!(
                        render_count.get(),
                        renders_before,
                        "shift-click must complete before any frame renders"
                    );
                    *copied_slot.borrow_mut() = Some(copy_in_window(window, cx));
                })
                .unwrap();
        })
    });

    fixture.append(BREAK_REF_CHUNK);
    assert!(ran_check.get(), "shift-click observer must have fired");
    assert_eq!(
        copied_result.borrow().clone().flatten().as_deref(),
        Some("Alpha beta"),
        "pre-frame shift-click must extend selection to `Alpha beta` in swapped-in parse"
    );
}

#[gpui::test]
fn context_menu_after_append_swap_in_before_frame_acts_on_swapped_in_parse(
    cx: &mut TestAppContext,
) {
    const INITIAL_REF_DOC: &str =
        "[Click here][k]\n\nAlpha beta gamma\n\n[k]: https://old.example.com";
    const BREAK_REF_CHUNK: &str = " invalid";

    // A. Vanished link must not offer Copy Link in a pre-frame context menu.
    {
        let mut app = cx.new_app();
        let mut fixture = BgFixture::open_with_noop_link(&mut app, 480., INITIAL_REF_DOC);
        let old_link_pos = fixture.bounds("markdown-link-0").center();
        let target_parses = fixture.parses_run() + 1;
        let renders_before = fixture.render_count();
        let render_count = fixture.render_count.clone();
        let window = fixture.window;
        let md = fixture.markdown.clone();
        let ran = Rc::new(Cell::new(false));
        let ran_check = ran.clone();
        let menu_labels: ObservedResult<Vec<String>> = Rc::default();
        let menu_slot = menu_labels.clone();

        let _sub = fixture.visual.update(|_, cx| {
            cx.observe(&md, move |md, cx| {
                if md.read(cx).parses_run() != target_parses || ran.replace(true) {
                    return;
                }
                assert_eq!(render_count.get(), renders_before);
                window
                    .update(cx, |_, window, cx| {
                        dispatch_mouse_click_in_window(
                            window,
                            cx,
                            old_link_pos,
                            Modifiers::default(),
                            1,
                            MouseButton::Right,
                        );
                        assert_eq!(
                            render_count.get(),
                            renders_before,
                            "context menu must open before any frame renders"
                        );
                        let (_, _, rows) = Menu::a11y_nodes(window, cx)
                            .expect("right-click before frame must open context menu");
                        let labels: Vec<String> = rows
                            .into_iter()
                            .filter(|(_, node)| node.role() == Role::MenuItem)
                            .filter_map(|(_, node)| node.label().map(ToOwned::to_owned))
                            .collect();
                        *menu_slot.borrow_mut() = Some(labels);
                    })
                    .unwrap();
            })
        });

        fixture.append(BREAK_REF_CHUNK);
        assert!(
            ran_check.get(),
            "context menu (link) observer must have fired"
        );
        let labels = menu_labels.borrow().clone().expect("recorded menu labels");
        assert!(
            !labels.iter().any(|label| label == "Copy Link"),
            "pre-frame context menu at vanished link must not offer Copy Link: {labels:?}"
        );
    }

    // B. Grown code block's pre-frame context menu Copy Code must copy swapped-in code.
    {
        let mut app = cx.new_app();
        let mut fixture = BgFixture::open(&mut app, 480., "```text\nold_line");
        let code_pos = fixture.bounds("markdown-code-0").center();
        let target_parses = fixture.parses_run() + 1;
        let renders_before = fixture.render_count();
        let render_count = fixture.render_count.clone();
        let window = fixture.window;
        let md = fixture.markdown.clone();
        let ran = Rc::new(Cell::new(false));
        let ran_check = ran.clone();
        let copy_code_index: ObservedResult<usize> = Rc::default();
        let index_slot = copy_code_index.clone();

        let _sub = fixture.visual.update(|_, cx| {
            cx.observe(&md, move |md, cx| {
                if md.read(cx).parses_run() != target_parses || ran.replace(true) {
                    return;
                }
                assert_eq!(render_count.get(), renders_before);
                window
                    .update(cx, |_, window, cx| {
                        dispatch_mouse_click_in_window(
                            window,
                            cx,
                            code_pos,
                            Modifiers::default(),
                            1,
                            MouseButton::Right,
                        );
                        assert_eq!(
                            render_count.get(),
                            renders_before,
                            "code context menu must open before any frame renders"
                        );
                        let (_, _, rows) = Menu::a11y_nodes(window, cx)
                            .expect("right-click on code block before frame must open menu");
                        let index = rows
                            .into_iter()
                            .enumerate()
                            .find_map(|(idx, (_, node))| {
                                (node.role() == Role::MenuItem && node.label() == Some("Copy Code"))
                                    .then_some(idx)
                            })
                            .expect("context menu on code block must contain Copy Code");
                        *index_slot.borrow_mut() = Some(index);
                    })
                    .unwrap();
            })
        });

        fixture.append("\nnew_line");
        assert!(
            ran_check.get(),
            "context menu (code) observer must have fired"
        );
        let idx = copy_code_index
            .borrow()
            .expect("recorded Copy Code menu index");
        let row_pos = fixture.bounds(MENU_ROW_SELECTORS[idx]).center();
        fixture.visual.update(|window, cx| {
            dispatch_mouse_click_in_window(
                window,
                cx,
                row_pos,
                Modifiers::default(),
                1,
                MouseButton::Left,
            );
        });
        fixture.settle();
        let copied = fixture
            .visual
            .read_from_clipboard()
            .and_then(|item| item.text());
        assert_eq!(
            copied.as_deref(),
            Some("old_line\nnew_line"),
            "Copy Code built before the next frame must copy the swapped-in code, not the older frame's"
        );
    }
}

#[gpui::test]
fn a11y_selection_after_append_swap_in_before_frame_acts_on_swapped_in_parse(
    cx: &mut TestAppContext,
) {
    const INITIAL_REF_DOC: &str =
        "[Click here][k]\n\nAlpha beta gamma\n\n[k]: https://old.example.com";
    const BREAK_REF_CHUNK: &str = " invalid";

    let mut fixture = BgFixture::open_with_noop_link(cx, 480., INITIAL_REF_DOC);
    let snap_before = fixture.snapshot();
    let old_b0_runs = block_text_run_nodes(&snap_before, 0);
    let b1_runs = block_text_run_nodes(&snap_before, 1);
    let stale_b0_sel = TextSelection {
        anchor: text_position_at_byte(&old_b0_runs, 0, "old b0 start"),
        focus: text_position_at_byte(&old_b0_runs, "Click".len(), "old b0 end"),
    };
    let live_b1_sel = TextSelection {
        anchor: text_position_at_byte(&b1_runs, 0, "b1 start"),
        focus: text_position_at_byte(&b1_runs, "Alpha".len(), "b1 end"),
    };

    let target_parses = fixture.parses_run() + 1;
    let renders_before = fixture.render_count();
    let render_count = fixture.render_count.clone();
    let window = fixture.window;
    let md = fixture.markdown.clone();
    let ran = Rc::new(Cell::new(false));
    let ran_check = ran.clone();
    type A11yOutcome = (bool, bool, Option<String>);
    let outcome: ObservedResult<A11yOutcome> = Rc::default();
    let outcome_slot = outcome.clone();

    let _sub = fixture.visual.update(|_, cx| {
        cx.observe(&md, move |md, cx| {
            if md.read(cx).parses_run() != target_parses || ran.replace(true) {
                return;
            }
            assert_eq!(render_count.get(), renders_before);
            window
                .update(cx, |_, window, cx| {
                    // Test BOTH stale and live a11y set-selection before any keystroke can draw.
                    let stale_ok = md.update(cx, |md, cx| {
                        md.set_a11y_selection_by_id(stale_b0_sel, window, cx)
                    });
                    let live_ok = md.update(cx, |md, cx| {
                        md.set_a11y_selection_by_id(live_b1_sel, window, cx)
                    });
                    assert_eq!(
                        render_count.get(),
                        renders_before,
                        "both a11y set-selection calls must run before any frame renders"
                    );
                    let live_copied = copy_in_window(window, cx);
                    *outcome_slot.borrow_mut() = Some((stale_ok, live_ok, live_copied));
                })
                .unwrap();
        })
    });

    fixture.append(BREAK_REF_CHUNK);
    assert!(ran_check.get(), "a11y observer must have fired");
    let (stale_ok, live_ok, live_copied) = outcome.borrow().clone().expect("recorded a11y outcome");
    assert!(
        !stale_ok,
        "pre-frame set_a11y_selection_by_id on replaced block's stale TextRun must be rejected"
    );
    assert!(
        live_ok,
        "set_a11y_selection_by_id on unchanged shifted block must succeed before frame"
    );
    assert_eq!(
        live_copied.as_deref(),
        Some("Alpha"),
        "pre-frame set_a11y_selection_by_id on shifted block must select `Alpha` in swapped-in parse"
    );
}

// =========================================================================
// 10. Item 4: A table's last cell vanishing
// =========================================================================

#[gpui::test]
fn vanishing_final_table_cell_places_selection_at_preceding_cell_not_after_tab(
    cx: &mut TestAppContext,
) {
    const PREFIX: &str = "| a | b |\n| - | - |\n| 1 | [](u";
    const SUFFIX: &str = ")";

    let cases = [
        ("forward_inside", 1usize, 3usize),
        ("forward_whole", 0, 4),
        ("backward_inside", 3, 1),
        ("backward_whole", 4, 0),
        ("caret_inside", 2, 2),
        ("caret_start", 0, 0),
        ("caret_end", 4, 4),
    ];

    for (label, anchor_byte, focus_byte) in cases {
        let mut app = cx.new_app();
        let mut fixture = BgFixture::open(&mut app, 480., PREFIX);
        assert_eq!(fixture.plain_text(), "a\tb\n1\t[](u");

        let snap = fixture.snapshot();
        let last_cell_runs = block_text_run_nodes(&snap, 3);
        let anchor = text_position_at_byte(&last_cell_runs, anchor_byte, label);
        let focus = text_position_at_byte(&last_cell_runs, focus_byte, label);
        assert!(
            fixture.set_a11y_selection_without_parking(TextSelection { anchor, focus }),
            "{label}: setup selection inside `[](u`"
        );

        fixture.append(SUFFIX);
        assert_eq!(fixture.plain_text(), "a\tb\n1\t");

        assert_eq!(
            fixture.copy_selected_without_parking(),
            None,
            "{label}: vanishing final table cell must collapse selection to a caret"
        );

        let snap_after = fixture.snapshot();
        let cell_1_runs = block_text_run_nodes(&snap_after, 2);
        let end_of_1 = text_position_at_byte(&cell_1_runs, "1".len(), "end of 1");
        assert_eq!(
            a11y_document_selection(&snap_after),
            Some(TextSelection {
                anchor: end_of_1,
                focus: end_of_1,
            }),
            "{label}: caret must publish at end of `1`"
        );

        fixture.key_without_parking("shift-left");
        let selected = fixture.copy_selected_without_parking();
        assert_ne!(
            selected.as_deref(),
            Some("\t"),
            "{label}: shift+Left must never select the trailing `\\t` separator"
        );
        assert_eq!(
            selected.as_deref(),
            Some("1"),
            "{label}: caret must sit at the end of `1` so shift+Left selects `1`"
        );
    }
}

// =========================================================================
// 11. Item 5: Swap-in keeps ends in unchanged blocks (correctness + timing)
// =========================================================================

#[gpui::test]
fn swap_in_keeps_selection_ends_in_unchanged_long_unicode_paragraph(cx: &mut TestAppContext) {
    let flags_unit = "🇺🇸🇫🇷🇯🇵🇧🇷";
    let combining_unit = "e\u{0301}a\u{0308}\u{0323}n\u{0303}";
    let zwj_unit = "👩‍👩‍👧‍👦👨‍💻🏳️‍🌈";

    let flags_section = flags_unit.repeat(120);
    let combining_section = combining_unit.repeat(120);
    let zwj_section = zwj_unit.repeat(80);
    let long_para = format!("{flags_section} {combining_section} {zwj_section}");
    let doc = format!("{long_para}\n\nTail 0");

    let combining_start = flags_section.len() + 1;
    let zwj_start = combining_start + combining_section.len() + 1;

    // Grapheme-aligned offsets inside each Unicode zone of the unchanged paragraph.
    let flag_caret = flags_unit.len() * 60 + "🇺🇸".len(); // right between 🇺🇸 and 🇫🇷
    let combining_caret = combining_start + combining_unit.len() * 60 + "e\u{0301}".len();
    let zwj_caret = zwj_start + zwj_unit.len() * 40 + "👩‍👩‍👧‍👦".len();

    let appends = [
        " one",
        " two",
        " **three**",
        "\n\nTail block 2",
        " more",
        " `code`",
        "\n\n- item a",
        "\n- item b",
        "\n\nTail block 3",
        " done.",
    ];

    // 1. Collapsed carets in flags, combining marks, and ZWJ sequences.
    let caret_cases = [
        ("flags_caret", flag_caret, "🇺🇸", "🇫🇷"),
        (
            "combining_caret",
            combining_caret,
            "e\u{0301}",
            "a\u{0308}\u{0323}",
        ),
        ("zwj_caret", zwj_caret, "👩‍👩‍👧‍👦", "👨‍💻"),
    ];
    for (label, caret_byte, prev_grapheme, next_grapheme) in caret_cases {
        let mut app = cx.new_app();
        let mut fixture = BgFixture::open(&mut app, 480., &doc);
        let snap = fixture.snapshot();
        let runs0 = block_text_run_nodes(&snap, 0);
        let pos = text_position_at_byte(&runs0, caret_byte, label);
        assert!(fixture.set_a11y_selection_without_parking(TextSelection {
            anchor: pos,
            focus: pos,
        }));
        fixture.settle();
        let initial_sel = a11y_document_selection(&fixture.snapshot())
            .expect("setup: caret must publish an accessibility selection");
        assert_eq!(
            initial_sel.anchor, initial_sel.focus,
            "{label}: setup caret must be collapsed"
        );

        for (step, chunk) in appends.iter().enumerate() {
            fixture.append(chunk);
            assert_eq!(
                a11y_document_selection(&fixture.snapshot()),
                Some(initial_sel),
                "{label}: caret moved after append #{step} ({chunk:?})"
            );
            assert_eq!(
                fixture.copy_selected_without_parking(),
                None,
                "{label}: caret must stay collapsed after append #{step}"
            );
        }

        fixture.key_without_parking("shift-right");
        assert_eq!(
            fixture.copy_selected_without_parking().as_deref(),
            Some(next_grapheme),
            "{label}: shift+Right after appends must select exact next grapheme"
        );
        assert!(fixture.set_a11y_selection_without_parking(initial_sel));
        fixture.key_without_parking("shift-left");
        assert_eq!(
            fixture.copy_selected_without_parking().as_deref(),
            Some(prev_grapheme),
            "{label}: shift+Left after appends must select exact preceding grapheme"
        );
    }

    // 2. Forward and backward selections spanning flags, combining marks, and ZWJ sequences.
    let range_cases = [
        ("forward_flags", flag_caret, flag_caret + "🇫🇷🇯🇵".len()),
        ("backward_flags", flag_caret + "🇫🇷🇯🇵".len(), flag_caret),
        ("forward_cross_unicode", flag_caret, zwj_caret),
        ("backward_cross_unicode", zwj_caret, flag_caret),
    ];
    for (label, anchor_byte, focus_byte) in range_cases {
        let mut app = cx.new_app();
        let mut fixture = BgFixture::open(&mut app, 480., &doc);
        let snap = fixture.snapshot();
        let runs0 = block_text_run_nodes(&snap, 0);
        let requested_sel = TextSelection {
            anchor: text_position_at_byte(&runs0, anchor_byte, label),
            focus: text_position_at_byte(&runs0, focus_byte, label),
        };
        let lo = anchor_byte.min(focus_byte);
        let hi = anchor_byte.max(focus_byte);
        let expected_text = &long_para[lo..hi];

        assert!(fixture.set_a11y_selection_without_parking(requested_sel));
        fixture.settle();
        let initial_snap = fixture.snapshot();
        let initial_runs = block_text_run_nodes(&initial_snap, 0);
        let initial_sel = a11y_document_selection(&initial_snap)
            .expect("setup: range must publish an accessibility selection");
        let order_key = |pos: TextPosition| {
            let run_idx = initial_runs
                .iter()
                .position(|(id, _)| *id == pos.node)
                .expect("selection position must belong to unchanged paragraph 0");
            (run_idx, pos.character_index)
        };
        if anchor_byte < focus_byte {
            assert!(
                order_key(initial_sel.anchor) < order_key(initial_sel.focus),
                "{label}: setup forward selection must have anchor < focus: {initial_sel:?}"
            );
        } else {
            assert!(
                order_key(initial_sel.anchor) > order_key(initial_sel.focus),
                "{label}: setup backward selection must have anchor > focus: {initial_sel:?}"
            );
        }
        assert_eq!(
            fixture.copy_selected_without_parking().as_deref(),
            Some(expected_text)
        );

        for (step, chunk) in appends.iter().enumerate() {
            fixture.append(chunk);
            assert_eq!(
                a11y_document_selection(&fixture.snapshot()),
                Some(initial_sel),
                "{label}: selection ends moved or flipped after append #{step} ({chunk:?})"
            );
            assert_eq!(
                fixture.copy_selected_without_parking().as_deref(),
                Some(expected_text),
                "{label}: selected text changed after append #{step} ({chunk:?})"
            );
        }
    }
}

#[gpui::test]
fn swap_in_time_with_selection_in_unchanged_paragraph_does_not_grow_with_length(
    cx: &mut TestAppContext,
) {
    fn measure_ui_swap_in_median(cx: &mut TestAppContext, flag_count: usize) -> Duration {
        let mut app = cx.new_app();
        let flag = "🇺🇸";
        let para = flag.repeat(flag_count);
        let doc = format!("{para}\n\nTail");
        let mut fixture = BgFixture::open(&mut app, 480., &doc);

        // Place a caret at 90% of the unchanged flag run so any linear
        // grapheme scan from byte 0 (or backward parity scan) must walk
        // almost the entire paragraph.
        let target_byte = (flag_count * 9 / 10) * flag.len();
        let snap = fixture.snapshot();
        let runs0 = block_text_run_nodes(&snap, 0);
        let pos = text_position_at_byte(&runs0, target_byte, "flag caret");
        assert!(fixture.set_a11y_selection_without_parking(TextSelection {
            anchor: pos,
            focus: pos,
        }));
        fixture.settle();

        // Unmount so cx.notify() on swap-in never draws; background parse runs
        // before Instant::now(), isolating strictly UI-thread swap-in work.
        fixture.set_mounted(false);

        const WARMUP: usize = 2;
        const SAMPLES: usize = 11;
        let mut samples = Vec::with_capacity(SAMPLES);

        for step in 0..(WARMUP + SAMPLES) {
            let p0 = fixture.parses_run();
            let r0 = fixture.render_count();
            let laid0 = fixture.blocks_laid_out();

            fixture.append_unparked(" x");
            fixture.drive_background_parse_without_swap(p0);
            assert_eq!(
                fixture.parses_run(),
                p0,
                "background parse must finish before timed UI swap-in"
            );

            let start = Instant::now();
            while fixture.parses_run() == p0 {
                assert!(fixture.tick_one(), "expected UI swap-in task to run");
            }
            let elapsed = start.elapsed();

            assert_eq!(fixture.parses_run(), p0 + 1);
            assert_eq!(
                fixture.render_count(),
                r0,
                "timed swap-in must not trigger any window render"
            );
            assert_eq!(
                fixture.blocks_laid_out(),
                laid0,
                "timed swap-in must not shape any blocks"
            );
            if step >= WARMUP {
                samples.push(elapsed);
            }
        }

        samples.sort();
        samples[samples.len() / 2]
    }

    // 20 KB (2,500 8-byte flags) vs 160 KB (20,000 8-byte flags): 8x paragraph length.
    const MAX_ROUNDS: usize = 5;
    const RETRY_BUDGET: Duration = Duration::from_secs(30);
    let measurement = timing::measure_ratio_with_retries(
        "swap-in unchanged paragraph length",
        1,
        MAX_ROUNDS,
        RETRY_BUDGET,
        |round| {
            if round % 2 == 0 {
                (
                    measure_ui_swap_in_median(cx, 2_500),
                    measure_ui_swap_in_median(cx, 20_000),
                )
            } else {
                let large = measure_ui_swap_in_median(cx, 20_000);
                let small = measure_ui_swap_in_median(cx, 2_500);
                (small, large)
            }
        },
        |small, large| large <= small.max(Duration::from_micros(500)) * 3,
    );
    let small_median = measurement.min_baseline;
    let large_median = measurement.min_candidate;
    let limit = small_median.max(Duration::from_micros(500)) * 3;
    assert!(
        large_median <= limit,
        "UI-thread swap-in with a caret in an unchanged paragraph must not grow with paragraph length: \
         20 KB median = {small_median:?}, 160 KB median = {large_median:?} after {} rounds \
         (ratio = {:.2}x, limit = {limit:?})",
        measurement.rounds,
        large_median.as_secs_f64() / small_median.as_secs_f64().max(1e-9),
    );
}

/// The median UI-thread time of one swap-in after an append to the last of
/// `blocks` paragraphs, with a selection in a block that does not change.
fn measure_swap_in_median_by_block_count(cx: &mut TestAppContext, blocks: usize) -> Duration {
    let mut app = cx.new_app();
    let doc = (0..blocks)
        .map(|index| format!("Paragraph {index} has a few words."))
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut fixture = BgFixture::open(&mut app, 480., &doc);

    // A selection in the middle block, so the swap-in has an end to keep.
    let snap = fixture.snapshot();
    let runs = block_text_run_nodes(&snap, blocks / 2);
    assert!(fixture.set_a11y_selection_without_parking(TextSelection {
        anchor: text_position_at_byte(&runs, 0, "selection start"),
        focus: text_position_at_byte(&runs, "Paragraph".len(), "selection end"),
    }));
    fixture.settle();
    assert_eq!(
        fixture.copy_selected_without_parking().as_deref(),
        Some("Paragraph")
    );

    // Unmounted, a swap-in draws nothing; the background parse is driven
    // before the clock starts, so only the UI-thread swap-in is timed.
    fixture.set_mounted(false);

    const WARMUP: usize = 2;
    const SAMPLES: usize = 11;
    let mut samples = Vec::with_capacity(SAMPLES);
    for step in 0..(WARMUP + SAMPLES) {
        let p0 = fixture.parses_run();
        let r0 = fixture.render_count();
        let laid0 = fixture.blocks_laid_out();

        fixture.append_unparked(" x");
        fixture.drive_background_parse_without_swap(p0);
        assert_eq!(
            fixture.parses_run(),
            p0,
            "the background parse must finish before the timed swap-in"
        );

        let start = Instant::now();
        while fixture.parses_run() == p0 {
            assert!(fixture.tick_one(), "expected the swap-in task to run");
        }
        let elapsed = start.elapsed();

        assert_eq!(fixture.parses_run(), p0 + 1);
        assert_eq!(
            fixture.render_count(),
            r0,
            "the timed swap-in must not render the window"
        );
        assert_eq!(
            fixture.blocks_laid_out(),
            laid0,
            "the timed swap-in must not shape any block"
        );
        if step >= WARMUP {
            samples.push(elapsed);
        }
    }

    fixture.set_mounted(true);
    assert_eq!(
        fixture.copy_selected_without_parking().as_deref(),
        Some("Paragraph"),
        "the selection in the unchanged block must be kept through the swap-ins"
    );

    samples.sort();
    samples[samples.len() / 2]
}

#[gpui::test]
fn swap_in_time_is_at_most_linear_in_the_number_of_blocks(cx: &mut TestAppContext) {
    const SMALL_BLOCKS: usize = 1_000;
    const LARGE_BLOCKS: usize = 8_000;
    // Linear work is 8 times longer for 8 times the blocks; quadratic work is
    // 64 times longer. Three times the linear growth sits between the two.
    const MARGIN: u32 = 3;
    // Below this the small sample is timer noise.
    const FLOOR: Duration = Duration::from_micros(200);

    const MAX_ROUNDS: usize = 5;
    const RETRY_BUDGET: Duration = Duration::from_secs(30);
    let growth = u32::try_from(LARGE_BLOCKS / SMALL_BLOCKS).unwrap();
    let measurement = timing::measure_ratio_with_retries(
        "swap-in block count scaling",
        1,
        MAX_ROUNDS,
        RETRY_BUDGET,
        |round| {
            if round % 2 == 0 {
                (
                    measure_swap_in_median_by_block_count(cx, SMALL_BLOCKS),
                    measure_swap_in_median_by_block_count(cx, LARGE_BLOCKS),
                )
            } else {
                let large = measure_swap_in_median_by_block_count(cx, LARGE_BLOCKS);
                let small = measure_swap_in_median_by_block_count(cx, SMALL_BLOCKS);
                (small, large)
            }
        },
        |small, large| large <= small.max(FLOOR) * growth * MARGIN,
    );
    let small_median = measurement.min_baseline;
    let large_median = measurement.min_candidate;
    let limit = small_median.max(FLOOR) * growth * MARGIN;
    assert!(
        large_median <= limit,
        "the UI-thread swap-in must be at most linear in the number of blocks: \
         {SMALL_BLOCKS} blocks median = {small_median:?}, {LARGE_BLOCKS} blocks median = \
         {large_median:?} after {} rounds (ratio = {:.2}x for {growth}x the blocks, limit = {limit:?})",
        measurement.rounds,
        large_median.as_secs_f64() / small_median.as_secs_f64().max(1e-9),
    );
}
