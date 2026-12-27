//! Round-2 acceptance tests for `#86 markdown` interactions, semantics, copy
//! rules, context menu, escape propagation, keyboard selection across
//! separators, and drawing rules (findings 5–13 + verbatim code copy).

#[path = "support/forced_colors.rs"]
mod scene_support;

use gpui::{
    AppContext, Bounds, ClipboardItem, Context, DevicePixels, Entity, FocusHandle, Focusable, Font,
    FontId, FontMetrics, FontRun, FontStyle, FontWeight, GlyphId, Hsla, InteractiveElement,
    IntoElement, KeyBinding, KeyUpEvent, Keystroke, LineLayout, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, NoopTextSystem, ParentElement, Pixels, PlatformTextSystem, Point,
    Render, RenderGlyphParams, Result, ScrollDelta, ScrollEvent, Size, StatefulInteractiveElement,
    Styled, TestAppContext, TextRenderingMode, TouchPhase, VisualTestContext, Window,
    accesskit::Role, div, point, px, size,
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
use theme::{ActiveTheme, Appearance};
use yard_ui::{
    Card, CardScroll, Markdown, Menu, TextColor, TextInput, bind_rich_text_keys,
    bind_text_input_keys, v_flex,
};

#[cfg(target_os = "macos")]
const PRIMARY: &str = "cmd";
#[cfg(not(target_os = "macos"))]
const PRIMARY: &str = "ctrl";

#[cfg(target_os = "macos")]
const ROW_START: &str = "cmd-shift-left";
#[cfg(not(target_os = "macos"))]
const ROW_START: &str = "shift-home";

#[cfg(target_os = "macos")]
const ROW_END: &str = "cmd-shift-right";
#[cfg(not(target_os = "macos"))]
const ROW_END: &str = "shift-end";

#[cfg(target_os = "macos")]
const WORD_LEFT: &str = "alt-shift-left";
#[cfg(not(target_os = "macos"))]
const WORD_LEFT: &str = "ctrl-shift-left";

#[cfg(target_os = "macos")]
const WORD_RIGHT: &str = "alt-shift-right";
#[cfg(not(target_os = "macos"))]
const WORD_RIGHT: &str = "ctrl-shift-right";

#[cfg(target_os = "macos")]
const TEXT_START: &str = "cmd-shift-up";
#[cfg(not(target_os = "macos"))]
const TEXT_START: &str = "ctrl-shift-home";

#[cfg(target_os = "macos")]
const TEXT_END: &str = "cmd-shift-down";
#[cfg(not(target_os = "macos"))]
const TEXT_END: &str = "ctrl-shift-end";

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
type Counter = Rc<Cell<u32>>;
type SharedMarkdownSlot = Rc<RefCell<Option<Entity<Markdown>>>>;

gpui::actions!(
    markdown_interaction_tests,
    [NextStop, PreviousStop, ParentEscape]
);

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
                KeyBinding::new("tab", NextStop, Some("MarkdownInteractionHost")),
                KeyBinding::new("shift-tab", PreviousStop, Some("MarkdownInteractionHost")),
                KeyBinding::new("escape", ParentEscape, Some("MarkdownInteractionHost")),
            ]);
        }
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    });
}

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

struct Host {
    root: FocusHandle,
    before: FocusHandle,
    after: FocusHandle,
    outside: FocusHandle,
    parent_escapes: Counter,
    markdown: Entity<Markdown>,
    width: Pixels,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let escapes = self.parent_escapes.clone();
        let outside = self.outside.clone();
        v_flex()
            .size_full()
            .relative()
            .items_start()
            .gap_3()
            .p_4()
            .key_context("MarkdownInteractionHost")
            .track_focus(&self.root)
            .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
            .on_action(move |_: &ParentEscape, _, _| escapes.set(escapes.get() + 1))
            .child(div().id("md-before").track_focus(&self.before).h(px(16.)))
            .child(div().w(self.width).child(self.markdown.clone()))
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
                    .on_click(move |_, window, cx| outside.focus(window, cx))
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

struct Fixture {
    visual: VisualTestContext,
    markdown: Entity<Markdown>,
    before: FocusHandle,
    after: FocusHandle,
    outside: FocusHandle,
    parent_escapes: Counter,
}

impl Fixture {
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
        let parent_escapes: Counter = Rc::new(Cell::new(0));
        let host_escapes = parent_escapes.clone();
        let window = cx.open_window(window_size, move |window, cx| Host {
            root: cx.focus_handle(),
            before: cx.focus_handle().tab_stop(true),
            after: cx.focus_handle().tab_stop(true),
            outside: cx.focus_handle().tab_stop(true),
            parent_escapes: host_escapes,
            markdown: cx.new(|cx| build(window, cx)),
            width: px(width),
        });
        let host = window.root(cx).expect("interaction host root");
        let (markdown, before, after, outside) = host.read_with(cx, |host, _| {
            (
                host.markdown.clone(),
                host.before.clone(),
                host.after.clone(),
                host.outside.clone(),
            )
        });
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, _| window.activate_window());
        settle_scheduled(&mut visual);
        Self {
            visual,
            markdown,
            before,
            after,
            outside,
            parent_escapes,
        }
    }

    fn open_text(cx: &mut TestAppContext, width: f32, text: &str) -> Self {
        let owned = text.to_owned();
        Self::open(cx, width, move |window, cx| {
            Markdown::new(owned.as_str(), window, cx).label("Doc")
        })
    }

    fn settle(&mut self) {
        settle_scheduled(&mut self.visual);
    }

    fn plain_text(&self) -> String {
        self.markdown
            .read_with(&self.visual, |md, _| md.plain_text().to_owned())
    }

    fn md_focus(&self) -> FocusHandle {
        self.visual.read(|cx| self.markdown.focus_handle(cx))
    }

    fn focus_markdown(&mut self) {
        let focus = self.md_focus();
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
            .unwrap_or_else(|| panic!("expected debug selector `{selector}`"))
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

    fn double_click_at(&mut self, at: Point<Pixels>) {
        self.visual
            .simulate_mouse_move(at, None, Modifiers::default());
        self.visual.simulate_event(MouseDownEvent {
            position: at,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        self.visual.simulate_event(MouseUpEvent {
            position: at,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 2,
        });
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
        self.write_clipboard("__INTERACTION_SENTINEL__");
        self.shortcut("c");
        self.clipboard()
            .filter(|value| value != "__INTERACTION_SENTINEL__")
    }

    fn menu_items(&mut self) -> Vec<MenuItemRow> {
        let (_, root, rows) = self
            .visual
            .update(|window, cx| Menu::a11y_nodes(window, cx))
            .expect("expected context menu to be open");
        assert_eq!(root.role(), Role::Menu);
        let mut items = Vec::new();
        for (index, (_, node)) in rows.into_iter().enumerate() {
            match node.role() {
                Role::Splitter => continue,
                Role::MenuItem => items.push(MenuItemRow {
                    index,
                    label: node.label().expect("menu item label").to_owned(),
                    enabled: !node.is_disabled(),
                }),
                other => panic!("unexpected menu row role {other:?} at index {index}"),
            }
        }
        items
    }

    fn click_menu_item(&mut self, label: &str) {
        let items = self.menu_items();
        let row = items
            .iter()
            .find(|item| item.label == label)
            .unwrap_or_else(|| panic!("menu item {label:?} not found in {items:?}"));
        self.click(MENU_ROW_SELECTORS[row.index]);
    }

    fn assert_menu_closed(&mut self) {
        assert!(
            self.visual.debug_bounds("menu-surface").is_none(),
            "expected context menu to be closed"
        );
    }

    fn has_focus_ring_on(&mut self, selector: &str) -> bool {
        let rect = self.bounds(selector);
        let outer = rect.dilate(px(8.));
        self.visual.update(|window, cx| {
            let color = yard_ui::palette(cx).border_focused;
            let scale = window.scale_factor();
            window.painted_quads().iter().any(|quad| {
                let has_border = quad.border_widths.top.as_f32() > 0.
                    || quad.border_widths.right.as_f32() > 0.
                    || quad.border_widths.bottom.as_f32() > 0.
                    || quad.border_widths.left.as_f32() > 0.;
                if quad.border_color != color || !has_border {
                    return false;
                }
                let q = quad.bounds.map(|edge| px(edge.as_f32() / scale));
                outer.contains(&q.origin)
                    && outer.contains(&q.bottom_right())
                    && rect.dilate(px(2.)).contains(&q.center())
            })
        })
    }

    fn tab_stops_inside_markdown(&mut self) -> Vec<FocusHandle> {
        let md_focus = self.md_focus();
        self.focus_before();
        let mut stops = Vec::new();
        for _ in 0..32 {
            self.key("tab");
            let current = self.focused().expect("Tab must land on a focus handle");
            if current == self.after {
                return stops;
            }
            if current != md_focus {
                stops.push(current);
            }
        }
        panic!("Tab did not reach `after` within 32 steps (stops={stops:?})");
    }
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

fn horizontal_scrollbar_thumbs(
    visual: &mut VisualTestContext,
    area: Bounds<Pixels>,
) -> Vec<Bounds<Pixels>> {
    let (quads, scale) = visual.update(|window, _| (window.painted_quads(), window.scale_factor()));
    quads
        .iter()
        .filter_map(|quad| {
            let solid = quad.background.as_solid()?;
            if solid.a <= 0.01 {
                return None;
            }
            let b = quad.bounds.map(|edge| px(edge.as_f32() / scale));
            let is_thumb = b.size.height >= px(2.)
                && b.size.height <= px(14.)
                && b.size.width >= px(10.)
                && b.size.width < area.size.width - px(24.)
                && b.origin.y >= area.bottom() - px(24.)
                && b.bottom() <= area.bottom() + px(1.)
                && b.left() >= area.left() - px(1.)
                && b.right() <= area.right() + px(1.);
            is_thumb.then_some(b)
        })
        .collect()
}

// =========================================================================
// Finding 5: Tight list items with nested code block or heading keep order
// =========================================================================

#[gpui::test]
fn tight_list_item_with_nested_code_preserves_order(cx: &mut TestAppContext) {
    let source = "- before\n  ```\n  c\n  ```\n  after\n";
    let fixture = Fixture::open_text(cx, 480., source);
    let plain = fixture.plain_text();

    let pos_before = plain
        .find("before")
        .unwrap_or_else(|| panic!("tight list item lost `before`: plain={plain:?}"));
    let pos_code = plain
        .find('c')
        .unwrap_or_else(|| panic!("tight list item lost `c`: plain={plain:?}"));
    let pos_after = plain
        .find("after")
        .unwrap_or_else(|| panic!("tight list item lost `after`: plain={plain:?}"));
    assert!(
        pos_before < pos_code && pos_code < pos_after,
        "tight list item must keep `before`, `c`, `after` in order: plain={plain:?}"
    );

    // Visual vertical order matches document order.
    let (_harness, scene) = open_markdown_scene("dark", 480., source);
    let b_before = scene.text_bounds("before");
    let b_code = scene.text_bounds("c");
    let b_after = scene.text_bounds("after");
    assert!(
        b_before.top() < b_code.top() && b_code.top() < b_after.top(),
        "visual order must be before < c < after: before={b_before:?}, code={b_code:?}, after={b_after:?}"
    );
}

#[gpui::test]
fn tight_list_item_with_nested_heading_preserves_order(cx: &mut TestAppContext) {
    let source = "- before\n  # mid_heading\n  after\n";
    let fixture = Fixture::open_text(cx, 480., source);
    let plain = fixture.plain_text();

    let pos_before = plain
        .find("before")
        .unwrap_or_else(|| panic!("tight list item lost `before`: plain={plain:?}"));
    let pos_heading = plain
        .find("mid_heading")
        .unwrap_or_else(|| panic!("tight list item lost `mid_heading`: plain={plain:?}"));
    let pos_after = plain
        .find("after")
        .unwrap_or_else(|| panic!("tight list item lost `after`: plain={plain:?}"));
    assert!(
        pos_before < pos_heading && pos_heading < pos_after,
        "tight list item must keep `before`, `mid_heading`, `after` in order: plain={plain:?}"
    );

    // Visual vertical order matches document order.
    let (_harness, scene) = open_markdown_scene("dark", 480., source);
    let b_before = scene.text_bounds("before");
    let b_heading = scene.text_bounds("mid_heading");
    let b_after = scene.text_bounds("after");
    assert!(
        b_before.top() < b_heading.top() && b_heading.top() < b_after.top(),
        "visual order must be before < mid_heading < after: before={b_before:?}, heading={b_heading:?}, after={b_after:?}"
    );
}

// =========================================================================
// Finding 6: Task checkboxes are not tab stops and not focusable
// =========================================================================

#[gpui::test]
fn task_checkboxes_are_not_tab_stops_and_not_focusable(cx: &mut TestAppContext) {
    let source = "- [x] Done task\n- [ ] Open task";
    let mut fixture = Fixture::open_text(cx, 480., source);

    // Tab traversal must skip both task checkboxes completely (0 inner stops).
    let inner_stops = fixture.tab_stops_inside_markdown();
    assert!(
        inner_stops.is_empty(),
        "task list checkboxes must not be tab stops, but Tab visited {} inner stop(s)",
        inner_stops.len()
    );

    // Clicking either task checkbox must not focus a separate checkbox handle.
    let md_focus = fixture.md_focus();
    fixture.click("markdown-task-0");
    assert_eq!(
        fixture.focused(),
        Some(md_focus.clone()),
        "clicking checked task checkbox must not focus a checkbox control"
    );
    fixture.click("markdown-task-1");
    assert_eq!(
        fixture.focused(),
        Some(md_focus),
        "clicking unchecked task checkbox must not focus a checkbox control"
    );
}

// =========================================================================
// Finding 7: Copy button (tab stop, Enter & Space, focus ring, keeps selection)
// =========================================================================

#[gpui::test]
fn code_copy_button_tab_enter_and_space_copy(cx: &mut TestAppContext) {
    let source = "```rust\nlet x = 42;\n```";
    let mut fixture = Fixture::open_text(cx, 480., source);
    fixture.move_mouse(point(px(2.), px(2.)));

    // Tab from `before` reaches the code block's copy button (1 inner tab stop).
    fixture.focus_before();
    let md_focus = fixture.md_focus();
    fixture.key("tab");
    if fixture.focused() == Some(md_focus) {
        fixture.key("tab");
    }
    assert!(
        fixture.maybe_bounds("markdown-code-copy-0").is_some(),
        "Tab must focus code block 0's copy button and reveal it"
    );

    // Enter copies the code.
    fixture.write_clipboard("before-enter");
    fixture.key("enter");
    assert_eq!(
        fixture.clipboard().as_deref(),
        Some("let x = 42;"),
        "Enter on focused copy button must copy the code"
    );

    // Space also copies the code.
    fixture.write_clipboard("before-space");
    fixture.key("space");
    assert_eq!(
        fixture.clipboard().as_deref(),
        Some("let x = 42;"),
        "Space on focused copy button must copy the code"
    );

    // Next Tab exits to `after`.
    fixture.key("tab");
    assert_eq!(fixture.focused(), Some(fixture.after.clone()));
}

#[gpui::test]
fn code_copy_button_keyboard_focus_ring(cx: &mut TestAppContext) {
    let source = "```rust\nlet x = 42;\n```";
    let mut fixture = Fixture::open_text(cx, 480., source);
    fixture.move_mouse(point(px(2.), px(2.)));

    fixture.focus_before();
    let md_focus = fixture.md_focus();
    fixture.key("tab");
    if fixture.focused() == Some(md_focus) {
        fixture.key("tab");
    }
    assert!(
        fixture.maybe_bounds("markdown-code-copy-0").is_some(),
        "Tab must focus code block 0's copy button and reveal it"
    );
    assert!(
        fixture.has_focus_ring_on("markdown-code-copy-0"),
        "keyboard-focused copy button must draw the border_focused focus ring"
    );
}

#[gpui::test]
fn code_copy_button_click_keeps_existing_selection(cx: &mut TestAppContext) {
    let source = "Paragraph alpha beta.\n\n```rust\nlet kept = 7;\n```";
    let mut fixture = Fixture::open_text(cx, 480., source);

    // Select "Paragraph" in block 0.
    let b0 = fixture.bounds("markdown-block-0");
    fixture.double_click_at(point(b0.left() + px(16.), b0.center().y));
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("Paragraph"),
        "setup: double-click must select `Paragraph`"
    );

    // Hover the code block and click its copy button.
    let code0 = fixture.bounds("markdown-code-0");
    fixture.move_mouse(code0.center());
    fixture.click("markdown-code-copy-0");
    assert_eq!(
        fixture.clipboard().as_deref(),
        Some("let kept = 7;"),
        "clicking copy button must copy the code block"
    );

    // The existing selection in paragraph 0 must still be intact.
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("Paragraph"),
        "clicking the code copy button must preserve the existing selection"
    );
}

// =========================================================================
// Finding 8: Links (multi-span, multi-line, linked image, focus ring, raw HTML)
// =========================================================================

#[gpui::test]
fn multi_span_and_multiline_links_are_one_link_and_one_tab_stop(cx: &mut TestAppContext) {
    for (name, source, expected_url) in [
        (
            "styled_link",
            "[Click **here** now](https://example.com)",
            "https://example.com",
        ),
        (
            "multiline_link",
            "[line 1\nline 2](https://example.com/lines)",
            "https://example.com/lines",
        ),
    ] {
        let mut app = cx.new_app();
        let opened: StringLog = Rc::default();
        let opened_cb = opened.clone();
        let owned = source.to_owned();
        let mut fixture = Fixture::open(&mut app, 480., move |window, cx| {
            let opened = opened_cb.clone();
            Markdown::new(owned.as_str(), window, cx)
                .label(name)
                .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
        });

        assert!(
            fixture.maybe_bounds("markdown-link-1").is_none(),
            "{name}: must not split into multiple link targets (markdown-link-1 exists)"
        );

        let stops = fixture.tab_stops_inside_markdown();
        assert_eq!(
            stops.len(),
            1,
            "{name}: must be exactly 1 tab stop inside Markdown, got {}",
            stops.len()
        );

        // Tab to the single stop and press Enter to open.
        fixture.focus_before();
        let md_focus = fixture.md_focus();
        fixture.key("tab");
        if fixture.focused() == Some(md_focus) {
            fixture.key("tab");
        }
        fixture.key("enter");
        assert_eq!(
            &*opened.borrow(),
            &[expected_url],
            "{name}: Enter opens link"
        );

        // Clicking near start and near end of the block both activate the same URL.
        opened.borrow_mut().clear();
        let b0 = fixture.bounds("markdown-block-0");
        fixture.click_at(point(b0.left() + px(6.), b0.center().y));
        fixture.click_at(point(b0.left() + px(96.), b0.center().y));
        assert_eq!(
            &*opened.borrow(),
            &[expected_url, expected_url],
            "{name}: clicking across all spans of the link must open {expected_url}"
        );
    }
}

#[gpui::test]
fn linked_image_keeps_page_url_for_whole_link(cx: &mut TestAppContext) {
    let source = "[![alt](img.png) tail](https://example.com/page)";
    let opened: StringLog = Rc::default();
    let opened_cb = opened.clone();
    let mut fixture = Fixture::open(cx, 480., move |window, cx| {
        let opened = opened_cb.clone();
        Markdown::new(source, window, cx)
            .label("Linked image")
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });

    assert_eq!(fixture.plain_text(), "alt tail");
    assert_eq!(
        fixture.tab_stops_inside_markdown().len(),
        1,
        "linked image must be a single tab stop"
    );

    // `alt` spans ~0..25px, ` tail` spans ~25..67px in NoopTextSystem.
    let b0 = fixture.bounds("markdown-block-0");
    fixture.click_at(point(b0.left() + px(10.), b0.center().y));
    fixture.click_at(point(b0.left() + px(48.), b0.center().y));
    assert_eq!(
        &*opened.borrow(),
        &["https://example.com/page", "https://example.com/page"],
        "both image alt text and trailing text must open the enclosing page URL, never img.png"
    );
}

#[gpui::test]
fn keyboard_focused_link_draws_focus_ring(cx: &mut TestAppContext) {
    let mut fixture =
        Fixture::open_text(cx, 480., "Visit [Example](https://example.com/ring) now.");

    fixture.focus_before();
    let md_focus = fixture.md_focus();
    fixture.key("tab");
    if fixture.focused() == Some(md_focus) {
        fixture.key("tab");
    }
    let link_focus = fixture.focused().expect("link must receive keyboard focus");
    assert_ne!(link_focus, fixture.before);
    assert_ne!(link_focus, fixture.after);
    assert!(
        fixture.has_focus_ring_on("markdown-link-0"),
        "keyboard-focused Markdown link must draw a border_focused focus ring"
    );
}

#[gpui::test]
fn urls_inside_raw_html_and_comments_are_not_links(cx: &mut TestAppContext) {
    let source = "Before <a href=\"https://example.com/html\">label</a> and <a href=\"https://x.y\">x</a> and <!-- https://example.com/comment --> and <!-- https://x.y --> after.\n\n<div>https://example.com/block</div>";
    let opened: StringLog = Rc::default();
    let opened_cb = opened.clone();
    let mut fixture = Fixture::open(cx, 640., move |window, cx| {
        let opened = opened_cb.clone();
        Markdown::new(source, window, cx)
            .label("Raw HTML URLs")
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });

    assert!(
        fixture.maybe_bounds("markdown-link-0").is_none(),
        "URLs inside raw HTML attributes, comments, or HTML blocks must not become links"
    );
    assert!(
        fixture.tab_stops_inside_markdown().is_empty(),
        "raw HTML URLs must create no link tab stops"
    );
    let plain = fixture.plain_text();
    for literal in [
        "<a href=\"https://example.com/html\">",
        "<a href=\"https://x.y\">",
        "<!-- https://example.com/comment -->",
        "<!-- https://x.y -->",
        "<div>https://example.com/block</div>",
    ] {
        assert!(
            plain.contains(literal),
            "raw HTML literal `{literal}` must stay visible in plain_text: {plain:?}"
        );
    }
}

// =========================================================================
// Finding 9 + Codex code copy: Copy separators and verbatim code copy
// =========================================================================

#[gpui::test]
fn copy_separators_around_breaks_html_loose_lists_and_blank_code_lines(cx: &mut TestAppContext) {
    let cases = [
        ("break_between_blocks", "A\n\n---\n\nB", "A\n\nB"),
        ("leading_break", "---\n\nA", "A"),
        ("trailing_break", "A\n\n---", "A"),
        (
            "html_block_followed",
            "<div>x</div>\n\nNext",
            "<div>x</div>\n\nNext",
        ),
        (
            "html_block_preceded",
            "Before\n\n<div>x</div>",
            "Before\n\n<div>x</div>",
        ),
        (
            "loose_list_paragraphs_and_items",
            "- first para\n\n  second para\n\n- next item\n",
            "first para\n\nsecond para\nnext item",
        ),
        ("code_blank_last_line_lf", "```\nline1\n\n```", "line1\n"),
        (
            "code_blank_last_line_crlf",
            "```\r\nline1\r\n\r\n```",
            "line1\n",
        ),
    ];

    for (name, source, expected) in cases {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open_text(&mut app, 480., source);
        assert_eq!(
            fixture.plain_text(),
            expected,
            "{name}: plain_text() mismatch"
        );
        fixture.focus_markdown();
        fixture.shortcut("a");
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some(expected),
            "{name}: Select All + Copy mismatch"
        );
    }
}

#[gpui::test]
fn copy_code_preserves_unicode_line_separators_and_handles_crlf(cx: &mut TestAppContext) {
    // U+2028 (LINE SEPARATOR), U+2029 (PARAGRAPH SEPARATOR), and U+0085 (NEL)
    // inside code must NOT be turned into `\n`; CRLF line endings separate code lines with `\n`.
    let source = "```\r\na\u{2028}b\u{2029}c\u{0085}d\r\nsecond\r\n\r\n```";
    let expected = "a\u{2028}b\u{2029}c\u{0085}d\nsecond\n";
    let mut fixture = Fixture::open_text(cx, 480., source);

    assert_eq!(
        fixture.plain_text(),
        expected,
        "plain_text() must preserve U+2028/U+2029/U+0085 verbatim and keep blank last line with CRLF"
    );

    // 1. Select All + Copy.
    fixture.focus_markdown();
    fixture.shortcut("a");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some(expected),
        "Select All + Copy must preserve code verbatim"
    );

    // 2. Copy button click.
    let code0 = fixture.bounds("markdown-code-0");
    fixture.move_mouse(code0.center());
    fixture.write_clipboard("stale");
    fixture.click("markdown-code-copy-0");
    assert_eq!(
        fixture.clipboard().as_deref(),
        Some(expected),
        "Copy button must copy code verbatim"
    );

    // 3. Context menu Copy Code.
    fixture.write_clipboard("stale");
    fixture.right_click_at(code0.center());
    fixture.click_menu_item("Copy Code");
    assert_eq!(
        fixture.clipboard().as_deref(),
        Some(expected),
        "Copy Code menu item must copy code verbatim"
    );
}

// =========================================================================
// Finding 10: Context menu scoping, empty code disabled, focus restoration
// =========================================================================

#[gpui::test]
fn context_menu_copy_code_appears_only_on_code_or_focused_copy_button(cx: &mut TestAppContext) {
    let source =
        "Paragraph with [a link](https://example.com).\n\n> ```rust\n> let x = 1;\n> ```\n\n---";
    let mut fixture = Fixture::open_text(cx, 520., source);

    let code = fixture.bounds("markdown-code-0");
    let quote = fixture.bounds("markdown-quote-0");
    let br = fixture.bounds("markdown-break-0");
    let para = fixture.bounds("markdown-block-0");

    // 1. Right-click directly on the code block -> Copy Code present and enabled.
    fixture.right_click_at(code.center());
    let on_code = fixture.menu_items();
    assert!(
        on_code
            .iter()
            .any(|item| item.label == "Copy Code" && item.enabled),
        "right-click on code block must offer enabled Copy Code: {on_code:?}"
    );
    fixture.key("escape");
    fixture.assert_menu_closed();

    // 2. Right-click on the thematic break below the code block -> NO Copy Code.
    fixture.right_click_at(br.center());
    let on_break = fixture.menu_items();
    assert!(
        !on_break.iter().any(|item| item.label == "Copy Code"),
        "right-click on thematic break next to a code block must NOT offer Copy Code: {on_break:?}"
    );
    fixture.key("escape");
    fixture.assert_menu_closed();

    // 3. Right-click on the blockquote left margin beside the code block -> NO Copy Code.
    assert!(
        code.left() > quote.left() + px(6.),
        "setup: blockquote left padding must leave a margin left of the code block: quote={quote:?}, code={code:?}"
    );
    fixture.right_click_at(point(quote.left() + px(4.), code.center().y));
    let on_margin = fixture.menu_items();
    assert!(
        !on_margin.iter().any(|item| item.label == "Copy Code"),
        "right-click on margin beside a code block must NOT offer Copy Code: {on_margin:?}"
    );
    fixture.key("escape");
    fixture.assert_menu_closed();

    // 4. Right-click on the paragraph above -> NO Copy Code.
    fixture.right_click_at(point(para.left() + px(8.), para.center().y));
    let on_para = fixture.menu_items();
    assert!(
        !on_para.iter().any(|item| item.label == "Copy Code"),
        "right-click on paragraph must NOT offer Copy Code: {on_para:?}"
    );
    fixture.key("escape");
    fixture.assert_menu_closed();

    // 5. Keyboard Shift+F10 while the copy button has focus -> Copy Code present and enabled.
    fixture.focus_before();
    let md_focus = fixture.md_focus();
    fixture.key("tab");
    if fixture.focused() == Some(md_focus) {
        fixture.key("tab");
    }
    // Currently on link 0 -> Shift+F10 must NOT offer Copy Code.
    fixture.key("shift-f10");
    let on_link_kbd = fixture.menu_items();
    assert!(
        !on_link_kbd.iter().any(|item| item.label == "Copy Code"),
        "Shift+F10 on a focused link must NOT offer Copy Code: {on_link_kbd:?}"
    );
    fixture.key("escape");
    fixture.assert_menu_closed();

    // Tab to copy button 0 -> Shift+F10 MUST offer enabled Copy Code.
    let mut on_copy_btn = false;
    for _ in 0..4 {
        fixture.key("tab");
        if fixture.maybe_bounds("markdown-code-copy-0").is_some() {
            on_copy_btn = true;
            break;
        }
    }
    assert!(on_copy_btn, "setup: Tab must reach copy button 0");
    fixture.key("shift-f10");
    let on_btn_kbd = fixture.menu_items();
    assert!(
        on_btn_kbd
            .iter()
            .any(|item| item.label == "Copy Code" && item.enabled),
        "Shift+F10 while copy button has focus must offer enabled Copy Code: {on_btn_kbd:?}"
    );
    fixture.key("escape");
    fixture.assert_menu_closed();
}

#[gpui::test]
fn context_menu_copy_code_is_disabled_for_empty_code_block(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open_text(cx, 480., "```rust\n```");
    let code = fixture.bounds("markdown-code-0");

    // 1. Pointer right-click on empty code block: Copy Code present and disabled.
    fixture.right_click_at(code.center());
    let ptr_items = fixture.menu_items();
    let ptr_copy_code = ptr_items
        .iter()
        .find(|item| item.label == "Copy Code")
        .unwrap_or_else(|| panic!("empty code block must show Copy Code item: {ptr_items:?}"));
    assert!(
        !ptr_copy_code.enabled,
        "Copy Code must be disabled for an empty code block (pointer): {ptr_items:?}"
    );
    fixture.key("escape");
    fixture.assert_menu_closed();

    // 2. Keyboard Shift+F10 while the empty code block's copy button has focus: Copy Code disabled.
    fixture.focus_before();
    let md_focus = fixture.md_focus();
    fixture.key("tab");
    if fixture.focused() == Some(md_focus) {
        fixture.key("tab");
    }
    assert!(
        fixture.maybe_bounds("markdown-code-copy-0").is_some(),
        "setup: Tab must focus empty code block's copy button"
    );
    fixture.key("shift-f10");
    let kbd_items = fixture.menu_items();
    let kbd_copy_code = kbd_items
        .iter()
        .find(|item| item.label == "Copy Code")
        .unwrap_or_else(|| {
            panic!("Shift+F10 on empty code copy button must show Copy Code: {kbd_items:?}")
        });
    assert!(
        !kbd_copy_code.enabled,
        "Copy Code must be disabled for an empty code block (keyboard): {kbd_items:?}"
    );
    fixture.key("escape");
    fixture.assert_menu_closed();
}

#[gpui::test]
fn context_menu_returns_focus_to_previous_element_on_close(cx: &mut TestAppContext) {
    let source = "Visit [Guide](https://example.com/guide).\n\n```rust\nlet x = 1;\n```";
    let mut fixture = Fixture::open_text(cx, 480., source);
    let md_focus = fixture.md_focus();

    // 1. Focus on Markdown root -> Shift+F10 -> Escape returns focus to Markdown root.
    fixture.focus_markdown();
    fixture.key("shift-f10");
    let _ = fixture.menu_items();
    fixture.key("escape");
    fixture.assert_menu_closed();
    assert_eq!(
        fixture.focused(),
        Some(md_focus.clone()),
        "closing context menu from Markdown root must return focus to Markdown"
    );

    // 2. Focus on link -> Shift+F10 -> Escape AND Copy Link both return focus to that link.
    fixture.focus_before();
    fixture.key("tab");
    if fixture.focused() == Some(md_focus.clone()) {
        fixture.key("tab");
    }
    let link_focus = fixture.focused().expect("link focus handle");
    assert_ne!(link_focus, md_focus);

    fixture.key("shift-f10");
    let _ = fixture.menu_items();
    fixture.key("escape");
    fixture.assert_menu_closed();
    assert_eq!(
        fixture.focused(),
        Some(link_focus.clone()),
        "Escape on context menu opened from a focused link must return focus to that link"
    );

    fixture.key("shift-f10");
    fixture.click_menu_item("Copy Link");
    fixture.assert_menu_closed();
    assert_eq!(
        fixture.focused(),
        Some(link_focus.clone()),
        "activating Copy Link must return focus to that link"
    );

    // 3. Focus on copy button -> Shift+F10 -> Escape AND Copy Code both return focus to copy button.
    fixture.key("tab");
    assert!(
        fixture.maybe_bounds("markdown-code-copy-0").is_some(),
        "setup: Tab from link must focus copy button"
    );
    let copy_focus = fixture.focused().expect("copy button focus handle");
    assert_ne!(copy_focus, md_focus);
    assert_ne!(copy_focus, link_focus);

    fixture.key("shift-f10");
    let _ = fixture.menu_items();
    fixture.key("escape");
    fixture.assert_menu_closed();
    assert_eq!(
        fixture.focused(),
        Some(copy_focus.clone()),
        "Escape on context menu opened from a focused copy button must return focus to it"
    );

    fixture.key("shift-f10");
    fixture.click_menu_item("Copy Code");
    fixture.assert_menu_closed();
    assert_eq!(
        fixture.focused(),
        Some(copy_focus),
        "activating Copy Code must return focus to the copy button"
    );

    // 4. Focus outside the view -> right-click Markdown -> Escape AND Select All return focus to
    //    Markdown, not back to the unrelated outside element.
    fixture.click("md-outside");
    assert_eq!(
        fixture.focused(),
        Some(fixture.outside.clone()),
        "setup: clicking outside element must move focus outside Markdown"
    );
    let b0 = fixture.bounds("markdown-block-0");
    fixture.right_click_at(point(b0.left() + px(8.), b0.center().y));
    let _ = fixture.menu_items();
    fixture.key("escape");
    fixture.assert_menu_closed();
    assert_eq!(
        fixture.focused(),
        Some(md_focus.clone()),
        "closing a right-click context menu opened while focus was outside must return focus to Markdown, not the outside element"
    );

    fixture.click("md-outside");
    assert_eq!(fixture.focused(), Some(fixture.outside.clone()));
    fixture.right_click_at(point(b0.left() + px(8.), b0.center().y));
    fixture.click_menu_item("Select All");
    fixture.assert_menu_closed();
    assert_eq!(
        fixture.focused(),
        Some(md_focus),
        "activating Select All from a right-click while focus was outside must leave focus on Markdown"
    );
    assert!(
        fixture
            .copy_selected()
            .is_some_and(|text| text.contains("Visit Guide.")),
        "Select All from outside-focus right-click must select Markdown's text"
    );
}

// =========================================================================
// Finding 11: Escape with no selection propagates to parent
// =========================================================================

#[gpui::test]
fn escape_with_no_selection_propagates_to_parent(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open_text(cx, 480., "Some paragraph text.");
    fixture.focus_markdown();

    // 1. With no selection on a fresh focused view, Escape propagates to parent.
    assert_eq!(fixture.parent_escapes.get(), 0);
    fixture.key("escape");
    assert_eq!(
        fixture.parent_escapes.get(),
        1,
        "Escape with no selection must propagate to parent handler"
    );

    // 2. With an active selection, first Escape clears selection and does NOT propagate.
    fixture.shortcut("a");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("Some paragraph text.")
    );
    fixture.key("escape");
    assert_eq!(fixture.copy_selected(), None);
    assert_eq!(
        fixture.parent_escapes.get(),
        1,
        "Escape that clears a selection must NOT propagate to parent"
    );

    // 3. Second Escape (now with no selection) propagates to parent.
    fixture.key("escape");
    assert_eq!(
        fixture.parent_escapes.get(),
        2,
        "Escape after selection is cleared must propagate to parent"
    );
}

// =========================================================================
// Finding 12: Keyboard selection across block separators and all offsets
// =========================================================================

#[gpui::test]
fn keyboard_selection_shift_right_then_shift_down_extends_into_next_block(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open_text(cx, 480., "Alpha\n\nBeta");
    let b0 = fixture.bounds("markdown-block-0");
    let b1 = fixture.bounds("markdown-block-1");

    fixture.click_at(point(b0.right() - px(1.), b0.center().y));
    fixture.key("shift-right");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("\n"),
        "setup: shift-right from end of block 0 puts cursor inside `\\n\\n` separator"
    );

    fixture.key("shift-down");
    let after_down = fixture
        .copy_selected()
        .expect("shift-down from separator must keep selection");
    assert!(
        after_down.starts_with("\n\n") && after_down.len() > 2,
        "shift-right then shift-down from end of paragraph must extend into `Beta`, got {after_down:?}"
    );

    // Symmetric: from start of Beta, shift-left (into `\n\n`) then shift-up extends into Alpha.
    fixture.click_at(point(b1.left() + px(1.), b1.center().y));
    fixture.key("shift-left");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("\n"),
        "setup: shift-left from start of block 1 puts cursor inside `\\n\\n` separator"
    );

    fixture.key("shift-up");
    let after_up = fixture
        .copy_selected()
        .expect("shift-up from separator must keep selection");
    assert!(
        after_up != "\n" && after_up.contains("\n\n"),
        "shift-left then shift-up from start of block 1 must cross back out of separator, got {after_up:?}"
    );
}

#[gpui::test]
fn keyboard_selection_shift_down_from_separator_stops_in_the_next_block(cx: &mut TestAppContext) {
    // A third block makes a second downward step visible even on macOS, where
    // moving down on the last row otherwise selects to the end of the text.
    for (source, expected) in [
        ("Alpha\n\nAlpha\n\nGamma", "\n\nAlpha"),
        // Even if the previous row is narrower than half the first glyph,
        // enter the next block by at least one complete grapheme.
        ("i\n\n# W\u{301}\n\nGamma", "\n\nW\u{301}"),
    ] {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open_text(&mut app, 480., source);
        let first = fixture.bounds("markdown-block-0");
        fixture.click_at(point(first.right() - px(1.), first.center().y));
        fixture.key("shift-right");
        assert_eq!(fixture.copy_selected().as_deref(), Some("\n"));
        fixture.key("shift-down");
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some(expected),
            "{source:?}"
        );
    }
}

#[gpui::test]
fn keyboard_selection_row_word_and_document_moves_work_from_every_offset(cx: &mut TestAppContext) {
    // 1. ROW_START, ROW_END, WORD_LEFT, WORD_RIGHT, TEXT_START, TEXT_END work from EVERY offset
    //    including offset 6 strictly inside the `\n\n` separator of `"aa bb\n\ncc dd"`.
    {
        let mut app = cx.new_app();
        let source = "aa bb\n\ncc dd";
        let mut fixture = Fixture::open_text(&mut app, 480., source);
        let b0 = fixture.bounds("markdown-block-0");
        let b1 = fixture.bounds("markdown-block-1");
        let start_pt = point(b0.left() + px(1.), b0.center().y);
        let end_pt = point(b1.right() - px(1.), b1.center().y);
        let len = source.len();
        assert_eq!(fixture.plain_text(), source);

        let position_from_start = |f: &mut Fixture, offset: usize| {
            f.click_at(start_pt);
            for _ in 0..offset {
                f.key("shift-right");
            }
            let expected = (offset > 0).then(|| source[..offset].to_owned());
            assert_eq!(
                f.copy_selected(),
                expected,
                "setup: failed to place cursor at offset {offset} from start"
            );
        };

        let position_from_end = |f: &mut Fixture, offset: usize| {
            f.click_at(end_pt);
            for _ in 0..(len - offset) {
                f.key("shift-left");
            }
            let expected = (offset < len).then(|| source[offset..].to_owned());
            assert_eq!(
                f.copy_selected(),
                expected,
                "setup: failed to place cursor at offset {offset} from end"
            );
        };

        for offset in 0..=len {
            // Document start: from anchor at end, cursor at `offset`, TEXT_START extends to 0..len on all OSes.
            position_from_end(&mut fixture, offset);
            fixture.key(TEXT_START);
            assert_eq!(
                fixture.copy_selected().as_deref(),
                Some(source),
                "TEXT_START from offset {offset} must extend cursor to 0"
            );

            // Document end: from anchor at 0, cursor at `offset`, TEXT_END extends to 0..len on all OSes.
            position_from_start(&mut fixture, offset);
            fixture.key(TEXT_END);
            assert_eq!(
                fixture.copy_selected().as_deref(),
                Some(source),
                "TEXT_END from offset {offset} must extend cursor to end of document"
            );

            // Word left: from offset > 0, strictly decreases cursor offset.
            if offset > 0 {
                position_from_start(&mut fixture, offset);
                fixture.key(WORD_LEFT);
                let after = fixture.copy_selected().unwrap_or_default();
                assert!(
                    after.len() < offset,
                    "WORD_LEFT from offset {offset} must move cursor left (got {after:?})"
                );
            }

            // Word right: from offset < len, strictly increases cursor offset.
            if offset < len {
                position_from_start(&mut fixture, offset);
                fixture.key(WORD_RIGHT);
                let after = fixture.copy_selected().unwrap_or_default();
                assert!(
                    after.len() > offset,
                    "WORD_RIGHT from offset {offset} must move cursor right (got {after:?})"
                );
            }

            // ROW_START: inside block 0 (0..=5) moves to 0; inside block 1 (7..=12) moves to 7;
            // inside separator (6) must not stall at 6!
            position_from_start(&mut fixture, offset);
            fixture.key(ROW_START);
            let after_home = fixture.copy_selected().unwrap_or_default();
            if offset <= 5 {
                assert_eq!(
                    after_home, "",
                    "ROW_START from offset {offset} in block 0 must reach 0"
                );
            } else if offset == 6 {
                assert_ne!(
                    after_home,
                    &source[..6],
                    "ROW_START from separator offset 6 must not stall"
                );
            } else {
                assert_eq!(
                    after_home,
                    &source[..7],
                    "ROW_START from offset {offset} in block 1 must reach start of block 1 (offset 7)"
                );
            }

            // ROW_END: inside block 0 (0..=5) moves to 5; inside block 1 (7..=12) moves to 12;
            // inside separator (6) must not stall at 6!
            position_from_start(&mut fixture, offset);
            fixture.key(ROW_END);
            let after_end = fixture.copy_selected().unwrap_or_default();
            if offset <= 5 {
                assert_eq!(
                    after_end,
                    &source[..5],
                    "ROW_END from offset {offset} in block 0 must reach end of block 0 (offset 5)"
                );
            } else if offset == 6 {
                assert!(
                    after_end.len() > 6 && after_end.starts_with(&source[..6]),
                    "ROW_END from separator offset 6 must move forward (len > 6), never backward or stall; got {after_end:?}"
                );
            } else {
                assert_eq!(
                    after_end, source,
                    "ROW_END from offset {offset} in block 1 must reach end of block 1 (offset 12)"
                );
            }
        }
    }

    // 2. Horizontal motion clears preferred_x before a subsequent vertical motion.
    {
        let mut app = cx.new_app();
        let mut fixture = Fixture::open_text(&mut app, 480., "mmmmmm\n\nx\n\nmmmmmm");
        let b0 = fixture.bounds("markdown-block-0");
        // Click end of block 0 (col 6), shift-down sets preferred_x to col 6 and lands at end of "x" (col 1).
        fixture.click_at(point(b0.right() - px(1.), b0.center().y));
        fixture.key("shift-down");
        assert_eq!(fixture.copy_selected().as_deref(), Some("\n\nx"));
        // Shift-left moves to start of "x" (col 0) and must clear preferred_x.
        fixture.key("shift-left");
        assert_eq!(fixture.copy_selected().as_deref(), Some("\n\n"));
        // Shift-down into block 2 should land at col 0 (NOT snap back to col 6!).
        fixture.key("shift-down");
        let after = fixture.copy_selected().unwrap_or_default();
        assert_eq!(
            after, "\n\nx\n\n",
            "horizontal motion must clear preferred_x before subsequent shift-down, got {after:?}"
        );
    }
}

// =========================================================================
// Finding 13: Drawing (horizontal scrollbars, 1px table lines, column width,
//             multi-digit ordered markers)
// =========================================================================

#[gpui::test]
fn drawing_wide_code_blocks_and_tables_show_horizontal_scrollbars(cx: &mut TestAppContext) {
    let long_code =
        "let wide_code_line_for_scrollbar = [100, 200, 300, 400, 500, 600, 700, 800, 900, 1000];";
    let source = format!(
        "```rust\n{long_code}\n```\n\n\
         ```rust\nlet short = 1;\n```\n\n\
         | ColOne | ColTwo | ColThree | ColFour | ColFive | ColSix | ColSeven | ColEight |\n\
         | --- | --- | --- | --- | --- | --- | --- | --- |\n\
         | v1 | v2 | v3 | v4 | v5 | v6 | v7 | v8 |\n\n\
         | A | B |\n\
         | --- | --- |\n\
         | 1 | 2 |"
    );
    let mut fixture = Fixture::open_text(cx, 260., &source);
    // Reduce motion settles scrollbar visibility in a single frame (as in scroll_axes.rs).
    fixture.visual.update(|window, cx| {
        cx.set_reduce_motion(true);
        window.refresh();
        window.draw(cx).clear(cx);
    });

    let wide_code = fixture.bounds("markdown-code-0");
    let fit_code = fixture.bounds("markdown-code-1");
    let wide_table = fixture.bounds("markdown-table-0");
    let fit_table = fixture.bounds("markdown-table-1");

    let wide_code_thumbs = horizontal_scrollbar_thumbs(&mut fixture.visual, wide_code);
    assert!(
        !wide_code_thumbs.is_empty(),
        "wide code block must paint YARD's horizontal scrollbar thumb inside {wide_code:?}"
    );
    let fit_code_thumbs = horizontal_scrollbar_thumbs(&mut fixture.visual, fit_code);
    assert!(
        fit_code_thumbs.is_empty(),
        "fitting code block must not paint a horizontal scrollbar thumb: {fit_code_thumbs:?}"
    );

    let wide_table_thumbs = horizontal_scrollbar_thumbs(&mut fixture.visual, wide_table);
    assert!(
        !wide_table_thumbs.is_empty(),
        "wide table must paint YARD's horizontal scrollbar thumb inside {wide_table:?}"
    );
    let fit_table_thumbs = horizontal_scrollbar_thumbs(&mut fixture.visual, fit_table);
    assert!(
        fit_table_thumbs.is_empty(),
        "fitting table must not paint a horizontal scrollbar thumb: {fit_table_thumbs:?}"
    );

    // Scrolling the wide code block moves its horizontal scrollbar thumb to the right.
    let thumb_before = wide_code_thumbs[0];
    fixture.scroll_at(wide_code.center(), -160., 0.);
    fixture.visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let thumbs_after = horizontal_scrollbar_thumbs(&mut fixture.visual, wide_code);
    assert!(
        thumbs_after
            .iter()
            .any(|thumb| thumb.left() > thumb_before.left() + px(2.)),
        "scrolling wide code block must advance its horizontal scrollbar thumb: before={thumb_before:?}, after={thumbs_after:?}"
    );
}

#[gpui::test]
fn drawing_table_has_single_1px_interior_lines(cx: &mut TestAppContext) {
    let source = "| A | B |\n| --- | --- |\n| 1 | 2 |";
    let mut fixture = Fixture::open_text(cx, 480., source);

    let c00 = fixture.bounds("markdown-cell-0-0");
    let c01 = fixture.bounds("markdown-cell-0-1");
    let c10 = fixture.bounds("markdown-cell-1-0");

    let (quads, scale) = fixture
        .visual
        .update(|window, _| (window.painted_quads(), window.scale_factor()));

    let clip_rect = |a: Bounds<Pixels>, b: Bounds<Pixels>| -> Option<Bounds<Pixels>> {
        let left = a.left().max(b.left());
        let top = a.top().max(b.top());
        let right = a.right().min(b.right());
        let bottom = a.bottom().min(b.bottom());
        (right > left && bottom > top)
            .then(|| Bounds::from_corners(point(left, top), point(right, bottom)))
    };
    let overlaps = |a0: Pixels, a1: Pixels, b0: Pixels, b1: Pixels| a0 < b1 && b0 < a1;

    // Count visible vertical border/divider strokes crossing y_mid along the seam between c00 and c01.
    // Intersect with `quad.content_mask` because GPUI splits border-only quads into 4 masked strips.
    let vx_lo = c00.right() - px(2.0);
    let vx_hi = c01.left() + px(2.0);
    let vy_mid = c00.center().y;
    let mut vertical_strokes = Vec::new();
    for quad in &quads {
        let b = quad.bounds.map(|edge| px(edge.as_f32() / scale));
        let mask = quad
            .content_mask
            .bounds
            .map(|edge| px(edge.as_f32() / scale));
        if quad.border_color.a > 0.01 {
            let bl = quad.border_widths.left.as_f32() / scale;
            if bl > 0.0
                && let Some(vis) = clip_rect(
                    Bounds::from_corners(b.origin, point(b.left() + px(bl), b.bottom())),
                    mask,
                )
                && vis.top() <= vy_mid
                && vis.bottom() >= vy_mid
                && overlaps(vis.left(), vis.right(), vx_lo, vx_hi)
            {
                vertical_strokes.push(f32::from(vis.size.width));
            }
            let br = quad.border_widths.right.as_f32() / scale;
            if br > 0.0
                && let Some(vis) = clip_rect(
                    Bounds::from_corners(point(b.right() - px(br), b.top()), b.bottom_right()),
                    mask,
                )
                && vis.top() <= vy_mid
                && vis.bottom() >= vy_mid
                && overlaps(vis.left(), vis.right(), vx_lo, vx_hi)
            {
                vertical_strokes.push(f32::from(vis.size.width));
            }
        }
        if quad.background.as_solid().is_some_and(|c| c.a > 0.01)
            && let Some(vis) = clip_rect(b, mask)
            && vis.size.width > px(0.0)
            && vis.size.width <= px(2.5)
            && vis.size.height >= c00.size.height * 0.5
            && vis.top() <= vy_mid
            && vis.bottom() >= vy_mid
            && overlaps(vis.left(), vis.right(), vx_lo, vx_hi)
        {
            vertical_strokes.push(f32::from(vis.size.width));
        }
    }
    assert_eq!(
        vertical_strokes.len(),
        1,
        "expected exactly one 1 px vertical line between cells (0,0) and (0,1), found strokes={vertical_strokes:?} (c00={c00:?}, c01={c01:?})"
    );
    assert!(
        (vertical_strokes[0] - 1.0).abs() <= 0.5,
        "vertical interior table line must be 1 px wide, got {} px",
        vertical_strokes[0]
    );

    // Count visible horizontal border/divider strokes crossing x_mid along the seam between c00 and c10.
    let hy_lo = c00.bottom() - px(2.0);
    let hy_hi = c10.top() + px(2.0);
    let hx_mid = c00.center().x;
    let mut horizontal_strokes = Vec::new();
    for quad in &quads {
        let b = quad.bounds.map(|edge| px(edge.as_f32() / scale));
        let mask = quad
            .content_mask
            .bounds
            .map(|edge| px(edge.as_f32() / scale));
        if quad.border_color.a > 0.01 {
            let bt = quad.border_widths.top.as_f32() / scale;
            if bt > 0.0
                && let Some(vis) = clip_rect(
                    Bounds::from_corners(b.origin, point(b.right(), b.top() + px(bt))),
                    mask,
                )
                && vis.left() <= hx_mid
                && vis.right() >= hx_mid
                && overlaps(vis.top(), vis.bottom(), hy_lo, hy_hi)
            {
                horizontal_strokes.push(f32::from(vis.size.height));
            }
            let bb = quad.border_widths.bottom.as_f32() / scale;
            if bb > 0.0
                && let Some(vis) = clip_rect(
                    Bounds::from_corners(point(b.left(), b.bottom() - px(bb)), b.bottom_right()),
                    mask,
                )
                && vis.left() <= hx_mid
                && vis.right() >= hx_mid
                && overlaps(vis.top(), vis.bottom(), hy_lo, hy_hi)
            {
                horizontal_strokes.push(f32::from(vis.size.height));
            }
        }
        if quad.background.as_solid().is_some_and(|c| c.a > 0.01)
            && let Some(vis) = clip_rect(b, mask)
            && vis.size.height > px(0.0)
            && vis.size.height <= px(2.5)
            && vis.size.width >= c00.size.width * 0.5
            && vis.left() <= hx_mid
            && vis.right() >= hx_mid
            && overlaps(vis.top(), vis.bottom(), hy_lo, hy_hi)
        {
            horizontal_strokes.push(f32::from(vis.size.height));
        }
    }
    assert_eq!(
        horizontal_strokes.len(),
        1,
        "expected exactly one 1 px horizontal line between cells (0,0) and (1,0), found strokes={horizontal_strokes:?} (c00={c00:?}, c10={c10:?})"
    );
    assert!(
        (horizontal_strokes[0] - 1.0).abs() <= 0.5,
        "horizontal interior table line must be 1 px wide, got {} px",
        horizontal_strokes[0]
    );
}

#[gpui::test]
fn drawing_table_columns_size_to_content_up_to_bound(cx: &mut TestAppContext) {
    let source = "\
| I | MediumTitle | LongCol |
| --- | --- | --- |
| 1 | medium body | This cell holds a very long prose sentence with many words so that the column hits its bounded maximum width and wraps onto multiple visual lines instead of growing across the whole window without limit |";

    let mut fixture = Fixture::open_sized(cx, size(px(900.), px(600.)), 820., move |window, cx| {
        Markdown::new(source, window, cx).label("Column widths")
    });

    let c0_hdr = fixture.bounds("markdown-cell-0-0");
    let c1_hdr = fixture.bounds("markdown-cell-0-1");
    let c2_hdr = fixture.bounds("markdown-cell-0-2");
    let c0_body = fixture.bounds("markdown-cell-1-0");
    let c1_body = fixture.bounds("markdown-cell-1-1");
    let c2_body = fixture.bounds("markdown-cell-1-2");

    // Header and body cells in each column must align to the same width.
    assert!((c0_hdr.size.width - c0_body.size.width).abs() <= px(1.));
    assert!((c1_hdr.size.width - c1_body.size.width).abs() <= px(1.));
    assert!((c2_hdr.size.width - c2_body.size.width).abs() <= px(1.));

    // Columns follow content widths: short < medium < long-bounded.
    assert!(
        c1_hdr.size.width > c0_hdr.size.width + px(16.),
        "medium column must be wider than 1-char column: c0={c0_hdr:?}, c1={c1_hdr:?}"
    );
    assert!(
        c2_hdr.size.width > c1_hdr.size.width + px(16.),
        "long column must be wider than medium column: c1={c1_hdr:?}, c2={c2_hdr:?}"
    );

    // Long column hits a bound (well below its ~1700 px unwrapped width) and wraps vertically.
    assert!(
        c2_hdr.size.width < px(600.),
        "long column must stop at a bounded max width, got {:?}",
        c2_hdr.size.width
    );
    assert!(
        c2_body.size.height > c2_hdr.size.height * 1.4,
        "long cell past column bound must wrap onto multiple lines: hdr={c2_hdr:?}, body={c2_body:?}"
    );
}

#[gpui::test]
fn drawing_multi_digit_ordered_markers_do_not_overlap_item_text(_cx: &mut TestAppContext) {
    let source = "9. NineItem\n10. TenItem\n\nSeparator\n\n100. HundredItem";
    let (_harness, scene) = open_markdown_scene("dark", 480., source);

    for (marker, item) in [("10.", "TenItem"), ("100.", "HundredItem")] {
        let m = scene.text_bounds(marker);
        let t = scene.text_bounds(item);
        assert!(
            (m.center().y - t.center().y).abs() < px(10.),
            "ordered marker {marker:?} ({m:?}) must stay on a single horizontal row with item {item:?} ({t:?})"
        );
        assert!(
            m.right() <= t.left(),
            "ordered marker {marker:?} ({m:?}) overlaps item text {item:?} ({t:?})"
        );
    }
}

// =========================================================================
// Round 3: Inline HTML in links, shaping cache, two-view menu, keys, wheel,
//          drag-scroll after parent scroll, and document focus ring
// =========================================================================

#[derive(Clone, Debug, PartialEq)]
struct RecordedRun {
    text: String,
    font: Font,
}

#[derive(Default)]
struct FontRecorder {
    fonts: Mutex<Vec<Font>>,
    runs: Mutex<Vec<RecordedRun>>,
}

impl FontRecorder {
    fn clear(&self) {
        self.runs.lock().unwrap().clear();
    }

    fn snapshot(&self) -> Vec<RecordedRun> {
        self.runs.lock().unwrap().clone()
    }
}

impl PlatformTextSystem for FontRecorder {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        vec!["IBM Plex Sans".into(), "Lilex".into(), "Menlo".into()]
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
        let mut out = self.runs.lock().unwrap();
        for run in runs {
            let end = (offset + run.len).min(text.len());
            if end > offset && text.is_char_boundary(offset) && text.is_char_boundary(end) {
                let font = fonts
                    .get(run.font_id.0.saturating_sub(1))
                    .cloned()
                    .unwrap_or_default();
                out.push(RecordedRun {
                    text: text[offset..end].to_owned(),
                    font,
                });
            }
            offset = end;
        }
        layout
    }

    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font, size)
    }
}

fn find_recorded_run<'a>(runs: &'a [RecordedRun], needle: &str) -> &'a RecordedRun {
    runs.iter()
        .find(|run| run.text.contains(needle))
        .unwrap_or_else(|| panic!("missing shaped run containing {needle:?} in {runs:#?}"))
}

fn has_glyph_color(scene: &scene_support::SceneSnapshot, needle: &str, color: Hsla) -> bool {
    let expected = scene_support::hsla_bytes(color);
    scene.glyphs.iter().any(|glyph| {
        glyph.text.contains(needle) && scene_support::hsla_bytes(glyph.color) == expected
    })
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

#[gpui::test]
fn inline_html_inside_link_is_one_link_tab_stop_and_node_keeping_enclosing_style(
    cx: &mut TestAppContext,
) {
    // 1. `[before <b> after](https://example.com)` and `[foo <span>bar</span> baz](https://example.com)`:
    //    each is 1 link, 1 tab stop, 1 Role::Link node, and shows literal HTML text.
    for (name, source, expected_plain) in [
        (
            "link_with_b_tag",
            "[before <b> after](https://example.com)",
            "before <b> after",
        ),
        (
            "link_with_span_tags",
            "[foo <span>bar</span> baz](https://example.com)",
            "foo <span>bar</span> baz",
        ),
        (
            "link_with_html_url_attr",
            "[before <a href=\"https://other.example\">x</a> after](https://example.com)",
            "before <a href=\"https://other.example\">x</a> after",
        ),
    ] {
        let mut app = cx.new_app();
        let opened: StringLog = Rc::default();
        let opened_cb = opened.clone();
        let owned = source.to_owned();
        let mut fixture = Fixture::open(&mut app, 640., move |window, cx| {
            let opened = opened_cb.clone();
            Markdown::new(owned.as_str(), window, cx)
                .label(name)
                .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
        });
        fixture.visual.update(yard_ui::debug_enable_production_a11y);
        fixture.settle();

        assert_eq!(
            fixture.plain_text(),
            expected_plain,
            "{name}: HTML inside link must show as literal text"
        );
        assert!(
            fixture.maybe_bounds("markdown-link-0").is_some()
                && fixture.maybe_bounds("markdown-link-1").is_none(),
            "{name}: inline HTML must not split link into multiple link targets"
        );
        assert_eq!(
            fixture.tab_stops_inside_markdown().len(),
            1,
            "{name}: inline HTML inside link must produce exactly 1 tab stop"
        );

        let snap = fixture
            .visual
            .update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
        let links: Vec<(Option<&str>, Option<&str>)> = snap
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Link)
            .map(|(_, node)| (node.label(), node.url()))
            .collect();
        assert_eq!(
            links,
            vec![(Some(expected_plain), Some("https://example.com"))],
            "{name}: must publish exactly 1 Role::Link node with full literal label and link URL"
        );

        // Clicking across start, HTML tag, and end of the block opens the enclosing link URL.
        let b0 = fixture.bounds("markdown-block-0");
        fixture.click_at(point(b0.left() + px(8.), b0.center().y));
        fixture.click_at(point(b0.left() + px(70.), b0.center().y));
        fixture.click_at(point(b0.left() + px(110.), b0.center().y));
        assert_eq!(
            &*opened.borrow(),
            &[
                "https://example.com",
                "https://example.com",
                "https://example.com"
            ],
            "{name}: clicking across literal HTML inside link must activate https://example.com"
        );
    }

    // 2. Inline HTML keeps enclosing bold and italic styles, inside links and outside links,
    //    and URLs inside inline HTML are never linkified.
    {
        let recorder = Arc::new(FontRecorder::default());
        let mut app =
            TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, recorder.clone());
        let source = "\
**[before <b> after](https://example.com)**

*[foo <span>bar</span> baz](https://example.com)*

**<a href=\"https://example.com/no-bold\">x</a>** and *<span data-url=\"https://example.com/no-italic\">y</span>*";
        let mut fixture = Fixture::open_text(&mut app, 700., source);
        fixture.visual.update(yard_ui::debug_enable_production_a11y);
        fixture.settle();

        let runs = recorder.snapshot();
        assert_eq!(
            find_recorded_run(&runs, "<b>").font.weight,
            FontWeight::BOLD,
            "inline HTML `<b>` inside bold link must keep FontWeight::BOLD"
        );
        assert_eq!(
            find_recorded_run(&runs, "<span>").font.style,
            FontStyle::Italic,
            "inline HTML `<span>` inside italic link must keep FontStyle::Italic"
        );
        assert_eq!(
            find_recorded_run(&runs, "<a href=\"https://example.com/no-bold\">")
                .font
                .weight,
            FontWeight::BOLD,
            "standalone bold inline HTML must keep FontWeight::BOLD"
        );
        assert_eq!(
            find_recorded_run(&runs, "<span data-url=\"https://example.com/no-italic\">")
                .font
                .style,
            FontStyle::Italic,
            "standalone italic inline HTML must keep FontStyle::Italic"
        );

        let snap = fixture
            .visual
            .update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
        let links: Vec<(Option<&str>, Option<&str>)> = snap
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Link)
            .map(|(_, node)| (node.label(), node.url()))
            .collect();
        assert_eq!(
            links,
            vec![
                (Some("before <b> after"), Some("https://example.com")),
                (
                    Some("foo <span>bar</span> baz"),
                    Some("https://example.com")
                ),
            ],
            "styled inline HTML in links must publish 2 links total and never linkify raw HTML URLs"
        );
        assert_eq!(
            fixture.tab_stops_inside_markdown().len(),
            2,
            "only the two enclosing Markdown links may be tab stops"
        );
    }
}

struct TempSettingsFile(PathBuf);

impl TempSettingsFile {
    fn write(value: &serde_json::Value) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "yard-md-cache-{}-{}.json",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        std::fs::write(&path, value.to_string()).expect("write temp settings");
        Self(path)
    }
}

impl Drop for TempSettingsFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn open_cache_scene(
    doc: &str,
) -> (
    scene_support::SceneHarness,
    scene_support::SceneSnapshot,
    Entity<Markdown>,
) {
    let owned = doc.to_owned();
    let slot: SharedMarkdownSlot = Rc::default();
    let md_out = slot.clone();
    let mut harness =
        scene_support::SceneHarness::open("dark", size(px(640.), px(600.)), move |b, w, cx| {
            let md = slot
                .borrow_mut()
                .get_or_insert_with(|| {
                    cx.new(|cx| Markdown::new(owned.as_str(), w, cx).label("Cache"))
                })
                .clone();
            scene_support::probe_box(b, "scene-md", div().w(px(480.)).child(md)).into_any_element()
        });
    let scene = harness.draw();
    let md = md_out.borrow().clone().expect("markdown entity");
    (harness, scene, md)
}

fn write_theme_setting(
    harness: &mut scene_support::SceneHarness,
    field: &str,
    value: serde_json::Value,
) -> (yard_settings::WriteOutcome, scene_support::SceneSnapshot) {
    let field = field.to_owned();
    let task =
        harness.update_window(|_, cx| yard_settings::write_value(cx, "theme", &field, value));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    harness.update_window(|_, cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    let scene = harness.settle();
    let outcome = slot
        .borrow_mut()
        .take()
        .expect("settings write task did not complete");
    (outcome, scene)
}

#[gpui::test]
fn shaping_cache_invalidates_on_text_accent_change(_cx: &mut TestAppContext) {
    let (mut harness, scene_initial, md) =
        open_cache_scene("[link_tok](https://example.com)\n\nPlain body.");

    let laid_initial = harness.update_window(|_, cx| md.read(cx).blocks_laid_out());
    assert!(
        laid_initial >= 2,
        "initial draw must shape all blocks, got {laid_initial}"
    );

    // Nothing changed -> redraw must shape nothing again.
    let _ = harness.draw();
    let laid_unchanged = harness.update_window(|_, cx| md.read(cx).blocks_laid_out());
    assert_eq!(
        laid_unchanged, laid_initial,
        "redrawing with nothing changed must not shape any block again"
    );

    let (default_text_0, accent_0) =
        harness.update_window(|_, cx| (TextColor::Default.hsla(cx), TextColor::Accent.hsla(cx)));
    assert!(has_glyph_color(&scene_initial, "link_tok", accent_0));

    let (outcome, scene_accent) = write_theme_setting(
        &mut harness,
        "color_customizations",
        serde_json::json!({ "text_accent": "#ff2266" }),
    );
    assert_eq!(outcome, yard_settings::WriteOutcome::Written);
    let (default_text_1, accent_1, laid_accent) = harness.update_window(|_, cx| {
        (
            TextColor::Default.hsla(cx),
            TextColor::Accent.hsla(cx),
            md.read(cx).blocks_laid_out(),
        )
    });
    assert_eq!(default_text_1, default_text_0);
    assert_ne!(accent_1, accent_0);
    assert!(
        laid_accent > laid_unchanged,
        "changing text_accent while default text color stays the same must re-shape the link block (before={laid_unchanged}, after={laid_accent})"
    );
    assert!(
        has_glyph_color(&scene_accent, "link_tok", accent_1),
        "link must draw the new text_accent color"
    );
    assert!(
        !has_glyph_color(&scene_accent, "link_tok", accent_0),
        "link must not draw the stale text_accent color"
    );

    // Nothing changed after accent update -> 0 reshapes.
    let _ = harness.draw();
    assert_eq!(
        harness.update_window(|_, cx| md.read(cx).blocks_laid_out()),
        laid_accent
    );
}

#[gpui::test]
fn shaping_cache_invalidates_on_element_background_change(_cx: &mut TestAppContext) {
    let (mut harness, scene_initial, md) = open_cache_scene("`chip_tok`\n\nPlain body.");
    let root = harness.box_bounds("scene-md");

    let laid_before = harness.update_window(|_, cx| md.read(cx).blocks_laid_out());
    let (default_text_0, chip_0) = harness.update_window(|_, cx| {
        (
            TextColor::Default.hsla(cx),
            cx.theme().colors().element_background,
        )
    });
    assert!(has_quad_with_fill(&scene_initial, root, chip_0));

    let (outcome, scene_chip) = write_theme_setting(
        &mut harness,
        "color_customizations",
        serde_json::json!({ "element_background": "#1266aa" }),
    );
    assert_eq!(outcome, yard_settings::WriteOutcome::Written);
    let (default_text_1, chip_1, laid_after) = harness.update_window(|_, cx| {
        (
            TextColor::Default.hsla(cx),
            cx.theme().colors().element_background,
            md.read(cx).blocks_laid_out(),
        )
    });
    assert_eq!(default_text_1, default_text_0);
    assert_ne!(chip_1, chip_0);
    assert!(
        laid_after > laid_before,
        "changing element_background while default text color stays the same must re-shape the inline-code block (before={laid_before}, after={laid_after})"
    );
    assert!(
        has_quad_with_fill(&scene_chip, root, chip_1),
        "inline-code chip must draw the new element_background color"
    );
    assert!(
        !has_quad_with_fill(&scene_chip, root, chip_0),
        "inline-code chip must not draw the stale element_background color"
    );

    let _ = harness.draw();
    assert_eq!(
        harness.update_window(|_, cx| md.read(cx).blocks_laid_out()),
        laid_after
    );
}

#[gpui::test]
fn shaping_cache_invalidates_on_appearance_change_with_unchanged_default_text(
    _cx: &mut TestAppContext,
) {
    let (mut harness, _, md) =
        open_cache_scene("[link_tok](https://example.com)\n\n`chip_tok`\n\nPlain body.");
    let root = harness.box_bounds("scene-md");

    // 1. Pin all four text/accent/chip colors so ONLY theme appearance changes (Dark -> Light).
    let (outcome, _) = write_theme_setting(
        &mut harness,
        "color_customizations",
        serde_json::json!({
            "text": "#d0d0d0",
            "text_muted": "#909090",
            "text_accent": "#ff2266",
            "element_background": "#1266aa",
        }),
    );
    assert_eq!(outcome, yard_settings::WriteOutcome::Written);
    let (appear_before, text_pinned, laid_before_appear) = harness.update_window(|_, cx| {
        (
            cx.theme().appearance(),
            TextColor::Default.hsla(cx),
            md.read(cx).blocks_laid_out(),
        )
    });
    assert_eq!(appear_before, Appearance::Dark);

    let (outcome, _) = write_theme_setting(&mut harness, "mode", serde_json::json!("light"));
    assert_eq!(outcome, yard_settings::WriteOutcome::Written);
    let (appear_after, text_after_appear, laid_after_appear) = harness.update_window(|_, cx| {
        (
            cx.theme().appearance(),
            TextColor::Default.hsla(cx),
            md.read(cx).blocks_laid_out(),
        )
    });
    assert_eq!(appear_after, Appearance::Light);
    assert_eq!(text_after_appear, text_pinned);
    assert!(
        laid_after_appear > laid_before_appear,
        "changing appearance while default text color stays identical must re-shape blocks (before={laid_before_appear}, after={laid_after_appear})"
    );

    // 2. Pin ONLY default text color and switch Light -> Dark: link & code chip draw One Dark's colors.
    let (outcome, _) = write_theme_setting(
        &mut harness,
        "color_customizations",
        serde_json::json!({ "text": "#d0d0d0" }),
    );
    assert_eq!(outcome, yard_settings::WriteOutcome::Written);
    let (light_accent, light_chip, laid_light) = harness.update_window(|_, cx| {
        (
            TextColor::Accent.hsla(cx),
            cx.theme().colors().element_background,
            md.read(cx).blocks_laid_out(),
        )
    });
    let (outcome, scene_dark) =
        write_theme_setting(&mut harness, "mode", serde_json::json!("dark"));
    assert_eq!(outcome, yard_settings::WriteOutcome::Written);
    let (dark_text, dark_accent, dark_chip, laid_dark) = harness.update_window(|_, cx| {
        (
            TextColor::Default.hsla(cx),
            TextColor::Accent.hsla(cx),
            cx.theme().colors().element_background,
            md.read(cx).blocks_laid_out(),
        )
    });
    assert_eq!(dark_text, text_pinned);
    assert_ne!(dark_accent, light_accent);
    assert_ne!(dark_chip, light_chip);
    assert!(
        laid_dark > laid_light,
        "switching light -> dark with pinned default text color must re-shape blocks (before={laid_light}, after={laid_dark})"
    );
    assert!(has_glyph_color(&scene_dark, "link_tok", dark_accent));
    assert!(has_quad_with_fill(&scene_dark, root, dark_chip));

    let _ = harness.draw();
    assert_eq!(
        harness.update_window(|_, cx| md.read(cx).blocks_laid_out()),
        laid_dark
    );
}

#[gpui::test]
fn shaping_cache_invalidates_on_ui_font_change_and_stays_cached_when_unchanged(
    cx: &mut TestAppContext,
) {
    let recorder = Arc::new(FontRecorder::default());
    let mut app =
        TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, recorder.clone());
    let settings = TempSettingsFile::write(&serde_json::json!({
        "theme": { "mode": "dark", "ui_font_family": "IBM Plex Sans" }
    }));
    let mut fixture = Fixture::open_text(&mut app, 480., "UI font invalidation paragraph.");
    fixture.visual.update(|_, cx| {
        yard_settings::load(cx, settings.0.clone());
        yard_ui::register_window_bar_colors(cx);
        yard_ui::register_theme_setting(cx);
        yard_ui::register_accessibility_setting(cx);
        yard_ui::finish_theme_startup(cx);
    });
    fixture.settle();

    let (text_before, font_before, laid_before) = fixture.visual.read(|cx| {
        (
            TextColor::Default.hsla(cx),
            yard_ui::ui_font(cx).family,
            fixture.markdown.read(cx).blocks_laid_out(),
        )
    });
    assert_eq!(font_before.as_ref(), "IBM Plex Sans");

    // Nothing changed -> no reshape.
    fixture
        .visual
        .update(|_, cx| fixture.markdown.update(cx, |_, cx| cx.notify()));
    fixture.settle();
    assert_eq!(
        fixture
            .markdown
            .read_with(&fixture.visual, |md, _| md.blocks_laid_out()),
        laid_before,
        "unchanged notify must not re-shape"
    );

    recorder.clear();
    let task = fixture.visual.update(|_, cx| {
        yard_settings::write_value(cx, "theme", "ui_font_family", serde_json::json!("Menlo"))
    });
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    fixture.visual.update(|_, cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    fixture.settle();
    assert_eq!(
        slot.borrow_mut().take().expect("task did not complete"),
        yard_settings::WriteOutcome::Written
    );

    let (text_after, font_after, laid_after) = fixture.visual.read(|cx| {
        (
            TextColor::Default.hsla(cx),
            yard_ui::ui_font(cx).family,
            fixture.markdown.read(cx).blocks_laid_out(),
        )
    });
    assert_eq!(text_after, text_before);
    assert_eq!(font_after.as_ref(), "Menlo");
    assert!(
        laid_after > laid_before,
        "changing ui_font_family while default text color stays identical must re-shape blocks (before={laid_before}, after={laid_after})"
    );
    let runs = recorder.snapshot();
    assert_eq!(
        find_recorded_run(&runs, "UI font invalidation")
            .font
            .family
            .as_ref(),
        "Menlo",
        "block must be shaped with the new UI font family"
    );

    // Nothing changed again -> 0 reshapes.
    fixture
        .visual
        .update(|_, cx| fixture.markdown.update(cx, |_, cx| cx.notify()));
    fixture.settle();
    assert_eq!(
        fixture
            .markdown
            .read_with(&fixture.visual, |md, _| md.blocks_laid_out()),
        laid_after
    );
}

struct TwoViewHost {
    root: FocusHandle,
    view_a: Entity<Markdown>,
    view_b: Entity<Markdown>,
    input: Entity<TextInput>,
}

impl Render for TwoViewHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .relative()
            .items_start()
            .gap_4()
            .p_4()
            .track_focus(&self.root)
            .child(
                div()
                    .w(px(400.))
                    .debug_selector(|| "two-md-a".into())
                    .child(self.view_a.clone()),
            )
            .child(
                div()
                    .w(px(400.))
                    .debug_selector(|| "two-md-b".into())
                    .child(self.view_b.clone()),
            )
            .child(
                div()
                    .w(px(260.))
                    .debug_selector(|| "two-md-input".into())
                    .child(self.input.clone()),
            )
            .child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

#[gpui::test]
fn context_menu_right_click_across_two_views_and_unrelated_input_focuses_target_and_clears_other(
    cx: &mut TestAppContext,
) {
    init_app(cx);
    cx.update(bind_text_input_keys);

    let window = cx.open_window(size(px(640.), px(640.)), |window, cx| TwoViewHost {
        root: cx.focus_handle(),
        view_a: cx.new(|cx| Markdown::new("Alpha text in view A.", window, cx).label("View A")),
        view_b: cx.new(|cx| Markdown::new("Beta text in view B.", window, cx).label("View B")),
        input: cx.new(|cx| {
            let mut input = TextInput::new(window, cx);
            input.set_text("Unrelated input value", cx);
            input
        }),
    });
    let host = window.root(cx).expect("two view host");
    let (view_a, view_b, input) = host.read_with(cx, |host, _| {
        (host.view_a.clone(), host.view_b.clone(), host.input.clone())
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, _| window.activate_window());
    settle_scheduled(&mut visual);

    let focus_a = visual.read(|cx| view_a.focus_handle(cx));
    let focus_b = visual.read(|cx| view_b.focus_handle(cx));
    let focus_input = visual.read(|cx| input.focus_handle(cx));

    let press_key = |visual: &mut VisualTestContext, key: &str| {
        let os = visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .unwrap()
            .with_simulated_ime();
        visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
        visual.simulate_event(KeyUpEvent { keystroke });
        settle_scheduled(visual);
    };
    let copy_from_focused = |visual: &mut VisualTestContext| -> Option<String> {
        visual.write_to_clipboard(ClipboardItem::new_string("__TWO_VIEW_EMPTY__".into()));
        press_key(visual, &format!("{PRIMARY}-c"));
        visual
            .read_from_clipboard()
            .and_then(|item| item.text())
            .filter(|value| value != "__TWO_VIEW_EMPTY__")
    };
    let right_click = |visual: &mut VisualTestContext, at: Point<Pixels>| {
        visual.simulate_mouse_move(at, None, Modifiers::default());
        visual.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        visual.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        settle_scheduled(visual);
    };

    // 1. Focus and select all in View A.
    visual.update(|window, cx| focus_a.focus(window, cx));
    settle_scheduled(&mut visual);
    press_key(&mut visual, &format!("{PRIMARY}-a"));
    assert_eq!(
        copy_from_focused(&mut visual).as_deref(),
        Some("Alpha text in view A."),
        "setup: View A must hold an active selection"
    );

    // 2. Right-click View B -> menu opens, B takes focus, A's selection is cleared,
    //    and Escape returns focus to B (not to A).
    let b_center = visual
        .debug_bounds("two-md-b")
        .expect("view B bounds")
        .center();
    right_click(&mut visual, b_center);
    assert!(
        visual
            .update(|window, cx| Menu::a11y_nodes(window, cx))
            .is_some(),
        "right-clicking View B must open its context menu"
    );

    press_key(&mut visual, "escape");
    assert!(
        visual.debug_bounds("menu-surface").is_none(),
        "Escape must close View B's context menu"
    );
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(focus_b.clone()),
        "closing View B's context menu with Escape must return focus to View B, not View A"
    );

    // Focusing View A programmatically does not clear a selection; copying must return None,
    // proving right-clicking View B cleared View A's selection.
    visual.update(|window, cx| focus_a.focus(window, cx));
    settle_scheduled(&mut visual);
    assert_eq!(
        copy_from_focused(&mut visual),
        None,
        "right-clicking View B must clear View A's selection"
    );

    // 3. Focus unrelated TextInput outside both views -> right-click View B -> Escape returns
    //    focus to View B (not back to the unrelated input).
    visual.update(|window, cx| focus_input.focus(window, cx));
    settle_scheduled(&mut visual);
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(focus_input.clone()),
        "setup: unrelated TextInput must hold focus"
    );

    right_click(&mut visual, b_center);
    assert!(
        visual
            .update(|window, cx| Menu::a11y_nodes(window, cx))
            .is_some(),
        "right-clicking View B while unrelated input is focused must open View B's menu"
    );
    press_key(&mut visual, "escape");
    assert!(visual.debug_bounds("menu-surface").is_none());
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(focus_b.clone()),
        "closing View B's context menu with Escape must return focus to View B, not the unrelated TextInput"
    );

    // 4. Focus unrelated TextInput again -> right-click View B -> click Select All ->
    //    focus stays on View B and View B's text is selected.
    visual.update(|window, cx| focus_input.focus(window, cx));
    settle_scheduled(&mut visual);
    right_click(&mut visual, b_center);
    let (_, _, rows) = visual
        .update(|window, cx| Menu::a11y_nodes(window, cx))
        .expect("context menu open");
    let select_all_idx = rows
        .into_iter()
        .enumerate()
        .find_map(|(index, (_, node))| {
            (node.role() == Role::MenuItem && node.label() == Some("Select All")).then_some(index)
        })
        .expect("Select All menu item");
    let row_center = visual
        .debug_bounds(MENU_ROW_SELECTORS[select_all_idx])
        .expect("Select All row bounds")
        .center();
    visual.simulate_mouse_move(row_center, None, Modifiers::default());
    visual.simulate_mouse_down(row_center, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(row_center, MouseButton::Left, Modifiers::default());
    settle_scheduled(&mut visual);

    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(focus_b),
        "activating Select All from unrelated-input right-click must return focus to View B"
    );
    assert_eq!(
        copy_from_focused(&mut visual).as_deref(),
        Some("Beta text in view B."),
        "Select All must select View B's text"
    );
}

#[gpui::test]
fn keyboard_selection_shift_down_crosses_empty_code_block_without_stalling(
    cx: &mut TestAppContext,
) {
    let source = "Alpha\n\n```\n```\n\nBeta";
    let mut fixture = Fixture::open_text(cx, 480., source);
    assert_eq!(fixture.plain_text(), "Alpha\n\nBeta");

    let b0 = fixture.bounds("markdown-block-0");
    let b2 = fixture.bounds("markdown-block-2");

    // 1. Shift+Down from start of Alpha crosses the empty code block into Beta without stalling.
    fixture.click_at(point(b0.left() + px(1.), b0.center().y));
    fixture.key("shift-down");
    let s1 = fixture
        .copy_selected()
        .expect("first Shift+Down from Alpha must extend selection");
    fixture.key("shift-down");
    let s2 = fixture
        .copy_selected()
        .expect("second Shift+Down must continue past empty code block");
    assert!(
        s1.starts_with("Alpha\n\n") || s2.starts_with("Alpha\n\n"),
        "Shift+Down over empty code block must move into Beta and not stall on Alpha: s1={s1:?}, s2={s2:?}"
    );

    // 2. Shift+Down from end of Alpha crosses into Beta immediately and selects `\n\nBeta`.
    fixture.click_at(point(b0.right() - px(1.), b0.center().y));
    fixture.key("shift-down");
    let from_end = fixture
        .copy_selected()
        .expect("Shift+Down from end of Alpha over empty code block must not stall");
    assert!(
        from_end.starts_with("\n\n") && from_end.contains("Beta"),
        "Shift+Down from end of Alpha over empty code block must select into Beta, got {from_end:?}"
    );

    // 3. Symmetric Shift+Up from start of Beta crosses back over the empty code block into Alpha.
    fixture.click_at(point(b2.left() + px(1.), b2.center().y));
    fixture.key("shift-up");
    let up = fixture
        .copy_selected()
        .expect("Shift+Up from Beta over empty code block must not stall");
    assert!(
        up.ends_with("\n\n") && up.contains("Alpha"),
        "Shift+Up from start of Beta over empty code block must reach Alpha, got {up:?}"
    );
}

#[gpui::test]
fn keyboard_selection_row_end_in_separator_moves_forward_never_backward(cx: &mut TestAppContext) {
    let source = "Alpha\n\nBeta";
    let mut fixture = Fixture::open_text(cx, 480., source);
    let b0 = fixture.bounds("markdown-block-0");

    // 1. Anchor at end of Alpha (offset 5), Shift+Right puts cursor inside `\n\n` (offset 6).
    fixture.click_at(point(b0.right() - px(1.), b0.center().y));
    fixture.key("shift-right");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("\n"),
        "setup: cursor must sit inside `\\n\\n` separator (offset 6)"
    );

    // ROW_END must move FORWARD (extending selection past `\n`), never backward to offset 5 (empty)!
    fixture.key(ROW_END);
    let after = fixture.copy_selected();
    assert!(
        after
            .as_deref()
            .is_some_and(|text| text.len() > 1 && text.starts_with("\n\n")),
        "ROW_END from inside `\\n\\n` separator must move forward into next line, never backward; got {after:?}"
    );

    // 2. Anchor at 0, cursor at offset 6 (`Alpha\n`): ROW_END moves strictly forward (len > 6).
    fixture.click_at(point(b0.left() + px(1.), b0.center().y));
    for _ in 0..6 {
        fixture.key("shift-right");
    }
    assert_eq!(fixture.copy_selected().as_deref(), Some("Alpha\n"));
    fixture.key(ROW_END);
    let after_from_0 = fixture
        .copy_selected()
        .expect("ROW_END from offset 6 must keep selection");
    assert!(
        after_from_0.len() > 6 && after_from_0.starts_with("Alpha\n\n"),
        "ROW_END from offset 6 with anchor 0 must move strictly forward, never backward; got {after_from_0:?}"
    );
}

struct ScrollMarkdownCard {
    markdown: Entity<Markdown>,
    width: Pixels,
}

impl Render for ScrollMarkdownCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Card::new()
            .debug_selector(|| "md-int-scroll-card".into())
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
                    .debug_selector(|| "md-int-scroll-viewport".into())
                    .w_full()
                    .h(self.viewport_height)
                    .flex_none()
                    .child(self.scroll.clone()),
            )
    }
}

fn open_in_card_scroll(
    cx: &mut TestAppContext,
    window_size: Size<Pixels>,
    viewport_height: f32,
    card_width: f32,
    doc: &str,
) -> VisualTestContext {
    init_app(cx);
    let owned = doc.to_owned();
    let window = cx.open_window(window_size, move |window, cx| {
        let markdown = cx.new(|cx| Markdown::new(owned.as_str(), window, cx).label("Scrolled doc"));
        let card = cx.new(|_| ScrollMarkdownCard {
            markdown,
            width: px(card_width),
        });
        let scroll = cx.new(|_| CardScroll::new(card));
        ParentScrollHost {
            scroll,
            viewport_height: px(viewport_height),
        }
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, _| window.activate_window());
    settle_scheduled(&mut visual);
    visual
}

#[gpui::test]
fn vertical_wheel_over_wide_code_and_table_scrolls_parent_not_horizontally(
    cx: &mut TestAppContext,
) {
    let wide_code_line = "let vertical_wheel_check = [100, 200, 300, 400, 500, 600, 700, 800, 900, 1000, 1100, 1200];";
    let filler = (0..18)
        .map(|i| format!("Filler paragraph {i:02} below the wide block so CardScroll overflows."))
        .collect::<Vec<_>>()
        .join("\n\n");

    // 1. Vertical wheel over a wide code block does not scroll it horizontally; it scrolls parent.
    {
        let mut app = cx.new_app();
        let doc = format!("```rust\n{wide_code_line}\n```\n\n{filler}");
        let mut visual = open_in_card_scroll(&mut app, size(px(520.), px(420.)), 240., 260., &doc);

        let code = visual.debug_bounds("markdown-code-0").expect("code 0");
        let content_before = visual
            .debug_bounds("markdown-code-content-0")
            .expect("code content 0");
        assert!(
            content_before.size.width > code.size.width + px(120.),
            "setup: code block must overflow horizontally: code={code:?}, content={content_before:?}"
        );
        let card_before = visual
            .debug_bounds("md-int-scroll-card")
            .expect("scroll card");

        visual.simulate_event(ScrollEvent {
            position: code.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-120.))),
            touch_phase: TouchPhase::Moved,
            ..ScrollEvent::default()
        });
        settle_scheduled(&mut visual);

        let content_after = visual
            .debug_bounds("markdown-code-content-0")
            .expect("code content 0 after vertical wheel");
        let card_after = visual
            .debug_bounds("md-int-scroll-card")
            .expect("scroll card after vertical wheel");

        assert!(
            (content_after.left() - content_before.left()).abs() <= px(0.5),
            "vertical wheel over wide code block must NOT scroll it horizontally: before={content_before:?}, after={content_after:?}"
        );
        assert!(
            card_after.top() < card_before.top() - px(20.),
            "vertical wheel over wide code block must scroll the parent vertically: before={card_before:?}, after={card_after:?}"
        );

        // Horizontal wheel over the wide code block still scrolls it horizontally.
        visual.simulate_event(ScrollEvent {
            position: code.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(120.))),
            touch_phase: TouchPhase::Moved,
            ..ScrollEvent::default()
        });
        settle_scheduled(&mut visual);
        let code_visible = visual
            .debug_bounds("markdown-code-0")
            .expect("code visible");
        let content_pre_h = visual
            .debug_bounds("markdown-code-content-0")
            .expect("code content pre horizontal");
        visual.simulate_event(ScrollEvent {
            position: code_visible.center(),
            delta: ScrollDelta::Pixels(point(px(-120.), px(0.))),
            touch_phase: TouchPhase::Moved,
            ..ScrollEvent::default()
        });
        settle_scheduled(&mut visual);
        let content_post_h = visual
            .debug_bounds("markdown-code-content-0")
            .expect("code content post horizontal");
        assert!(
            content_post_h.left() < content_pre_h.left() - px(20.),
            "horizontal wheel over wide code block must still scroll it horizontally: before={content_pre_h:?}, after={content_post_h:?}"
        );
    }

    // 2. Vertical wheel over a wide table does not scroll it horizontally; it scrolls parent.
    {
        let mut app = cx.new_app();
        let doc = format!(
            "| ColOne | ColTwo | ColThree | ColFour | ColFive | ColSix | ColSeven | ColEight |\n\
             | --- | --- | --- | --- | --- | --- | --- | --- |\n\
             | val_one | val_two | val_three | val_four | val_five | val_six | val_seven | val_eight |\n\n\
             {filler}"
        );
        let mut visual = open_in_card_scroll(&mut app, size(px(520.), px(420.)), 240., 260., &doc);

        let table = visual.debug_bounds("markdown-table-0").expect("table 0");
        let grid_before = visual
            .debug_bounds("markdown-table-grid-0")
            .expect("table grid 0");
        assert!(
            grid_before.size.width > table.size.width + px(120.),
            "setup: table must overflow horizontally: table={table:?}, grid={grid_before:?}"
        );
        let card_before = visual
            .debug_bounds("md-int-scroll-card")
            .expect("scroll card");

        visual.simulate_event(ScrollEvent {
            position: table.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-120.))),
            touch_phase: TouchPhase::Moved,
            ..ScrollEvent::default()
        });
        settle_scheduled(&mut visual);

        let grid_after = visual
            .debug_bounds("markdown-table-grid-0")
            .expect("table grid 0 after vertical wheel");
        let card_after = visual
            .debug_bounds("md-int-scroll-card")
            .expect("scroll card after vertical wheel");

        assert!(
            (grid_after.left() - grid_before.left()).abs() <= px(0.5),
            "vertical wheel over wide table must NOT scroll it horizontally: before={grid_before:?}, after={grid_after:?}"
        );
        assert!(
            card_after.top() < card_before.top() - px(20.),
            "vertical wheel over wide table must scroll the parent vertically: before={card_before:?}, after={card_after:?}"
        );

        // Horizontal wheel over the wide table still scrolls it horizontally.
        visual.simulate_event(ScrollEvent {
            position: table.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(120.))),
            touch_phase: TouchPhase::Moved,
            ..ScrollEvent::default()
        });
        settle_scheduled(&mut visual);
        let table_visible = visual
            .debug_bounds("markdown-table-0")
            .expect("table visible");
        let grid_pre_h = visual
            .debug_bounds("markdown-table-grid-0")
            .expect("table grid pre horizontal");
        visual.simulate_event(ScrollEvent {
            position: table_visible.center(),
            delta: ScrollDelta::Pixels(point(px(-120.), px(0.))),
            touch_phase: TouchPhase::Moved,
            ..ScrollEvent::default()
        });
        settle_scheduled(&mut visual);
        let grid_post_h = visual
            .debug_bounds("markdown-table-grid-0")
            .expect("table grid post horizontal");
        assert!(
            grid_post_h.left() < grid_pre_h.left() - px(20.),
            "horizontal wheel over wide table must still scroll it horizontally: before={grid_pre_h:?}, after={grid_post_h:?}"
        );
    }
}

#[gpui::test]
fn drag_scroll_works_after_parent_scrolls_and_across_different_wide_blocks(
    cx: &mut TestAppContext,
) {
    let wide_tokens = (0..40)
        .map(|i| format!("tok{i:02}"))
        .collect::<Vec<_>>()
        .join(" ");

    // 1. Start a drag in the text ABOVE a wide code block, scroll the parent so the block moves,
    //    then drag across the block's right edge -> the block scrolls horizontally.
    {
        let mut app = cx.new_app();
        let above = (0..6)
            .map(|i| format!("Above paragraph {i:02} line."))
            .collect::<Vec<_>>()
            .join("\n\n");
        let below = (0..12)
            .map(|i| format!("Below paragraph {i:02} line."))
            .collect::<Vec<_>>()
            .join("\n\n");
        let doc = format!("{above}\n\n```text\n{wide_tokens}\n```\n\n{below}");
        let mut visual = open_in_card_scroll(&mut app, size(px(560.), px(460.)), 320., 260., &doc);

        let b0 = visual.debug_bounds("markdown-block-0").expect("block 0");
        let code_before_vscroll = visual
            .debug_bounds("markdown-code-0")
            .expect("code 0 initial");
        let viewport = visual
            .debug_bounds("md-int-scroll-viewport")
            .expect("viewport");

        // Start drag in text above the wide code block.
        let start = point(b0.left() + px(8.), b0.center().y);
        visual.simulate_mouse_move(start, None, Modifiers::default());
        visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        settle_scheduled(&mut visual);

        // Scroll the parent CardScroll vertically so the wide code block moves upward.
        visual.simulate_event(ScrollEvent {
            position: viewport.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-100.))),
            touch_phase: TouchPhase::Moved,
            ..ScrollEvent::default()
        });
        settle_scheduled(&mut visual);

        let code_after_vscroll = visual
            .debug_bounds("markdown-code-0")
            .expect("code 0 after parent scroll");
        assert!(
            code_after_vscroll.top() < code_before_vscroll.top() - px(40.),
            "setup: parent scroll must move the code block vertically: before={code_before_vscroll:?}, after={code_after_vscroll:?}"
        );
        assert!(
            code_after_vscroll.top() >= viewport.top()
                && code_after_vscroll.bottom() <= viewport.bottom(),
            "setup: moved code block must sit inside viewport: code={code_after_vscroll:?}, viewport={viewport:?}"
        );
        assert!(
            start.y < code_after_vscroll.top() || start.y > code_after_vscroll.bottom(),
            "setup: press y ({:?}) must not lie inside moved code block ({code_after_vscroll:?})",
            start.y
        );

        let content_before_drag = visual
            .debug_bounds("markdown-code-content-0")
            .expect("code content before horizontal drag");
        let past_right = point(
            code_after_vscroll.right() + px(24.),
            code_after_vscroll.center().y,
        );
        visual.simulate_mouse_move(past_right, Some(MouseButton::Left), Modifiers::default());
        settle_scheduled(&mut visual);
        for _ in 0..10 {
            visual.executor().advance_clock(Duration::from_millis(40));
            settle_scheduled(&mut visual);
        }

        let content_after_drag = visual
            .debug_bounds("markdown-code-content-0")
            .expect("code content after horizontal drag");
        visual.simulate_mouse_up(past_right, MouseButton::Left, Modifiers::default());
        settle_scheduled(&mut visual);

        assert!(
            content_after_drag.left() < content_before_drag.left() - px(20.),
            "dragging from text above a wide code block across its right edge after parent scroll must scroll the block horizontally: before={content_before_drag:?}, after={content_after_drag:?}"
        );
    }

    // 2. A drag that starts inside wide block A and enters a DIFFERENT wide block B
    //    (a wide table, and a second wide code block) scrolls block B horizontally.
    {
        let mut app = cx.new_app();
        let doc = format!(
            "```text\n{wide_tokens}\n```\n\n\
             | ColOne | ColTwo | ColThree | ColFour | ColFive | ColSix | ColSeven | ColEight |\n\
             | --- | --- | --- | --- | --- | --- | --- | --- |\n\
             | val_one | val_two | val_three | val_four | val_five | val_six | val_seven | val_eight |\n\n\
             ```text\nsecond_{wide_tokens}\n```"
        );
        let mut fixture = Fixture::open_text(&mut app, 260., &doc);

        let code0 = fixture.bounds("markdown-code-0");
        let table0 = fixture.bounds("markdown-table-0");
        let code1 = fixture.bounds("markdown-code-1");
        let grid_before = fixture.bounds("markdown-table-grid-0");
        let code1_content_before = fixture.bounds("markdown-code-content-1");

        // Press in code block 0, drag down into wide table 0 and past its right edge.
        let start = point(code0.left() + px(12.), code0.center().y);
        let past_table_right = point(table0.right() + px(24.), table0.center().y);
        fixture
            .visual
            .simulate_mouse_move(start, None, Modifiers::default());
        fixture
            .visual
            .simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        fixture.settle();
        fixture.visual.simulate_mouse_move(
            past_table_right,
            Some(MouseButton::Left),
            Modifiers::default(),
        );
        fixture.settle();
        for _ in 0..10 {
            fixture
                .visual
                .executor()
                .advance_clock(Duration::from_millis(40));
            fixture.settle();
        }
        let grid_after = fixture.bounds("markdown-table-grid-0");

        // Continue the same drag down into code block 1 and past its right edge.
        let past_code1_right = point(code1.right() + px(24.), code1.center().y);
        fixture.visual.simulate_mouse_move(
            past_code1_right,
            Some(MouseButton::Left),
            Modifiers::default(),
        );
        fixture.settle();
        for _ in 0..10 {
            fixture
                .visual
                .executor()
                .advance_clock(Duration::from_millis(40));
            fixture.settle();
        }
        let code1_content_after = fixture.bounds("markdown-code-content-1");

        fixture
            .visual
            .simulate_mouse_up(past_code1_right, MouseButton::Left, Modifiers::default());
        fixture.settle();

        assert!(
            grid_after.left() < grid_before.left() - px(20.),
            "drag entering a different wide table than the press must scroll that table horizontally: before={grid_before:?}, after={grid_after:?}"
        );
        assert!(
            code1_content_after.left() < code1_content_before.left() - px(20.),
            "drag entering a different wide code block than the press must scroll that block horizontally: before={code1_content_before:?}, after={code1_content_after:?}"
        );
    }
}

#[gpui::test]
fn document_root_draws_keyboard_focus_ring_when_focused_by_tab(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open_text(cx, 480., "Plain document paragraph with no links.");
    let md_focus = fixture.md_focus();

    let has_root_focus_ring = |f: &mut Fixture| -> bool {
        let rect = f.bounds("markdown-view");
        let outer = rect.dilate(px(8.));
        f.visual.update(|window, cx| {
            let color = yard_ui::palette(cx).border_focused;
            let scale = window.scale_factor();
            window.painted_quads().iter().any(|quad| {
                let has_border = quad.border_widths.top.as_f32() > 0.
                    && quad.border_widths.right.as_f32() > 0.
                    && quad.border_widths.bottom.as_f32() > 0.
                    && quad.border_widths.left.as_f32() > 0.;
                if quad.border_color != color || !has_border {
                    return false;
                }
                let q = quad.bounds.map(|edge| px(edge.as_f32() / scale));
                outer.contains(&q.origin)
                    && outer.contains(&q.bottom_right())
                    && q.size.width >= rect.size.width - px(2.)
                    && q.size.height >= rect.size.height - px(2.)
            })
        })
    };

    // 1. Focus via Tab -> Document root holds focus and draws a keyboard focus ring.
    fixture.focus_before();
    fixture.key("tab");
    assert_eq!(
        fixture.focused(),
        Some(md_focus.clone()),
        "setup: Tab from `before` must stop on the Markdown Document root"
    );
    assert!(
        has_root_focus_ring(&mut fixture),
        "Markdown Document root must draw a keyboard focus ring when focused via Tab"
    );

    // 2. Tab away -> focus ring disappears.
    fixture.key("tab");
    assert_eq!(fixture.focused(), Some(fixture.after.clone()));
    assert!(
        !has_root_focus_ring(&mut fixture),
        "Markdown Document focus ring must disappear when focus moves away"
    );

    // 3. Pointer click focuses Document without drawing a keyboard focus ring.
    let b0 = fixture.bounds("markdown-block-0");
    fixture.click_at(point(b0.left() + px(8.), b0.center().y));
    assert_eq!(fixture.focused(), Some(md_focus));
    assert!(
        !has_root_focus_ring(&mut fixture),
        "pointer click on Markdown Document must not draw a keyboard focus ring"
    );
}

// =========================================================================
// Round 4: Link grouping (bare URL after link, trailing soft break) and
//          wide table/code horizontal scrollbar frame bounds after scroll
// =========================================================================

type LinkNodeSummary<'a> = (Option<&'a str>, Option<&'a str>);

#[gpui::test]
fn link_followed_by_same_bare_url_is_two_links_tab_stops_and_nodes(cx: &mut TestAppContext) {
    let source = "[foo](https://x.com)https://x.com";
    let opened: StringLog = Rc::default();
    let opened_cb = opened.clone();
    let mut fixture = Fixture::open(cx, 520., move |window, cx| {
        let opened = opened_cb.clone();
        Markdown::new(source, window, cx)
            .label("Link plus bare URL")
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });
    fixture.visual.update(yard_ui::debug_enable_production_a11y);
    fixture.settle();

    assert_eq!(fixture.plain_text(), "foohttps://x.com");
    assert!(
        fixture.maybe_bounds("markdown-link-0").is_some()
            && fixture.maybe_bounds("markdown-link-1").is_some()
            && fixture.maybe_bounds("markdown-link-2").is_none(),
        "[foo](https://x.com)https://x.com must draw exactly 2 link targets (markdown-link-0 and markdown-link-1)"
    );
    assert_eq!(
        fixture.tab_stops_inside_markdown().len(),
        2,
        "[foo](https://x.com)https://x.com must expose 2 link tab stops"
    );

    let snap = fixture
        .visual
        .update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
    let links: Vec<LinkNodeSummary<'_>> = snap
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Link)
        .map(|(_, node)| (node.label(), node.url()))
        .collect();
    assert_eq!(
        links,
        vec![
            (Some("foo"), Some("https://x.com")),
            (Some("https://x.com"), Some("https://x.com")),
        ],
        "[foo](https://x.com)https://x.com must publish two Role::Link nodes: `foo` and `https://x.com`"
    );

    fixture.click("markdown-link-0");
    fixture.click("markdown-link-1");
    assert_eq!(
        &*opened.borrow(),
        &["https://x.com", "https://x.com"],
        "both the markdown link and the following bare URL must activate https://x.com"
    );
}

#[gpui::test]
fn adjacent_links_with_trailing_soft_break_keep_break_in_first_link(cx: &mut TestAppContext) {
    let source = "[a\n](https://x.com)[b](https://x.com)";
    let opened: StringLog = Rc::default();
    let opened_cb = opened.clone();
    let mut fixture = Fixture::open(cx, 520., move |window, cx| {
        let opened = opened_cb.clone();
        Markdown::new(source, window, cx)
            .label("Adjacent links with soft break")
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });
    fixture.visual.update(yard_ui::debug_enable_production_a11y);
    fixture.settle();

    assert_eq!(fixture.plain_text(), "a b");
    assert!(
        fixture.maybe_bounds("markdown-link-0").is_some()
            && fixture.maybe_bounds("markdown-link-1").is_some()
            && fixture.maybe_bounds("markdown-link-2").is_none(),
        "[a\\n](https://x.com)[b](https://x.com) must draw exactly 2 link targets"
    );
    assert_eq!(
        fixture.tab_stops_inside_markdown().len(),
        2,
        "[a\\n](https://x.com)[b](https://x.com) must expose 2 link tab stops"
    );

    let snap = fixture
        .visual
        .update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
    let links: Vec<LinkNodeSummary<'_>> = snap
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Link)
        .map(|(_, node)| (node.label(), node.url()))
        .collect();
    assert_eq!(
        links,
        vec![
            (Some("a "), Some("https://x.com")),
            (Some("b"), Some("https://x.com")),
        ],
        "first link must hold `a` and its line break (`a `), and second link must hold `b` only (no leading space)"
    );

    fixture.click("markdown-link-0");
    fixture.click("markdown-link-1");
    assert_eq!(&*opened.borrow(), &["https://x.com", "https://x.com"]);
}

#[gpui::test]
fn drawing_wide_code_blocks_and_tables_scrollbars_stay_in_frame_and_move_right(
    cx: &mut TestAppContext,
) {
    let long_code =
        "let wide_code_line_for_scrollbar = [100, 200, 300, 400, 500, 600, 700, 800, 900, 1000];";
    let source = format!(
        "```rust\n{long_code}\n```\n\n\
         | ColOne | ColTwo | ColThree | ColFour | ColFive | ColSix | ColSeven | ColEight |\n\
         | --- | --- | --- | --- | --- | --- | --- | --- |\n\
         | v1 | v2 | v3 | v4 | v5 | v6 | v7 | v8 |"
    );
    let mut fixture = Fixture::open_text(cx, 260., &source);
    fixture.visual.update(|window, cx| {
        cx.set_reduce_motion(true);
        window.refresh();
        window.draw(cx).clear(cx);
    });

    let thumb_inside_frame = |thumb: Bounds<Pixels>, frame: Bounds<Pixels>| {
        thumb.left() >= frame.left()
            && thumb.right() <= frame.right()
            && thumb.top() >= frame.top()
            && thumb.bottom() <= frame.bottom()
    };

    // 1. Wide code block: scrolling horizontally keeps its scrollbar thumb inside the code
    //    block's frame and moves it right.
    let wide_code = fixture.bounds("markdown-code-0");
    let code_content_before = fixture.bounds("markdown-code-content-0");
    let code_thumbs_before = horizontal_scrollbar_thumbs(&mut fixture.visual, wide_code);
    let code_thumb_before = *code_thumbs_before
        .iter()
        .find(|&&thumb| thumb_inside_frame(thumb, wide_code))
        .unwrap_or_else(|| {
            panic!(
                "wide code block must paint a horizontal scrollbar thumb inside {wide_code:?}: {code_thumbs_before:?}"
            )
        });

    fixture.scroll_at(wide_code.center(), -160., 0.);
    fixture.visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });

    let code_content_after = fixture.bounds("markdown-code-content-0");
    assert!(
        code_content_after.left() < code_content_before.left() - px(20.),
        "setup: wide code block must scroll horizontally: before={code_content_before:?}, after={code_content_after:?}"
    );
    let code_thumbs_after = horizontal_scrollbar_thumbs(&mut fixture.visual, wide_code);
    assert!(
        code_thumbs_after.iter().any(|&thumb| {
            thumb_inside_frame(thumb, wide_code) && thumb.left() > code_thumb_before.left() + px(2.)
        }),
        "scrolled wide code block scrollbar thumb must stay inside frame {wide_code:?} and move right from {code_thumb_before:?}: after={code_thumbs_after:?}"
    );

    // 2. Wide table: scrolling horizontally keeps its scrollbar thumb inside the table's frame
    //    and moves it right (never scrolling off-screen to the left with the table grid).
    let wide_table = fixture.bounds("markdown-table-0");
    let grid_before = fixture.bounds("markdown-table-grid-0");
    let table_thumbs_before = horizontal_scrollbar_thumbs(&mut fixture.visual, wide_table);
    let table_thumb_before = *table_thumbs_before
        .iter()
        .find(|&&thumb| thumb_inside_frame(thumb, wide_table))
        .unwrap_or_else(|| {
            panic!(
                "wide table must paint a horizontal scrollbar thumb inside {wide_table:?}: {table_thumbs_before:?}"
            )
        });

    fixture.scroll_at(wide_table.center(), -160., 0.);
    fixture.visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });

    let grid_after = fixture.bounds("markdown-table-grid-0");
    assert!(
        grid_after.left() < grid_before.left() - px(20.),
        "setup: wide table must scroll horizontally: before={grid_before:?}, after={grid_after:?}"
    );
    let table_thumbs_after = horizontal_scrollbar_thumbs(&mut fixture.visual, wide_table);
    assert!(
        table_thumbs_after.iter().any(|&thumb| {
            thumb_inside_frame(thumb, wide_table)
                && thumb.left() > table_thumb_before.left() + px(2.)
        }),
        "scrolled wide table scrollbar thumb must stay inside frame {wide_table:?} and move right from {table_thumb_before:?}: after={table_thumbs_after:?}"
    );
}

// =========================================================================
// Round 5: Adjacent bare URLs separated only by emphasis/strikethrough
// =========================================================================

#[gpui::test]
fn bare_urls_separated_by_emphasis_markers_are_two_links_tab_stops_and_nodes(
    cx: &mut TestAppContext,
) {
    let cases = [
        ("strong", "**https://x.com**https://x.com"),
        ("emphasis", "*https://x.com*https://x.com"),
        ("strikethrough", "~~https://x.com~~https://x.com"),
    ];

    for (name, source) in cases {
        let mut app = cx.new_app();
        let opened: StringLog = Rc::default();
        let opened_cb = opened.clone();
        let mut fixture = Fixture::open(&mut app, 520., move |window, cx| {
            let opened = opened_cb.clone();
            Markdown::new(source, window, cx)
                .label("Adjacent bare URLs")
                .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
        });
        fixture.visual.update(yard_ui::debug_enable_production_a11y);
        fixture.settle();

        assert_eq!(
            fixture.plain_text(),
            "https://x.comhttps://x.com",
            "{name} ({source}): plain_text mismatch"
        );
        assert!(
            fixture.maybe_bounds("markdown-link-0").is_some()
                && fixture.maybe_bounds("markdown-link-1").is_some()
                && fixture.maybe_bounds("markdown-link-2").is_none(),
            "{name} ({source}): must draw exactly 2 link targets (markdown-link-0 and markdown-link-1)"
        );
        assert_eq!(
            fixture.tab_stops_inside_markdown().len(),
            2,
            "{name} ({source}): must expose 2 link tab stops"
        );

        let snap = fixture
            .visual
            .update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
        let links: Vec<LinkNodeSummary<'_>> = snap
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Link)
            .map(|(_, node)| (node.label(), node.url()))
            .collect();
        assert_eq!(
            links,
            vec![
                (Some("https://x.com"), Some("https://x.com")),
                (Some("https://x.com"), Some("https://x.com")),
            ],
            "{name} ({source}): must publish two separate Role::Link nodes"
        );

        fixture.click("markdown-link-0");
        fixture.click("markdown-link-1");
        assert_eq!(
            &*opened.borrow(),
            &["https://x.com", "https://x.com"],
            "{name} ({source}): clicking both bare URLs must invoke on_link twice"
        );
    }
}

// =========================================================================
// Round 6: A link inside an image's alt text with the same URL stays two links
// =========================================================================

#[gpui::test]
fn link_inside_same_url_image_alt_is_two_links_tab_stops_and_nodes(cx: &mut TestAppContext) {
    let source = "![[a](https://x.com) bar](https://x.com)";
    let opened: StringLog = Rc::default();
    let opened_cb = opened.clone();
    let mut fixture = Fixture::open(cx, 520., move |window, cx| {
        let opened = opened_cb.clone();
        Markdown::new(source, window, cx)
            .label("Link inside image alt")
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });
    fixture.visual.update(yard_ui::debug_enable_production_a11y);
    fixture.settle();

    assert_eq!(fixture.plain_text(), "a bar");
    let snap = fixture
        .visual
        .update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
    let links: Vec<LinkNodeSummary<'_>> = snap
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Link)
        .map(|(_, node)| (node.label(), node.url()))
        .collect();
    assert_eq!(
        links,
        vec![
            (Some("a"), Some("https://x.com")),
            (Some(" bar"), Some("https://x.com")),
        ],
        "{source}: must publish two separate Role::Link nodes (`a` and ` bar`), both to https://x.com"
    );

    assert!(
        fixture.maybe_bounds("markdown-link-0").is_some()
            && fixture.maybe_bounds("markdown-link-1").is_some()
            && fixture.maybe_bounds("markdown-link-2").is_none(),
        "{source}: must draw exactly 2 link targets (markdown-link-0 and markdown-link-1)"
    );
    let link0 = fixture.bounds("markdown-link-0");
    let link1 = fixture.bounds("markdown-link-1");
    assert!(
        link0.right() <= link1.left() + px(1.),
        "inner link `a` ({link0:?}) must not include trailing alt text ` bar` ({link1:?})"
    );
    assert_eq!(
        fixture.tab_stops_inside_markdown().len(),
        2,
        "{source}: must expose 2 link tab stops"
    );

    fixture.click("markdown-link-0");
    fixture.click("markdown-link-1");
    assert_eq!(
        &*opened.borrow(),
        &["https://x.com", "https://x.com"],
        "{source}: clicking both links must invoke on_link twice with https://x.com"
    );
}
