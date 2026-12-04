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
//! Test (a) uses only plain `yard_ui::Button` controls (no `VirtualList`, runs without `dev`).
//! Test (b) adds a `VirtualList` (and its rows) above the revealed `yard_ui::Button` (`dev` only).

use gpui::{
    AnyElement, App, AppContext, Bounds, Context, Element, ElementId, Entity, FocusHandle,
    GlobalElementId, InspectorElementId, InteractiveElement, IntoElement, KeyBinding, Keystroke,
    LayoutId, ParentElement, Pixels, Render, Styled, TestAppContext, VisualTestContext, Window,
    div, px, size,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc};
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

#[gpui::test]
#[ignore = "YARD#32: CardScroll reveal prepaints twice in one frame"]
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

    draw_frame(&mut visual);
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
    draw_frame(&mut visual);
    log.borrow_mut().clear();
    press_tab(&mut visual);
    draw_frame(&mut visual);
    assert!(
        log.borrow().duplicates_in_any_frame().is_empty(),
        "focusing visible top button must not prepaint any button twice in one frame: {:?}",
        log.borrow().duplicates_in_any_frame()
    );

    // Tab to the below-the-fold button so CardScroll scrolls to reveal it.
    log.borrow_mut().clear();
    press_tab(&mut visual);
    draw_frame(&mut visual);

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

#[cfg(feature = "dev")]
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
    #[ignore = "YARD#32: CardScroll reveal prepaints twice in one frame"]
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

        draw_frame(&mut visual);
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
        draw_frame(&mut visual);
        press_tab(&mut visual);
        draw_frame(&mut visual);
        assert!(
            visual.update(|window, cx| list.read(cx).focus_handle(cx).is_focused(window)),
            "first Tab must focus the VirtualList"
        );

        // Tab out of the VirtualList to the below-the-fold Button, triggering CardScroll reveal.
        log.borrow_mut().clear();
        press_tab(&mut visual);
        draw_frame(&mut visual);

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
