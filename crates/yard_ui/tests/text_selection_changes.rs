//! Contract tests for `c4-text-selection` (YARD #114):
//! - Each real selection change in `TextInput` and `TextArea` records exactly
//!   one `TextInputStateChange::SelectionChanged`.
//! - Changes that do not move the selection record none.
//! - `TextArea` drag autoscroll records a `SelectionChanged` on each tick that
//!   moves the selection.
//! - `TextArea` clears `preferred_x` on `select_all` (verified with `up` onto a
//!   long row, and confirming `down` stays at the end).
//!
//! Item 4 (waking the caret on `select_all` after it blinks off) lives in unit
//! tests in `crates/yard_ui/src/text_input/tests.rs` and
//! `crates/yard_ui/src/text_area/tests.rs`, where the private blink state is
//! visible.

#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;

#[allow(dead_code)]
#[path = "support/text_input_state_platform.rs"]
mod platform_support;

use gpui::{
    AnyWindowHandle, AppContext as _, AsyncApp, Bounds, Context, Entity, EntityInputHandler,
    Focusable, InteractiveElement, IntoElement, Modifiers, MouseButton, ParentElement, Pixels,
    Point, Render, Styled, TextInputStateChange, Window, WindowBounds, WindowOptions,
    accesskit::{Action as A11yAction, ActionData, NodeId, TextPosition, TextSelection},
    div, point, px, size,
};
use platform_support::{WindowProbe, run_with_text_input_probe};
use std::{cell::Cell, ops::Range, rc::Rc, time::Duration};
use yard_ui::{TextArea, TextInput, bind_text_area_keys, bind_text_input_keys, v_flex};

#[cfg(target_os = "macos")]
const SELECT_ALL: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL: &str = "ctrl-a";

const INPUT_HOST_SELECTOR: &str = "c4-input-host";

struct InputHost {
    input: Entity<TextInput>,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Render for InputHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let bounds = self.bounds.clone();
        v_flex().size_full().child(
            div()
                .debug_selector(|| INPUT_HOST_SELECTOR.into())
                .w(px(480.))
                .on_children_prepainted(move |children, _, _| {
                    if let Some(first) = children.first() {
                        bounds.set(Some(*first));
                    }
                })
                .child(self.input.clone()),
        )
    }
}

struct AreaHost {
    area: Entity<TextArea>,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Render for AreaHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let bounds = self.bounds.clone();
        v_flex().size_full().child(
            div()
                .w(px(240.))
                .on_children_prepainted(move |children, _, _| {
                    if let Some(first) = children.first() {
                        bounds.set(Some(*first));
                    }
                })
                .child(self.area.clone()),
        )
    }
}

#[derive(Clone, Copy, Debug)]
enum ComponentKind {
    TextInput,
    TextArea,
}

enum Target {
    TextInput(Entity<TextInput>),
    TextArea(Entity<TextArea>),
}

struct Harness {
    target: Target,
    host_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    window: AnyWindowHandle,
    probe: WindowProbe,
    cx: AsyncApp,
}

impl Harness {
    async fn open(kind: ComponentKind, probe: WindowProbe, cx: AsyncApp) -> Self {
        let host_bounds = Rc::new(Cell::new(None));
        let bounds_for_view = host_bounds.clone();
        let (window, target) = match kind {
            ComponentKind::TextInput => {
                let handle = cx
                    .open_window(
                        WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                                Point::default(),
                                size(px(640.), px(240.)),
                            ))),
                            ..Default::default()
                        },
                        move |window, cx| {
                            let input = cx.new(|cx| TextInput::new(window, cx));
                            cx.new(|_| InputHost {
                                input,
                                bounds: bounds_for_view,
                            })
                        },
                    )
                    .await
                    .expect("open TextInput window");
                let input = handle
                    .read_with(&cx, |host, _| host.input.clone())
                    .expect("read TextInput entity");
                (AnyWindowHandle::from(handle), Target::TextInput(input))
            }
            ComponentKind::TextArea => {
                let handle = cx
                    .open_window(
                        WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                                Point::default(),
                                size(px(640.), px(480.)),
                            ))),
                            ..Default::default()
                        },
                        move |window, cx| {
                            let area = cx.new(|cx| TextArea::new(window, cx).rows(4));
                            cx.new(|_| AreaHost {
                                area,
                                bounds: bounds_for_view,
                            })
                        },
                    )
                    .await
                    .expect("open TextArea window");
                let area = handle
                    .read_with(&cx, |host, _| host.area.clone())
                    .expect("read TextArea entity");
                (AnyWindowHandle::from(handle), Target::TextArea(area))
            }
        };

        let mut h = Self {
            target,
            host_bounds,
            window,
            probe,
            cx,
        };
        h.focus_and_draw().await;
        h
    }

    async fn open_area_rows(
        rows: usize,
        probe: WindowProbe,
        cx: AsyncApp,
    ) -> (Self, Entity<TextArea>) {
        let host_bounds = Rc::new(Cell::new(None));
        let bounds_for_view = host_bounds.clone();
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Point::default(),
                        size(px(640.), px(480.)),
                    ))),
                    ..Default::default()
                },
                move |window, cx| {
                    let area = cx.new(|cx| TextArea::new(window, cx).rows(rows));
                    cx.new(|_| AreaHost {
                        area,
                        bounds: bounds_for_view,
                    })
                },
            )
            .await
            .expect("open TextArea window");
        let area = handle
            .read_with(&cx, |host, _| host.area.clone())
            .expect("read TextArea entity");
        let mut h = Self {
            target: Target::TextArea(area.clone()),
            host_bounds,
            window: AnyWindowHandle::from(handle),
            probe,
            cx,
        };
        h.focus_and_draw().await;
        (h, area)
    }

    async fn focus_and_draw(&mut self) {
        let focus = match &self.target {
            Target::TextInput(e) => {
                let e = e.clone();
                self.cx.update(|cx| e.focus_handle(cx))
            }
            Target::TextArea(e) => {
                let e = e.clone();
                self.cx.update(|cx| e.focus_handle(cx))
            }
        };
        self.window
            .update(&mut self.cx, |_, window, cx| {
                window.activate_window();
                focus.focus(window, cx);
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .expect("focus and draw window");
        self.probe.settle(&self.cx).await;
        self.probe.clear_state_changes();
    }

    async fn draw(&mut self) {
        self.window
            .update(&mut self.cx, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .expect("draw window");
        self.probe.settle(&self.cx).await;
    }

    async fn set_text(&mut self, text: &str) {
        let owned = text.to_owned();
        match &self.target {
            Target::TextInput(input) => {
                self.cx
                    .update_entity(input, |input, cx| input.set_text(owned, cx));
            }
            Target::TextArea(area) => {
                self.cx
                    .update_entity(area, |area, cx| area.set_text(owned, cx));
            }
        }
        self.draw().await;
        self.probe.clear_state_changes();
    }

    fn text(&self) -> String {
        match &self.target {
            Target::TextInput(input) => {
                input.read_with(&self.cx, |input, _| input.text().to_owned())
            }
            Target::TextArea(area) => area.read_with(&self.cx, |area, _| area.text().to_owned()),
        }
    }

    fn selection(&mut self) -> Range<usize> {
        let text = self.text();
        match &self.target {
            Target::TextInput(input) => {
                let input = input.clone();
                let range_utf16 = self
                    .window
                    .update(&mut self.cx, |_, window, cx| {
                        input.update(cx, |input, cx| {
                            input
                                .selected_text_range(false, window, cx)
                                .expect("TextInput selection")
                                .range
                        })
                    })
                    .expect("read TextInput selection");
                utf16_to_byte(&text, range_utf16.start)..utf16_to_byte(&text, range_utf16.end)
            }
            Target::TextArea(area) => area.read_with(&self.cx, |area, _| area.selection()),
        }
    }

    fn selected_text(&mut self) -> String {
        let text = self.text();
        let range = self.selection();
        text[range].to_owned()
    }

    fn bounds_for_bytes(&mut self, byte_range: Range<usize>) -> Bounds<Pixels> {
        let text = self.text();
        let utf16 = byte_to_utf16(&text, byte_range.start)..byte_to_utf16(&text, byte_range.end);
        let host = self.host_bounds.get().expect("host bounds drawn");
        match &self.target {
            Target::TextInput(input) => {
                let input = input.clone();
                self.window
                    .update(&mut self.cx, |_, window, cx| {
                        input.update(cx, |input, cx| {
                            input
                                .bounds_for_range(utf16, host, window, cx)
                                .expect("TextInput bounds_for_range")
                        })
                    })
                    .expect("query TextInput bounds")
            }
            Target::TextArea(area) => {
                let area = area.clone();
                self.window
                    .update(&mut self.cx, |_, window, cx| {
                        area.update(cx, |area, cx| {
                            area.bounds_for_range(utf16, host, window, cx)
                                .expect("TextArea bounds_for_range")
                        })
                    })
                    .expect("query TextArea bounds")
            }
        }
    }

    fn viewport(&mut self) -> Bounds<Pixels> {
        self.host_bounds.get().expect("TextArea bounds drawn")
    }

    async fn place_caret_at_start(&mut self) {
        let start = self.bounds_for_bytes(0..0);
        let at = point(start.left() + px(0.25), start.center().y);
        self.probe.mouse_down(at, 1, Modifiers::default());
        self.probe.mouse_up(at, 1, Modifiers::default());
        self.draw().await;
        assert_eq!(self.selection(), 0..0, "caret starts at 0");
        self.probe.clear_state_changes();
    }

    async fn key(&mut self, spec: &'static str) {
        self.probe.key(spec);
        self.draw().await;
    }

    async fn set_a11y_selection(&mut self, range: Range<usize>) {
        match &self.target {
            Target::TextInput(input) => {
                let input = input.clone();
                self.probe.activate_a11y();
                self.draw().await;
                let tree = self.probe.a11y_tree();
                let run_id: NodeId = a11y::descendants(&tree, tree.focus)
                    .into_iter()
                    .find(|(_, node)| node.role() == gpui::Role::TextRun)
                    .map(|(id, _)| id)
                    .expect("TextInput TextRun node");
                let data = ActionData::SetTextSelection(TextSelection {
                    anchor: TextPosition {
                        node: run_id,
                        character_index: range.start,
                    },
                    focus: TextPosition {
                        node: run_id,
                        character_index: range.end,
                    },
                });
                self.window
                    .update(&mut self.cx, |_, window, cx| {
                        input.update(cx, |input, cx| {
                            assert!(input.perform_a11y_action(
                                A11yAction::SetTextSelection,
                                Some(data),
                                window,
                                cx
                            ));
                        });
                    })
                    .expect("perform TextInput SetTextSelection");
            }
            Target::TextArea(area) => {
                let area = area.clone();
                self.window
                    .update(&mut self.cx, |_, window, cx| {
                        area.update(cx, |area, cx| {
                            assert!(area.set_a11y_selection(
                                (0, range.start),
                                (0, range.end),
                                window,
                                cx
                            ));
                        });
                    })
                    .expect("perform TextArea set_a11y_selection");
            }
        }
        self.draw().await;
    }
}

fn byte_to_utf16(text: &str, byte: usize) -> usize {
    text[..byte].encode_utf16().count()
}

fn utf16_to_byte(text: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        if units >= utf16 {
            return byte;
        }
        units += ch.len_utf16();
    }
    text.len()
}

fn run_for(
    kind: ComponentKind,
    body: impl FnOnce(Harness) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()>>> + 'static,
) {
    run_with_text_input_probe(
        move |cx| {
            yard_ui::init(cx);
            match kind {
                ComponentKind::TextInput => bind_text_input_keys(cx),
                ComponentKind::TextArea => bind_text_area_keys(cx),
            }
        },
        move |probe, cx| async move {
            let h = Harness::open(kind, probe, cx).await;
            body(h).await;
        },
    );
}

fn assert_one_selection_change(h: &Harness, label: &str) {
    let changes = h.probe.take_state_changes();
    assert_eq!(
        changes,
        vec![TextInputStateChange::SelectionChanged],
        "{label}: expected exactly one SelectionChanged, got {changes:?}"
    );
}

fn assert_no_state_change(h: &Harness, label: &str) {
    let changes = h.probe.take_state_changes();
    assert!(
        changes.is_empty(),
        "{label}: expected no text-input state change, got {changes:?}"
    );
}

fn verify_real_selection_changes(kind: ComponentKind) {
    run_for(kind, move |mut h| {
        Box::pin(async move {
            let text = "alpha beta gamma";
            h.set_text(text).await;
            h.place_caret_at_start().await;

            // right
            h.key("right").await;
            assert_eq!(h.selection(), 1..1, "{kind:?}: right moves caret");
            assert_one_selection_change(&h, &format!("{kind:?} right"));

            // shift-right
            h.key("shift-right").await;
            assert_eq!(
                h.selection(),
                1..2,
                "{kind:?}: shift-right extends selection"
            );
            assert_one_selection_change(&h, &format!("{kind:?} shift-right"));

            // cmd-a / ctrl-a (select all)
            h.key(SELECT_ALL).await;
            assert_eq!(h.selection(), 0..text.len(), "{kind:?}: select all");
            assert_one_selection_change(&h, &format!("{kind:?} select_all"));

            // click at a new place
            let beta = h.bounds_for_bytes(6..10);
            let beta_mid = beta.center();
            h.probe.mouse_down(beta_mid, 1, Modifiers::default());
            h.probe.mouse_up(beta_mid, 1, Modifiers::default());
            h.draw().await;
            let after_click = h.selection();
            assert!(
                after_click.is_empty() && after_click.start >= 6 && after_click.start <= 10,
                "{kind:?}: click lands inside beta, got {after_click:?}"
            );
            assert_one_selection_change(&h, &format!("{kind:?} click"));

            // shift-click
            let gamma_mid = h.bounds_for_bytes(11..16).center();
            let shift = Modifiers {
                shift: true,
                ..Modifiers::default()
            };
            h.probe.mouse_down(gamma_mid, 1, shift);
            h.probe.mouse_up(gamma_mid, 1, shift);
            h.draw().await;
            let after_shift = h.selection();
            assert!(
                !after_shift.is_empty() && after_shift.end > after_click.start,
                "{kind:?}: shift-click extends selection, got {after_shift:?}"
            );
            assert_one_selection_change(&h, &format!("{kind:?} shift-click"));

            // double click (place caret first, clear, then double click the same spot)
            h.probe.mouse_down(beta_mid, 1, Modifiers::default());
            h.probe.mouse_up(beta_mid, 1, Modifiers::default());
            h.draw().await;
            h.probe.clear_state_changes();
            h.probe.mouse_down(beta_mid, 2, Modifiers::default());
            h.probe.mouse_up(beta_mid, 2, Modifiers::default());
            h.draw().await;
            assert_eq!(
                h.selected_text(),
                "beta",
                "{kind:?}: double click selects word"
            );
            assert_one_selection_change(&h, &format!("{kind:?} double click"));

            // drag step that moves the selection
            let drag_start = h.bounds_for_bytes(0..0);
            let start_pt = point(drag_start.left() + px(0.25), drag_start.center().y);
            h.probe.mouse_down(start_pt, 1, Modifiers::default());
            h.draw().await;
            h.probe.clear_state_changes();
            let drag_end = h.bounds_for_bytes(5..5);
            let end_pt = point(drag_end.left() + px(0.25), drag_end.center().y);
            h.probe
                .mouse_move(end_pt, Some(MouseButton::Left), Modifiers::default());
            h.draw().await;
            assert_eq!(
                h.selected_text(),
                "alpha",
                "{kind:?}: drag extends selection"
            );
            assert_one_selection_change(&h, &format!("{kind:?} drag step"));
            h.probe.mouse_up(end_pt, 1, Modifiers::default());
            h.draw().await;
            h.probe.clear_state_changes();

            // accessibility SetTextSelection
            h.set_a11y_selection(6..10).await;
            assert_eq!(h.selected_text(), "beta", "{kind:?}: SetTextSelection");
            assert_one_selection_change(&h, &format!("{kind:?} SetTextSelection"));
        })
    });
}

#[derive(Clone, Copy, Debug)]
enum NoopCase {
    LeftAtStart,
    MouseMoveNoButton,
    ClickOnCaret,
    DragSameOffset,
}

fn verify_noop_case(kind: ComponentKind, case: NoopCase) {
    run_for(kind, move |mut h| {
        Box::pin(async move {
            h.set_text("alpha beta gamma").await;
            h.place_caret_at_start().await;

            match case {
                NoopCase::LeftAtStart => {
                    h.key("left").await;
                    assert_eq!(h.selection(), 0..0, "{kind:?}: left at start stays at 0");
                    assert_no_state_change(&h, &format!("{kind:?} left at start"));
                }
                NoopCase::MouseMoveNoButton => {
                    let elsewhere = h.bounds_for_bytes(6..10).center();
                    h.probe.mouse_move(elsewhere, None, Modifiers::default());
                    h.draw().await;
                    assert_eq!(
                        h.selection(),
                        0..0,
                        "{kind:?}: mouse move without button keeps caret"
                    );
                    assert_no_state_change(&h, &format!("{kind:?} mouse move no button"));
                }
                NoopCase::ClickOnCaret => {
                    let caret = h.bounds_for_bytes(0..0);
                    let caret_pt = point(caret.left() + px(0.25), caret.center().y);
                    h.probe.mouse_down(caret_pt, 1, Modifiers::default());
                    h.probe.mouse_up(caret_pt, 1, Modifiers::default());
                    h.draw().await;
                    assert_eq!(
                        h.selection(),
                        0..0,
                        "{kind:?}: clicking caret keeps selection"
                    );
                    assert_no_state_change(&h, &format!("{kind:?} click on caret"));
                }
                NoopCase::DragSameOffset => {
                    let caret = h.bounds_for_bytes(0..0);
                    let caret_pt = point(caret.left() + px(0.25), caret.center().y);
                    h.probe.mouse_down(caret_pt, 1, Modifiers::default());
                    h.draw().await;
                    h.probe.clear_state_changes();
                    let same_offset_pt = point(caret_pt.x + px(0.25), caret_pt.y);
                    h.probe.mouse_move(
                        same_offset_pt,
                        Some(MouseButton::Left),
                        Modifiers::default(),
                    );
                    h.draw().await;
                    assert_eq!(
                        h.selection(),
                        0..0,
                        "{kind:?}: drag staying on offset 0 keeps selection"
                    );
                    assert_no_state_change(&h, &format!("{kind:?} drag step same offset"));
                    h.probe.mouse_up(same_offset_pt, 1, Modifiers::default());
                }
            }
        })
    });
}

#[test]
fn text_input_real_selection_changes_record_exactly_one_change() {
    verify_real_selection_changes(ComponentKind::TextInput);
}

#[test]
fn text_area_real_selection_changes_record_exactly_one_change() {
    verify_real_selection_changes(ComponentKind::TextArea);
}

#[test]
fn text_input_left_at_start_records_no_change() {
    verify_noop_case(ComponentKind::TextInput, NoopCase::LeftAtStart);
}

#[test]
fn text_area_left_at_start_records_no_change() {
    verify_noop_case(ComponentKind::TextArea, NoopCase::LeftAtStart);
}

#[test]
fn text_input_mouse_move_without_button_records_no_change() {
    verify_noop_case(ComponentKind::TextInput, NoopCase::MouseMoveNoButton);
}

#[test]
fn text_area_mouse_move_without_button_records_no_change() {
    verify_noop_case(ComponentKind::TextArea, NoopCase::MouseMoveNoButton);
}

#[test]
fn text_input_click_on_caret_records_no_change() {
    verify_noop_case(ComponentKind::TextInput, NoopCase::ClickOnCaret);
}

#[test]
fn text_area_click_on_caret_records_no_change() {
    verify_noop_case(ComponentKind::TextArea, NoopCase::ClickOnCaret);
}

#[test]
fn text_input_drag_same_offset_records_no_change() {
    verify_noop_case(ComponentKind::TextInput, NoopCase::DragSameOffset);
}

#[test]
fn text_area_drag_same_offset_records_no_change() {
    verify_noop_case(ComponentKind::TextArea, NoopCase::DragSameOffset);
}

#[test]
fn text_area_drag_autoscroll_records_selection_change_on_each_moving_tick() {
    run_with_text_input_probe(
        |cx| {
            yard_ui::init(cx);
            bind_text_area_keys(cx);
        },
        |probe, cx| async move {
            let (mut h, area) = Harness::open_area_rows(2, probe, cx).await;
            h.set_text(&"abcd\n".repeat(120)).await;
            let viewport = h.viewport();
            let caret = h.bounds_for_bytes(0..0);
            let start = point(caret.left() + px(0.25), caret.center().y);
            let below = point(start.x, viewport.bottom() + px(20.));

            h.probe.mouse_down(start, 1, Modifiers::default());
            h.draw().await;
            assert_eq!(h.selection(), 0..0);
            h.probe
                .mouse_move(below, Some(MouseButton::Left), Modifiers::default());
            h.draw().await;
            let initial_scroll = area.read_with(&h.cx, |area, _| area.scroll_y());

            let mut moving_ticks = 0usize;
            for tick in 1..=6 {
                let before = h.selection();
                h.probe.clear_state_changes();
                h.probe
                    .advance_clock(Duration::from_millis(40), &h.cx)
                    .await;
                h.draw().await;
                let after = h.selection();
                let changes = h.probe.take_state_changes();
                if after != before {
                    moving_ticks += 1;
                    assert_eq!(
                        changes,
                        vec![TextInputStateChange::SelectionChanged],
                        "autoscroll tick {tick} moved selection {before:?} -> {after:?}; expected one SelectionChanged, got {changes:?}"
                    );
                } else {
                    assert!(
                        changes.is_empty(),
                        "autoscroll tick {tick} did not move selection {after:?}; expected no change, got {changes:?}"
                    );
                }
            }

            let final_scroll = area.read_with(&h.cx, |area, _| area.scroll_y());
            assert!(
                final_scroll > initial_scroll,
                "drag autoscroll scrolled down (initial={initial_scroll:?}, final={final_scroll:?}, moving_ticks={moving_ticks}, sel={:?}, viewport={viewport:?}, below={below:?})",
                h.selection()
            );
            assert!(
                moving_ticks > 0,
                "expected at least one autoscroll tick to move the selection"
            );

            h.probe.mouse_up(below, 1, Modifiers::default());
        },
    );
}

#[test]
fn text_area_select_all_clears_preferred_column() {
    run_with_text_input_probe(
        |cx| {
            yard_ui::init(cx);
            bind_text_area_keys(cx);
        },
        |probe, cx| async move {
            let (mut h, area) = Harness::open_area_rows(5, probe, cx).await;
            // Row 0: "mmmmmm" (0..6)
            // Row 1: "m"      (7..8)  <- short row
            // Row 2: "mmmmmm" (9..15) <- long row reached by `up` after select_all
            // Row 3: "mmmmmm" (16..22)
            let text = "mmmmmm\nm\nmmmmmm\nmmmmmm";
            h.set_text(text).await;
            h.place_caret_at_start().await;

            // Move to middle of long row 0 (col 3), then `down` to short row 1 so
            // preferred_x holds col 3.
            h.key("right").await;
            h.key("right").await;
            h.key("right").await;
            assert_eq!(h.selection(), 3..3);
            h.key("down").await;
            assert_eq!(h.selection(), 8..8, "clamped to end of short row");

            // Select all places the caret at the end of row 3 (22) and must clear
            // preferred_x.
            h.key(SELECT_ALL).await;
            assert_eq!(h.selection(), 0..text.len());
            assert_eq!(area.read_with(&h.cx, |a, _| a.caret().0), text.len());

            // Pressing `down` from the end of the last row stays at the end.
            h.key("down").await;
            assert_eq!(
                h.selection(),
                text.len()..text.len(),
                "down after select_all stays at the end of the text"
            );

            // Re-select all and press `up` onto long row 2: with preferred_x
            // cleared, the caret lands at the end of row 2 (15), not col 3 (12).
            h.key(SELECT_ALL).await;
            h.key("up").await;
            assert_eq!(
                h.selection(),
                15..15,
                "up after select_all must use the end column, not the old preferred column"
            );
        },
    );
}
