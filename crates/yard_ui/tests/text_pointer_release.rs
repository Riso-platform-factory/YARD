//! Contract tests for `c4-text-input` section 1: a lost mouse up.
//!
//! - In `TextInput` and `TextArea`, a `MouseMoveEvent` without the left button
//!   pressed ends the pointer selection: the selection stays as it was, no
//!   event is sent, and a running autoscroll of the text area stops.
//! - Pressing the left button later without a new press in the field does not
//!   go on selecting.
//! - An autoscroll tick alone, with the button still held and no move, keeps
//!   scrolling and extending the selection.

#[allow(dead_code)]
#[path = "support/text_input_state_platform.rs"]
mod platform_support;

use gpui::{
    AnyWindowHandle, AppContext as _, AsyncApp, Bounds, Context, Entity, EntityInputHandler,
    Focusable, IntoElement, Modifiers, MouseButton, ParentElement, Pixels, Point, Render, Styled,
    TextInputStateChange, Window, WindowBounds, WindowOptions, div, point, px, size,
};
use platform_support::{WindowProbe, run_with_text_input_probe};
use std::{cell::Cell, ops::Range, rc::Rc, time::Duration};
use yard_ui::{
    TextArea, TextInput, TextInputEvent, bind_text_area_keys, bind_text_input_keys, v_flex,
};

struct InputHost {
    input: Entity<TextInput>,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Render for InputHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let bounds = self.bounds.clone();
        v_flex().size_full().child(
            div()
                .w(px(360.))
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
                .w(px(360.))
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
    text_events: Rc<Cell<usize>>,
}

impl Harness {
    async fn open(kind: ComponentKind, rows: usize, probe: WindowProbe, cx: AsyncApp) -> Self {
        let host_bounds = Rc::new(Cell::new(None));
        let bounds_for_view = host_bounds.clone();
        let text_events = Rc::new(Cell::new(0));
        let events_for_sub = text_events.clone();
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
                            cx.subscribe(&input, move |_, _: &TextInputEvent, _| {
                                events_for_sub.set(events_for_sub.get() + 1);
                            })
                            .detach();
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
                            let area = cx.new(|cx| TextArea::new(window, cx).rows(rows));
                            cx.subscribe(&area, move |_, _: &TextInputEvent, _| {
                                events_for_sub.set(events_for_sub.get() + 1);
                            })
                            .detach();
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
            text_events,
        };
        h.focus_and_draw().await;
        h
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
        self.clear_events();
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
        self.clear_events();
    }

    fn clear_events(&self) {
        self.probe.clear_state_changes();
        self.text_events.set(0);
    }

    fn selection(&mut self) -> Range<usize> {
        match &self.target {
            Target::TextInput(input) => {
                let input = input.clone();
                self.window
                    .update(&mut self.cx, |_, window, cx| {
                        input.update(cx, |input, cx| {
                            input
                                .selected_text_range(false, window, cx)
                                .expect("TextInput selection")
                                .range
                        })
                    })
                    .expect("read TextInput selection")
            }
            Target::TextArea(area) => area.read_with(&self.cx, |area, _| area.selection()),
        }
    }

    fn scroll_y(&self) -> Pixels {
        match &self.target {
            Target::TextInput(_) => Pixels::ZERO,
            Target::TextArea(area) => area.read_with(&self.cx, |area, _| area.scroll_y()),
        }
    }

    fn viewport(&self) -> Bounds<Pixels> {
        self.host_bounds.get().expect("host bounds drawn")
    }

    fn bounds_for_range(&mut self, range: Range<usize>) -> Bounds<Pixels> {
        let host = self.viewport();
        match &self.target {
            Target::TextInput(input) => {
                let input = input.clone();
                self.window
                    .update(&mut self.cx, |_, window, cx| {
                        input.update(cx, |input, cx| {
                            input
                                .bounds_for_range(range, host, window, cx)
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
                            area.bounds_for_range(range, host, window, cx)
                                .expect("TextArea bounds_for_range")
                        })
                    })
                    .expect("query TextArea bounds")
            }
        }
    }

    fn assert_no_events(&self, context: &str) {
        let changes = self.probe.take_state_changes();
        assert!(
            changes.is_empty(),
            "{context}: expected no TextInputStateChange, got {changes:?}"
        );
        assert_eq!(
            self.text_events.get(),
            0,
            "{context}: expected no TextInputEvent"
        );
    }
}

fn run_for(
    kind: ComponentKind,
    rows: usize,
    body: impl FnOnce(Harness) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()>>> + 'static,
) {
    run_with_text_input_probe(
        |cx| {
            yard_ui::init(cx);
            bind_text_input_keys(cx);
            bind_text_area_keys(cx);
        },
        move |probe, cx| async move {
            let h = Harness::open(kind, rows, probe, cx).await;
            body(h).await;
        },
    );
}

fn verify_move_without_left_button_ends_selection(
    kind: ComponentKind,
    release_button: Option<MouseButton>,
) {
    run_for(kind, 4, move |mut h| {
        Box::pin(async move {
            h.set_text("alpha beta gamma").await;
            let start = h.bounds_for_range(0..0);
            let mid = h.bounds_for_range(5..5);
            let end = h.bounds_for_range(16..16);
            let start_pt = point(start.left() + px(0.25), start.center().y);
            let mid_pt = point(mid.left() + px(0.25), mid.center().y);
            let end_pt = point(end.left() + px(0.25), end.center().y);

            h.probe.mouse_down(start_pt, 1, Modifiers::default());
            h.draw().await;
            h.probe
                .mouse_move(mid_pt, Some(MouseButton::Left), Modifiers::default());
            h.draw().await;
            let dragged = h.selection();
            assert_eq!(dragged, 0..5, "{kind:?}: initial drag selects 'alpha'");

            h.clear_events();
            h.probe
                .mouse_move(end_pt, release_button, Modifiers::default());
            h.draw().await;
            assert_eq!(
                h.selection(),
                dragged,
                "{kind:?}: move with {release_button:?} keeps selection unchanged"
            );
            h.assert_no_events(&format!("{kind:?} move with {release_button:?}"));

            // Pressing left again outside the field without a new MouseDown in
            // the field must not resume pointer selection.
            h.probe
                .mouse_move(end_pt, Some(MouseButton::Left), Modifiers::default());
            h.draw().await;
            assert_eq!(
                h.selection(),
                dragged,
                "{kind:?}: later left-pressed move without a new press does not resume selecting"
            );
            h.assert_no_events(&format!(
                "{kind:?} later left-pressed move without new press"
            ));

            // A new MouseDown inside the field starts a fresh selection.
            h.probe.mouse_down(mid_pt, 1, Modifiers::default());
            h.draw().await;
            h.probe
                .mouse_move(end_pt, Some(MouseButton::Left), Modifiers::default());
            h.draw().await;
            assert_eq!(
                h.selection(),
                5..16,
                "{kind:?}: new press and drag selects again"
            );
            h.probe.mouse_up(end_pt, 1, Modifiers::default());
        })
    });
}

fn verify_double_click_word_drag_ends_on_plain_move(kind: ComponentKind) {
    run_for(kind, 4, move |mut h| {
        Box::pin(async move {
            h.set_text("alpha beta gamma").await;
            let first = h.bounds_for_range(1..2).center();
            let second = h.bounds_for_range(7..8).center();
            let third = h.bounds_for_range(13..14).center();

            h.probe.mouse_down(first, 2, Modifiers::default());
            h.draw().await;
            h.probe
                .mouse_move(second, Some(MouseButton::Left), Modifiers::default());
            h.draw().await;
            let dragged = h.selection();
            assert_eq!(
                dragged,
                0..10,
                "{kind:?}: word drag extends to 'alpha beta'"
            );

            h.clear_events();
            h.probe.mouse_move(third, None, Modifiers::default());
            h.draw().await;
            assert_eq!(
                h.selection(),
                dragged,
                "{kind:?}: plain move ends word drag without extending"
            );
            h.assert_no_events(&format!("{kind:?} plain move ending word drag"));

            h.probe
                .mouse_move(third, Some(MouseButton::Left), Modifiers::default());
            h.draw().await;
            assert_eq!(
                h.selection(),
                dragged,
                "{kind:?}: later left-pressed move does not resume word drag"
            );
            h.assert_no_events(&format!("{kind:?} pressed move after ended word drag"));
        })
    });
}

#[test]
fn text_input_plain_move_ends_pointer_selection_and_ignores_later_pressed_move() {
    verify_move_without_left_button_ends_selection(ComponentKind::TextInput, None);
}

#[test]
fn text_area_plain_move_ends_pointer_selection_and_ignores_later_pressed_move() {
    verify_move_without_left_button_ends_selection(ComponentKind::TextArea, None);
}

#[test]
fn text_input_right_button_move_ends_pointer_selection() {
    verify_move_without_left_button_ends_selection(
        ComponentKind::TextInput,
        Some(MouseButton::Right),
    );
}

#[test]
fn text_area_right_button_move_ends_pointer_selection() {
    verify_move_without_left_button_ends_selection(
        ComponentKind::TextArea,
        Some(MouseButton::Right),
    );
}

#[test]
fn text_input_double_click_word_drag_ends_on_plain_move() {
    verify_double_click_word_drag_ends_on_plain_move(ComponentKind::TextInput);
}

#[test]
fn text_area_double_click_word_drag_ends_on_plain_move() {
    verify_double_click_word_drag_ends_on_plain_move(ComponentKind::TextArea);
}

#[test]
fn text_area_lost_mouse_up_during_autoscroll_stops_autoscroll_and_keeps_selection() {
    run_for(ComponentKind::TextArea, 2, |mut h| {
        Box::pin(async move {
            h.set_text(&"abcd\n".repeat(120)).await;
            let viewport = h.viewport();
            let caret = h.bounds_for_range(0..0);
            let start = point(caret.left() + px(0.25), caret.center().y);
            let below = point(start.x, viewport.bottom() + px(20.));

            h.probe.mouse_down(start, 1, Modifiers::default());
            h.draw().await;
            h.probe
                .mouse_move(below, Some(MouseButton::Left), Modifiers::default());
            h.draw().await;
            let initial_scroll = h.scroll_y();

            // Let autoscroll run at least one tick so we know it is active.
            h.probe
                .advance_clock(Duration::from_millis(40), &h.cx)
                .await;
            h.draw().await;
            let scroll_before = h.scroll_y();
            let sel_before = h.selection();
            assert!(
                scroll_before > initial_scroll,
                "autoscroll must be running before the lost mouse up ({initial_scroll:?} -> {scroll_before:?})"
            );
            assert!(
                !sel_before.is_empty(),
                "selection must be non-empty before the lost mouse up"
            );

            // Simulate a lost mouse up: a move below the viewport with no left button.
            h.clear_events();
            h.probe.mouse_move(below, None, Modifiers::default());
            h.draw().await;
            assert_eq!(h.selection(), sel_before);
            assert_eq!(h.scroll_y(), scroll_before);
            h.assert_no_events("plain move during autoscroll");

            // Several autoscroll intervals later, nothing should have scrolled or changed.
            for _ in 0..5 {
                h.probe
                    .advance_clock(Duration::from_millis(40), &h.cx)
                    .await;
                h.draw().await;
            }
            assert_eq!(
                h.scroll_y(),
                scroll_before,
                "autoscroll must stop after a move without the left button"
            );
            assert_eq!(
                h.selection(),
                sel_before,
                "selection must stay as it was after autoscroll stops"
            );
            h.assert_no_events("ticks after autoscroll stopped");

            // A later left-pressed move without a new press must not restart autoscroll.
            h.probe
                .mouse_move(below, Some(MouseButton::Left), Modifiers::default());
            h.draw().await;
            h.probe
                .advance_clock(Duration::from_millis(80), &h.cx)
                .await;
            h.draw().await;
            assert_eq!(h.scroll_y(), scroll_before);
            assert_eq!(h.selection(), sel_before);
            h.assert_no_events("pressed move without new press during stopped autoscroll");
        })
    });
}

#[test]
fn text_area_autoscroll_tick_alone_with_button_held_continues() {
    run_for(ComponentKind::TextArea, 2, |mut h| {
        Box::pin(async move {
            h.set_text(&"abcd\n".repeat(120)).await;
            let viewport = h.viewport();
            let caret = h.bounds_for_range(0..0);
            let start = point(caret.left() + px(0.25), caret.center().y);
            let below = point(start.x, viewport.bottom() + px(20.));

            h.probe.mouse_down(start, 1, Modifiers::default());
            h.draw().await;
            h.probe
                .mouse_move(below, Some(MouseButton::Left), Modifiers::default());
            h.draw().await;
            let initial_scroll = h.scroll_y();
            let initial_sel = h.selection();

            let mut moved = false;
            for _ in 0..4 {
                let before = h.selection();
                h.probe.clear_state_changes();
                h.probe
                    .advance_clock(Duration::from_millis(40), &h.cx)
                    .await;
                h.draw().await;
                let after = h.selection();
                let changes = h.probe.take_state_changes();
                if after != before {
                    moved = true;
                    assert_eq!(changes, vec![TextInputStateChange::SelectionChanged]);
                }
            }
            assert!(h.scroll_y() > initial_scroll, "autoscroll kept scrolling");
            assert!(
                h.selection().end > initial_sel.end && moved,
                "autoscroll kept extending the selection with no further mouse move"
            );

            h.probe.mouse_up(below, 1, Modifiers::default());
        })
    });
}
