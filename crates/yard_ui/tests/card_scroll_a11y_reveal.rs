//! Reproduces the accessibility defect when `CardScroll` reveals a focused control below the fold
//! (tracked as a known platform issue in YARD#32: https://github.com/Riso-platform-factory/YARD/issues/32).
//! Both tests are ignored by default; run with `--ignored` to reproduce.
//!
//! GPUI's `TestPlatform` at `ddb90e5` does not override `PlatformWindow::a11y_init`, so
//! `window.is_a11y_enabled()` is `true` while `window.is_a11y_active()` stays `false` in headless
//! tests (and `yard_ui` cannot implement a custom `PlatformWindow` without `raw-window-handle`).
//! However, when accessibility is active, GPUI's `Drawable::prepaint` pushes an AccessKit node for
//! every element with an `id` and `a11y_role()` (including every `yard_ui::Button`, `VirtualList`,
//! and `VirtualList` row) and `Interactivity::prepaint` calls `window.a11y.set_focus` for the
//! focused element. Because `Window::transact` does not roll back `window.a11y`, prepainting a
//! card's subtree twice in a single draw frame pushes duplicate AccessKit `NodeId`s (a debug panic
//! in `A11yNodeBuilder::can_push`, or dropped nodes in release) and calls `set_focus` twice.
//!
//! Test (a) uses only plain `yard_ui::Button` controls (no `VirtualList`).
//! Test (b) adds a `VirtualList` (and its rows) above the revealed `yard_ui::Button`.

use gpui::{
    AnyElement, App, AppContext, Bounds, Context, Element, ElementId, Entity, FocusHandle,
    GlobalElementId, InspectorElementId, InteractiveElement, IntoElement, KeyBinding, Keystroke,
    LayoutId, ParentElement, Pixels, Point, Render, Styled, TestAppContext, VisualTestContext,
    Window, div, px, size,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
};
use yard_ui::{Button, Card, CardScroll, v_flex};

gpui::actions!(card_scroll_a11y_reveal_test, [FocusNext, FocusPrevious]);

#[derive(Default)]
struct FrameLog {
    frames: Vec<Vec<String>>,
}

impl FrameLog {
    fn start_frame(&mut self) {
        self.frames.push(Vec::new());
    }

    fn record(&mut self, tag: impl Into<String>) {
        if let Some(frame) = self.frames.last_mut() {
            frame.push(tag.into());
        }
    }

    fn clear(&mut self) {
        self.frames.clear();
    }

    fn duplicates_in_any_frame(&self) -> Vec<(usize, Vec<(String, usize)>)> {
        let mut out = Vec::new();
        for (frame_ix, tags) in self.frames.iter().enumerate() {
            let mut counts: HashMap<&str, usize> = HashMap::new();
            for tag in tags {
                *counts.entry(tag.as_str()).or_default() += 1;
            }
            let mut dupes: Vec<(String, usize)> = counts
                .into_iter()
                .filter(|(_, count)| *count > 1)
                .map(|(tag, count)| (tag.to_owned(), count))
                .collect();
            dupes.sort();
            if !dupes.is_empty() {
                out.push((frame_ix, dupes));
            }
        }
        out
    }
}

struct PrepaintProbe {
    child: AnyElement,
    on_prepaint: Box<dyn FnMut()>,
}

impl PrepaintProbe {
    fn new(child: impl IntoElement, on_prepaint: impl FnMut() + 'static) -> Self {
        Self {
            child: child.into_any_element(),
            on_prepaint: Box::new(on_prepaint),
        }
    }
}

impl IntoElement for PrepaintProbe {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for PrepaintProbe {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        (self.on_prepaint)();
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

struct RevealHost {
    focus: FocusHandle,
    scroll: Entity<CardScroll>,
    log: Rc<RefCell<FrameLog>>,
}

impl Render for RevealHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let log = self.log.clone();
        PrepaintProbe::new(
            v_flex()
                .size_full()
                .track_focus(&self.focus)
                .key_context("CardScrollRevealHost")
                .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
                .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
                .child(self.scroll.clone()),
            move || log.borrow_mut().start_frame(),
        )
    }
}

fn press_tab(visual: &mut VisualTestContext) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os("tab", os)
        .expect("valid keystroke")
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke, cx));
    visual.run_until_parked();
}

fn draw_frame(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
}

/// Pumps only frames GPUI scheduled itself (executor tasks and `on_next_frame`
/// callbacks). Never calls `window.refresh()` or `window.draw(cx)`, so GPUI's
/// `flush_effects` draws the window only when GPUI itself marked it dirty.
fn settle_scheduled_frames(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..16 {
        let ran = visual.update(|window, cx| window.simulate_next_frame(cx));
        visual.run_until_parked();
        if ran == 0 {
            break;
        }
    }
}

fn open_in_card_scroll<V: Render + 'static>(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
    log: Rc<RefCell<FrameLog>>,
    build_card: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) -> (VisualTestContext, FocusHandle) {
    cx.update(|cx| {
        yard_ui::init(cx);
        cx.bind_keys([
            KeyBinding::new("tab", FocusNext, Some("CardScrollRevealHost")),
            KeyBinding::new("shift-tab", FocusPrevious, Some("CardScrollRevealHost")),
        ]);
    });
    let host_focus = Rc::new(RefCell::new(None::<FocusHandle>));
    let window = cx.open_window(size(px(width), px(height)), {
        let host_focus = host_focus.clone();
        move |window, cx| {
            let focus = cx.focus_handle();
            *host_focus.borrow_mut() = Some(focus.clone());
            let card = cx.new(|cx| build_card(window, cx));
            let scroll = cx.new(|_| CardScroll::new(card));
            RevealHost { focus, scroll, log }
        }
    });
    let focus = host_focus.borrow().clone().expect("host focus handle");
    (VisualTestContext::from_window(window.into(), cx), focus)
}

struct PlainButtonsCard {
    log: Rc<RefCell<FrameLog>>,
}

impl Render for PlainButtonsCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let top_log = self.log.clone();
        let bottom_log = self.log.clone();
        Card::new()
            .child(CardScroll::focus_target(PrepaintProbe::new(
                div()
                    .debug_selector(|| "top-button".into())
                    .child(Button::new("top-button", "Top").on_click(|_, _| {})),
                move || top_log.borrow_mut().record("top-button"),
            )))
            .child(div().w_full().h(px(260.)))
            .child(CardScroll::focus_target(PrepaintProbe::new(
                div()
                    .debug_selector(|| "bottom-button".into())
                    .child(Button::new("bottom-button", "Bottom").on_click(|_, _| {})),
                move || bottom_log.borrow_mut().record("bottom-button"),
            )))
    }
}

fn assert_wheel_cancels_pending_reveal(cx: &mut TestAppContext, wheel_delta: f32) {
    let viewport_height = 180.;
    let log = Rc::new(RefCell::new(FrameLog::default()));
    let (mut visual, host_focus) = open_in_card_scroll(cx, 360., viewport_height, log.clone(), {
        let log = log.clone();
        move |_, _| PlainButtonsCard { log }
    });
    settle_scheduled_frames(&mut visual);
    visual.update(|window, cx| {
        window.activate_window();
        host_focus.focus(window, cx);
    });
    settle_scheduled_frames(&mut visual);
    press_tab(&mut visual);
    settle_scheduled_frames(&mut visual);
    let top_focus = visual.update(|window, cx| window.focused(cx).expect("top button focus"));
    let natural = visual
        .debug_bounds("bottom-button")
        .expect("bottom button bounds at top scroll limit");
    assert!(natural.bottom() > px(viewport_height));

    // Paint only the frame that schedules the reveal. Do not run scheduled
    // next-frame callbacks yet so the wheel arrives before the reveal frame.
    log.borrow_mut().clear();
    visual.update(|window, cx| {
        window.focus_next(cx);
    });
    let bottom_focus = visual.update(|window, cx| window.focused(cx).expect("bottom button focus"));
    assert_ne!(
        top_focus, bottom_focus,
        "keyboard focus must move below the fold"
    );
    let first = visual
        .debug_bounds("bottom-button")
        .expect("bottom button bounds before deferred reveal");
    assert_eq!(first, natural, "first frame must leave the reveal pending");

    // Positive wheel input at the top limit cannot change the offset. It must still cancel
    // the request, so detecting cancellation only by a changed scroll offset is insufficient.
    // Negative input scrolls down by just the delta, leaving the control below the fold.
    let expected_top = natural.top() + px(wheel_delta.min(0.));
    assert!(expected_top > px(viewport_height));
    visual.update(|window, cx| {
        window.dispatch_event(
            gpui::PlatformInput::Scroll(gpui::ScrollEvent {
                position: gpui::point(px(100.), px(100.)),
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(wheel_delta))),
                touch_phase: gpui::TouchPhase::Moved,
                ..Default::default()
            }),
            cx,
        );
        assert!(
            window.last_input_was_keyboard(),
            "pinned GPUI retains keyboard modality for wheel input"
        );
        assert!(
            bottom_focus.is_focused(window),
            "wheel must keep the same focus"
        );
    });
    settle_scheduled_frames(&mut visual);
    let after_wheel = visual
        .debug_bounds("bottom-button")
        .expect("bottom button bounds after wheel");
    assert!(
        (after_wheel.top() - expected_top).abs() < px(1.),
        "pending reveal overwrote wheel input (delta={wheel_delta}): \
         before={first:?}, after={after_wheel:?}, expected top={expected_top:?}"
    );

    for _ in 0..3 {
        draw_frame(&mut visual);
        assert!(visual.update(|window, _| bottom_focus.is_focused(window)));
        assert_eq!(
            visual
                .debug_bounds("bottom-button")
                .expect("unchanged focus bounds"),
            after_wheel,
            "later frames with unchanged focus must not retry the cancelled reveal"
        );
    }

    // A new keyboard focus change must enable reveal again.
    press_tab(&mut visual);
    settle_scheduled_frames(&mut visual);
    assert!(visual.update(|window, _| top_focus.is_focused(window)));
    press_tab(&mut visual);
    settle_scheduled_frames(&mut visual);
    assert!(visual.update(|window, _| bottom_focus.is_focused(window)));
    let revealed = visual
        .debug_bounds("bottom-button")
        .expect("revealed bottom button");
    assert!(
        revealed.top() >= px(0.) && revealed.bottom() <= px(viewport_height),
        "next keyboard focus change must reveal the control again: {revealed:?}"
    );
    assert_prepainted_once_per_frame(
        &log.borrow(),
        &["top-button", "bottom-button"],
        "wheel between reveal frames",
    );
}

#[gpui::test]
fn card_scroll_downward_wheel_between_reveal_frames_cancels_pending_reveal(
    cx: &mut TestAppContext,
) {
    assert_wheel_cancels_pending_reveal(cx, -30.);
}

#[gpui::test]
fn card_scroll_wheel_at_top_limit_between_reveal_frames_cancels_pending_reveal(
    cx: &mut TestAppContext,
) {
    assert_wheel_cancels_pending_reveal(cx, 30.);
}

#[gpui::test]
fn card_scroll_reveal_of_plain_button_below_fold_prepaints_once_per_frame(cx: &mut TestAppContext) {
    let viewport_height = 180.;
    let log = Rc::new(RefCell::new(FrameLog::default()));
    let (mut visual, host_focus) = open_in_card_scroll(cx, 360., viewport_height, log.clone(), {
        let log = log.clone();
        move |_, _| PlainButtonsCard { log }
    });

    assert!(
        visual.update(|window, _| window.is_a11y_enabled()),
        "window accessibility support must be enabled in tests"
    );

    settle_scheduled_frames(&mut visual);
    let bottom_before = visual
        .debug_bounds("bottom-button")
        .expect("bottom button bounds before reveal");
    assert!(
        bottom_before.bottom() > px(viewport_height),
        "bottom button must start below the fold: {bottom_before:?}"
    );

    // Focus the top button via keyboard so the next Tab moves to the below-the-fold button.
    visual.update(|window, cx| {
        window.activate_window();
        host_focus.focus(window, cx);
    });
    settle_scheduled_frames(&mut visual);
    log.borrow_mut().clear();
    press_tab(&mut visual);
    settle_scheduled_frames(&mut visual);
    assert!(
        log.borrow().duplicates_in_any_frame().is_empty(),
        "focusing visible top button must not prepaint any button twice in one frame: {:?}",
        log.borrow().duplicates_in_any_frame()
    );

    // Tab to the below-the-fold button so CardScroll scrolls to reveal it.
    log.borrow_mut().clear();
    press_tab(&mut visual);
    settle_scheduled_frames(&mut visual);

    let bottom_after = visual
        .debug_bounds("bottom-button")
        .expect("bottom button bounds after reveal");
    assert!(
        bottom_after.top() < bottom_before.top()
            && bottom_after.top() >= px(0.)
            && bottom_after.bottom() <= px(viewport_height) + px(1.),
        "CardScroll must scroll to reveal the below-the-fold button: before={bottom_before:?}, after={bottom_after:?}"
    );
    let dupes = log.borrow().duplicates_in_any_frame();
    assert!(
        dupes.is_empty(),
        "CardScroll reveal prepainted yard_ui::Button(s) more than once in a single frame \
         (pushes duplicate AccessKit node ids and calls set_focus twice when accessibility is active): {dupes:?}"
    );
}

mod with_virtual_list {
    use super::*;
    use gpui::Focusable;
    use yard_ui::{Label, VirtualList, VirtualListRow};

    struct ListAndButtonCard {
        list: Entity<VirtualList>,
        log: Rc<RefCell<FrameLog>>,
    }

    impl Render for ListAndButtonCard {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let list_log = self.log.clone();
            let button_log = self.log.clone();
            Card::new()
                .child(CardScroll::focus_target(PrepaintProbe::new(
                    div()
                        .debug_selector(|| "list-box".into())
                        .w_full()
                        .h(px(220.))
                        .child(self.list.clone()),
                    move || list_log.borrow_mut().record("virtual-list"),
                )))
                .child(CardScroll::focus_target(PrepaintProbe::new(
                    div().debug_selector(|| "below-list-button".into()).child(
                        Button::new("below-list-button", "Remove active").on_click(|_, _| {}),
                    ),
                    move || button_log.borrow_mut().record("below-list-button"),
                )))
        }
    }

    #[gpui::test]
    fn card_scroll_reveal_below_virtual_list_prepaints_list_rows_and_control_once_per_frame(
        cx: &mut TestAppContext,
    ) {
        let viewport_height = 180.;
        let log = Rc::new(RefCell::new(FrameLog::default()));
        let list_holder = Rc::new(RefCell::new(None::<Entity<VirtualList>>));

        let (mut visual, host_focus) =
            open_in_card_scroll(cx, 360., viewport_height, log.clone(), {
                let (log, list_holder) = (log.clone(), list_holder.clone());
                move |_, cx| {
                    let row_log = log.clone();
                    let list = cx.new(|cx| {
                        VirtualList::new(
                            "reveal-virtual-list",
                            "Reveal list",
                            20,
                            |index, _| ElementId::Integer(index as u64),
                            move |index, _, _, _| {
                                let row_log = row_log.clone();
                                VirtualListRow::new(PrepaintProbe::new(
                                    div()
                                        .w_full()
                                        .h(px(30.))
                                        .child(Label::new(format!("Row {index}"))),
                                    move || row_log.borrow_mut().record(format!("row/{index}")),
                                ))
                            },
                            cx,
                        )
                    });
                    *list_holder.borrow_mut() = Some(list.clone());
                    ListAndButtonCard { list, log }
                }
            });
        let list = list_holder.borrow().clone().expect("list created");

        settle_scheduled_frames(&mut visual);
        let button_before = visual
            .debug_bounds("below-list-button")
            .expect("below-list button bounds before reveal");
        assert!(
            button_before.bottom() > px(viewport_height),
            "control below VirtualList must start below the fold: {button_before:?}"
        );

        // Tab into the VirtualList first.
        visual.update(|window, cx| {
            window.activate_window();
            host_focus.focus(window, cx);
        });
        settle_scheduled_frames(&mut visual);
        press_tab(&mut visual);
        settle_scheduled_frames(&mut visual);
        assert!(
            visual.update(|window, cx| list.read(cx).focus_handle(cx).is_focused(window)),
            "first Tab must focus the VirtualList"
        );

        // Tab out of the VirtualList to the below-the-fold Button, triggering CardScroll reveal.
        log.borrow_mut().clear();
        press_tab(&mut visual);
        settle_scheduled_frames(&mut visual);

        let button_after = visual
            .debug_bounds("below-list-button")
            .expect("below-list button bounds after reveal");
        assert!(
            button_after.top() < button_before.top()
                && button_after.top() >= px(0.)
                && button_after.bottom() <= px(viewport_height) + px(1.),
            "CardScroll must scroll to reveal the button below VirtualList: before={button_before:?}, after={button_after:?}"
        );
        let dupes = log.borrow().duplicates_in_any_frame();
        assert!(
            dupes.is_empty(),
            "CardScroll reveal prepainted VirtualList / rows / Button more than once in a single frame \
             (pushes duplicate AccessKit node ids when accessibility is active): {dupes:?}"
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum DynamicTarget {
    Inserted,
    A,
    B,
    C,
}

impl DynamicTarget {
    fn tag(self) -> &'static str {
        match self {
            Self::Inserted => "target-inserted",
            Self::A => "target-a",
            Self::B => "target-b",
            Self::C => "target-c",
        }
    }
}

struct DynamicTargetsCard {
    order: Rc<RefCell<Vec<DynamicTarget>>>,
    handles: HashMap<DynamicTarget, FocusHandle>,
    log: Rc<RefCell<FrameLog>>,
}

impl Render for DynamicTargetsCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let items: Vec<DynamicTarget> = self.order.borrow().clone();
        let mut card = Card::new();
        for (ix, item) in items.iter().copied().enumerate() {
            let tag = item.tag();
            let handle = &self.handles[&item];
            let item_log = self.log.clone();
            card = card.child(CardScroll::focus_target(PrepaintProbe::new(
                div()
                    .id(tag)
                    .debug_selector(move || tag.into())
                    .h(px(30.))
                    .track_focus(handle)
                    .child(tag),
                move || item_log.borrow_mut().record(tag),
            )));
            if ix + 1 < items.len() {
                card = card.child(div().w_full().h(px(260.)).flex_none());
            }
        }
        card
    }
}

fn build_dynamic_handles(cx: &mut TestAppContext) -> HashMap<DynamicTarget, FocusHandle> {
    cx.update(|cx| {
        [
            DynamicTarget::Inserted,
            DynamicTarget::A,
            DynamicTarget::B,
            DynamicTarget::C,
        ]
        .into_iter()
        .map(|target| (target, cx.focus_handle().tab_stop(true)))
        .collect()
    })
}

fn assert_prepainted_once_per_frame(log: &FrameLog, expected_tags: &[&str], context: &str) {
    let dupes = log.duplicates_in_any_frame();
    assert!(
        dupes.is_empty(),
        "{context}: CardScroll prepainted element(s) more than once in a single frame: {dupes:?}"
    );
    assert!(
        !log.frames.is_empty(),
        "{context}: expected at least one rendered frame"
    );
    let mut expected: Vec<&str> = expected_tags.to_vec();
    expected.sort();
    for (frame_ix, tags) in log.frames.iter().enumerate() {
        let mut actual: Vec<&str> = tags.iter().map(String::as_str).collect();
        actual.sort();
        assert_eq!(
            actual, expected,
            "{context}: frame {frame_ix} must prepaint every active focus target exactly once"
        );
    }
}

#[gpui::test]
fn card_scroll_reveal_after_insertion_before_focus_target_reveals_focused_control(
    cx: &mut TestAppContext,
) {
    let viewport_height = 180.;
    let log = Rc::new(RefCell::new(FrameLog::default()));
    let order = Rc::new(RefCell::new(vec![
        DynamicTarget::A,
        DynamicTarget::B,
        DynamicTarget::C,
    ]));
    let handles = build_dynamic_handles(cx);

    let (mut visual, host_focus) = open_in_card_scroll(cx, 360., viewport_height, log.clone(), {
        let (order, handles, log) = (order.clone(), handles.clone(), log.clone());
        move |_, _| DynamicTargetsCard {
            order,
            handles,
            log,
        }
    });

    settle_scheduled_frames(&mut visual);
    let c_before = visual
        .debug_bounds(DynamicTarget::C.tag())
        .expect("target C bounds before reveal");
    assert!(
        c_before.bottom() > px(viewport_height),
        "target C must start below the fold: {c_before:?}"
    );

    visual.update(|window, cx| {
        window.activate_window();
        host_focus.focus(window, cx);
    });
    settle_scheduled_frames(&mut visual);
    press_tab(&mut visual);
    settle_scheduled_frames(&mut visual);

    // Insert a new focus target before A and move keyboard focus to C in the same update.
    log.borrow_mut().clear();
    *order.borrow_mut() = vec![
        DynamicTarget::Inserted,
        DynamicTarget::A,
        DynamicTarget::B,
        DynamicTarget::C,
    ];
    let target_c = handles[&DynamicTarget::C].clone();
    visual.update(|window, cx| target_c.focus(window, cx));
    settle_scheduled_frames(&mut visual);

    let c_after = visual
        .debug_bounds(DynamicTarget::C.tag())
        .expect("target C bounds after insertion and focus move");
    assert!(
        c_after.top() >= px(0.) && c_after.bottom() <= px(viewport_height),
        "focused target C must be fully inside the viewport after inserting a target before A: {c_after:?}"
    );
    assert_prepainted_once_per_frame(
        &log.borrow(),
        &[
            DynamicTarget::Inserted.tag(),
            DynamicTarget::A.tag(),
            DynamicTarget::B.tag(),
            DynamicTarget::C.tag(),
        ],
        "insertion before focus target",
    );
}

#[gpui::test]
fn card_scroll_reveal_after_reordering_focus_target_before_first_reveals_focused_control(
    cx: &mut TestAppContext,
) {
    let viewport_height = 180.;
    let log = Rc::new(RefCell::new(FrameLog::default()));
    let order = Rc::new(RefCell::new(vec![
        DynamicTarget::A,
        DynamicTarget::B,
        DynamicTarget::C,
    ]));
    let handles = build_dynamic_handles(cx);

    let (mut visual, host_focus) = open_in_card_scroll(cx, 360., viewport_height, log.clone(), {
        let (order, handles, log) = (order.clone(), handles.clone(), log.clone());
        move |_, _| DynamicTargetsCard {
            order,
            handles,
            log,
        }
    });

    settle_scheduled_frames(&mut visual);
    visual.update(|window, cx| {
        window.activate_window();
        host_focus.focus(window, cx);
    });
    settle_scheduled_frames(&mut visual);
    // Tab through A -> B so the top of the card is scrolled above the viewport before moving C before A.
    for _ in 0..2 {
        press_tab(&mut visual);
        settle_scheduled_frames(&mut visual);
    }
    let a_before = visual
        .debug_bounds(DynamicTarget::A.tag())
        .expect("target A bounds while scrolled to B");
    assert!(
        a_before.top() < px(0.),
        "top of card must be scrolled above the viewport before reordering C before A: {a_before:?}"
    );

    // Move C before A and move keyboard focus to C in the same update.
    log.borrow_mut().clear();
    *order.borrow_mut() = vec![DynamicTarget::C, DynamicTarget::A, DynamicTarget::B];
    let target_c = handles[&DynamicTarget::C].clone();
    visual.update(|window, cx| target_c.focus(window, cx));
    settle_scheduled_frames(&mut visual);

    let c_after = visual
        .debug_bounds(DynamicTarget::C.tag())
        .expect("target C bounds after reorder and focus move");
    assert!(
        c_after.top() >= px(0.) && c_after.bottom() <= px(viewport_height),
        "focused target C must be fully inside the viewport after moving C before A: {c_after:?}"
    );
    assert_prepainted_once_per_frame(
        &log.borrow(),
        &[
            DynamicTarget::C.tag(),
            DynamicTarget::A.tag(),
            DynamicTarget::B.tag(),
        ],
        "reordering C before A",
    );
}

#[gpui::test]
fn card_scroll_reveal_after_removal_before_focus_target_reveals_focused_control(
    cx: &mut TestAppContext,
) {
    let viewport_height = 180.;
    let log = Rc::new(RefCell::new(FrameLog::default()));
    let order = Rc::new(RefCell::new(vec![
        DynamicTarget::A,
        DynamicTarget::B,
        DynamicTarget::C,
    ]));
    let handles = build_dynamic_handles(cx);

    let (mut visual, host_focus) = open_in_card_scroll(cx, 360., viewport_height, log.clone(), {
        let (order, handles, log) = (order.clone(), handles.clone(), log.clone());
        move |_, _| DynamicTargetsCard {
            order,
            handles,
            log,
        }
    });

    settle_scheduled_frames(&mut visual);
    visual.update(|window, cx| {
        window.activate_window();
        host_focus.focus(window, cx);
    });
    settle_scheduled_frames(&mut visual);

    // Tab through A -> B -> C so the viewport scrolls down to C and B is above the fold.
    for _ in 0..3 {
        press_tab(&mut visual);
        settle_scheduled_frames(&mut visual);
    }
    let b_before = visual
        .debug_bounds(DynamicTarget::B.tag())
        .expect("target B bounds while scrolled to C");
    assert!(
        b_before.top() < px(0.),
        "target B must be scrolled above the viewport before removal: {b_before:?}"
    );

    // Remove A (before B) and move keyboard focus to B in the same update.
    log.borrow_mut().clear();
    *order.borrow_mut() = vec![DynamicTarget::B, DynamicTarget::C];
    let target_b = handles[&DynamicTarget::B].clone();
    visual.update(|window, cx| target_b.focus(window, cx));
    settle_scheduled_frames(&mut visual);

    let b_after = visual
        .debug_bounds(DynamicTarget::B.tag())
        .expect("target B bounds after removal before it");
    assert!(
        b_after.top() >= px(0.) && b_after.bottom() <= px(viewport_height),
        "focused target B must be fully inside the viewport after removing target A before it: {b_after:?}"
    );
    assert_prepainted_once_per_frame(
        &log.borrow(),
        &[DynamicTarget::B.tag(), DynamicTarget::C.tag()],
        "removal before focus target",
    );
}

struct PanicOnLayout {
    armed: Rc<Cell<bool>>,
    child: AnyElement,
}

impl PanicOnLayout {
    fn new(armed: Rc<Cell<bool>>, child: impl IntoElement) -> Self {
        Self {
            armed,
            child: child.into_any_element(),
        }
    }
}

impl IntoElement for PanicOnLayout {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for PanicOnLayout {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        if self.armed.get() {
            panic!("simulated layout panic inside CardScroll child");
        }
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

struct AutoscrollProbe {
    child: AnyElement,
    captured: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl AutoscrollProbe {
    fn new(child: impl IntoElement, captured: Rc<Cell<Option<Bounds<Pixels>>>>) -> Self {
        Self {
            child: child.into_any_element(),
            captured,
        }
    }
}

impl IntoElement for AutoscrollProbe {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for AutoscrollProbe {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
        self.captured.set(window.take_autoscroll());
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

struct PanickingCard {
    armed: Rc<Cell<bool>>,
}

impl Render for PanickingCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Card::new().child(PanicOnLayout::new(
            self.armed.clone(),
            div().h(px(30.)).child("panicking-child"),
        ))
    }
}

struct StandaloneTargetView {
    focus: FocusHandle,
    autoscroll: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Render for StandaloneTargetView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        AutoscrollProbe::new(
            CardScroll::focus_target(
                div()
                    .id("standalone-focus-target")
                    .h(px(30.))
                    .track_focus(&self.focus)
                    .child("Standalone"),
            ),
            self.autoscroll.clone(),
        )
    }
}

#[gpui::test]
fn card_scroll_layout_panic_restores_scope_for_standalone_target_in_other_window(
    cx: &mut TestAppContext,
) {
    let armed = Rc::new(Cell::new(false));
    let (mut card_window, _) = open_in_card_scroll(cx, 360., 180., Rc::default(), {
        let armed = armed.clone();
        move |_, _| PanickingCard { armed }
    });
    draw_frame(&mut card_window);

    let autoscroll = Rc::new(Cell::new(None));
    let standalone_focus = cx.update(|cx| cx.focus_handle().tab_stop(true));
    let other_handle = cx.open_window(size(px(360.), px(180.)), {
        let focus = standalone_focus.clone();
        let autoscroll = autoscroll.clone();
        move |_, _| StandaloneTargetView { focus, autoscroll }
    });
    let mut other_window = VisualTestContext::from_window(other_handle.into(), cx);

    // Baseline: outside any CardScroll, a focused CardScroll::focus_target requests autoscroll.
    other_window.update(|window, cx| {
        window.activate_window();
        standalone_focus.focus(window, cx);
    });
    draw_frame(&mut other_window);
    assert!(
        autoscroll.get().is_some(),
        "baseline standalone focus_target outside any CardScroll must request autoscroll"
    );

    // Trigger and catch a panic inside a CardScroll child during layout.
    armed.set(true);
    let draw_result = card_window.update(|window, cx| {
        catch_unwind(AssertUnwindSafe(|| {
            window.refresh();
            window.draw(cx).clear(cx);
        }))
    });
    assert!(
        draw_result.is_err(),
        "armed child inside CardScroll must panic during layout"
    );

    // A subsequent draw in another window must still treat a standalone focus_target as outside a card.
    autoscroll.set(None);
    draw_frame(&mut other_window);
    assert!(
        autoscroll.get().is_some(),
        "standalone focus_target in another window lost its autoscroll fallback after a caught \
         CardScroll layout panic (RevealScope was left installed)"
    );
}

#[gpui::test]
fn card_scroll_layout_panic_restores_scope_for_standalone_target_in_same_window(
    cx: &mut TestAppContext,
) {
    // GPUI's `Window::with_rendered_view` and `Window::with_id` do not pop
    // `rendered_entity_stack` / `element_id_stack` on unwind, so a second full `window.draw(cx)`
    // on the same panicked window always fails GPUI's own stack-emptiness assertions regardless
    // of `CardScroll`. After catching the layout panic inside `window.draw(cx)`, this test drives
    // a standalone `CardScroll::focus_target` directly on the same `Window` via
    // `AnyElement::prepaint_as_root` and checks `window.take_autoscroll()`.
    cx.update(yard_ui::init);

    // Control: a layout panic outside CardScroll still allows a standalone focus_target on the
    // same window to request autoscroll via `prepaint_as_root`.
    let control_armed = Rc::new(Cell::new(false));
    let control_focus = cx.update(|cx| cx.focus_handle().tab_stop(true));
    let control_handle = cx.open_window(size(px(360.), px(180.)), {
        let armed = control_armed.clone();
        move |_, _| PanickingCard { armed }
    });
    let mut control_window = VisualTestContext::from_window(control_handle.into(), cx);
    draw_frame(&mut control_window);

    control_armed.set(true);
    let control_autoscroll = control_window.update(|window, cx| {
        window.activate_window();
        control_focus.focus(window, cx);
        let draw_result = catch_unwind(AssertUnwindSafe(|| {
            window.refresh();
            window.draw(cx).clear(cx);
        }));
        assert!(
            draw_result.is_err(),
            "control window must panic during layout"
        );
        let mut standalone = CardScroll::focus_target(div().h(px(30.)).track_focus(&control_focus))
            .into_any_element();
        standalone.prepaint_as_root(
            Point::default(),
            size(px(360.), px(180.)).into(),
            window,
            cx,
        );
        let autoscroll = window.take_autoscroll();
        window.remove_window();
        autoscroll
    });
    assert!(
        control_autoscroll.is_some(),
        "control: standalone focus_target on the same window after a non-CardScroll layout panic \
         must request autoscroll"
    );

    // Under test: a child of CardScroll panics during layout and the panic is caught.
    let armed = Rc::new(Cell::new(false));
    let standalone_focus = cx.update(|cx| cx.focus_handle().tab_stop(true));
    let (mut card_window, _) = open_in_card_scroll(cx, 360., 180., Rc::default(), {
        let armed = armed.clone();
        move |_, _| PanickingCard { armed }
    });
    draw_frame(&mut card_window);

    armed.set(true);
    let same_window_autoscroll = card_window.update(|window, cx| {
        window.activate_window();
        standalone_focus.focus(window, cx);
        let draw_result = catch_unwind(AssertUnwindSafe(|| {
            window.refresh();
            window.draw(cx).clear(cx);
        }));
        assert!(
            draw_result.is_err(),
            "armed child inside CardScroll must panic during layout"
        );
        let mut standalone =
            CardScroll::focus_target(div().h(px(30.)).track_focus(&standalone_focus))
                .into_any_element();
        standalone.prepaint_as_root(
            Point::default(),
            size(px(360.), px(180.)).into(),
            window,
            cx,
        );
        let autoscroll = window.take_autoscroll();
        window.remove_window();
        autoscroll
    });
    assert!(
        same_window_autoscroll.is_some(),
        "standalone focus_target in the same window lost its autoscroll fallback after a caught \
         CardScroll layout panic (RevealScope was left installed)"
    );
}
