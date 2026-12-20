use gpui::{
    AnyElement, App, AppContext, Bounds, Context, Element, ElementId, Entity, EntityInputHandler,
    FocusHandle, Focusable, GlobalElementId, InspectorElementId, InteractiveElement, IntoElement,
    KeyBinding, Keystroke, LayoutId, Modifiers, MouseButton, ParentElement, Pixels, Render,
    ScrollDelta, ScrollEvent, Style, Styled, TestAppContext, VisualTestContext, Window, div, point,
    px, size,
};
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
    time::Duration,
};
use yard_ui::{
    Button, Card, CardScroll, SectionHeader, Space, TextArea, TextField, bind_text_area_keys,
    v_flex,
};

gpui::actions!(text_area_grow_parent_test, [FocusNext, FocusPrevious]);

type Counter = Rc<Cell<usize>>;
type OnPrepaint = Box<dyn FnMut()>;
type SharedNotesCard = Rc<RefCell<Option<Entity<NotesCard>>>>;
type SharedWrappedNotesCard = Rc<RefCell<Option<Entity<WrappedNotesCard>>>>;
type SharedOwnershipCard = Rc<RefCell<Option<Entity<OwnershipCard>>>>;
type SharedPlainAreaCard = Rc<RefCell<Option<Entity<PlainAreaCard>>>>;
type SharedFocusHandle = Rc<RefCell<Option<FocusHandle>>>;
type SharedBoundsCell = Rc<Cell<Option<Bounds<Pixels>>>>;

#[cfg(target_os = "macos")]
const TEXT_START_KEY: &str = "cmd-up";
#[cfg(not(target_os = "macos"))]
const TEXT_START_KEY: &str = "ctrl-home";

#[cfg(target_os = "macos")]
const TEXT_END_KEY: &str = "cmd-down";
#[cfg(not(target_os = "macos"))]
const TEXT_END_KEY: &str = "ctrl-end";

fn bounds_inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    let eps = px(0.5);
    inner.top() >= outer.top() - eps
        && inner.bottom() <= outer.bottom() + eps
        && inner.left() >= outer.left() - eps
        && inner.right() <= outer.right() + eps
}

struct PrepaintProbe {
    child: AnyElement,
    on_prepaint: OnPrepaint,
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

struct NotesCard {
    area: Entity<TextArea>,
    width: Pixels,
}

impl Render for NotesCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Card::new()
            .debug_selector(|| "parent-scroll-card".into())
            .child(
                div()
                    .debug_selector(|| "parent-scroll-area-box".into())
                    .w(self.width)
                    .child(self.area.clone()),
            )
    }
}

struct ParentScrollHost {
    scroll: Entity<CardScroll>,
    viewport_height: Pixels,
    top_margin: Pixels,
    draws: Counter,
}

impl Render for ParentScrollHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let draws = self.draws.clone();
        PrepaintProbe::new(
            v_flex()
                .size_full()
                .child(div().h(self.top_margin).flex_none())
                .child(
                    div()
                        .debug_selector(|| "parent-scroll-viewport".into())
                        .w_full()
                        .h(self.viewport_height)
                        .flex_none()
                        .child(self.scroll.clone()),
                ),
            move || draws.set(draws.get() + 1),
        )
    }
}

struct ParentScrollFixture {
    card: Entity<NotesCard>,
    area: Entity<TextArea>,
    cx: VisualTestContext,
    draws: Counter,
}

impl ParentScrollFixture {
    fn open(cx: &mut TestAppContext, area_width: f32, viewport_height: f32) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            bind_text_area_keys(cx);
        });
        let draws: Counter = Rc::default();
        let draws_for_host = draws.clone();
        let card_holder: SharedNotesCard = Rc::default();
        let card_out = card_holder.clone();
        // Leave margin above and below the CardScroll viewport inside the window so
        // drag points past either visible edge remain valid in-window coordinates.
        let window = cx.open_window(size(px(500.), px(320.)), move |window, cx| {
            let area = cx.new(|cx| {
                TextArea::new(window, cx)
                    .label("Notes")
                    .auto_height(1, None)
            });
            let card = cx.new(|_| NotesCard {
                area,
                width: px(area_width),
            });
            *card_out.borrow_mut() = Some(card.clone());
            let scroll = cx.new(|_| CardScroll::new(card));
            ParentScrollHost {
                scroll,
                viewport_height: px(viewport_height),
                top_margin: px(50.),
                draws: draws_for_host,
            }
        });
        let card = card_holder.borrow().clone().expect("notes card created");
        let area = card.read_with(cx, |card, _| card.area.clone());
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, cx| {
            window.activate_window();
            area.focus_handle(cx).focus(window, cx);
        });
        let mut fixture = Self {
            card,
            area,
            cx: visual,
            draws,
        };
        fixture.settle_scheduled();
        fixture
    }

    fn settle_scheduled(&mut self) {
        settle_scheduled_frames(&mut self.cx, &self.draws);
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
        self.settle_scheduled();
    }

    fn set_area_width(&mut self, width: f32) {
        self.card.update(&mut self.cx, |card, cx| {
            card.width = px(width);
            cx.notify();
        });
    }

    fn caret(&mut self) -> usize {
        self.read(|area| area.caret().0)
    }

    fn selection(&mut self) -> Range<usize> {
        self.read(TextArea::selection)
    }

    fn parent_viewport(&mut self) -> Bounds<Pixels> {
        self.cx
            .debug_bounds("parent-scroll-viewport")
            .expect("parent CardScroll viewport was drawn")
    }

    fn card_bounds(&mut self) -> Bounds<Pixels> {
        self.cx
            .debug_bounds("parent-scroll-card")
            .expect("Card inside CardScroll was drawn")
    }

    /// Vertical scroll offset of the enclosing `CardScroll` (>= 0 as the card scrolls down).
    fn parent_scroll_y(&mut self) -> Pixels {
        self.parent_viewport().top() - self.card_bounds().top()
    }

    fn area_viewport(&mut self) -> Bounds<Pixels> {
        self.cx
            .debug_bounds("yard-text-area-viewport")
            .expect("TextArea viewport was drawn")
    }

    /// Queries the IME anchor through `EntityInputHandler::bounds_for_range`.
    fn ime_bounds(&mut self, range_utf16: Range<usize>) -> Bounds<Pixels> {
        let viewport = self.area_viewport();
        self.update(|area, window, cx| area.bounds_for_range(range_utf16, viewport, window, cx))
            .expect("TextArea reports bounds for the requested UTF-16 range")
    }

    fn ime_caret_bounds(&mut self) -> Bounds<Pixels> {
        let offset = self.caret();
        let utf16 = self.text()[..offset].encode_utf16().count();
        self.ime_bounds(utf16..utf16)
    }

    fn line_height(&mut self) -> Pixels {
        self.ime_bounds(0..0).size.height
    }

    fn press_key(&mut self, key: &str) {
        let os = self.cx.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .unwrap_or_else(|err| panic!("valid keystroke {key:?}: {err}"))
            .with_simulated_ime();
        self.cx.update(|window, cx| {
            window.dispatch_keystroke(keystroke, cx);
        });
    }

    fn wheel_parent(&mut self, delta_y: f32) {
        let position = self.parent_viewport().center();
        self.cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(delta_y))),
            ..ScrollEvent::default()
        });
        self.settle_scheduled();
    }

    /// Runs `action` and allows at most two draws for the caret to come inside
    /// `CardScroll`'s visible bounds, letting GPUI schedule any follow-up frame
    /// on its own without forcing `window.refresh()`.
    ///
    /// `CardScroll` intentionally prepaints its subtree only once per frame so
    /// GPUI does not push duplicate AccessKit node ids (see
    /// `card_scroll_a11y_reveal.rs`). Therefore, an autoscroll requested by
    /// `TextArea` in draw 1 is applied either in draw 1 (if the parent handles
    /// it synchronously) or on draw 2 at the latest (when `CardScroll` schedules
    /// the next frame and applies the deferred scroll before prepainting children).
    fn run_and_settle_reveal(
        &mut self,
        prime_keyboard: bool,
        action: impl FnOnce(&mut Self),
    ) -> usize {
        if prime_keyboard {
            self.cx.update(|window, cx| {
                if !window.last_input_was_keyboard() {
                    window.dispatch_keystroke(Keystroke::default(), cx);
                }
            });
        }
        self.settle_scheduled();
        self.draws.set(0);
        action(self);
        self.cx.run_until_parked();
        if self.draws.get() == 0 {
            self.cx.update(|window, cx| {
                window.draw(cx).clear(cx);
            });
        }
        self.settle_scheduled();
        self.draws.get()
    }

    fn advance_drag_tick(&mut self) {
        self.cx.executor().advance_clock(Duration::from_millis(40));
        self.settle_scheduled();
    }
}

#[gpui::test]
fn unlimited_area_typing_past_parent_bottom_reveals_caret_and_ime_anchor(cx: &mut TestAppContext) {
    let mut f = ParentScrollFixture::open(cx, 320., 160.);
    let parent = f.parent_viewport();
    let line_height = f.line_height();
    let initial_row0_top = f.ime_bounds(0..0).top();
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
    assert_eq!(f.parent_scroll_y(), Pixels::ZERO);

    let mut scrolled_at_least_once = false;

    // Type 12 short lines key-by-key, passing well below the 160px CardScroll bottom.
    for line in 0..12 {
        for key in ["r", "o", "w"] {
            let draws = f.run_and_settle_reveal(true, |f| f.press_key(key));
            assert!(
                draws <= 2,
                "line {line} key {key:?}: reveal took {draws} draws, expected at most 2"
            );
            let caret = f.ime_caret_bounds();
            assert!(
                bounds_inside(caret, parent),
                "line {line} key {key:?}: IME caret anchor {caret:?} must lie inside parent viewport {parent:?} \
                 (parent_scroll_y={:?}, area_scroll_y={:?})",
                f.parent_scroll_y(),
                f.read(TextArea::scroll_y),
            );
            assert_eq!(
                f.read(TextArea::scroll_y),
                Pixels::ZERO,
                "line {line} key {key:?}: unlimited TextArea must keep scroll_y at 0"
            );
        }

        if line + 1 < 12 {
            let prev_scroll_before_enter = f.parent_scroll_y();
            let draws = f.run_and_settle_reveal(true, |f| f.press_key("enter"));
            assert!(
                draws <= 2,
                "line {line} Enter: reveal took {draws} draws, expected at most 2"
            );
            let caret = f.ime_caret_bounds();
            let parent_scroll = f.parent_scroll_y();
            assert!(
                bounds_inside(caret, parent),
                "line {line} Enter: IME caret anchor {caret:?} must lie inside parent viewport {parent:?} \
                 (parent_scroll_y={parent_scroll:?}, area_scroll_y={:?})",
                f.read(TextArea::scroll_y),
            );
            assert_eq!(
                f.read(TextArea::scroll_y),
                Pixels::ZERO,
                "line {line} Enter: unlimited TextArea must keep scroll_y at 0"
            );

            let new_row = line + 1;
            let projected_bottom_before_scroll =
                initial_row0_top + line_height * (new_row as f32 + 1.) - prev_scroll_before_enter;
            if projected_bottom_before_scroll > parent.bottom() + px(0.5) {
                scrolled_at_least_once = true;
                assert!(
                    parent_scroll > prev_scroll_before_enter + px(1.),
                    "line {line} Enter past parent bottom: CardScroll must advance scroll offset \
                     (before={prev_scroll_before_enter:?}, after={parent_scroll:?})"
                );
            }
        }
    }

    assert!(
        scrolled_at_least_once,
        "test must type enough lines to pass the parent viewport bottom"
    );
    assert!(
        f.parent_scroll_y() > line_height * 4.,
        "expected CardScroll to have scrolled down by several rows, got {:?}",
        f.parent_scroll_y()
    );

    // An IME preedit at the scrolled bottom also reports its anchor inside the visible parent.
    let preedit_start_utf16 = f.text().encode_utf16().count();
    let draws = f.run_and_settle_reveal(true, |f| {
        let marked = "かな";
        let end = marked.encode_utf16().count();
        f.update(|area, window, cx| {
            area.replace_and_mark_text_in_range(None, marked, Some(end..end), window, cx);
        });
    });
    assert!(draws <= 2);
    let marked_end_utf16 = preedit_start_utf16 + "かな".encode_utf16().count();
    let ime_caret = f.ime_caret_bounds();
    let ime_marked = f.ime_bounds(preedit_start_utf16..marked_end_utf16);
    assert!(
        bounds_inside(ime_caret, parent),
        "IME caret anchor during composition {ime_caret:?} must lie inside parent viewport {parent:?}"
    );
    assert!(
        bounds_inside(ime_marked, parent),
        "IME marked range anchor {ime_marked:?} must lie inside parent viewport {parent:?}"
    );
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
}

#[gpui::test]
fn unlimited_area_caret_motion_to_top_and_end_reveals_through_parent(cx: &mut TestAppContext) {
    let mut f = ParentScrollFixture::open(cx, 320., 160.);
    let parent = f.parent_viewport();
    let line_height = f.line_height();
    let text = (1..=14)
        .map(|row| format!("line {row}"))
        .collect::<Vec<_>>()
        .join("\n");
    f.set_text(&text);
    assert_eq!(f.read(TextArea::visual_rows).len(), 14);
    assert_eq!(f.parent_scroll_y(), Pixels::ZERO);

    // Put the caret at byte 0 first so the jump to the end genuinely moves the caret.
    let draws_init = f.run_and_settle_reveal(true, |f| f.press_key(TEXT_START_KEY));
    assert!(draws_init <= 2);
    assert_eq!(f.caret(), 0);
    assert_eq!(f.parent_scroll_y(), Pixels::ZERO);

    // Move to the end of the 14-line document: CardScroll must scroll down to show the caret.
    let draws_end_1 = f.run_and_settle_reveal(true, |f| f.press_key(TEXT_END_KEY));
    assert!(
        draws_end_1 <= 2,
        "{TEXT_END_KEY} reveal took {draws_end_1} draws, expected at most 2"
    );
    assert_eq!(f.caret(), text.len());
    let scroll_at_end = f.parent_scroll_y();
    assert!(
        scroll_at_end > line_height * 5.,
        "{TEXT_END_KEY} must scroll CardScroll down to row 14: scroll={scroll_at_end:?}"
    );
    let end_caret = f.ime_caret_bounds();
    assert!(
        bounds_inside(end_caret, parent),
        "{TEXT_END_KEY} IME caret anchor {end_caret:?} must lie inside parent viewport {parent:?}"
    );
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);

    // Move to the start with cmd-up / ctrl-home: CardScroll must scroll back up to row 0.
    let draws_start = f.run_and_settle_reveal(true, |f| f.press_key(TEXT_START_KEY));
    assert!(
        draws_start <= 2,
        "{TEXT_START_KEY} reveal took {draws_start} draws, expected at most 2"
    );
    assert_eq!(f.caret(), 0);
    let scroll_at_start = f.parent_scroll_y();
    assert!(
        scroll_at_start < scroll_at_end - line_height * 4.,
        "{TEXT_START_KEY} must scroll CardScroll back up toward top: end={scroll_at_end:?}, start={scroll_at_start:?}"
    );
    let start_caret = f.ime_caret_bounds();
    assert!(
        bounds_inside(start_caret, parent),
        "{TEXT_START_KEY} IME caret anchor {start_caret:?} must lie inside parent viewport {parent:?}"
    );
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);

    // Move back down to the end: CardScroll must scroll down again and keep the IME anchor in view.
    let draws_end_2 = f.run_and_settle_reveal(true, |f| f.press_key(TEXT_END_KEY));
    assert!(
        draws_end_2 <= 2,
        "second {TEXT_END_KEY} reveal took {draws_end_2} draws, expected at most 2"
    );
    assert_eq!(f.caret(), text.len());
    let scroll_back_end = f.parent_scroll_y();
    assert!(
        scroll_back_end > scroll_at_start + line_height * 4.,
        "second {TEXT_END_KEY} must scroll CardScroll back down: start={scroll_at_start:?}, end={scroll_back_end:?}"
    );
    let back_end_caret = f.ime_caret_bounds();
    assert!(
        bounds_inside(back_end_caret, parent),
        "second {TEXT_END_KEY} IME caret anchor {back_end_caret:?} must lie inside parent viewport {parent:?}"
    );
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
}

#[gpui::test]
fn unlimited_area_width_reflow_pushing_caret_down_reveals_through_parent(cx: &mut TestAppContext) {
    let mut f = ParentScrollFixture::open(cx, 420., 160.);
    let parent = f.parent_viewport();
    let line_height = f.line_height();
    let sentence = "word ".repeat(20);
    f.set_text(&sentence);
    assert_eq!(f.caret(), sentence.len());

    let wide_rows = f.read(TextArea::visual_rows).len();
    assert!(
        wide_rows <= 3,
        "wide text should fit in <= 3 rows inside the 160px parent, got {wide_rows}"
    );
    assert_eq!(f.parent_scroll_y(), Pixels::ZERO);
    assert!(
        bounds_inside(f.ime_caret_bounds(), parent),
        "caret starts visible inside the parent at wide width"
    );

    // Narrow the area's container so the text wraps into many rows, pushing the caret
    // past CardScroll's visible bottom.
    let draws = f.run_and_settle_reveal(false, |f| f.set_area_width(110.));
    assert!(
        draws <= 2,
        "width reflow reveal took {draws} draws, expected at most 2"
    );
    let narrow_rows = f.read(TextArea::visual_rows).len();
    assert!(
        narrow_rows >= 8,
        "narrowing to 110px must reflow into >= 8 rows so the caret passes the parent bottom, got {narrow_rows}"
    );
    assert!(
        f.parent_scroll_y() > line_height * 2.,
        "width reflow pushing caret below parent bottom must scroll CardScroll: scroll={:?}",
        f.parent_scroll_y()
    );
    let caret = f.ime_caret_bounds();
    assert!(
        bounds_inside(caret, parent),
        "IME caret anchor after reflow {caret:?} must lie inside parent viewport {parent:?}"
    );
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
}

#[gpui::test]
fn unlimited_area_drag_past_parent_bottom_selects_and_scrolls_parent(cx: &mut TestAppContext) {
    let mut f = ParentScrollFixture::open(cx, 320., 160.);
    let text = "abcd\n".repeat(40);
    f.set_text(&text);
    let parent = f.parent_viewport();
    let line_height = f.line_height();
    let first = f.ime_bounds(0..0);
    assert!(bounds_inside(first, parent));
    assert_eq!(f.parent_scroll_y(), Pixels::ZERO);
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);

    let initial_last_visible_row =
        (((parent.bottom() - first.top()) / line_height).floor() as usize).max(1);
    let start = point(first.left() + px(0.25), first.center().y);
    let below_parent = point(start.x, parent.bottom() + px(15.));

    f.cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    f.settle_scheduled();
    assert_eq!(f.caret(), 0);

    // Drag just past CardScroll's visible bottom and hold while advancing the clock.
    f.cx.simulate_mouse_move(below_parent, MouseButton::Left, Modifiers::default());
    f.settle_scheduled();
    f.advance_drag_tick();
    let scroll_early = f.parent_scroll_y();
    let sel_early = f.selection();
    assert_eq!(
        f.read(TextArea::scroll_y),
        Pixels::ZERO,
        "unlimited area must keep scroll_y at 0 during bottom-edge drag"
    );
    assert!(
        scroll_early > Pixels::ZERO,
        "dragging past CardScroll bottom must start scrolling the parent: scroll_early={scroll_early:?}"
    );

    for _ in 0..8 {
        f.advance_drag_tick();
        assert_eq!(
            f.read(TextArea::scroll_y),
            Pixels::ZERO,
            "unlimited area must keep scroll_y at 0 across drag autoscroll ticks"
        );
    }

    let scroll_later = f.parent_scroll_y();
    let sel_later = f.selection();
    assert!(
        scroll_later > scroll_early + line_height,
        "holding pointer past CardScroll bottom must keep scrolling parent: early={scroll_early:?}, later={scroll_later:?}"
    );
    assert_eq!(sel_later.start, 0);
    assert!(
        sel_later.end > sel_early.end,
        "selection must keep extending as rows come into view: early={sel_early:?}, later={sel_later:?}"
    );
    let focus_row = sel_later.end / 5;
    assert!(
        focus_row > initial_last_visible_row,
        "selection must reach rows initially below parent bottom (initial_last_visible_row={initial_last_visible_row}, focus_row={focus_row}, sel={sel_later:?})"
    );

    // Mouse up stops parent drag autoscroll.
    f.cx.simulate_mouse_up(below_parent, MouseButton::Left, Modifiers::default());
    f.cx.executor().advance_clock(Duration::from_millis(120));
    f.settle_scheduled();
    assert_eq!(
        f.parent_scroll_y(),
        scroll_later,
        "releasing mouse must stop parent autoscroll"
    );
    assert_eq!(
        f.selection(),
        sel_later,
        "releasing mouse must freeze selection"
    );
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
}

#[gpui::test]
fn unlimited_area_drag_past_parent_top_selects_and_scrolls_parent(cx: &mut TestAppContext) {
    let mut f = ParentScrollFixture::open(cx, 320., 160.);
    let text = "abcd\n".repeat(40);
    f.set_text(&text);
    let parent = f.parent_viewport();
    let line_height = f.line_height();

    // Scroll CardScroll well down so many rows are clipped above the parent's top edge.
    f.wheel_parent(-450.);
    f.settle_scheduled();
    let scroll_before = f.parent_scroll_y();
    assert!(
        scroll_before > line_height * 12.,
        "CardScroll must start scrolled down past many rows: scroll_before={scroll_before:?}"
    );
    assert_eq!(
        f.read(TextArea::scroll_y),
        Pixels::ZERO,
        "wheel on unlimited area must scroll CardScroll, not TextArea"
    );

    let row0_top = f.ime_bounds(0..0).top();
    assert!(
        row0_top < parent.top() - line_height * 10.,
        "row 0 must be clipped well above parent top: row0_top={row0_top:?}, parent={parent:?}"
    );
    let initial_first_visible_row =
        ((parent.top() - row0_top) / line_height).ceil().max(0.) as usize;
    assert!(initial_first_visible_row >= 10);

    // Press near the bottom of the visible portion, then drag past the parent's visible top.
    let press_y = parent.bottom() - line_height;
    let press_x = f.ime_bounds(0..0).left() + px(0.25);
    let start = point(press_x, press_y);
    let above_parent = point(press_x, parent.top() - px(15.));

    f.cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    f.settle_scheduled();
    let anchor = f.caret();
    let anchor_row = anchor / 5;
    assert!(
        anchor_row > initial_first_visible_row,
        "drag anchor must start inside visible rows below top edge (anchor_row={anchor_row}, first_visible={initial_first_visible_row})"
    );

    f.cx.simulate_mouse_move(above_parent, MouseButton::Left, Modifiers::default());
    f.settle_scheduled();
    f.advance_drag_tick();
    let scroll_early = f.parent_scroll_y();
    let sel_early = f.selection();
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
    assert!(
        scroll_early < scroll_before,
        "dragging past CardScroll top must start scrolling the parent up: before={scroll_before:?}, early={scroll_early:?}"
    );

    for _ in 0..8 {
        f.advance_drag_tick();
        assert_eq!(
            f.read(TextArea::scroll_y),
            Pixels::ZERO,
            "unlimited area must keep scroll_y at 0 across top-edge drag ticks"
        );
    }

    let scroll_later = f.parent_scroll_y();
    let sel_later = f.selection();
    assert!(
        scroll_later < scroll_early - line_height,
        "holding pointer past CardScroll top must keep scrolling parent up: early={scroll_early:?}, later={scroll_later:?}"
    );
    assert!(
        f.read(TextArea::selection_reversed),
        "dragging upward must produce a reversed selection"
    );
    assert_eq!(sel_later.end, anchor);
    assert!(
        sel_later.start < sel_early.start,
        "selection must keep extending upward as rows come into view: early={sel_early:?}, later={sel_later:?}"
    );
    let focus_row = sel_later.start / 5;
    assert!(
        focus_row < initial_first_visible_row,
        "selection must reach rows initially above parent top (initial_first_visible_row={initial_first_visible_row}, focus_row={focus_row}, sel={sel_later:?})"
    );

    // Mouse up stops parent drag autoscroll.
    f.cx.simulate_mouse_up(above_parent, MouseButton::Left, Modifiers::default());
    f.cx.executor().advance_clock(Duration::from_millis(120));
    f.settle_scheduled();
    assert_eq!(
        f.parent_scroll_y(),
        scroll_later,
        "releasing mouse must stop top-edge parent autoscroll"
    );
    assert_eq!(
        f.selection(),
        sel_later,
        "releasing mouse must freeze selection"
    );
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
}

#[gpui::test]
fn unlimited_area_drag_inside_visible_part_never_scrolls_parent(cx: &mut TestAppContext) {
    let mut f = ParentScrollFixture::open(cx, 320., 160.);
    let text = "abcd\n".repeat(40);
    f.set_text(&text);
    let parent = f.parent_viewport();
    let line_height = f.line_height();

    // Scroll to the middle so CardScroll has room to scroll both up and down, and
    // top/bottom rows straddle the parent's clip boundaries.
    f.wheel_parent(-250.);
    f.settle_scheduled();
    let fixed_scroll = f.parent_scroll_y();
    assert!(
        fixed_scroll > line_height * 5.,
        "parent must start scrolled partway down so upward scroll is possible: {fixed_scroll:?}"
    );
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);

    let x = f.ime_bounds(0..0).left() + px(12.);
    let start = point(x, parent.center().y);
    f.cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    f.settle_scheduled();
    let anchor = f.caret();

    // Drag to multiple points strictly inside the visible viewport and hold still.
    for (label, target_y) in [
        ("lower inside", parent.bottom() - px(10.)),
        ("upper inside", parent.top() + px(10.)),
        ("near center", parent.center().y + line_height),
    ] {
        let target = point(x, target_y);
        f.cx.simulate_mouse_move(target, MouseButton::Left, Modifiers::default());
        f.settle_scheduled();
        for _ in 0..4 {
            f.advance_drag_tick();
        }
        assert_eq!(
            f.parent_scroll_y(),
            fixed_scroll,
            "{label}: dragging inside visible parent viewport must never scroll CardScroll"
        );
        assert_eq!(
            f.read(TextArea::scroll_y),
            Pixels::ZERO,
            "{label}: unlimited TextArea scroll_y must stay 0"
        );
        assert_ne!(
            f.selection(),
            anchor..anchor,
            "{label}: dragging inside visible area must still update selection"
        );
    }

    f.cx.simulate_mouse_up(
        point(x, parent.center().y + line_height),
        MouseButton::Left,
        Modifiers::default(),
    );
    f.settle_scheduled();
    assert_eq!(f.parent_scroll_y(), fixed_scroll);
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
}

fn dispatch_parsed_key(cx: &mut VisualTestContext, key: &str) {
    let os = cx.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap_or_else(|err| panic!("valid keystroke {key:?}: {err}"))
        .with_simulated_ime();
    cx.update(|window, cx| {
        window.dispatch_keystroke(keystroke, cx);
    });
}

fn row_of_offset(rows: &[Range<usize>], offset: usize) -> usize {
    rows.iter()
        .position(|row| offset >= row.start && offset <= row.end)
        .unwrap_or_else(|| panic!("offset {offset} not found in visual rows {rows:?}"))
}

/// Pumps only frames GPUI scheduled itself (executor tasks and `on_next_frame`
/// callbacks). Never calls `window.refresh()` or `window.draw(cx)`, so GPUI's
/// `flush_effects` draws the window only when GPUI itself marked it dirty.
fn settle_scheduled_frames(cx: &mut VisualTestContext, draws: &Counter) {
    cx.run_until_parked();
    for _ in 0..16 {
        let before_draws = draws.get();
        let ran = cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
        if ran == 0 && draws.get() == before_draws {
            return;
        }
    }
    panic!("CardScroll scheduled frames did not settle within 16 iterations");
}

struct WrappedNotesCard {
    area: Entity<TextArea>,
    area_width: Pixels,
}

impl Render for WrappedNotesCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Card::new()
            .debug_selector(|| "wrapped-notes-card".into())
            .child(CardScroll::reveal_group(
                v_flex()
                    .gap(Space::S8.rems(cx))
                    .child(SectionHeader::new("Top"))
                    .child(CardScroll::focus_target(
                        Button::new("wrapped-top-button", "Top action").on_click(|_, _| {}),
                    )),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "wrapped-notes-group".into())
                    .gap(Space::S8.rems(cx))
                    .child(SectionHeader::new("Notes (no limit)"))
                    .child(
                        div().w(self.area_width).child(CardScroll::focus_target(
                            TextField::frame(self.area.focus_handle(cx).is_focused(window), cx)
                                .debug_selector(|| "wrapped-notes-frame".into())
                                .child(self.area.clone()),
                        )),
                    ),
            ))
    }
}

struct WrappedNotesHost {
    focus: FocusHandle,
    scroll: Entity<CardScroll>,
    viewport_height: Pixels,
    draws: Counter,
}

impl Render for WrappedNotesHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let draws = self.draws.clone();
        PrepaintProbe::new(
            v_flex()
                .size_full()
                .track_focus(&self.focus)
                .key_context("WrappedNotesHost")
                .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
                .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
                .child(
                    div()
                        .debug_selector(|| "wrapped-scroll-viewport".into())
                        .w_full()
                        .h(self.viewport_height)
                        .flex_none()
                        .child(self.scroll.clone()),
                ),
            move || draws.set(draws.get() + 1),
        )
    }
}

struct WrappedNotesFixture {
    host_focus: FocusHandle,
    card: Entity<WrappedNotesCard>,
    area: Entity<TextArea>,
    cx: VisualTestContext,
    draws: Counter,
}

impl WrappedNotesFixture {
    fn open(cx: &mut TestAppContext, area_width: f32, viewport_height: f32) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            bind_text_area_keys(cx);
            cx.bind_keys([
                KeyBinding::new("tab", FocusNext, Some("WrappedNotesHost")),
                KeyBinding::new("shift-tab", FocusPrevious, Some("WrappedNotesHost")),
            ]);
        });
        let draws: Counter = Rc::default();
        let draws_for_host = draws.clone();
        let host_focus_holder: SharedFocusHandle = Rc::default();
        let host_focus_out = host_focus_holder.clone();
        let card_holder: SharedWrappedNotesCard = Rc::default();
        let card_out = card_holder.clone();
        let window = cx.open_window(size(px(500.), px(320.)), move |window, cx| {
            let focus = cx.focus_handle();
            *host_focus_out.borrow_mut() = Some(focus.clone());
            let area = cx.new(|cx| {
                TextArea::new(window, cx)
                    .label("Notes (no limit)")
                    .auto_height(2, None)
            });
            let card = cx.new(|_| WrappedNotesCard {
                area,
                area_width: px(area_width),
            });
            *card_out.borrow_mut() = Some(card.clone());
            let scroll = cx.new(|_| CardScroll::new(card));
            WrappedNotesHost {
                focus,
                scroll,
                viewport_height: px(viewport_height),
                draws: draws_for_host,
            }
        });
        let host_focus = host_focus_holder
            .borrow()
            .clone()
            .expect("host focus handle created");
        let card = card_holder
            .borrow()
            .clone()
            .expect("wrapped notes card created");
        let area = card.read_with(cx, |card, _| card.area.clone());
        let mut fixture = Self {
            host_focus,
            card,
            area,
            cx: VisualTestContext::from_window(window.into(), cx),
            draws,
        };
        fixture.cx.update(|window, _| window.activate_window());
        fixture.draw_until_settled();
        fixture
    }

    fn draw_until_settled(&mut self) {
        settle_scheduled_frames(&mut self.cx, &self.draws);
    }

    fn focus_notes_with_keyboard(&mut self) {
        let host_focus = self.host_focus.clone();
        self.cx.update(|window, cx| {
            host_focus.focus(window, cx);
        });
        self.draw_until_settled();
        // Tab 1: top button; Tab 2: unlimited Notes TextArea.
        dispatch_parsed_key(&mut self.cx, "tab");
        self.draw_until_settled();
        dispatch_parsed_key(&mut self.cx, "tab");
        self.draw_until_settled();
        let (focused, keyboard) = self.cx.update(|window, cx| {
            (
                self.area.focus_handle(cx).is_focused(window),
                window.last_input_was_keyboard(),
            )
        });
        assert!(focused, "Tab traversal must focus the wrapped Notes area");
        assert!(
            keyboard,
            "focusing Notes via Tab must keep keyboard modality active"
        );
    }

    fn press_key(&mut self, key: &str) {
        dispatch_parsed_key(&mut self.cx, key);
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
        self.draw_until_settled();
    }

    fn set_area_width(&mut self, width: f32) {
        self.card.update(&mut self.cx, |card, cx| {
            card.area_width = px(width);
            cx.notify();
        });
    }

    fn caret(&mut self) -> usize {
        self.read(|area| area.caret().0)
    }

    fn parent_viewport(&mut self) -> Bounds<Pixels> {
        self.cx
            .debug_bounds("wrapped-scroll-viewport")
            .expect("wrapped CardScroll viewport drawn")
    }

    fn card_bounds(&mut self) -> Bounds<Pixels> {
        self.cx
            .debug_bounds("wrapped-notes-card")
            .expect("wrapped notes card drawn")
    }

    fn parent_scroll_y(&mut self) -> Pixels {
        self.parent_viewport().top() - self.card_bounds().top()
    }

    fn area_viewport(&mut self) -> Bounds<Pixels> {
        self.cx
            .debug_bounds("yard-text-area-viewport")
            .expect("wrapped TextArea viewport drawn")
    }

    fn ime_bounds(&mut self, range_utf16: Range<usize>) -> Bounds<Pixels> {
        let viewport = self.area_viewport();
        self.update(|area, window, cx| area.bounds_for_range(range_utf16, viewport, window, cx))
            .expect("TextArea reports IME bounds for range")
    }

    fn ime_caret_bounds(&mut self) -> Bounds<Pixels> {
        let offset = self.caret();
        let utf16 = self.text()[..offset].encode_utf16().count();
        self.ime_bounds(utf16..utf16)
    }

    fn line_height(&mut self) -> Pixels {
        self.ime_bounds(0..0).size.height
    }
}

#[gpui::test]
fn wrapped_unlimited_area_typing_past_bottom_beats_card_focus_reveal(cx: &mut TestAppContext) {
    let mut f = WrappedNotesFixture::open(cx, 320., 140.);
    let parent = f.parent_viewport();
    let line_height = f.line_height();
    f.focus_notes_with_keyboard();

    for line in 0..12 {
        for key in ["r", "o", "w"] {
            f.press_key(key);
            f.draw_until_settled();
            let caret = f.ime_caret_bounds();
            assert!(
                bounds_inside(caret, parent),
                "line {line} key {key:?}: after all frames settle, caret/IME anchor {caret:?} \
                 must remain inside CardScroll viewport {parent:?} (parent_scroll_y={:?})",
                f.parent_scroll_y(),
            );
            assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
        }
        if line + 1 < 12 {
            f.press_key("enter");
            f.draw_until_settled();
            let caret = f.ime_caret_bounds();
            assert!(
                bounds_inside(caret, parent),
                "line {line} Enter: after all frames settle, caret/IME anchor {caret:?} \
                 must remain inside CardScroll viewport {parent:?} (parent_scroll_y={:?})",
                f.parent_scroll_y(),
            );
            assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
        }
    }

    assert!(
        f.area_viewport().size.height > parent.size.height,
        "unlimited area must grow taller than the short CardScroll: area={:?}, parent={:?}",
        f.area_viewport().size.height,
        parent.size.height,
    );
    assert!(
        f.parent_scroll_y() > line_height * 4.,
        "CardScroll must settle scrolled down to the bottom caret: scroll_y={:?}",
        f.parent_scroll_y(),
    );

    // An IME preedit at the bottom also settles with its anchor inside the visible card.
    let start_utf16 = f.text().encode_utf16().count();
    let marked = "かな";
    let marked_end = marked.encode_utf16().count();
    f.update(|area, window, cx| {
        area.replace_and_mark_text_in_range(None, marked, Some(marked_end..marked_end), window, cx);
    });
    f.draw_until_settled();
    let ime_caret = f.ime_caret_bounds();
    let ime_marked = f.ime_bounds(start_utf16..start_utf16 + marked_end);
    assert!(
        bounds_inside(ime_caret, parent),
        "IME caret anchor {ime_caret:?} must remain inside CardScroll viewport {parent:?}"
    );
    assert!(
        bounds_inside(ime_marked, parent),
        "IME marked range anchor {ime_marked:?} must remain inside CardScroll viewport {parent:?}"
    );
}

#[gpui::test]
fn wrapped_unlimited_area_caret_to_end_beats_card_focus_reveal(cx: &mut TestAppContext) {
    let mut f = WrappedNotesFixture::open(cx, 320., 140.);
    let parent = f.parent_viewport();
    let line_height = f.line_height();
    let text = (1..=18)
        .map(|row| format!("line {row}"))
        .collect::<Vec<_>>()
        .join("\n");
    f.set_text(&text);
    assert_eq!(f.read(TextArea::visual_rows).len(), 18);
    assert!(
        f.area_viewport().size.height > parent.size.height,
        "18-line unlimited area must be taller than the 140px CardScroll"
    );

    f.focus_notes_with_keyboard();

    // Move to the start first so jumping to the end moves across the whole tall area.
    f.press_key(TEXT_START_KEY);
    f.draw_until_settled();
    assert_eq!(f.caret(), 0);
    assert!(
        bounds_inside(f.ime_caret_bounds(), parent),
        "{TEXT_START_KEY} must settle with row 0 caret inside {parent:?}, got {:?}",
        f.ime_caret_bounds()
    );

    // Jump to the end with the keyboard: caret reveal must beat CardScroll::focus_target.
    f.press_key(TEXT_END_KEY);
    f.draw_until_settled();
    assert_eq!(f.caret(), text.len());
    let end_caret = f.ime_caret_bounds();
    assert!(
        bounds_inside(end_caret, parent),
        "{TEXT_END_KEY} after settling must keep caret/IME anchor {end_caret:?} inside {parent:?} \
         (parent_scroll_y={:?})",
        f.parent_scroll_y(),
    );
    assert!(
        f.parent_scroll_y() > line_height * 5.,
        "{TEXT_END_KEY} must keep CardScroll scrolled down to the end: scroll_y={:?}",
        f.parent_scroll_y(),
    );
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
}

#[gpui::test]
fn wrapped_unlimited_area_reflow_beats_card_focus_reveal(cx: &mut TestAppContext) {
    let mut f = WrappedNotesFixture::open(cx, 420., 140.);
    let parent = f.parent_viewport();
    let line_height = f.line_height();
    let sentence = "word ".repeat(30);
    f.set_text(&sentence);
    assert_eq!(f.caret(), sentence.len());
    assert!(
        f.read(TextArea::visual_rows).len() <= 4,
        "wide text must start short enough to fit in a few rows, got {}",
        f.read(TextArea::visual_rows).len()
    );

    f.focus_notes_with_keyboard();
    assert!(
        bounds_inside(f.ime_caret_bounds(), parent),
        "caret must start visible at wide width"
    );

    // Narrow so the unlimited area grows taller than CardScroll and pushes the caret below the fold.
    f.set_area_width(110.);
    f.draw_until_settled();
    assert!(
        f.read(TextArea::visual_rows).len() >= 10,
        "narrowing must reflow into >= 10 rows, got {}",
        f.read(TextArea::visual_rows).len()
    );
    assert!(
        f.area_viewport().size.height > parent.size.height,
        "reflowed unlimited area must be taller than the 140px CardScroll"
    );
    let caret = f.ime_caret_bounds();
    assert!(
        bounds_inside(caret, parent),
        "after reflow settles, caret/IME anchor {caret:?} must remain inside {parent:?} \
         (parent_scroll_y={:?})",
        f.parent_scroll_y(),
    );
    assert!(
        f.parent_scroll_y() > line_height * 2.,
        "reflow pushing caret past bottom must settle scrolled down: scroll_y={:?}",
        f.parent_scroll_y(),
    );
    assert_eq!(f.read(TextArea::scroll_y), Pixels::ZERO);
}

/// Tiny test element that calls `window.request_autoscroll` once during prepaint when armed.
struct AutoscrollEmitter {
    pending: SharedBoundsCell,
    fired: Counter,
}

impl AutoscrollEmitter {
    fn new(pending: SharedBoundsCell, fired: Counter) -> Self {
        Self { pending, fired }
    }
}

impl IntoElement for AutoscrollEmitter {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for AutoscrollEmitter {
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
        (window.request_layout(Style::default(), [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) {
        if let Some(bounds) = self.pending.take() {
            self.fired.set(self.fired.get() + 1);
            window.request_autoscroll(bounds);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }
}

/// Outer observer that reads any unconsumed `window.take_autoscroll()` after its subtree prepaints.
struct AutoscrollObserver {
    child: AnyElement,
    captured: SharedBoundsCell,
}

impl AutoscrollObserver {
    fn new(child: impl IntoElement, captured: SharedBoundsCell) -> Self {
        Self {
            child: child.into_any_element(),
            captured,
        }
    }
}

impl IntoElement for AutoscrollObserver {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for AutoscrollObserver {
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

struct OwnershipCard {
    card_control_focus: FocusHandle,
    area: Entity<TextArea>,
    area_width: Pixels,
    inner_autoscroll: SharedBoundsCell,
    inner_fired: Counter,
}

impl Render for OwnershipCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Card::new()
            .debug_selector(|| "ownership-card".into())
            .child(CardScroll::focus_target(
                div()
                    .id("ownership-card-control")
                    .h(px(28.))
                    .track_focus(&self.card_control_focus)
                    .child("Card control"),
            ))
            .child(div().h(px(120.)).flex_none())
            .child(AutoscrollEmitter::new(
                self.inner_autoscroll.clone(),
                self.inner_fired.clone(),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .gap(Space::S8.rems(cx))
                    .child(SectionHeader::new("Notes"))
                    .child(
                        div().w(self.area_width).child(CardScroll::focus_target(
                            TextField::frame(self.area.focus_handle(cx).is_focused(window), cx)
                                .child(self.area.clone()),
                        )),
                    ),
            ))
    }
}

struct OwnershipHost {
    outside_focus: FocusHandle,
    earlier_autoscroll: SharedBoundsCell,
    earlier_fired: Counter,
    outer_observed_autoscroll: SharedBoundsCell,
    scroll: Entity<CardScroll>,
    viewport_height: Pixels,
    draws: Counter,
}

impl Render for OwnershipHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let draws = self.draws.clone();
        AutoscrollObserver::new(
            PrepaintProbe::new(
                v_flex()
                    .size_full()
                    .child(AutoscrollEmitter::new(
                        self.earlier_autoscroll.clone(),
                        self.earlier_fired.clone(),
                    ))
                    .child(
                        div()
                            .id("ownership-outside-control")
                            .h(px(28.))
                            .flex_none()
                            .track_focus(&self.outside_focus)
                            .child("Outside control"),
                    )
                    .child(
                        div()
                            .debug_selector(|| "ownership-scroll-viewport".into())
                            .w_full()
                            .h(self.viewport_height)
                            .flex_none()
                            .child(self.scroll.clone()),
                    ),
                move || draws.set(draws.get() + 1),
            ),
            self.outer_observed_autoscroll.clone(),
        )
    }
}

struct OwnershipFixture {
    host: Entity<OwnershipHost>,
    outside_focus: FocusHandle,
    card_control_focus: FocusHandle,
    card: Entity<OwnershipCard>,
    area: Entity<TextArea>,
    earlier_autoscroll: SharedBoundsCell,
    earlier_fired: Counter,
    inner_autoscroll: SharedBoundsCell,
    inner_fired: Counter,
    outer_observed_autoscroll: SharedBoundsCell,
    cx: VisualTestContext,
    draws: Counter,
}

impl OwnershipFixture {
    fn open(cx: &mut TestAppContext, area_width: f32, viewport_height: f32) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            bind_text_area_keys(cx);
        });
        let draws: Counter = Rc::default();
        let draws_for_host = draws.clone();
        let earlier_autoscroll: SharedBoundsCell = Rc::default();
        let earlier_fired: Counter = Rc::default();
        let inner_autoscroll: SharedBoundsCell = Rc::default();
        let inner_fired: Counter = Rc::default();
        let outer_observed_autoscroll: SharedBoundsCell = Rc::default();
        let outside_holder: SharedFocusHandle = Rc::default();
        let card_control_holder: SharedFocusHandle = Rc::default();
        let card_holder: SharedOwnershipCard = Rc::default();

        let window = cx.open_window(size(px(500.), px(320.)), {
            let earlier_autoscroll = earlier_autoscroll.clone();
            let earlier_fired = earlier_fired.clone();
            let inner_autoscroll = inner_autoscroll.clone();
            let inner_fired = inner_fired.clone();
            let outer_observed_autoscroll = outer_observed_autoscroll.clone();
            let outside_out = outside_holder.clone();
            let card_control_out = card_control_holder.clone();
            let card_out = card_holder.clone();
            move |window, cx| {
                let outside_focus = cx.focus_handle().tab_stop(true);
                let card_control_focus = cx.focus_handle().tab_stop(true);
                *outside_out.borrow_mut() = Some(outside_focus.clone());
                *card_control_out.borrow_mut() = Some(card_control_focus.clone());
                let area = cx.new(|cx| {
                    TextArea::new(window, cx)
                        .label("Notes")
                        .auto_height(2, None)
                });
                let card = cx.new(|_| OwnershipCard {
                    card_control_focus,
                    area,
                    area_width: px(area_width),
                    inner_autoscroll,
                    inner_fired,
                });
                *card_out.borrow_mut() = Some(card.clone());
                let scroll = cx.new(|_| CardScroll::new(card));
                OwnershipHost {
                    outside_focus,
                    earlier_autoscroll,
                    earlier_fired,
                    outer_observed_autoscroll,
                    scroll,
                    viewport_height: px(viewport_height),
                    draws: draws_for_host,
                }
            }
        });

        let host = window.root(cx).expect("ownership host created");
        let outside_focus = outside_holder
            .borrow()
            .clone()
            .expect("outside focus handle created");
        let card_control_focus = card_control_holder
            .borrow()
            .clone()
            .expect("card control focus handle created");
        let card = card_holder
            .borrow()
            .clone()
            .expect("ownership card created");
        let area = card.read_with(cx, |card, _| card.area.clone());
        let mut fixture = Self {
            host,
            outside_focus,
            card_control_focus,
            card,
            area,
            earlier_autoscroll,
            earlier_fired,
            inner_autoscroll,
            inner_fired,
            outer_observed_autoscroll,
            cx: VisualTestContext::from_window(window.into(), cx),
            draws,
        };
        fixture.cx.update(|window, _| window.activate_window());
        fixture.draw_until_settled();
        fixture
    }

    fn notify_host(&mut self) {
        self.host.update(&mut self.cx, |_, cx| cx.notify());
    }

    fn notify_card(&mut self) {
        self.card.update(&mut self.cx, |_, cx| cx.notify());
    }

    fn draw_until_settled(&mut self) {
        settle_scheduled_frames(&mut self.cx, &self.draws);
    }

    fn focus(&mut self, handle: &FocusHandle) {
        let handle = handle.clone();
        self.cx.update(|window, cx| {
            handle.focus(window, cx);
        });
        self.draw_until_settled();
    }

    fn set_text(&mut self, text: &str) {
        self.cx
            .update(|_, cx| self.area.update(cx, |area, cx| area.set_text(text, cx)));
        self.draw_until_settled();
    }

    fn set_area_width(&mut self, width: f32) {
        self.card.update(&mut self.cx, |card, cx| {
            card.area_width = px(width);
            cx.notify();
        });
        self.draw_until_settled();
    }

    fn parent_viewport(&mut self) -> Bounds<Pixels> {
        self.cx
            .debug_bounds("ownership-scroll-viewport")
            .expect("ownership CardScroll viewport drawn")
    }

    fn card_bounds(&mut self) -> Bounds<Pixels> {
        self.cx
            .debug_bounds("ownership-card")
            .expect("ownership card drawn")
    }

    fn parent_scroll_y(&mut self) -> Pixels {
        self.parent_viewport().top() - self.card_bounds().top()
    }

    fn area_viewport(&mut self) -> Bounds<Pixels> {
        self.cx
            .debug_bounds("yard-text-area-viewport")
            .expect("ownership TextArea viewport drawn")
    }

    fn ime_caret_bounds(&mut self) -> Bounds<Pixels> {
        let viewport = self.area_viewport();
        let (offset, text) = self
            .area
            .read_with(&self.cx, |area, _| (area.caret().0, area.text().to_owned()));
        let utf16 = text[..offset].encode_utf16().count();
        self.cx
            .update(|window, cx| {
                self.area.update(cx, |area, cx| {
                    area.bounds_for_range(utf16..utf16, viewport, window, cx)
                })
            })
            .expect("TextArea reports caret bounds")
    }

    fn visual_rows_len(&mut self) -> usize {
        self.area
            .read_with(&self.cx, |area, _| area.visual_rows().len())
    }
}

#[gpui::test]
fn unfocused_unlimited_area_reflow_and_set_text_do_not_move_card_with_sibling_focus(
    cx: &mut TestAppContext,
) {
    let mut f = OwnershipFixture::open(cx, 360., 140.);
    f.set_text(&"word ".repeat(30));
    let card_control = f.card_control_focus.clone();
    f.focus(&card_control);

    let (control_focused, area_focused) = f.cx.update(|window, cx| {
        (
            card_control.is_focused(window),
            f.area.focus_handle(cx).is_focused(window),
        )
    });
    assert!(control_focused, "sibling control in card must be focused");
    assert!(!area_focused, "unlimited area must be unfocused");

    let parent = f.parent_viewport();
    let scroll_before = f.parent_scroll_y();
    assert_eq!(scroll_before, Pixels::ZERO);
    assert!(
        f.ime_caret_bounds().bottom() > parent.bottom(),
        "unfocused area caret must sit below the card viewport so a stray autoscroll would move it"
    );
    let wide_rows = f.visual_rows_len();

    // Narrowing triggers a width reflow on the unfocused unlimited area.
    f.set_area_width(110.);
    assert!(
        f.visual_rows_len() > wide_rows,
        "narrowing must reflow the unfocused area: wide={wide_rows}, narrow={}",
        f.visual_rows_len()
    );
    assert!(f.cx.update(|window, _| card_control.is_focused(window)));
    assert_eq!(
        f.parent_scroll_y(),
        scroll_before,
        "reflowing an unfocused unlimited area must not move CardScroll while another control in the card has focus"
    );

    // Replacing text via set_text while unfocused must also leave CardScroll untouched.
    f.set_text(&"extra line\n".repeat(20));
    assert!(f.visual_rows_len() >= 20);
    assert_eq!(
        f.parent_scroll_y(),
        scroll_before,
        "set_text on an unfocused unlimited area must not move CardScroll while another control in the card has focus"
    );

    // Widening back while still unfocused must also leave CardScroll untouched.
    f.set_area_width(360.);
    assert_eq!(
        f.parent_scroll_y(),
        scroll_before,
        "widening an unfocused unlimited area must not move CardScroll"
    );
}

#[gpui::test]
fn focus_outside_card_ignores_area_reflow_and_inner_autoscroll(cx: &mut TestAppContext) {
    let mut f = OwnershipFixture::open(cx, 360., 140.);
    f.set_text(&"word ".repeat(30));
    let outside = f.outside_focus.clone();
    f.focus(&outside);

    let (outside_focused, area_focused) = f.cx.update(|window, cx| {
        (
            outside.is_focused(window),
            f.area.focus_handle(cx).is_focused(window),
        )
    });
    assert!(
        outside_focused,
        "control outside CardScroll must be focused"
    );
    assert!(!area_focused, "area inside CardScroll must be unfocused");

    let parent = f.parent_viewport();
    let scroll_before = f.parent_scroll_y();
    assert_eq!(scroll_before, Pixels::ZERO);
    assert!(
        f.ime_caret_bounds().bottom() > parent.bottom(),
        "area caret must sit below the card viewport so a stray autoscroll would move it"
    );
    let wide_rows = f.visual_rows_len();

    // Width reflow inside the card while focus is in a sibling region outside the card.
    f.set_area_width(110.);
    assert!(f.visual_rows_len() > wide_rows);
    assert_eq!(
        f.parent_scroll_y(),
        scroll_before,
        "reflowing an area inside CardScroll must not move the card while focus is outside it"
    );

    // set_text inside the card while focus is outside.
    f.set_text(&"line\n".repeat(20));
    assert!(f.visual_rows_len() >= 20);
    assert_eq!(
        f.parent_scroll_y(),
        scroll_before,
        "set_text inside CardScroll must not move the card while focus is outside it"
    );

    // Even an explicit window.request_autoscroll emitted inside CardScroll's content
    // must not move the card when focus is outside CardScroll.
    let below_fold = Bounds::new(
        point(parent.left() + px(20.), parent.bottom() + px(140.)),
        size(px(10.), px(20.)),
    );
    f.inner_autoscroll.set(Some(below_fold));
    f.notify_card();
    f.draw_until_settled();
    assert_eq!(
        f.inner_fired.get(),
        1,
        "inner AutoscrollEmitter must have run during prepaint"
    );
    assert!(f.cx.update(|window, _| outside.is_focused(window)));
    assert_eq!(
        f.parent_scroll_y(),
        scroll_before,
        "CardScroll must not honor an inner autoscroll request while focus is outside the card"
    );
}

#[gpui::test]
fn card_scroll_does_not_take_earlier_sibling_autoscroll_request(cx: &mut TestAppContext) {
    let mut f = OwnershipFixture::open(cx, 360., 140.);
    f.set_text(&"line\n".repeat(20));
    let parent = f.parent_viewport();
    assert!(
        f.card_bounds().size.height > parent.size.height + px(200.),
        "card must have plenty of scrollable height below the viewport"
    );

    let sibling_target = Bounds::new(
        point(parent.left() + px(20.), parent.bottom() + px(140.)),
        size(px(10.), px(20.)),
    );

    // Focus inside the card: an earlier sibling outside CardScroll requests autoscroll before
    // CardScroll prepaints. CardScroll must neither scroll nor consume that request.
    let card_control = f.card_control_focus.clone();
    f.focus(&card_control);
    assert_eq!(f.parent_scroll_y(), Pixels::ZERO);

    f.outer_observed_autoscroll.set(None);
    f.earlier_autoscroll.set(Some(sibling_target));
    f.notify_host();
    assert_eq!(
        f.earlier_fired.get(),
        1,
        "earlier sibling AutoscrollEmitter must have run before CardScroll prepainted"
    );
    assert_eq!(
        f.outer_observed_autoscroll.get(),
        Some(sibling_target),
        "CardScroll must not take an autoscroll request emitted by an earlier sibling outside the card"
    );
    f.draw_until_settled();
    assert_eq!(
        f.parent_scroll_y(),
        Pixels::ZERO,
        "CardScroll must not scroll in response to an earlier sibling's autoscroll request"
    );

    // Repeat with focus outside the card as well.
    let outside = f.outside_focus.clone();
    f.focus(&outside);
    f.outer_observed_autoscroll.set(None);
    f.earlier_autoscroll.set(Some(sibling_target));
    f.notify_host();
    assert_eq!(f.earlier_fired.get(), 2);
    assert_eq!(
        f.outer_observed_autoscroll.get(),
        Some(sibling_target),
        "CardScroll must leave earlier sibling's autoscroll request intact when focus is outside"
    );
    f.draw_until_settled();
    assert_eq!(f.parent_scroll_y(), Pixels::ZERO);
}

struct PlainAreaCard {
    area: Entity<TextArea>,
    width: Pixels,
}

impl Render for PlainAreaCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "plain-area-card".into())
            .w(self.width)
            .child(self.area.clone())
    }
}

struct PlainParentScrollHost {
    scroll: Entity<CardScroll>,
    viewport_height: Pixels,
    draws: Counter,
}

impl Render for PlainParentScrollHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let draws = self.draws.clone();
        PrepaintProbe::new(
            v_flex().size_full().child(
                div()
                    .debug_selector(|| "plain-scroll-viewport".into())
                    .w_full()
                    .h(self.viewport_height)
                    .flex_none()
                    .child(self.scroll.clone()),
            ),
            move || draws.set(draws.get() + 1),
        )
    }
}

struct FixedReferenceHost {
    area: Entity<TextArea>,
    width: Pixels,
}

impl Render for FixedReferenceHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(div().w(self.width).child(self.area.clone()))
    }
}

fn fixed_five_row_page_reference(
    cx: &mut TestAppContext,
    width: f32,
    text: &str,
) -> (Pixels, usize, usize, usize) {
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_text_area_keys(cx);
    });
    let window = cx.open_window(size(px(500.), px(320.)), move |window, cx| {
        let area = cx.new(|cx| TextArea::new(window, cx).label("Fixed 5").rows(5));
        FixedReferenceHost {
            area,
            width: px(width),
        }
    });
    let root = window.root(cx).expect("fixed reference window has a root");
    let area = root.read_with(cx, |host, _| host.area.clone());
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.activate_window();
        area.focus_handle(cx).focus(window, cx);
        area.update(cx, |area, cx| area.set_text(text, cx));
    });
    visual.run_until_parked();

    let viewport = visual
        .debug_bounds("yard-text-area-viewport")
        .expect("fixed 5-row TextArea viewport drawn");
    let rows = area.read_with(&visual, |area, _| area.visual_rows());
    assert_eq!(rows.len(), 100);

    dispatch_parsed_key(&mut visual, TEXT_START_KEY);
    visual.run_until_parked();
    assert_eq!(area.read_with(&visual, |area, _| area.caret().0), 0);

    dispatch_parsed_key(&mut visual, "pagedown");
    visual.run_until_parked();
    let down_row = row_of_offset(&rows, area.read_with(&visual, |area, _| area.caret().0));
    assert_eq!(down_row, 5, "fixed 5-row area pagedown must move 5 rows");

    dispatch_parsed_key(&mut visual, "pageup");
    visual.run_until_parked();
    let up_row = row_of_offset(&rows, area.read_with(&visual, |area, _| area.caret().0));
    assert_eq!(up_row, 0, "fixed 5-row area pageup must return to row 0");

    dispatch_parsed_key(&mut visual, "shift-pagedown");
    visual.run_until_parked();
    let sel = area.read_with(&visual, |area, _| area.selection());
    assert_eq!(sel.start, 0);
    let sel_end_row = row_of_offset(&rows, sel.end);
    assert_eq!(
        sel_end_row, 5,
        "fixed 5-row area shift-pagedown must select 5 rows"
    );

    visual.update(|window, _| window.remove_window());
    (viewport.size.height, down_row, up_row, sel_end_row)
}

#[gpui::test]
fn unlimited_area_page_keys_move_and_select_by_visible_rows_and_scroll_parent(
    cx: &mut TestAppContext,
) {
    let text = (0..100)
        .map(|row| format!("row {row:03}"))
        .collect::<Vec<_>>()
        .join("\n");
    let (five_row_height, fixed_down_step, fixed_up_row, fixed_sel_end_row) =
        fixed_five_row_page_reference(cx, 320., &text);
    assert_eq!(fixed_up_row, 0);

    let draws: Counter = Rc::default();
    let draws_for_host = draws.clone();
    let card_holder: SharedPlainAreaCard = Rc::default();
    let card_out = card_holder.clone();
    let window = cx.open_window(size(px(500.), px(320.)), move |window, cx| {
        let area = cx.new(|cx| {
            TextArea::new(window, cx)
                .label("Notes 100")
                .auto_height(1, None)
        });
        let card = cx.new(|_| PlainAreaCard {
            area,
            width: px(320.),
        });
        *card_out.borrow_mut() = Some(card.clone());
        let scroll = cx.new(|_| CardScroll::new(card));
        PlainParentScrollHost {
            scroll,
            viewport_height: five_row_height,
            draws: draws_for_host,
        }
    });
    let card = card_holder.borrow().clone().expect("plain card created");
    let area = card.read_with(cx, |card, _| card.area.clone());
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.activate_window();
        area.focus_handle(cx).focus(window, cx);
        area.update(cx, |area, cx| area.set_text(&text, cx));
    });

    let parent_scroll_y = |cx: &mut VisualTestContext| -> Pixels {
        let viewport = cx
            .debug_bounds("plain-scroll-viewport")
            .expect("plain CardScroll viewport drawn");
        let content = cx
            .debug_bounds("plain-area-card")
            .expect("plain area card drawn");
        viewport.top() - content.top()
    };
    let settle = |cx: &mut VisualTestContext| settle_scheduled_frames(cx, &draws);
    let caret_bounds = |cx: &mut VisualTestContext| -> Bounds<Pixels> {
        let viewport = cx
            .debug_bounds("yard-text-area-viewport")
            .expect("unlimited TextArea viewport drawn");
        let (offset, text) = area.read_with(cx, |area, _| (area.caret().0, area.text().to_owned()));
        let utf16 = text[..offset].encode_utf16().count();
        cx.update(|window, cx| {
            area.update(cx, |area, cx| {
                area.bounds_for_range(utf16..utf16, viewport, window, cx)
            })
        })
        .expect("unlimited TextArea reports caret bounds")
    };

    settle(&mut visual);
    let rows = area.read_with(&visual, |area, _| area.visual_rows());
    assert_eq!(rows.len(), 100);
    assert_eq!(
        area.read_with(&visual, |area, _| area.scroll_y()),
        Pixels::ZERO
    );

    let parent = visual
        .debug_bounds("plain-scroll-viewport")
        .expect("plain CardScroll viewport drawn");

    // Start at row 0.
    dispatch_parsed_key(&mut visual, TEXT_START_KEY);
    settle(&mut visual);
    assert_eq!(
        row_of_offset(&rows, area.read_with(&visual, |area, _| area.caret().0)),
        0
    );
    assert_eq!(parent_scroll_y(&mut visual), Pixels::ZERO);
    assert!(bounds_inside(caret_bounds(&mut visual), parent));

    // First pagedown moves by ~5 visible rows (within 1 row of the fixed 5-row area), not 99.
    dispatch_parsed_key(&mut visual, "pagedown");
    settle(&mut visual);
    let row_after_down1 = row_of_offset(&rows, area.read_with(&visual, |area, _| area.caret().0));
    assert!(
        row_after_down1.abs_diff(fixed_down_step) <= 1,
        "first pagedown must move within 1 row of fixed 5-row area ({fixed_down_step}), got row {row_after_down1}"
    );
    assert!(
        bounds_inside(caret_bounds(&mut visual), parent),
        "parent must keep caret visible after first pagedown: caret={:?}, parent={parent:?}",
        caret_bounds(&mut visual)
    );
    assert_eq!(
        area.read_with(&visual, |area, _| area.scroll_y()),
        Pixels::ZERO
    );

    // Second pagedown moves another ~5 visible rows and definitely scrolls the parent down.
    dispatch_parsed_key(&mut visual, "pagedown");
    settle(&mut visual);
    let row_after_down2 = row_of_offset(&rows, area.read_with(&visual, |area, _| area.caret().0));
    let step2 = row_after_down2.saturating_sub(row_after_down1);
    assert!(
        step2.abs_diff(fixed_down_step) <= 1,
        "second pagedown must move within 1 row of fixed 5-row area ({fixed_down_step}), \
         moved from {row_after_down1} to {row_after_down2} (delta {step2})"
    );
    let scroll_after_down2 = parent_scroll_y(&mut visual);
    assert!(
        scroll_after_down2 > Pixels::ZERO,
        "parent must scroll down to reveal caret after pagedown: scroll={scroll_after_down2:?}"
    );
    assert!(
        bounds_inside(caret_bounds(&mut visual), parent),
        "parent must keep caret visible after second pagedown: caret={:?}, parent={parent:?}",
        caret_bounds(&mut visual)
    );
    assert_eq!(
        area.read_with(&visual, |area, _| area.scroll_y()),
        Pixels::ZERO
    );

    // First pageup moves back by ~5 visible rows, keeping caret visible.
    dispatch_parsed_key(&mut visual, "pageup");
    settle(&mut visual);
    let row_after_up1 = row_of_offset(&rows, area.read_with(&visual, |area, _| area.caret().0));
    let up_step1 = row_after_down2.saturating_sub(row_after_up1);
    assert!(
        up_step1.abs_diff(fixed_down_step) <= 1,
        "first pageup must move back within 1 row of fixed 5-row area ({fixed_down_step}), \
         moved from {row_after_down2} to {row_after_up1} (delta {up_step1})"
    );
    assert!(
        bounds_inside(caret_bounds(&mut visual), parent),
        "parent must keep caret visible after first pageup: caret={:?}, parent={parent:?}",
        caret_bounds(&mut visual)
    );
    assert_eq!(
        area.read_with(&visual, |area, _| area.scroll_y()),
        Pixels::ZERO
    );

    // Second pageup returns near/to row 0 and scrolls the parent back up.
    dispatch_parsed_key(&mut visual, "pageup");
    settle(&mut visual);
    let row_after_up2 = row_of_offset(&rows, area.read_with(&visual, |area, _| area.caret().0));
    let up_step2 = row_after_up1.saturating_sub(row_after_up2);
    if row_after_up1 >= fixed_down_step {
        assert!(
            up_step2.abs_diff(fixed_down_step) <= 1,
            "second pageup must move back within 1 row of fixed 5-row area ({fixed_down_step}), \
             moved from {row_after_up1} to {row_after_up2} (delta {up_step2})"
        );
    } else {
        assert_eq!(
            row_after_up2, 0,
            "second pageup from row {row_after_up1} must clamp at row 0, got {row_after_up2}"
        );
    }
    assert!(
        row_after_up2 <= 2,
        "two pageups after two pagedowns from row 0 must return near row 0, got {row_after_up2}"
    );
    let scroll_after_up2 = parent_scroll_y(&mut visual);
    assert!(
        scroll_after_up2 < scroll_after_down2,
        "pageup must scroll parent back up: down2={scroll_after_down2:?}, up2={scroll_after_up2:?}"
    );
    assert!(bounds_inside(caret_bounds(&mut visual), parent));
    assert_eq!(
        area.read_with(&visual, |area, _| area.scroll_y()),
        Pixels::ZERO
    );

    // shift-pagedown from row 0 selects ~5 rows (matching fixed 5-row area within 1 row)
    // and scrolls the parent to keep the active caret visible.
    dispatch_parsed_key(&mut visual, TEXT_START_KEY);
    settle(&mut visual);
    assert_eq!(area.read_with(&visual, |area, _| area.caret().0), 0);

    dispatch_parsed_key(&mut visual, "shift-pagedown");
    settle(&mut visual);
    let sel1 = area.read_with(&visual, |area, _| area.selection());
    assert_eq!(sel1.start, 0);
    assert!(!area.read_with(&visual, |area, _| area.selection_reversed()));
    let sel1_end_row = row_of_offset(&rows, sel1.end);
    assert!(
        sel1_end_row.abs_diff(fixed_sel_end_row) <= 1,
        "shift-pagedown must select within 1 row of fixed 5-row area ({fixed_sel_end_row}), \
         selected to row {sel1_end_row}"
    );
    assert!(
        bounds_inside(caret_bounds(&mut visual), parent),
        "parent must keep selection focus visible after shift-pagedown: caret={:?}, parent={parent:?}",
        caret_bounds(&mut visual)
    );
    assert_eq!(
        area.read_with(&visual, |area, _| area.scroll_y()),
        Pixels::ZERO
    );

    // Second shift-pagedown extends selection another ~5 rows and scrolls parent down.
    dispatch_parsed_key(&mut visual, "shift-pagedown");
    settle(&mut visual);
    let sel2 = area.read_with(&visual, |area, _| area.selection());
    assert_eq!(sel2.start, 0);
    assert!(sel2.end > sel1.end);
    let sel2_end_row = row_of_offset(&rows, sel2.end);
    let sel_step2 = sel2_end_row.saturating_sub(sel1_end_row);
    assert!(
        sel_step2.abs_diff(fixed_down_step) <= 1,
        "second shift-pagedown must extend selection within 1 row of fixed 5-row area ({fixed_down_step}), \
         extended from row {sel1_end_row} to {sel2_end_row} (delta {sel_step2})"
    );
    assert!(
        parent_scroll_y(&mut visual) > Pixels::ZERO,
        "parent must scroll down to keep extended shift-pagedown selection focus visible"
    );
    assert!(bounds_inside(caret_bounds(&mut visual), parent));
    assert_eq!(
        area.read_with(&visual, |area, _| area.scroll_y()),
        Pixels::ZERO
    );
}
