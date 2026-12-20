#[allow(dead_code)]
#[path = "support/text_area_text_system.rs"]
mod text_system;

use gpui::{
    AppContext, Bounds, ClipboardItem, Context, Entity, EntityInputHandler, Focusable,
    InteractiveElement, IntoElement, Keystroke, ParentElement, Pixels, Point, Render, ScrollDelta,
    ScrollEvent, Styled, TestAppContext, VisualTestContext, Window,
    accesskit::{Action, Node, Role},
    div, point, px, size,
};
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use yard_ui::{TextArea, TextField, TextInputEvent, bind_text_area_keys, v_flex};

type HeightLog = Rc<RefCell<Vec<Pixels>>>;
type Counter = Rc<Cell<usize>>;
type ShapedLog = Arc<Mutex<Vec<String>>>;
type MeasureAction<'a> = &'a mut dyn FnMut(&mut GrowFixture);

#[cfg(target_os = "macos")]
const PRIMARY: &str = "cmd";
#[cfg(not(target_os = "macos"))]
const PRIMARY: &str = "ctrl";

fn shortcut(key: &str) -> String {
    format!("{PRIMARY}-{key}")
}

fn approx(actual: Pixels, expected: Pixels) -> bool {
    (f32::from(actual) - f32::from(expected)).abs() <= 0.5
}

fn assert_height(actual: Pixels, expected: Pixels, context: &str) {
    assert!(
        approx(actual, expected),
        "{context}: expected height {expected:?}, got {actual:?}"
    );
}

#[derive(Clone, Copy)]
enum Sizing {
    Fixed(usize),
    Auto {
        min: usize,
        max: Option<usize>,
    },
    AutoThenFixed {
        min: usize,
        max: Option<usize>,
        rows: usize,
    },
    FixedThenAuto {
        rows: usize,
        min: usize,
        max: Option<usize>,
    },
}

struct GrowHost {
    area: Entity<TextArea>,
    width: Pixels,
    max_height: Option<Pixels>,
    framed: bool,
    frame_heights: HeightLog,
    wheel_events: Counter,
}

impl Render for GrowHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let heights = self.frame_heights.clone();
        let wheel_events = self.wheel_events.clone();
        let content = if self.framed {
            let focused = self.area.focus_handle(cx).is_focused(window);
            TextField::frame(focused, cx)
                .debug_selector(|| "grow-test-frame".into())
                .child(self.area.clone())
                .into_any_element()
        } else {
            self.area.clone().into_any_element()
        };
        let box_wrapper = div()
            .debug_selector(|| "grow-test-box".into())
            .w(self.width)
            .on_children_prepainted(move |children, _, _| {
                if let Some(first) = children.first() {
                    heights.borrow_mut().push(first.size.height);
                }
            })
            .child(content);
        let area_container = match self.max_height {
            Some(height) => div()
                .debug_selector(|| "grow-test-clip".into())
                .w(self.width)
                .h(height)
                .overflow_hidden()
                .child(box_wrapper)
                .into_any_element(),
            None => box_wrapper.into_any_element(),
        };
        v_flex()
            .size_full()
            .on_scroll(move |_, _, _| wheel_events.set(wheel_events.get() + 1))
            .child(area_container)
    }
}

struct GrowFixture {
    host: Entity<GrowHost>,
    area: Entity<TextArea>,
    cx: VisualTestContext,
    frame_heights: HeightLog,
    parent_wheels: Counter,
    changed: Counter,
}

impl GrowFixture {
    fn open(cx: &mut TestAppContext, width: f32, sizing: Sizing) -> Self {
        Self::open_with(cx, width, 720., sizing, false, false)
    }

    fn open_with(
        cx: &mut TestAppContext,
        width: f32,
        window_height: f32,
        sizing: Sizing,
        framed: bool,
        read_only: bool,
    ) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            bind_text_area_keys(cx);
        });
        let frame_heights: HeightLog = Rc::default();
        let parent_wheels: Counter = Rc::default();
        let heights_for_host = frame_heights.clone();
        let wheels_for_host = parent_wheels.clone();
        let window = cx.open_window(size(px(640.), px(window_height)), move |window, cx| {
            let area = cx.new(|cx| {
                let base = TextArea::new(window, cx)
                    .label("Message")
                    .placeholder("Write a message…")
                    .read_only(read_only);
                let configured: TextArea = match sizing {
                    Sizing::Fixed(rows) => base.rows(rows),
                    Sizing::Auto { min, max } => base.auto_height(min, max),
                    Sizing::AutoThenFixed { min, max, rows } => {
                        base.auto_height(min, max).rows(rows)
                    }
                    Sizing::FixedThenAuto { rows, min, max } => {
                        base.rows(rows).auto_height(min, max)
                    }
                };
                configured
            });
            GrowHost {
                area,
                width: px(width),
                max_height: None,
                framed,
                frame_heights: heights_for_host,
                wheel_events: wheels_for_host,
            }
        });
        let host = window.root(cx).expect("grow fixture window has a root");
        let area = host.read_with(cx, |host, _| host.area.clone());
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        let changed: Counter = Rc::default();
        let changes = changed.clone();
        visual.update(|window, cx| {
            cx.subscribe(&area, move |_, event: &TextInputEvent, _| {
                if matches!(event, TextInputEvent::Changed) {
                    changes.set(changes.get() + 1);
                }
            })
            .detach();
            window.activate_window();
            area.focus_handle(cx).focus(window, cx);
        });
        let mut fixture = Self {
            host,
            area,
            cx: visual,
            frame_heights,
            parent_wheels,
            changed,
        };
        fixture.draw();
        fixture
    }

    fn draw_once(&mut self) {
        self.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }

    fn draw(&mut self) {
        self.draw_once();
        self.cx.run_until_parked();
    }

    fn clear_frame_heights(&self) {
        self.frame_heights.borrow_mut().clear();
    }

    fn recorded_heights(&self) -> Vec<Pixels> {
        self.frame_heights.borrow().clone()
    }

    /// Runs `action` and verifies that every frame painted for it (including the very
    /// first frame) already has `expected` height, catching any stale-height frame.
    fn assert_same_draw_height(
        &mut self,
        expected: Pixels,
        context: &str,
        action: impl FnOnce(&mut Self),
    ) {
        // GPUI's `Window::dispatch_event` switches `last_input_modality` from
        // `Mouse` (its initial state) to `Keyboard` on the first `KeyDown` by
        // calling `refresh()`, which causes `dispatch_key_event` to paint a
        // pre-edit frame before the key runs. Prime keyboard modality with a
        // no-op keystroke and draw/settle the window before clearing the frame
        // log so only frames painted after `action` starts are checked.
        self.cx.update(|window, cx| {
            if !window.last_input_was_keyboard() {
                window.dispatch_keystroke(Keystroke::default(), cx);
            }
        });
        self.draw();
        self.clear_frame_heights();
        action(self);
        if self.recorded_heights().is_empty() {
            self.draw_once();
        }
        let frames = self.recorded_heights();
        assert!(
            !frames.is_empty(),
            "{context}: expected at least one painted frame"
        );
        for (index, &height) in frames.iter().enumerate() {
            assert!(
                approx(height, expected),
                "{context}: frame {index} of {} had stale height {height:?}, expected {expected:?} (all frames: {frames:?})",
                frames.len()
            );
        }
        self.cx.run_until_parked();
        assert_height(self.height(), expected, context);
    }

    fn viewport(&mut self) -> Bounds<Pixels> {
        self.cx
            .debug_bounds("yard-text-area-viewport")
            .expect("the TextArea viewport was drawn")
    }

    fn root_bounds(&mut self) -> Bounds<Pixels> {
        self.cx
            .debug_bounds("yard-text-area")
            .expect("the TextArea root was drawn")
    }

    fn height(&mut self) -> Pixels {
        let box_bounds = self
            .cx
            .debug_bounds("grow-test-box")
            .expect("grow-test-box was drawn");
        if !self.host.read_with(&self.cx, |host, _| host.framed) {
            let root = self.root_bounds();
            let viewport = self.viewport();
            assert_height(
                root.size.height,
                viewport.size.height,
                "TextArea root matches viewport height",
            );
            assert_height(
                box_bounds.size.height,
                viewport.size.height,
                "wrapper box matches viewport height",
            );
        }
        box_bounds.size.height
    }

    fn read<T>(&mut self, read: impl FnOnce(&TextArea) -> T) -> T {
        self.area.read_with(&self.cx, |area, _| read(area))
    }

    fn update<T>(
        &mut self,
        update: impl FnOnce(&mut TextArea, &mut Window, &mut Context<TextArea>) -> T,
    ) -> T {
        self.cx
            .update(|window, cx| self.area.update(cx, |area, cx| update(area, window, cx)))
    }

    fn text(&mut self) -> String {
        self.read(|area| area.text().to_owned())
    }

    fn set_text(&mut self, text: &str) {
        self.update(|area, _, cx| area.set_text(text, cx));
        self.draw();
    }

    fn set_width(&mut self, width: f32) {
        self.host.update(&mut self.cx, |host, cx| {
            host.width = px(width);
            cx.notify();
        });
    }

    fn caret(&mut self) -> usize {
        self.read(|area| area.caret().0)
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
    }

    fn shortcut(&mut self, key: &str) {
        self.keys(&shortcut(key));
    }

    fn type_chunk(&mut self, text: &str) {
        self.cx.update(|window, cx| {
            window.dispatch_keystroke(
                Keystroke {
                    key: "a".into(),
                    key_char: Some(text.into()),
                    ..Keystroke::default()
                },
                cx,
            );
        });
        self.cx.run_until_parked();
    }

    fn paste(&mut self, text: &str) {
        self.cx
            .write_to_clipboard(ClipboardItem::new_string(text.into()));
        self.shortcut("v");
    }

    fn mark(&mut self, text: &str) {
        let at = text.encode_utf16().count();
        self.update(|area, window, cx| {
            area.replace_and_mark_text_in_range(None, text, Some(at..at), window, cx);
        });
    }

    fn commit(&mut self, text: &str) {
        self.update(|area, window, cx| area.replace_text_in_range(None, text, window, cx));
    }

    fn bounds(&mut self, range: Range<usize>) -> Bounds<Pixels> {
        let viewport = self.viewport();
        self.update(|area, window, cx| area.bounds_for_range(range, viewport, window, cx))
            .expect("the TextArea reports bounds for the requested UTF-16 range")
    }

    fn caret_bounds(&mut self) -> Bounds<Pixels> {
        let offset = self.caret();
        let utf16 = self.text()[..offset].encode_utf16().count();
        self.bounds(utf16..utf16)
    }

    fn line_height_and_padding(&mut self) -> (Pixels, Pixels) {
        let viewport = self.viewport();
        let caret = self.bounds(0..0);
        let padding_y = caret.top() - viewport.top() + self.read(TextArea::scroll_y);
        (caret.size.height, padding_y)
    }

    fn wheel(&mut self, delta_y: f32) {
        let position = self.viewport().center();
        self.wheel_at(position, delta_y);
    }

    fn wheel_at(&mut self, position: Point<Pixels>, delta_y: f32) {
        self.cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(delta_y))),
            ..ScrollEvent::default()
        });
        self.draw();
    }
}

fn fixed_height(cx: &TestAppContext, width: f32, rows: usize, framed: bool) -> Pixels {
    let mut app = cx.new_app();
    let mut reference =
        GrowFixture::open_with(&mut app, width, 720., Sizing::Fixed(rows), framed, false);
    reference.height()
}

struct ThemeFixture(PathBuf);

impl ThemeFixture {
    fn apply(visual: &mut VisualTestContext, density: &str, font: f32) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "yard-text-area-grow-{}-{}.json",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        let settings = serde_json::json!({
            "theme": { "ui_density": density, "ui_font_size": font, "mode": "dark" }
        });
        std::fs::write(&path, settings.to_string()).unwrap();
        visual.update(|window, cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, path.clone());
            yard_ui::apply_theme_setting(cx);
            let font_size = yard_ui::ui_font_size(cx);
            assert_eq!(font_size, px(font));
            window.set_rem_size(font_size);
        });
        Self(path)
    }
}

impl Drop for ThemeFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn a11y_multiline_node(f: &mut GrowFixture) -> (Node, f32) {
    f.cx.update(yard_ui::debug_enable_production_a11y);
    f.draw();
    let (frames, scale) = f.cx.update(|window, cx| {
        (
            yard_ui::debug_take_production_a11y_updates(window, cx),
            window.scale_factor(),
        )
    });
    let node = frames
        .into_iter()
        .flat_map(|update| update.nodes)
        .find_map(|(_, node)| (node.role() == Role::MultilineTextInput).then_some(node))
        .expect("MultilineTextInput node recorded in production a11y snapshot");
    (node, scale)
}

#[gpui::test]
fn empty_height_matches_min_rows_and_placeholder_adds_no_height(cx: &mut TestAppContext) {
    let fixed_1 = fixed_height(cx, 240., 1, false);
    let fixed_3 = fixed_height(cx, 240., 3, false);
    let fixed_1_framed = fixed_height(cx, 240., 1, true);

    {
        let mut app = cx.new_app();
        let mut f = GrowFixture::open(
            &mut app,
            240.,
            Sizing::Auto {
                min: 1,
                max: Some(6),
            },
        );
        assert_height(f.height(), fixed_1, "empty auto_height(1, Some(6))");
        assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
    }
    {
        let mut app = cx.new_app();
        let mut f = GrowFixture::open(
            &mut app,
            240.,
            Sizing::Auto {
                min: 3,
                max: Some(8),
            },
        );
        assert_height(f.height(), fixed_3, "empty auto_height(3, Some(8))");
    }
    {
        let mut app = cx.new_app();
        let mut f = GrowFixture::open(
            &mut app,
            240.,
            Sizing::Auto {
                min: 0,
                max: Some(5),
            },
        );
        assert_height(f.height(), fixed_1, "min_rows=0 clamps to at least 1 row");
    }
    {
        let mut app = cx.new_app();
        let mut f = GrowFixture::open_with(
            &mut app,
            240.,
            720.,
            Sizing::Auto {
                min: 1,
                max: Some(6),
            },
            true,
            false,
        );
        assert_height(
            f.height(),
            fixed_1_framed,
            "framed empty auto_height(1, Some(6)) matches framed fixed rows(1)",
        );
    }

    // A long wrapping placeholder must not make an empty auto-height text area taller.
    let fixed_narrow_1 = fixed_height(cx, 110., 1, false);
    let mut app = cx.new_app();
    let mut f = GrowFixture::open(
        &mut app,
        110.,
        Sizing::Auto {
            min: 1,
            max: Some(6),
        },
    );
    f.update(|area, _, cx| {
        area.set_placeholder(
            "A very long placeholder that wraps across several rows inside a narrow box. "
                .repeat(4),
            cx,
        );
    });
    f.draw();
    let hint =
        f.cx.debug_bounds("yard-text-area-placeholder")
            .expect("placeholder drawn while empty and focused");
    let (line_height, _) = f.line_height_and_padding();
    assert!(
        hint.size.height > line_height,
        "placeholder itself wraps taller than one line ({hint:?})"
    );
    assert_height(
        f.height(),
        fixed_narrow_1,
        "wrapping placeholder must not add height to empty auto-height TextArea",
    );
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
}

#[gpui::test]
fn enter_grows_row_by_row_up_to_max_rows_then_scrolls_inside(cx: &mut TestAppContext) {
    let expected: Vec<Pixels> = (1..=4)
        .map(|rows| fixed_height(cx, 240., rows, false))
        .collect();
    let mut f = GrowFixture::open(
        cx,
        240.,
        Sizing::Auto {
            min: 1,
            max: Some(4),
        },
    );
    let (line_height, _) = f.line_height_and_padding();
    assert_height(f.height(), expected[0], "empty starts at 1 row");
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);

    // Rows 2, 3, 4: each Enter grows by one row in the same draw and never scrolls.
    for row in 2..=4 {
        f.assert_same_draw_height(
            expected[row - 1],
            &format!("Enter grows to row {row}"),
            |f| f.keys("enter"),
        );
        assert_eq!(f.read(TextArea::visual_rows).len(), row);
        assert_eq!(
            f.read(TextArea::scroll_y),
            Pixels::ZERO,
            "row {row} at or below max_rows must not scroll"
        );
        let viewport = f.viewport();
        let caret = f.caret_bounds();
        assert!(
            viewport.contains(&caret.center()),
            "caret must stay visible at row {row}: viewport={viewport:?}, caret={caret:?}"
        );
    }

    // Rows 5 and 6: above max_rows (4), height stays fixed at 4 rows and text scrolls inside.
    for extra in 1..=2 {
        let total = 4 + extra;
        f.assert_same_draw_height(
            expected[3],
            &format!("Enter at row {total} stays clamped at max_rows=4"),
            |f| f.keys("enter"),
        );
        assert_eq!(f.read(TextArea::visual_rows).len(), total);
        assert_height(
            f.read(TextArea::scroll_y),
            line_height * extra as f32,
            &format!("scroll_y advances by {extra} line(s) above max_rows"),
        );
        let viewport = f.viewport();
        let caret = f.caret_bounds();
        assert!(
            viewport.contains(&caret.center()),
            "caret must stay visible while scrolling at row {total}: viewport={viewport:?}, caret={caret:?}"
        );
    }
}

#[gpui::test]
fn soft_wraps_trailing_lf_unlimited_none_and_parent_clip_follow_height_rules(
    cx: &mut TestAppContext,
) {
    let fixed_1 = fixed_height(cx, 110., 1, false);
    let fixed_2 = fixed_height(cx, 110., 2, false);
    let fixed_3 = fixed_height(cx, 110., 3, false);
    let fixed_5 = fixed_height(cx, 110., 5, false);

    // 1. Soft-wrapped rows count toward height and clamp at max_rows.
    {
        let mut app = cx.new_app();
        let mut f = GrowFixture::open(
            &mut app,
            110.,
            Sizing::Auto {
                min: 1,
                max: Some(5),
            },
        );
        let three_row_word = "m".repeat(26);
        f.set_text(&three_row_word);
        let rows = f.read(TextArea::visual_rows).len();
        assert!(
            (2..=4).contains(&rows),
            "expected a single wrapped line of 2..=4 visual rows, got {rows}"
        );
        let expected_wrapped = fixed_height(cx, 110., rows, false);
        assert_height(
            f.height(),
            expected_wrapped,
            "soft-wrapped visual rows determine height",
        );
        assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);

        // Wrapping beyond max_rows=5 clamps at 5 rows and allows scrolling.
        let long_word = "m".repeat(120);
        f.set_text(&long_word);
        assert!(
            f.read(TextArea::visual_rows).len() > 5,
            "long single line wraps past max_rows=5"
        );
        assert_height(
            f.height(),
            fixed_5,
            "soft-wrapped text clamps at max_rows=5",
        );
        f.wheel(-10_000.);
        assert!(
            f.read(TextArea::scroll_y) > Pixels::ZERO,
            "soft-wrapped text above max_rows scrolls"
        );
    }

    // 2. Final LF counts as an extra empty row.
    {
        let mut app = cx.new_app();
        let mut f = GrowFixture::open(
            &mut app,
            110.,
            Sizing::Auto {
                min: 1,
                max: Some(5),
            },
        );
        f.set_text("hello");
        assert_height(f.height(), fixed_1, "single line without trailing LF");
        f.set_text("hello\n");
        assert_eq!(f.read(TextArea::visual_rows).len(), 2);
        assert_height(f.height(), fixed_2, "trailing LF adds one empty row");
        f.set_text("a\nb\n");
        assert_eq!(f.read(TextArea::visual_rows).len(), 3);
        assert_height(f.height(), fixed_3, "two lines plus trailing LF is 3 rows");
    }

    // 3. max_rows = None grows without a limit, starting from min_rows.
    {
        let fixed_2_wide = fixed_height(cx, 240., 2, false);
        let fixed_12_wide = fixed_height(cx, 240., 12, false);
        let mut app = cx.new_app();
        let mut f = GrowFixture::open(&mut app, 240., Sizing::Auto { min: 2, max: None });
        assert_height(f.height(), fixed_2_wide, "empty auto_height(2, None)");
        f.set_text("one");
        assert_height(
            f.height(),
            fixed_2_wide,
            "single line stays at min_rows=2 when max_rows=None",
        );
        let twelve = format!("{}row12", "row\n".repeat(11));
        f.set_text(&twelve);
        assert_eq!(f.read(TextArea::visual_rows).len(), 12);
        assert_height(
            f.height(),
            fixed_12_wide,
            "auto_height(2, None) grows to 12 rows without capping",
        );
        assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
    }

    // 4. Parent giving less height clips the text area as today; viewport & reveal use it.
    {
        let clip_height = fixed_height(cx, 240., 2, false);
        let mut app = cx.new_app();
        let mut f = GrowFixture::open(
            &mut app,
            240.,
            Sizing::Auto {
                min: 1,
                max: Some(8),
            },
        );
        let (line_height, padding_y) = f.line_height_and_padding();
        f.host.update(&mut f.cx, |host, cx| {
            host.max_height = Some(clip_height);
            cx.notify();
        });
        let text = format!("{}last", "line\n".repeat(7));
        f.set_text(&text);
        f.keys("right");
        f.draw();
        let clip =
            f.cx.debug_bounds("grow-test-clip")
                .expect("clip parent bounds");
        assert_height(clip.size.height, clip_height, "clip parent holds 2 rows");
        let caret = f.caret_bounds();
        assert_height(
            caret.bottom(),
            clip.top() + clip_height - padding_y,
            "caret reveals inside parent's clipped height",
        );
        assert_height(
            f.read(TextArea::scroll_y),
            line_height * 6.,
            "scroll limit respects parent's clipped 2-row viewport for 8 rows",
        );
    }
}

#[gpui::test]
fn every_edit_path_changes_height_in_the_same_draw(cx: &mut TestAppContext) {
    let h: Vec<Pixels> = (1..=6)
        .map(|rows| fixed_height(cx, 110., rows, false))
        .collect();
    let mut f = GrowFixture::open(
        cx,
        110.,
        Sizing::Auto {
            min: 1,
            max: Some(6),
        },
    );

    // Discover the exact single-row character capacity at width 110 so one typed char wraps.
    f.set_text(&"m".repeat(24));
    let boundary = f.read(TextArea::visual_rows)[0].end;
    assert!(boundary > 2, "row 1 must hold several characters");
    let almost_full = "m".repeat(boundary);
    f.set_text(&almost_full);
    assert_eq!(f.read(TextArea::visual_rows).len(), 1);
    assert_height(f.height(), h[0], "full single row before typing wrap char");

    // 1. Typing one character that wraps grows to 2 rows in the same draw.
    f.assert_same_draw_height(h[1], "typing wrap character grows in same draw", |f| {
        f.cx.simulate_input("m");
    });
    assert_eq!(f.read(TextArea::visual_rows).len(), 2);

    // Backspace shrinks back to 1 row in the same draw.
    f.assert_same_draw_height(h[0], "backspace shrinks in same draw", |f| {
        f.keys("backspace");
    });

    // 2. Enter grows in the same draw.
    f.set_text("a");
    assert_height(f.height(), h[0], "reset to 1 row before Enter");
    f.assert_same_draw_height(h[1], "Enter grows to 2 rows in same draw", |f| {
        f.keys("enter");
    });

    // 3. Paste grows to 4 rows in the same draw.
    f.set_text("");
    f.assert_same_draw_height(h[3], "paste 4 lines grows in same draw", |f| {
        f.paste("p1\np2\np3\np4");
    });
    assert_eq!(f.text(), "p1\np2\np3\np4");

    // 4. Cut shrinks from 4 rows to 2 rows in the same draw.
    for _ in 0..6 {
        f.keys("shift-left");
    }
    assert_eq!(f.read(TextArea::selection), 5..11);
    f.assert_same_draw_height(h[1], "cut 2 lines shrinks in same draw", |f| {
        f.shortcut("x");
    });
    assert_eq!(f.text(), "p1\np2");

    // 5. Undo restores 4 rows in the same draw.
    f.assert_same_draw_height(h[3], "undo restores 4 rows in same draw", |f| {
        f.shortcut("z");
    });
    assert_eq!(f.text(), "p1\np2\np3\np4");

    // 6. Redo shrinks back to 2 rows in the same draw.
    f.assert_same_draw_height(h[1], "redo shrinks back to 2 rows in same draw", |f| {
        f.shortcut("shift-z");
    });
    assert_eq!(f.text(), "p1\np2");

    // Cut all shrinks back to min_rows=1 in the same draw.
    f.shortcut("a");
    f.assert_same_draw_height(h[0], "cut all shrinks to min_rows in same draw", |f| {
        f.shortcut("x");
    });
    assert_eq!(f.text(), "");

    // 7. IME preedit and commit through EntityInputHandler resize in the same draw.
    f.assert_same_draw_height(h[2], "IME preedit grows to 3 rows in same draw", |f| {
        f.mark("m1\nm2\nm3");
    });
    assert_eq!(f.text(), "m1\nm2\nm3");

    f.assert_same_draw_height(h[4], "IME commit grows to 5 rows in same draw", |f| {
        f.commit("c1\nc2\nc3\nc4\nc5");
    });
    assert_eq!(f.text(), "c1\nc2\nc3\nc4\nc5");

    // Multi-char single text-input chunk also resizes in the same draw.
    f.set_text("");
    f.assert_same_draw_height(h[2], "type_chunk grows to 3 rows in same draw", |f| {
        f.type_chunk("x\ny\nz");
    });

    // 8. set_text grows and set_text("") clears back to min_rows in the same draw.
    let changed_before = f.changed.get();
    f.assert_same_draw_height(h[3], "set_text grows to 4 rows in same draw", |f| {
        f.update(|area, _, cx| area.set_text("s1\ns2\ns3\ns4", cx));
    });
    assert_eq!(f.changed.get(), changed_before + 1);
    f.assert_same_draw_height(
        h[0],
        "set_text(\"\") shrinks back to min_rows in same draw",
        |f| {
            f.update(|area, _, cx| area.set_text("", cx));
        },
    );
    assert_eq!(f.changed.get(), changed_before + 2);
}

#[gpui::test]
fn width_change_reflows_and_resizes_in_the_same_draw_with_no_stale_frame(cx: &mut TestAppContext) {
    let mut f = GrowFixture::open(
        cx,
        480.,
        Sizing::Auto {
            min: 1,
            max: Some(8),
        },
    );
    let sentence = "word ".repeat(10);
    f.set_text(&sentence);
    assert_eq!(
        f.read(TextArea::visual_rows).len(),
        1,
        "sentence fits on 1 row at wide width"
    );
    let wide_1 = fixed_height(cx, 480., 1, false);
    assert_height(f.height(), wide_1, "wide initial 1 row");

    // Measure expected wrapped row count at narrow width from a fixed reference area.
    let narrow_rows = {
        let mut ref_app = cx.new_app();
        let mut r = GrowFixture::open(&mut ref_app, 110., Sizing::Fixed(8));
        r.set_text(&sentence);
        r.read(TextArea::visual_rows).len()
    };
    assert!(
        (3..=7).contains(&narrow_rows),
        "narrow width must reflow into 3..=7 rows, got {narrow_rows}"
    );
    let narrow_expected = fixed_height(cx, 110., narrow_rows, false);

    // Narrow: single draw_once must produce the new taller height immediately, zero stale frames.
    let changed_before_reflow = f.changed.get();
    f.draw();
    f.clear_frame_heights();
    f.set_width(110.);
    if f.recorded_heights().is_empty() {
        f.draw_once();
    }
    let narrow_frames = f.recorded_heights();
    assert!(!narrow_frames.is_empty());
    for (index, &height) in narrow_frames.iter().enumerate() {
        assert!(
            approx(height, narrow_expected),
            "narrowing frame {index} had stale height {height:?}, expected {narrow_expected:?} (frames={narrow_frames:?})"
        );
    }
    assert_eq!(f.read(TextArea::visual_rows).len(), narrow_rows);
    assert_eq!(
        f.changed.get(),
        changed_before_reflow,
        "width reflow must not emit TextInputEvent::Changed"
    );

    // Widen back: single draw_once must immediately shrink back to 1 row, zero stale frames.
    f.draw();
    f.clear_frame_heights();
    f.set_width(480.);
    if f.recorded_heights().is_empty() {
        f.draw_once();
    }
    let wide_frames = f.recorded_heights();
    assert!(!wide_frames.is_empty());
    for (index, &height) in wide_frames.iter().enumerate() {
        assert!(
            approx(height, wide_1),
            "widening frame {index} had stale height {height:?}, expected {wide_1:?} (frames={wide_frames:?})"
        );
    }
    assert_eq!(f.read(TextArea::visual_rows).len(), 1);

    // Narrow past max_rows (clamps & scrolls keeping caret visible), then widen back below max_rows.
    let mut app = cx.new_app();
    let mut capped = GrowFixture::open(
        &mut app,
        480.,
        Sizing::Auto {
            min: 1,
            max: Some(3),
        },
    );
    let long = "word ".repeat(24);
    capped.set_text(&long);
    let wide_rows = capped.read(TextArea::visual_rows).len();
    assert!(
        wide_rows <= 3,
        "fits under max_rows=3 when wide: {wide_rows}"
    );
    let wide_expected = fixed_height(cx, 480., wide_rows, false);
    let capped_3 = fixed_height(cx, 110., 3, false);

    capped.assert_same_draw_height(capped_3, "narrowing past max_rows clamps at 3 rows", |f| {
        f.set_width(110.);
    });
    assert!(capped.read(TextArea::visual_rows).len() > 3);
    capped.keys("right");
    capped.draw();
    assert!(
        capped.viewport().contains(&capped.caret_bounds().center()),
        "caret remains in view after narrowing past max_rows"
    );
    assert!(capped.read(TextArea::scroll_y) > Pixels::ZERO);

    capped.assert_same_draw_height(
        wide_expected,
        "widening back under max_rows shrinks and resets scroll",
        |f| f.set_width(480.),
    );
    assert_eq!(capped.read(TextArea::scroll_y), Pixels::ZERO);
}

#[gpui::test]
fn scrolling_above_limit_leaves_no_gap_resets_at_top_and_bubbles_wheel_to_parent(
    cx: &mut TestAppContext,
) {
    let fixed_2 = fixed_height(cx, 240., 2, false);
    let fixed_3 = fixed_height(cx, 240., 3, false);

    // 1. Under limit: wheel goes straight to parent, scroll_y stays 0.
    {
        let mut app = cx.new_app();
        let mut f = GrowFixture::open(
            &mut app,
            240.,
            Sizing::Auto {
                min: 1,
                max: Some(4),
            },
        );
        f.set_text("line1\nline2");
        assert_height(f.height(), fixed_2, "2 lines under max_rows=4");
        let before = f.parent_wheels.get();
        f.wheel(-40.);
        f.wheel(40.);
        assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
        assert_eq!(
            f.parent_wheels.get(),
            before + 2,
            "wheel must reach parent when content fits without scrolling"
        );
    }

    // 2. Deleting lines above the limit leaves no empty gap under the last row,
    //    and shrinking back under the limit returns scroll_y to 0.
    {
        let mut app = cx.new_app();
        let mut f = GrowFixture::open(
            &mut app,
            240.,
            Sizing::Auto {
                min: 1,
                max: Some(3),
            },
        );
        let (line_height, padding_y) = f.line_height_and_padding();
        f.set_text("row0\nrow1\nrow2\nrow3\nrow4\nrow5\nrow6\nrow7");
        f.keys("right");
        f.draw();
        assert_height(f.height(), fixed_3, "8 lines clamped at 3 rows");
        assert_height(
            f.read(TextArea::scroll_y),
            line_height * 5.,
            "scrolled to show last 3 of 8 rows",
        );

        // Delete the last 2 lines ("\nrow6\nrow7", 10 bytes): 6 lines remain (> max_rows=3).
        for _ in 0..10 {
            f.keys("shift-left");
        }
        f.keys("backspace");
        f.draw();
        assert_eq!(f.text(), "row0\nrow1\nrow2\nrow3\nrow4\nrow5");
        assert_height(f.height(), fixed_3, "6 lines still clamped at 3 rows");
        assert_height(
            f.read(TextArea::scroll_y),
            line_height * 3.,
            "scroll_y clamps to 3 * line_height with no empty gap beneath row5",
        );
        let viewport = f.viewport();
        let last_row = f.caret_bounds();
        assert_height(
            last_row.bottom(),
            viewport.bottom() - padding_y,
            "last row sits flush at inner viewport bottom (no empty gap)",
        );

        // Delete 4 more lines ("\nrow2\nrow3\nrow4\nrow5", 20 bytes): 2 lines remain (< max_rows=3).
        for _ in 0..20 {
            f.keys("shift-left");
        }
        f.keys("backspace");
        f.draw();
        assert_eq!(f.text(), "row0\nrow1");
        assert_height(f.height(), fixed_2, "shrunk back under limit to 2 rows");
        assert_eq!(
            f.read(TextArea::scroll_y),
            Pixels::ZERO,
            "shrinking under limit resets scroll_y to top"
        );
        let top_row = f.bounds(0..0);
        let viewport = f.viewport();
        assert_height(
            top_row.top(),
            viewport.top() + padding_y,
            "first row sits at inner viewport top after returning under limit",
        );
    }

    // 3. Above limit: wheel scrolls inside without bubbling, bubbles at both top and bottom
    //    limits, and typing reveals the caret again.
    {
        let mut app = cx.new_app();
        let mut f = GrowFixture::open(
            &mut app,
            240.,
            Sizing::Auto {
                min: 1,
                max: Some(3),
            },
        );
        let text = "abcd\n".repeat(10);
        f.set_text(&text);
        f.keys("right");
        f.draw();
        let bottom = f.read(TextArea::scroll_y);
        assert!(bottom > Pixels::ZERO);

        // At bottom limit, downward wheel reaches parent.
        let before_bottom = f.parent_wheels.get();
        f.wheel(-40.);
        assert_eq!(f.read(TextArea::scroll_y), bottom);
        assert_eq!(
            f.parent_wheels.get(),
            before_bottom + 1,
            "wheel down at bottom limit must bubble to parent"
        );

        // Scroll partway up: consumed by TextArea, not parent.
        let before_mid = f.parent_wheels.get();
        f.wheel(f32::from(bottom) / 2.);
        assert!(f.read(TextArea::scroll_y) < bottom);
        assert_eq!(
            f.parent_wheels.get(),
            before_mid,
            "inner scroll must consume wheel before reaching top"
        );

        // Scroll to top limit, then extra wheel up reaches parent.
        f.wheel(10_000.);
        assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
        let before_top = f.parent_wheels.get();
        f.wheel(40.);
        assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
        assert_eq!(
            f.parent_wheels.get(),
            before_top + 1,
            "wheel up at top limit must bubble to parent"
        );

        // Typing while scrolled away brings the caret back into view.
        f.cx.simulate_input("z");
        f.draw();
        assert_eq!(f.text(), format!("{text}z"));
        assert_eq!(f.read(TextArea::scroll_y), bottom);
        assert!(f.viewport().contains(&f.caret_bounds().center()));
    }
}

fn assert_clipped_wheel_round_trip(
    cx: &TestAppContext,
    sizing: Sizing,
    total_rows: usize,
    clip_rows: usize,
    step_rows: usize,
    label: &str,
) {
    let clip_height = fixed_height(cx, 240., clip_rows, false);
    let mut app = cx.new_app();
    let mut f = GrowFixture::open(&mut app, 240., sizing);
    let (line_height, _) = f.line_height_and_padding();
    f.host.update(&mut f.cx, |host, cx| {
        host.max_height = Some(clip_height);
        cx.notify();
    });
    let text = (1..=total_rows)
        .map(|row| format!("row {row}"))
        .collect::<Vec<_>>()
        .join("\n");
    f.set_text(&text);
    f.keys("right");
    f.draw();

    assert_eq!(
        f.read(TextArea::visual_rows).len(),
        total_rows,
        "{label}: text must have {total_rows} visual rows"
    );
    let clip =
        f.cx.debug_bounds("grow-test-clip")
            .expect("clip parent bounds");
    assert_height(
        clip.size.height,
        clip_height,
        &format!("{label}: clip parent holds {clip_rows} rows"),
    );

    let max_scroll_rows = total_rows - clip_rows;
    let bottom = f.read(TextArea::scroll_y);
    assert_height(
        bottom,
        line_height * max_scroll_rows as f32,
        &format!("{label}: starts scrolled to bottom ({max_scroll_rows} hidden rows)"),
    );
    let wheel_pos = clip.center();
    let step = f32::from(line_height) * step_rows as f32;
    let expected_steps = max_scroll_rows.div_ceil(step_rows);

    // 1. Wheel up from the end scrolls inside until top without reaching parent.
    let parent_before_up = f.parent_wheels.get();
    let mut up_steps = 0;
    while f.read(TextArea::scroll_y) > Pixels::ZERO {
        let prev = f.read(TextArea::scroll_y);
        f.wheel_at(wheel_pos, step);
        let now = f.read(TextArea::scroll_y);
        up_steps += 1;
        assert!(
            now < prev,
            "{label}: wheel up step {up_steps} must scroll toward top (prev={prev:?}, now={now:?}, parent_wheels={})",
            f.parent_wheels.get() - parent_before_up
        );
        assert_eq!(
            f.parent_wheels.get(),
            parent_before_up,
            "{label}: wheel up step {up_steps} before reaching top must not reach parent"
        );
        assert!(
            up_steps <= expected_steps,
            "{label}: wheel up took more than {expected_steps} steps"
        );
    }
    assert_eq!(
        up_steps, expected_steps,
        "{label}: expected {expected_steps} inner wheel-up steps to reach top"
    );
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);

    // Only at the top do wheel-up events reach the parent.
    f.wheel_at(wheel_pos, 40.);
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
    assert_eq!(
        f.parent_wheels.get(),
        parent_before_up + 1,
        "{label}: wheel up at top limit must reach parent"
    );
    f.wheel_at(wheel_pos, 40.);
    assert_eq!(
        f.parent_wheels.get(),
        parent_before_up + 2,
        "{label}: repeated wheel up at top limit must reach parent"
    );

    // 2. Wheel down from the top scrolls inside until end without reaching parent.
    let parent_before_down = f.parent_wheels.get();
    let mut down_steps = 0;
    while !approx(f.read(TextArea::scroll_y), bottom) {
        let prev = f.read(TextArea::scroll_y);
        f.wheel_at(wheel_pos, -step);
        let now = f.read(TextArea::scroll_y);
        down_steps += 1;
        assert!(
            now > prev,
            "{label}: wheel down step {down_steps} must scroll toward bottom (prev={prev:?}, now={now:?}, parent_wheels={})",
            f.parent_wheels.get() - parent_before_down
        );
        assert_eq!(
            f.parent_wheels.get(),
            parent_before_down,
            "{label}: wheel down step {down_steps} before reaching bottom must not reach parent"
        );
        assert!(
            down_steps <= expected_steps,
            "{label}: wheel down took more than {expected_steps} steps"
        );
    }
    assert_eq!(
        down_steps, expected_steps,
        "{label}: expected {expected_steps} inner wheel-down steps to reach bottom"
    );
    assert_height(
        f.read(TextArea::scroll_y),
        bottom,
        &format!("{label}: reached bottom limit after wheeling down"),
    );

    // Only at the bottom do wheel-down events reach the parent.
    f.wheel_at(wheel_pos, -40.);
    assert_height(
        f.read(TextArea::scroll_y),
        bottom,
        &format!("{label}: stays at bottom limit"),
    );
    assert_eq!(
        f.parent_wheels.get(),
        parent_before_down + 1,
        "{label}: wheel down at bottom limit must reach parent"
    );
    f.wheel_at(wheel_pos, -40.);
    assert_eq!(
        f.parent_wheels.get(),
        parent_before_down + 2,
        "{label}: repeated wheel down at bottom limit must reach parent"
    );
}

#[gpui::test]
fn wheel_in_clipping_parent_scrolls_bounded_auto_height_both_ways_before_bubbling(
    cx: &mut TestAppContext,
) {
    assert_clipped_wheel_round_trip(
        cx,
        Sizing::Auto {
            min: 1,
            max: Some(8),
        },
        8,
        2,
        2,
        "auto_height(1, Some(8)) with 8 rows in 2-row clip",
    );
}

#[gpui::test]
fn wheel_in_clipping_parent_never_scrolls_unlimited_auto_height(cx: &mut TestAppContext) {
    let clip_height = fixed_height(cx, 240., 3, false);
    let full_height = fixed_height(cx, 240., 20, false);
    let mut app = cx.new_app();
    let mut f = GrowFixture::open(&mut app, 240., Sizing::Auto { min: 1, max: None });
    f.host.update(&mut f.cx, |host, cx| {
        host.max_height = Some(clip_height);
        cx.notify();
    });

    let text = (1..=19)
        .map(|row| format!("row {row}"))
        .collect::<Vec<_>>()
        .join("\n");
    f.set_text(&text);
    f.keys("enter");
    f.cx.simulate_input("row 20");
    f.draw();

    assert_eq!(
        f.read(TextArea::visual_rows).len(),
        20,
        "unlimited text area must have 20 visual rows"
    );
    assert_eq!(
        f.caret(),
        f.text().len(),
        "caret must be at the end after typing row 20"
    );
    assert_height(
        f.height(),
        full_height,
        "auto_height(1, None) stays as tall as all 20 rows inside a 3-row clip parent",
    );
    let clip =
        f.cx.debug_bounds("grow-test-clip")
            .expect("clip parent bounds");
    assert_height(clip.size.height, clip_height, "clip parent holds 3 rows");
    assert_eq!(
        f.read(TextArea::scroll_y),
        Pixels::ZERO,
        "auto_height(1, None) in a clipping parent must keep scroll_y at 0 after typing at the end"
    );

    let wheel_pos = clip.center();
    let mut expected_wheels = f.parent_wheels.get();
    for (step, delta_y) in [
        ("wheel down 40", -40.),
        ("wheel down 120", -120.),
        ("wheel down 1000", -1_000.),
        ("wheel up 40", 40.),
        ("wheel up 120", 120.),
        ("wheel up 1000", 1_000.),
        ("wheel down again", -80.),
        ("wheel up again", 80.),
    ] {
        f.wheel_at(wheel_pos, delta_y);
        expected_wheels += 1;
        assert_eq!(
            f.parent_wheels.get(),
            expected_wheels,
            "{step}: every wheel event on auto_height(1, None) in a clipping parent must reach parent"
        );
        assert_eq!(
            f.read(TextArea::scroll_y),
            Pixels::ZERO,
            "{step}: scroll_y must stay 0 throughout"
        );
    }
}

#[gpui::test]
fn wheel_in_unclipped_auto_height_always_reaches_parent(cx: &mut TestAppContext) {
    // 1. Bounded auto_height(1, Some(8)), unclipped and under its limit (and at exact limit):
    //    never consumes wheel; parent receives every event.
    {
        let mut app = cx.new_app();
        let mut f = GrowFixture::open(
            &mut app,
            240.,
            Sizing::Auto {
                min: 1,
                max: Some(8),
            },
        );
        f.set_text("r1\nr2\nr3\nr4");
        assert!(
            f.viewport().bottom() <= px(720.),
            "4-row area must not be clipped by window"
        );
        let before = f.parent_wheels.get();
        f.wheel(-40.);
        f.wheel(-120.);
        f.wheel(40.);
        f.wheel(120.);
        assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
        assert_eq!(
            f.parent_wheels.get(),
            before + 4,
            "unclipped area under limit must let every wheel event reach parent"
        );

        let eight = (1..=8)
            .map(|row| format!("row {row}"))
            .collect::<Vec<_>>()
            .join("\n");
        f.set_text(&eight);
        f.keys("right");
        f.draw();
        assert!(
            f.viewport().bottom() <= px(720.),
            "8-row area must not be clipped by window"
        );
        let before_exact = f.parent_wheels.get();
        f.wheel(-40.);
        f.wheel(40.);
        assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
        assert_eq!(
            f.parent_wheels.get(),
            before_exact + 2,
            "unclipped area at exact max_rows limit must let every wheel event reach parent"
        );
    }

    // 2. Unlimited auto_height(1, None) with its full height given (20 rows):
    //    never consumes wheel; parent receives every event.
    {
        let mut app = cx.new_app();
        let mut f = GrowFixture::open(&mut app, 240., Sizing::Auto { min: 1, max: None });
        let twenty = (1..=20)
            .map(|row| format!("row {row}"))
            .collect::<Vec<_>>()
            .join("\n");
        f.set_text(&twenty);
        f.keys("right");
        f.draw();
        assert_eq!(f.read(TextArea::visual_rows).len(), 20);
        assert!(
            f.viewport().bottom() <= px(720.),
            "20-row unlimited area must receive its full height in the 720px window"
        );
        let before = f.parent_wheels.get();
        f.wheel(-40.);
        f.wheel(-120.);
        f.wheel(40.);
        f.wheel(120.);
        assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
        assert_eq!(
            f.parent_wheels.get(),
            before + 4,
            "unclipped unlimited area with full height must let every wheel event reach parent"
        );
    }
}

#[gpui::test]
fn visual_row_count_matches_visual_rows_across_typing_width_empty_and_final_lf(
    cx: &mut TestAppContext,
) {
    let assert_count = |f: &mut GrowFixture, context: &str| -> usize {
        let rows_len = f.read(TextArea::visual_rows).len();
        let count = f.read(TextArea::visual_row_count);
        assert_eq!(
            count, rows_len,
            "{context}: visual_row_count() ({count}) must equal visual_rows().len() ({rows_len})"
        );
        count
    };

    // 1. Empty text (including when min_rows > 1: visual_row_count tracks text rows, not min_rows).
    {
        let mut app = cx.new_app();
        let mut f = GrowFixture::open(
            &mut app,
            240.,
            Sizing::Auto {
                min: 3,
                max: Some(6),
            },
        );
        assert_eq!(assert_count(&mut f, "empty with min_rows=3"), 1);
    }

    // 2. Typing, soft wrapping, Enter past max_rows (unclamped), backspace, and clearing to empty.
    let mut f = GrowFixture::open(
        cx,
        110.,
        Sizing::Auto {
            min: 1,
            max: Some(4),
        },
    );
    assert_eq!(assert_count(&mut f, "empty initial auto_height"), 1);

    f.cx.simulate_input("hi");
    f.draw();
    assert_eq!(assert_count(&mut f, "after typing short text"), 1);

    // Type enough characters to soft-wrap across multiple rows at width 110.
    f.cx.simulate_input(&"m".repeat(24));
    f.draw();
    let wrapped = assert_count(&mut f, "after typing soft-wrapped text");
    assert!(
        wrapped >= 2,
        "expected soft wrap to produce >= 2 visual rows, got {wrapped}"
    );

    // Enter past max_rows=4: visual_row_count reports all visual rows, not clamped at max_rows.
    for _ in 0..4 {
        f.keys("enter");
        f.cx.simulate_input("line");
        f.draw();
        assert_count(&mut f, "after typing Enter and line");
    }
    let above_max = assert_count(&mut f, "above max_rows=4");
    assert!(
        above_max > 4,
        "visual_row_count must report total visual rows above max_rows=4, got {above_max}"
    );

    // Backspace deletes back down and stays in sync.
    f.shortcut("a");
    f.keys("backspace");
    f.draw();
    assert_eq!(assert_count(&mut f, "after clearing via backspace"), 1);

    // 3. Final LF adds an empty visual row.
    f.set_text("hello");
    assert_eq!(assert_count(&mut f, "single line without final LF"), 1);

    f.keys("enter");
    f.draw();
    assert_eq!(assert_count(&mut f, "typing Enter adds final LF row"), 2);

    f.set_text("\n");
    assert_eq!(assert_count(&mut f, "lone final LF"), 2);

    f.set_text("a\nb\n");
    assert_eq!(assert_count(&mut f, "two lines with final LF"), 3);

    f.set_text("");
    assert_eq!(assert_count(&mut f, "set_text(\"\") back to empty"), 1);

    // 4. Width changes reflow and update visual_row_count in sync with visual_rows().len().
    f.set_width(480.);
    f.set_text(&"word ".repeat(10));
    assert_eq!(assert_count(&mut f, "wide width fits on 1 row"), 1);

    f.set_width(110.);
    f.draw();
    let narrow = assert_count(&mut f, "after narrowing to 110px");
    assert!(
        narrow >= 3,
        "narrowing to 110px must reflow into >= 3 rows, got {narrow}"
    );

    f.set_width(80.);
    f.draw();
    let narrower = assert_count(&mut f, "after narrowing to 80px past max_rows=4");
    assert!(
        narrower > 4,
        "narrowing to 80px must exceed max_rows=4, got {narrower}"
    );

    f.set_width(480.);
    f.draw();
    assert_eq!(assert_count(&mut f, "after widening back to 480px"), 1);

    // 5. Fixed .rows(3) TextArea also tracks visual_row_count accurately.
    {
        let mut app = cx.new_app();
        let mut fixed = GrowFixture::open(&mut app, 480., Sizing::Fixed(3));
        assert_eq!(assert_count(&mut fixed, "fixed empty"), 1);

        fixed.set_text("one\ntwo\nthree\nfour\n");
        assert_eq!(assert_count(&mut fixed, "fixed 4 lines + final LF"), 5);

        fixed.set_text(&"word ".repeat(10));
        assert_eq!(assert_count(&mut fixed, "fixed wide single row"), 1);

        fixed.set_width(110.);
        fixed.draw();
        let fixed_narrow = assert_count(&mut fixed, "fixed after narrowing");
        assert!(
            fixed_narrow >= 3,
            "fixed narrow must reflow into >= 3 rows, got {fixed_narrow}"
        );
    }
}

#[gpui::test]
fn mode_switching_between_rows_and_auto_height_works_at_build_and_runtime(cx: &mut TestAppContext) {
    let fixed_1 = fixed_height(cx, 240., 1, false);
    let fixed_3 = fixed_height(cx, 240., 3, false);
    let fixed_4 = fixed_height(cx, 240., 4, false);
    let fixed_5 = fixed_height(cx, 240., 5, false);
    let fixed_6 = fixed_height(cx, 240., 6, false);
    let fixed_7 = fixed_height(cx, 240., 7, false);

    // Builder: .auto_height(..) followed by .rows(4) -> fixed at 4 rows.
    {
        let mut app = cx.new_app();
        let mut f = GrowFixture::open(
            &mut app,
            240.,
            Sizing::AutoThenFixed {
                min: 1,
                max: Some(6),
                rows: 4,
            },
        );
        assert_height(
            f.height(),
            fixed_4,
            "empty .auto_height().rows(4) is fixed 4",
        );
        f.set_text("1\n2\n3\n4\n5\n6\n7");
        assert_height(
            f.height(),
            fixed_4,
            "7 lines .auto_height().rows(4) stays fixed 4",
        );
    }

    // Builder: .rows(4) followed by .auto_height(1, Some(6)) -> auto-height.
    {
        let mut app = cx.new_app();
        let mut f = GrowFixture::open(
            &mut app,
            240.,
            Sizing::FixedThenAuto {
                rows: 4,
                min: 1,
                max: Some(6),
            },
        );
        assert_height(
            f.height(),
            fixed_1,
            "empty .rows(4).auto_height(1, Some(6)) is 1 row",
        );
        f.set_text("1\n2\n3\n4\n5");
        assert_height(f.height(), fixed_5, "5 lines grows to 5 rows");
        f.set_text("1\n2\n3\n4\n5\n6\n7\n8");
        assert_height(f.height(), fixed_6, "8 lines clamps at 6 rows");
    }

    // Runtime switching: set_auto_height and set_rows take effect in the same draw.
    let mut app = cx.new_app();
    let mut f = GrowFixture::open(&mut app, 240., Sizing::Fixed(4));
    f.set_text("single");
    assert_height(f.height(), fixed_4, "starts fixed at 4 rows");

    f.assert_same_draw_height(
        fixed_1,
        "set_auto_height(1, Some(5)) shrinks to 1 row",
        |f| {
            f.update(|area, _, cx| area.set_auto_height(1, Some(5), cx));
        },
    );

    f.set_text("1\n2\n3");
    assert_height(f.height(), fixed_3, "grows to 3 rows in auto mode");

    f.set_text("1\n2\n3\n4\n5\n6\n7");
    assert_height(f.height(), fixed_5, "clamps at 5 rows in auto mode");
    f.wheel(-10_000.);
    assert!(f.read(TextArea::scroll_y) > Pixels::ZERO);

    f.assert_same_draw_height(
        fixed_7,
        "set_auto_height(2, None) expands to all 7 rows",
        |f| f.update(|area, _, cx| area.set_auto_height(2, None, cx)),
    );
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);

    f.assert_same_draw_height(fixed_3, "set_rows(3) switches back to fixed 3 rows", |f| {
        f.update(|area, _, cx| area.set_rows(3, cx));
    });
    f.set_text("");
    assert_height(
        f.height(),
        fixed_3,
        "clearing text stays at fixed 3 rows after set_rows(3)",
    );

    f.assert_same_draw_height(
        fixed_1,
        "set_rows(0) clamps to 1 row without panicking",
        |f| {
            f.update(|area, _, cx| area.set_rows(0, cx));
        },
    );
}

#[gpui::test]
fn max_rows_below_min_rows_uses_min_rows_without_panicking(cx: &mut TestAppContext) {
    let fixed_1 = fixed_height(cx, 240., 1, false);
    let fixed_3 = fixed_height(cx, 240., 3, false);
    let fixed_4 = fixed_height(cx, 240., 4, false);
    let fixed_5 = fixed_height(cx, 240., 5, false);

    // Builder: max_rows < min_rows
    {
        let mut app = cx.new_app();
        let mut f = GrowFixture::open(
            &mut app,
            240.,
            Sizing::Auto {
                min: 4,
                max: Some(2),
            },
        );
        assert_height(
            f.height(),
            fixed_4,
            "auto_height(4, Some(2)) empty uses min_rows=4",
        );
        f.set_text(&"line\n".repeat(10));
        assert_height(
            f.height(),
            fixed_4,
            "auto_height(4, Some(2)) with 11 lines stays at min_rows=4",
        );
        f.wheel(-10_000.);
        assert!(f.read(TextArea::scroll_y) > Pixels::ZERO);
    }

    // Builder: max_rows = Some(0) < min_rows = 3
    {
        let mut app = cx.new_app();
        let mut f = GrowFixture::open(
            &mut app,
            240.,
            Sizing::Auto {
                min: 3,
                max: Some(0),
            },
        );
        assert_height(
            f.height(),
            fixed_3,
            "auto_height(3, Some(0)) uses min_rows=3",
        );
        f.set_text(&"line\n".repeat(8));
        assert_height(
            f.height(),
            fixed_3,
            "auto_height(3, Some(0)) stays at 3 rows",
        );
    }

    // Builder: (0, Some(0)) -> min clamps to 1, max clamps to 1.
    {
        let mut app = cx.new_app();
        let mut f = GrowFixture::open(
            &mut app,
            240.,
            Sizing::Auto {
                min: 0,
                max: Some(0),
            },
        );
        assert_height(
            f.height(),
            fixed_1,
            "auto_height(0, Some(0)) clamps to 1 row",
        );
        f.set_text("a\nb\nc\nd");
        assert_height(
            f.height(),
            fixed_1,
            "auto_height(0, Some(0)) stays at 1 row",
        );
    }

    // Runtime: set_auto_height(5, Some(2), cx)
    {
        let mut app = cx.new_app();
        let mut f = GrowFixture::open(
            &mut app,
            240.,
            Sizing::Auto {
                min: 1,
                max: Some(6),
            },
        );
        f.update(|area, _, cx| area.set_auto_height(5, Some(2), cx));
        f.draw();
        assert_height(
            f.height(),
            fixed_5,
            "set_auto_height(5, Some(2)) uses min_rows=5",
        );
        f.set_text(&"line\n".repeat(8));
        assert_height(
            f.height(),
            fixed_5,
            "set_auto_height(5, Some(2)) clamps at 5 rows",
        );
        f.wheel(-10_000.);
        assert!(f.read(TextArea::scroll_y) > Pixels::ZERO);
    }
}

#[gpui::test]
fn compact_comfortable_density_and_larger_ui_font_keep_auto_heights_aligned(
    cx: &mut TestAppContext,
) {
    let mut single_row_heights = Vec::new();
    for (density, font) in [
        ("compact", 16.),
        ("default", 16.),
        ("comfortable", 16.),
        ("default", 24.),
        ("comfortable", 24.),
    ] {
        let fixed_for = |rows: usize| {
            let mut app = cx.new_app();
            let mut reference = GrowFixture::open(&mut app, 240., Sizing::Fixed(rows));
            let _theme = ThemeFixture::apply(&mut reference.cx, density, font);
            reference.draw();
            reference.height()
        };
        let fixed_1 = fixed_for(1);
        let fixed_3 = fixed_for(3);
        let fixed_5 = fixed_for(5);

        let mut app = cx.new_app();
        let mut f = GrowFixture::open(
            &mut app,
            240.,
            Sizing::Auto {
                min: 1,
                max: Some(5),
            },
        );
        let _theme = ThemeFixture::apply(&mut f.cx, density, font);
        f.draw();

        assert_height(
            f.height(),
            fixed_1,
            &format!("{density} @ {font}px: empty height matches fixed rows(1)"),
        );
        single_row_heights.push(((density, font), f.height()));

        f.set_text("one\ntwo\nthree");
        assert_height(
            f.height(),
            fixed_3,
            &format!("{density} @ {font}px: 3 lines match fixed rows(3)"),
        );

        f.set_text("1\n2\n3\n4\n5\n6\n7\n8");
        assert_height(
            f.height(),
            fixed_5,
            &format!("{density} @ {font}px: 8 lines clamp to fixed rows(5)"),
        );
    }

    let compact_16 = single_row_heights[0].1;
    let default_16 = single_row_heights[1].1;
    let comfortable_16 = single_row_heights[2].1;
    let default_24 = single_row_heights[3].1;
    let comfortable_24 = single_row_heights[4].1;
    assert!(
        compact_16 < default_16 && default_16 < comfortable_16,
        "density must scale vertical padding: compact={compact_16:?}, default={default_16:?}, comfortable={comfortable_16:?}"
    );
    assert!(
        default_16 < default_24 && default_24 < comfortable_24,
        "larger UI font must scale line height and padding: default@16={default_16:?}, default@24={default_24:?}, comfortable@24={comfortable_24:?}"
    );
}

#[gpui::test]
fn accessibility_node_bounds_and_value_follow_auto_height(cx: &mut TestAppContext) {
    let fixed_1 = fixed_height(cx, 240., 1, false);
    let fixed_4 = fixed_height(cx, 240., 4, false);
    let fixed_5 = fixed_height(cx, 240., 5, false);

    let mut f = GrowFixture::open(
        cx,
        240.,
        Sizing::Auto {
            min: 1,
            max: Some(5),
        },
    );
    for (label, text, expected_height) in [
        ("empty", "", fixed_1),
        ("4 lines", "a\nb\nc\nd", fixed_4),
        ("8 lines clamped", "1\n2\n3\n4\n5\n6\n7\n8", fixed_5),
        ("cleared", "", fixed_1),
    ] {
        f.set_text(text);
        let (node, scale) = a11y_multiline_node(&mut f);
        assert_eq!(node.value(), Some(text), "{label}: a11y value");
        assert!(
            node.supports_action(Action::SetValue),
            "{label}: editable auto-height TextArea supports SetValue"
        );
        let rect = node
            .bounds()
            .unwrap_or_else(|| panic!("{label}: MultilineTextInput node has bounds"));
        let node_height = px(((rect.y1 - rect.y0) / scale as f64) as f32);
        assert_height(
            node_height,
            expected_height,
            &format!("{label}: a11y node bounds height follows TextArea height"),
        );
    }

    // Read-only auto-height area still grows on set_text and omits SetValue.
    let mut ro_app = cx.new_app();
    let mut ro = GrowFixture::open_with(
        &mut ro_app,
        240.,
        720.,
        Sizing::Auto {
            min: 1,
            max: Some(5),
        },
        false,
        true,
    );
    ro.set_text("r1\nr2\nr3\nr4");
    let (node, scale) = a11y_multiline_node(&mut ro);
    assert!(!node.supports_action(Action::SetValue));
    let rect = node.bounds().expect("read-only node has bounds");
    let node_height = px(((rect.y1 - rect.y0) / scale as f64) as f32);
    assert_height(node_height, fixed_4, "read-only node bounds grow to 4 rows");
}

fn fixture_with_shaping_log(
    cx: &TestAppContext,
    width: f32,
    sizing: Sizing,
) -> (GrowFixture, ShapedLog) {
    let shaped: ShapedLog = Arc::new(Mutex::new(Vec::new()));
    let backend = Arc::new(text_system::TestTextSystem::RecordShaping(shaped.clone()));
    let mut headless = TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, backend);
    let fixture = GrowFixture::open(&mut headless, width, sizing);
    (fixture, shaped)
}

#[gpui::test]
fn typing_at_end_of_100_kib_text_matches_fixed_shaping_and_work_budget(cx: &mut TestAppContext) {
    let paragraph = "abcd ".repeat(20_480);
    assert_eq!(paragraph.len(), 100 * 1024);
    let many_lines = "Line text abcdefghij 0123456789\n".repeat(3200);
    assert_eq!(many_lines.len(), 100 * 1024);

    let fixed_8_narrow = fixed_height(cx, 170., 8, false);
    let fixed_8_wide = fixed_height(cx, 240., 8, false);

    for (name, width, expected_height, text) in [
        (
            "100 KiB paragraph",
            170.,
            fixed_8_narrow,
            paragraph.as_str(),
        ),
        (
            "100 KiB many lines",
            240.,
            fixed_8_wide,
            many_lines.as_str(),
        ),
    ] {
        let (mut fixed, fixed_shaped) = fixture_with_shaping_log(cx, width, Sizing::Fixed(8));
        let (mut auto, auto_shaped) = fixture_with_shaping_log(
            cx,
            width,
            Sizing::Auto {
                min: 1,
                max: Some(8),
            },
        );

        fixed.set_text(text);
        fixed.wheel(-1_000_000.);
        fixed.keys("right");
        fixed.draw();

        auto.set_text(text);
        auto.wheel(-1_000_000.);
        auto.keys("right");
        auto.draw();
        assert_height(
            auto.height(),
            expected_height,
            &format!("{name}: auto_height(1, Some(8)) clamped at 8 rows"),
        );

        fixed_shaped.lock().unwrap().clear();
        auto_shaped.lock().unwrap().clear();

        fixed.cx.simulate_input("x");
        fixed.draw();
        auto.cx.simulate_input("x");
        auto.draw();

        let fixed_count = fixed_shaped.lock().unwrap().len();
        let auto_count = auto_shaped.lock().unwrap().len();
        assert!(
            fixed_count > 0,
            "{name}: fixed baseline must record at least one shaped line"
        );
        assert!(
            auto_count <= fixed_count,
            "{name}: auto_height(1, Some(8)) reshaped {auto_count} lines on end typing, exceeding fixed .rows(8) budget of {fixed_count}"
        );

        // Redrawing and scrolling without edits must not reshape the 100 KiB text.
        auto_shaped.lock().unwrap().clear();
        auto.draw();
        auto.wheel(40.);
        assert_eq!(
            auto_shaped.lock().unwrap().len(),
            0,
            "{name}: redraw and wheel scroll must reuse cached layout without reshaping"
        );
    }

    // Per-frame selection fragments, grapheme scan budget, and UTF-16 index budget on
    // auto_height(1, Some(8)) with a 100 KiB wrapped paragraph, matching text_area_work.rs.
    let mut f = GrowFixture::open(
        cx,
        170.,
        Sizing::Auto {
            min: 1,
            max: Some(8),
        },
    );
    f.set_text(&paragraph);
    f.wheel(-1_000_000.);
    f.shortcut("a");
    f.draw();
    let fragments = f.read(TextArea::selection_fragments_computed_in_last_paint);
    assert!(
        (1..=10).contains(&fragments),
        "auto_height(1, Some(8)) computed {fragments} selection fragments for 100 KiB text"
    );

    let rows = f.read(TextArea::visual_rows);
    let last = rows.last().unwrap();
    let near_end = last.start + 2;
    f.update(|area, window, cx| area.set_selected_text_range(near_end..near_end, window, cx));
    f.draw();

    let mut scanned = Vec::new();
    let mut measure = |f: &mut GrowFixture, label: &'static str, action: MeasureAction<'_>| {
        let before = f.read(TextArea::grapheme_bytes_scanned);
        action(f);
        scanned.push((label, f.read(TextArea::grapheme_bytes_scanned) - before));
    };
    measure(&mut f, "left", &mut |f| {
        f.keys("left");
        assert_eq!(f.caret(), near_end - 1);
    });
    measure(&mut f, "right", &mut |f| {
        f.keys("right");
        assert_eq!(f.caret(), near_end);
    });
    measure(&mut f, "type", &mut |f| {
        f.cx.simulate_input("z");
        f.draw();
    });
    measure(&mut f, "backspace", &mut |f| {
        f.keys("backspace");
        f.draw();
    });
    assert!(
        scanned.iter().all(|(_, bytes)| *bytes <= 512),
        "near-end operations in auto_height(1, Some(8)) scanned too many grapheme bytes: {scanned:?}"
    );

    let measure_near_end_utf16 = |fixture: &mut GrowFixture| {
        fixture.set_text(&paragraph);
        let before = fixture.read(TextArea::utf16_bytes_scanned);
        let end_utf16 = paragraph.encode_utf16().count();
        for _ in 0..8 {
            fixture.update(|area, window, cx| {
                let mut adjusted = None;
                let range = end_utf16 - 5..end_utf16;
                assert_eq!(
                    area.text_for_range(range.clone(), &mut adjusted, window, cx)
                        .as_deref(),
                    Some("abcd ")
                );
                assert_eq!(adjusted, Some(range));
            });
        }
        fixture.read(TextArea::utf16_bytes_scanned) - before
    };

    let mut fixed_app = cx.new_app();
    let mut fixed_utf16 = GrowFixture::open(&mut fixed_app, 170., Sizing::Fixed(8));
    let fixed_utf16_scanned = measure_near_end_utf16(&mut fixed_utf16);
    let auto_utf16_scanned = measure_near_end_utf16(&mut f);
    assert!(
        fixed_utf16_scanned > 0,
        "fixed .rows(8) baseline must record UTF-16 scan work"
    );
    assert!(
        auto_utf16_scanned <= fixed_utf16_scanned,
        "near-end UTF-16 queries in auto_height(1, Some(8)) scanned {auto_utf16_scanned} bytes, \
         exceeding fixed .rows(8) budget of {fixed_utf16_scanned} bytes"
    );
}
