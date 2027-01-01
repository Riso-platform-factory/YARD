//! Contract tests for `c4-text-caret` (YARD #114 slices 3 and 4, #191 items 4 and 9):
//! verify painted caret blinking, wakes, blur, window deactivation, unfocused edits,
//! reduced motion, notification counts, and focus handoff for both `TextInput` and `TextArea`.

use gpui::{
    App, AppContext as _, Entity, EntityInputHandler as _, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyUpEvent, Keystroke, MouseButton, MouseDownEvent,
    MouseUpEvent, ParentElement as _, Render, Styled as _, Task, TestAppContext, VisualTestContext,
    Window, div, point, px, size,
};
use std::{cell::Cell, cell::RefCell, ops::Range, rc::Rc, time::Duration};
use theme::ActiveTheme as _;
use yard_ui::{
    CompletionItem, CompletionProvider, CompletionQuery, CompletionResult, StaticCompletions,
    TextArea, TextInput, bind_text_area_keys, bind_text_input_keys, render_menu_overlay, v_flex,
};

const LIST_SELECTOR: &str = "yard-completion-list";

const BLINK: Duration = Duration::from_millis(500);
const BEFORE_BLINK: Duration = Duration::from_millis(499);
const ONE_MS: Duration = Duration::from_millis(1);
const WAKE_AT: Duration = Duration::from_millis(400);

#[cfg(target_os = "macos")]
const SELECT_ALL_KEY: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL_KEY: &str = "ctrl-a";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FieldKind {
    Input,
    Area,
}

#[derive(Clone)]
enum FieldEntity {
    Input(Entity<TextInput>),
    Area(Entity<TextArea>),
}

impl FieldEntity {
    fn new(kind: FieldKind, window: &mut Window, cx: &mut App) -> Self {
        match kind {
            FieldKind::Input => Self::Input(cx.new(|cx| TextInput::new(window, cx))),
            FieldKind::Area => Self::Area(cx.new(|cx| TextArea::new(window, cx).rows(4))),
        }
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Input(e) => e.focus_handle(cx),
            Self::Area(e) => e.focus_handle(cx),
        }
    }

    fn set_text(&self, text: &str, cx: &mut App) {
        match self {
            Self::Input(e) => e.update(cx, |input, cx| input.set_text(text, cx)),
            Self::Area(e) => e.update(cx, |area, cx| area.set_text(text, cx)),
        }
    }

    fn selected_utf16(&self, window: &mut Window, cx: &mut App) -> Range<usize> {
        match self {
            Self::Input(e) => {
                e.update(cx, |input, cx| input.selected_text_range(false, window, cx))
                    .expect("TextInput selection")
                    .range
            }
            Self::Area(e) => {
                e.update(cx, |area, cx| area.selected_text_range(false, window, cx))
                    .expect("TextArea selection")
                    .range
            }
        }
    }

    fn bounds_for_utf16(
        &self,
        range: Range<usize>,
        bounds: gpui::Bounds<gpui::Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Bounds<gpui::Pixels> {
        match self {
            Self::Input(e) => e
                .update(cx, |input, cx| {
                    input.bounds_for_range(range, bounds, window, cx)
                })
                .expect("TextInput caret bounds"),
            Self::Area(e) => e
                .update(cx, |area, cx| {
                    area.bounds_for_range(range, bounds, window, cx)
                })
                .expect("TextArea caret bounds"),
        }
    }

    fn replace_text_in_range(
        &self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        match self {
            Self::Input(e) => e.update(cx, |input, cx| {
                input.replace_text_in_range(range, text, window, cx)
            }),
            Self::Area(e) => e.update(cx, |area, cx| {
                area.replace_text_in_range(range, text, window, cx)
            }),
        }
    }

    fn mark(&self, text: &str, window: &mut Window, cx: &mut App) {
        let end = text.encode_utf16().count();
        match self {
            Self::Input(e) => e.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(None, text, Some(end..end), window, cx)
            }),
            Self::Area(e) => e.update(cx, |area, cx| {
                area.replace_and_mark_text_in_range(None, text, Some(end..end), window, cx)
            }),
        }
    }

    fn set_disabled(&self, disabled: bool, cx: &mut App) {
        match self {
            Self::Input(e) => e.update(cx, |input, cx| input.set_disabled(disabled, cx)),
            Self::Area(_) => panic!("TextArea has no set_disabled"),
        }
    }

    fn observe_notifications(&self, count: Rc<Cell<usize>>, cx: &mut App) {
        match self {
            Self::Input(e) => cx
                .observe(e, move |_, _| count.set(count.get() + 1))
                .detach(),
            Self::Area(e) => cx
                .observe(e, move |_, _| count.set(count.get() + 1))
                .detach(),
        }
    }

    fn render_element(&self) -> gpui::AnyElement {
        match self {
            Self::Input(e) => e.clone().into_any_element(),
            Self::Area(e) => e.clone().into_any_element(),
        }
    }
}

struct ObservedProvider {
    inner: StaticCompletions,
    shown: Rc<RefCell<Option<usize>>>,
}

impl ObservedProvider {
    fn people() -> (Rc<dyn CompletionProvider>, Rc<RefCell<Option<usize>>>) {
        let shown: Rc<RefCell<Option<usize>>> = Rc::default();
        let items = vec![
            CompletionItem::new("ada", "Ada").insert("@ada"),
            CompletionItem::new("alan", "Alan").insert("@alan"),
        ];
        let provider: Rc<dyn CompletionProvider> = Rc::new(Self {
            inner: StaticCompletions::new('@', items),
            shown: shown.clone(),
        });
        (provider, shown)
    }
}

impl CompletionProvider for ObservedProvider {
    fn triggers(&self) -> &[char] {
        self.inner.triggers()
    }

    fn complete(&self, query: &CompletionQuery, cx: &mut App) -> CompletionResult {
        self.inner.complete(query, cx)
    }

    fn shown(&self, count: Option<usize>, _: &mut App) {
        *self.shown.borrow_mut() = count;
    }
}

struct ImmediatePendingProvider {
    shown: Rc<RefCell<Option<usize>>>,
}

impl ImmediatePendingProvider {
    fn people() -> (Rc<dyn CompletionProvider>, Rc<RefCell<Option<usize>>>) {
        let shown: Rc<RefCell<Option<usize>>> = Rc::default();
        let provider: Rc<dyn CompletionProvider> = Rc::new(Self {
            shown: shown.clone(),
        });
        (provider, shown)
    }
}

impl CompletionProvider for ImmediatePendingProvider {
    fn triggers(&self) -> &[char] {
        &['@']
    }

    fn complete(&self, _: &CompletionQuery, _: &mut App) -> CompletionResult {
        CompletionResult::Pending(Task::ready(vec![
            CompletionItem::new("ada", "Ada").insert("@ada"),
            CompletionItem::new("alan", "Alan").insert("@alan"),
        ]))
    }

    fn shown(&self, count: Option<usize>, _: &mut App) {
        *self.shown.borrow_mut() = count;
    }
}

struct Host {
    root: FocusHandle,
    other: FocusHandle,
    fields: Vec<(FieldEntity, &'static str)>,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let mut root = v_flex()
            .size_full()
            .relative()
            .track_focus(&self.root)
            .p(px(16.))
            .gap(px(8.))
            .child(div().id("other").track_focus(&self.other).h(px(20.)));
        for (field, selector) in &self.fields {
            let selector = *selector;
            root = root.child(
                div()
                    .w(px(320.))
                    .debug_selector(move || selector.into())
                    .child(field.render_element()),
            );
        }
        root.child(render_menu_overlay(&self.root, window, cx))
    }
}

fn draw_frame(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
}

struct Fixture {
    kind: FieldKind,
    other: FocusHandle,
    fields: Vec<(FieldEntity, &'static str)>,
    notifications: Vec<Rc<Cell<usize>>>,
    visual: VisualTestContext,
}

impl Fixture {
    fn open_one(cx: &mut TestAppContext, kind: FieldKind) -> Self {
        Self::open(cx, kind, &["field-0"], None)
    }

    fn open_one_with_provider(
        cx: &mut TestAppContext,
        kind: FieldKind,
        provider: Rc<dyn CompletionProvider>,
    ) -> Self {
        Self::open(cx, kind, &["field-0"], Some(provider))
    }

    fn open_two(cx: &mut TestAppContext, kind: FieldKind) -> Self {
        Self::open(cx, kind, &["field-0", "field-1"], None)
    }

    fn open(
        cx: &mut TestAppContext,
        kind: FieldKind,
        selectors: &[&'static str],
        provider: Option<Rc<dyn CompletionProvider>>,
    ) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            bind_text_input_keys(cx);
            bind_text_area_keys(cx);
        });
        let selectors: Vec<&'static str> = selectors.to_vec();
        let window = cx.open_window(size(px(640.), px(480.)), move |window, cx| {
            let root = cx.focus_handle();
            let other = cx.focus_handle().tab_stop(true);
            let fields = selectors
                .iter()
                .map(|selector| {
                    let field = match (kind, provider.clone()) {
                        (FieldKind::Input, Some(provider)) => FieldEntity::Input(
                            cx.new(|cx| TextInput::new(window, cx).completions(provider)),
                        ),
                        (FieldKind::Area, Some(provider)) => FieldEntity::Area(
                            cx.new(|cx| TextArea::new(window, cx).rows(4).completions(provider)),
                        ),
                        (_, None) => FieldEntity::new(kind, window, cx),
                    };
                    (field, *selector)
                })
                .collect();
            Host {
                root,
                other,
                fields,
            }
        });
        let (other, fields) = window
            .read_with(cx, |host, _| (host.other.clone(), host.fields.clone()))
            .unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        let mut notifications = Vec::with_capacity(fields.len());
        visual.update(|window, cx| {
            window.activate_window();
            other.focus(window, cx);
            for (field, _) in &fields {
                let count = Rc::new(Cell::new(0));
                field.observe_notifications(count.clone(), cx);
                notifications.push(count);
            }
        });
        draw_frame(&mut visual);
        Self {
            kind,
            other,
            fields,
            notifications,
            visual,
        }
    }

    fn field(&self, index: usize) -> FieldEntity {
        self.fields[index].0.clone()
    }

    fn selector(&self, index: usize) -> &'static str {
        self.fields[index].1
    }

    fn focus(&mut self, index: usize) {
        let field = self.field(index);
        self.visual.update(|window, cx| {
            field.focus_handle(cx).focus(window, cx);
        });
        draw_frame(&mut self.visual);
    }

    fn blur(&mut self) {
        let other = self.other.clone();
        self.visual.update(|window, cx| {
            other.focus(window, cx);
        });
        draw_frame(&mut self.visual);
    }

    fn set_text(&mut self, index: usize, text: &str) {
        let field = self.field(index);
        self.visual.update(|_, cx| field.set_text(text, cx));
        draw_frame(&mut self.visual);
    }

    fn replace_text_in_range(&mut self, index: usize, range: Option<Range<usize>>, text: &str) {
        let field = self.field(index);
        self.visual
            .update(|window, cx| field.replace_text_in_range(range, text, window, cx));
        draw_frame(&mut self.visual);
    }

    fn mark(&mut self, index: usize, text: &str) {
        let field = self.field(index);
        self.visual
            .update(|window, cx| field.mark(text, window, cx));
        draw_frame(&mut self.visual);
    }

    fn set_disabled(&mut self, index: usize, disabled: bool) {
        let field = self.field(index);
        self.visual.update(|_, cx| field.set_disabled(disabled, cx));
        draw_frame(&mut self.visual);
    }

    fn completion_open(&mut self) -> bool {
        self.visual.debug_bounds(LIST_SELECTOR).is_some()
    }

    fn selected_utf16(&mut self, index: usize) -> Range<usize> {
        let field = self.field(index);
        self.visual
            .update(|window, cx| field.selected_utf16(window, cx))
    }

    fn type_text(&mut self, text: &str) {
        self.visual.simulate_input(text);
        draw_frame(&mut self.visual);
    }

    fn key(&mut self, key: &str) {
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .unwrap()
            .with_simulated_ime();
        self.visual
            .update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
        self.visual.simulate_event(KeyUpEvent { keystroke });
        draw_frame(&mut self.visual);
    }

    fn click_start(&mut self, index: usize) {
        let field = self.field(index);
        let bounds = self
            .visual
            .debug_bounds(self.selector(index))
            .unwrap_or_else(|| panic!("expected bounds for {}", self.selector(index)));
        let caret0 = self
            .visual
            .update(|window, cx| field.bounds_for_utf16(0..0, bounds, window, cx));
        let position = point(caret0.left(), caret0.center().y);
        self.visual.simulate_event(MouseDownEvent {
            position,
            button: MouseButton::Left,
            click_count: 1,
            ..Default::default()
        });
        self.visual.simulate_event(MouseUpEvent {
            position,
            button: MouseButton::Left,
            click_count: 1,
            ..Default::default()
        });
        draw_frame(&mut self.visual);
    }

    fn advance(&mut self, duration: Duration) {
        self.visual.executor().advance_clock(duration);
        self.visual.run_until_parked();
    }

    fn advance_and_draw(&mut self, duration: Duration) {
        self.advance(duration);
        draw_frame(&mut self.visual);
    }

    fn reset_notifications(&self, index: usize) {
        self.notifications[index].set(0);
    }

    fn notification_count(&self, index: usize) -> usize {
        self.notifications[index].get()
    }

    fn is_focused(&mut self, index: usize) -> bool {
        let field = self.field(index);
        self.visual
            .update(|window, cx| field.focus_handle(cx).is_focused(window))
    }

    fn set_reduce_motion(&mut self, on: bool) {
        self.visual.update(|_, cx| cx.set_reduce_motion(on));
    }

    fn draw(&mut self) {
        draw_frame(&mut self.visual);
    }

    fn total_carets(&mut self) -> usize {
        self.visual.update(|window, cx| {
            let color = gpui::Background::from(cx.theme().players().local().cursor);
            window
                .painted_quads()
                .iter()
                .filter(|quad| quad.background == color)
                .count()
        })
    }

    fn carets_in(&mut self, index: usize) -> usize {
        let selector = self.selector(index);
        let within = self
            .visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("expected debug bounds for {selector}"))
            .dilate(px(0.5));
        self.visual.update(|window, cx| {
            let color = gpui::Background::from(cx.theme().players().local().cursor);
            let scale = window.scale_factor();
            window
                .painted_quads()
                .iter()
                .filter(|quad| {
                    let bounds = quad.bounds.map(|pixel| px(pixel.as_f32() / scale));
                    quad.background == color
                        && within.left() <= bounds.left()
                        && within.top() <= bounds.top()
                        && within.right() >= bounds.right()
                        && within.bottom() >= bounds.bottom()
                })
                .count()
        })
    }

    fn assert_caret(&mut self, index: usize, expected_shown: bool, context: &str) {
        let expected = usize::from(expected_shown);
        let got = self.carets_in(index);
        assert_eq!(
            got, expected,
            "{:?} ({context}): expected caret count {expected}, got {got}",
            self.kind
        );
    }
}

fn case_focus_blinks_at_500ms_intervals(cx: &mut TestAppContext, kind: FieldKind) {
    let mut f = Fixture::open_one(cx, kind);
    f.focus(0);
    f.assert_caret(0, true, "t=0ms on focus");

    f.advance_and_draw(BEFORE_BLINK);
    f.assert_caret(0, true, "t=499ms");

    f.advance_and_draw(ONE_MS);
    f.assert_caret(0, false, "t=500ms");

    f.advance_and_draw(BEFORE_BLINK);
    f.assert_caret(0, false, "t=999ms");

    f.advance_and_draw(ONE_MS);
    f.assert_caret(0, true, "t=1000ms");

    f.advance_and_draw(BEFORE_BLINK);
    f.assert_caret(0, true, "t=1499ms");

    f.advance_and_draw(ONE_MS);
    f.assert_caret(0, false, "t=1500ms");
}

fn case_wake_at_400ms(
    cx: &mut TestAppContext,
    kind: FieldKind,
    label: &str,
    wake: impl FnOnce(&mut Fixture),
) {
    let mut f = Fixture::open_one(cx, kind);
    f.set_text(0, "alpha");
    f.focus(0);
    assert_eq!(f.selected_utf16(0), 5..5);
    f.assert_caret(0, true, &format!("{label}: t=0ms"));

    f.advance_and_draw(WAKE_AT);
    f.assert_caret(0, true, &format!("{label}: t=400ms before wake"));

    wake(&mut f);
    f.assert_caret(0, true, &format!("{label}: t=400ms right after wake"));

    f.advance_and_draw(BEFORE_BLINK);
    f.assert_caret(0, true, &format!("{label}: t=899ms"));

    f.advance_and_draw(ONE_MS);
    f.assert_caret(0, false, &format!("{label}: t=900ms"));
}

fn case_wake_while_hidden_shows_at_once(cx: &mut TestAppContext, kind: FieldKind) {
    let mut f = Fixture::open_one(cx, kind);
    f.set_text(0, "alpha");
    f.focus(0);
    f.assert_caret(0, true, "t=0ms");

    f.advance_and_draw(BLINK);
    f.assert_caret(0, false, "t=500ms hidden");

    f.key("left");
    assert_eq!(f.selected_utf16(0), 4..4);
    f.assert_caret(0, true, "immediately after wake while hidden");

    f.advance_and_draw(BEFORE_BLINK);
    f.assert_caret(0, true, "+499ms after wake");

    f.advance_and_draw(ONE_MS);
    f.assert_caret(0, false, "+500ms after wake");
}

fn case_blur_and_refocus(cx: &mut TestAppContext, kind: FieldKind) {
    let mut f = Fixture::open_one(cx, kind);
    f.focus(0);
    f.assert_caret(0, true, "focused");

    f.blur();
    f.assert_caret(0, false, "after blur");

    f.advance_and_draw(BLINK);
    f.assert_caret(0, false, "blurred +500ms");
    f.advance_and_draw(BLINK);
    f.assert_caret(0, false, "blurred +1000ms");

    f.focus(0);
    f.assert_caret(0, true, "refocused after blur");
    f.advance_and_draw(BEFORE_BLINK);
    f.assert_caret(0, true, "refocused +499ms");
    f.advance_and_draw(ONE_MS);
    f.assert_caret(0, false, "refocused +500ms");

    // Blur while hidden, then refocus: must show at once for a full interval.
    f.blur();
    f.assert_caret(0, false, "blurred while hidden");
    f.advance_and_draw(Duration::from_millis(200));
    f.focus(0);
    f.assert_caret(0, true, "refocused after blur-while-hidden");
    f.advance_and_draw(BEFORE_BLINK);
    f.assert_caret(0, true, "refocused after blur-while-hidden +499ms");
    f.advance_and_draw(ONE_MS);
    f.assert_caret(0, false, "refocused after blur-while-hidden +500ms");
}

fn case_deactivated_window(cx: &mut TestAppContext, kind: FieldKind) {
    let mut f = Fixture::open_one(cx, kind);
    f.focus(0);
    f.assert_caret(0, true, "active window focused");

    f.visual.deactivate_window();
    f.draw();
    f.assert_caret(0, false, "deactivated window");

    f.reset_notifications(0);
    f.advance_and_draw(BLINK);
    f.assert_caret(0, false, "deactivated +500ms");
    assert_eq!(
        f.notification_count(0),
        0,
        "{kind:?}: deactivated window must not notify by time at +500ms"
    );
    f.advance_and_draw(BLINK);
    f.assert_caret(0, false, "deactivated +1000ms");
    assert_eq!(
        f.notification_count(0),
        0,
        "{kind:?}: deactivated window must not notify by time at +1000ms"
    );

    f.visual.update(|window, _| window.activate_window());
    f.draw();
    f.assert_caret(0, true, "reactivated window");

    f.advance_and_draw(BEFORE_BLINK);
    f.assert_caret(0, true, "reactivated +499ms");
    f.advance_and_draw(ONE_MS);
    f.assert_caret(0, false, "reactivated +500ms");
}

fn case_edit_without_focus_draws_no_caret_and_starts_no_blinking(
    cx: &mut TestAppContext,
    kind: FieldKind,
) {
    let mut f = Fixture::open_one(cx, kind);
    f.assert_caret(0, false, "never focused before set_text");

    f.set_text(0, "hello");
    f.assert_caret(0, false, "never focused after set_text");
    f.reset_notifications(0);
    for step in 1..=3 {
        f.advance_and_draw(BLINK);
        f.assert_caret(0, false, &format!("never focused +{step}x500ms"));
        assert_eq!(
            f.notification_count(0),
            0,
            "{kind:?}: unfocused set_text must not notify by time at step {step}"
        );
    }

    // Also verify after the field has been focused once and blurred.
    f.focus(0);
    f.blur();
    f.set_text(0, "world");
    f.assert_caret(0, false, "blurred after set_text");
    f.reset_notifications(0);
    for step in 1..=3 {
        f.advance_and_draw(BLINK);
        f.assert_caret(0, false, &format!("blurred +{step}x500ms"));
        assert_eq!(
            f.notification_count(0),
            0,
            "{kind:?}: blurred set_text must not notify by time at step {step}"
        );
    }
}

fn case_reduced_motion_on_keeps_caret_shown_without_notifications(
    cx: &mut TestAppContext,
    kind: FieldKind,
) {
    let mut f = Fixture::open_one(cx, kind);
    f.set_reduce_motion(true);
    f.focus(0);
    f.assert_caret(0, true, "reduced motion on at focus");

    f.reset_notifications(0);
    for step in 1..=4 {
        f.advance_and_draw(BLINK);
        f.assert_caret(0, true, &format!("reduced motion +{step}x500ms"));
        assert_eq!(
            f.notification_count(0),
            0,
            "{kind:?}: reduced motion must not notify by time at step {step}"
        );
    }
}

fn case_reduced_motion_switched_on_while_hidden(cx: &mut TestAppContext, kind: FieldKind) {
    let mut f = Fixture::open_one(cx, kind);
    f.focus(0);
    f.assert_caret(0, true, "t=0ms");

    f.advance_and_draw(BLINK);
    f.assert_caret(0, false, "t=500ms hidden before reduced motion");

    f.set_reduce_motion(true);
    f.draw();
    f.assert_caret(0, true, "shown at next draw after reduced motion on");

    f.reset_notifications(0);
    for step in 1..=3 {
        f.advance_and_draw(BLINK);
        f.assert_caret(0, true, &format!("reduced motion on +{step}x500ms"));
        assert_eq!(
            f.notification_count(0),
            0,
            "{kind:?}: no time notifications once reduced motion is on at step {step}"
        );
    }
}

fn case_reduced_motion_switched_off_blinks_at_next_tick(cx: &mut TestAppContext, kind: FieldKind) {
    let mut f = Fixture::open_one(cx, kind);
    f.set_reduce_motion(true);
    f.focus(0);
    f.assert_caret(0, true, "reduced motion on");

    f.reset_notifications(0);
    for step in 1..=2 {
        f.advance_and_draw(BLINK);
        f.assert_caret(0, true, &format!("reduced motion +{step}x500ms"));
        assert_eq!(
            f.notification_count(0),
            0,
            "{kind:?}: reduced motion must not notify by time at step {step}"
        );
    }

    f.set_reduce_motion(false);
    f.reset_notifications(0);
    f.advance_and_draw(BLINK);
    f.assert_caret(0, false, "hidden at next tick after reduced motion off");
    assert_eq!(
        f.notification_count(0),
        1,
        "{kind:?}: next tick after reduced motion off must notify once"
    );

    f.advance_and_draw(BLINK);
    f.assert_caret(0, true, "shown at following tick after reduced motion off");
    assert_eq!(
        f.notification_count(0),
        2,
        "{kind:?}: following tick after reduced motion off must notify once"
    );
}

fn case_reduced_motion_switched_on_and_off_while_focused_blinks_at_next_tick(
    cx: &mut TestAppContext,
    kind: FieldKind,
) {
    let mut f = Fixture::open_one(cx, kind);
    f.focus(0);
    f.assert_caret(0, true, "t=0ms");

    f.advance_and_draw(BLINK);
    f.assert_caret(0, false, "t=500ms hidden before reduced motion");

    f.set_reduce_motion(true);
    f.draw();
    f.assert_caret(0, true, "shown at next draw after reduced motion on");

    f.reset_notifications(0);
    for step in 1..=2 {
        f.advance_and_draw(BLINK);
        f.assert_caret(0, true, &format!("reduced motion on +{step}x500ms"));
        assert_eq!(
            f.notification_count(0),
            0,
            "{kind:?}: reduced motion on must not notify by time at step {step}"
        );
    }

    f.set_reduce_motion(false);
    f.reset_notifications(0);
    f.advance_and_draw(BLINK);
    f.assert_caret(0, false, "hidden at next tick after reduced motion off");
    assert_eq!(
        f.notification_count(0),
        1,
        "{kind:?}: next tick after reduced motion off must notify once"
    );

    f.advance_and_draw(BLINK);
    f.assert_caret(0, true, "shown at following tick after reduced motion off");
    assert_eq!(
        f.notification_count(0),
        2,
        "{kind:?}: following tick after reduced motion off must notify once"
    );
}

fn case_time_notifications(cx: &mut TestAppContext, kind: FieldKind) {
    let mut f = Fixture::open_one(cx, kind);
    f.focus(0);
    f.reset_notifications(0);

    for expected in 1..=3 {
        f.advance(BLINK);
        assert_eq!(
            f.notification_count(0),
            expected,
            "{kind:?}: focused field should be notified once per blink interval"
        );
    }

    f.blur();
    f.reset_notifications(0);
    for step in 1..=3 {
        f.advance(BLINK);
        assert_eq!(
            f.notification_count(0),
            0,
            "{kind:?}: blurred field must never be notified by time at step {step}"
        );
    }
}

fn case_two_fields_focus_handoff(cx: &mut TestAppContext, kind: FieldKind) {
    let mut f = Fixture::open_two(cx, kind);
    assert_eq!(f.total_carets(), 0, "{kind:?}: no field focused initially");

    f.focus(0);
    assert_eq!(
        f.total_carets(),
        1,
        "{kind:?}: one caret when field 0 focused"
    );
    f.assert_caret(0, true, "field 0 focused");
    f.assert_caret(1, false, "field 1 unfocused");

    f.focus(1);
    assert_eq!(
        f.total_carets(),
        1,
        "{kind:?}: one caret when focus moves to field 1"
    );
    f.assert_caret(0, false, "field 0 blurred");
    f.assert_caret(1, true, "field 1 focused");

    f.advance_and_draw(BLINK);
    assert_eq!(f.total_carets(), 0, "{kind:?}: zero carets after 500ms");

    f.focus(0);
    assert_eq!(
        f.total_carets(),
        1,
        "{kind:?}: one caret when focus returns to field 0"
    );
    f.assert_caret(0, true, "field 0 refocused");
    f.assert_caret(1, false, "field 1 blurred again");
}

fn case_replace_text_in_range_without_focus(cx: &mut TestAppContext, kind: FieldKind) {
    let (provider, shown) = ObservedProvider::people();
    let mut f = Fixture::open_one_with_provider(cx, kind, provider);
    f.replace_text_in_range(0, None, "@");
    f.assert_caret(0, false, "unfocused replace_text_in_range");
    assert!(
        !f.completion_open(),
        "{kind:?}: unfocused replace_text_in_range must not open completion"
    );
    assert_eq!(*shown.borrow(), None);

    f.reset_notifications(0);
    for step in 1..=3 {
        f.advance_and_draw(BLINK);
        f.assert_caret(0, false, &format!("unfocused replace +{step}x500ms"));
        assert_eq!(
            f.notification_count(0),
            0,
            "{kind:?}: unfocused replace_text_in_range must not notify by time at step {step}"
        );
    }
}

fn case_replace_text_in_range_in_inactive_window(cx: &mut TestAppContext, kind: FieldKind) {
    let (provider, shown) = ObservedProvider::people();
    let mut f = Fixture::open_one_with_provider(cx, kind, provider);
    f.focus(0);
    f.assert_caret(0, true, "active window focused");

    f.visual.deactivate_window();
    f.draw();
    f.assert_caret(0, false, "deactivated before replace");

    f.replace_text_in_range(0, None, "@");
    f.assert_caret(0, false, "deactivated after replace");
    assert!(
        !f.completion_open(),
        "{kind:?}: inactive window replace_text_in_range must not open completion"
    );
    assert_eq!(
        *shown.borrow(),
        None,
        "{kind:?}: inactive window replace_text_in_range must not report shown count"
    );

    f.reset_notifications(0);
    for step in 1..=3 {
        f.advance_and_draw(BLINK);
        f.assert_caret(0, false, &format!("inactive replace +{step}x500ms"));
        assert_eq!(
            f.notification_count(0),
            0,
            "{kind:?}: inactive window replace_text_in_range must not notify by time at step {step}"
        );
    }

    f.visual.update(|window, _| window.activate_window());
    f.draw();
    f.assert_caret(0, true, "reactivated after inactive replace");
    f.advance_and_draw(BEFORE_BLINK);
    f.assert_caret(0, true, "reactivated +499ms");
    f.advance_and_draw(ONE_MS);
    f.assert_caret(0, false, "reactivated +500ms");
}

fn case_text_input_set_disabled_stops_and_reenable_restarts(
    cx: &mut TestAppContext,
    with_composition: bool,
) {
    let mut f = Fixture::open_one(cx, FieldKind::Input);
    f.focus(0);
    f.assert_caret(0, true, "focused before disable");

    if with_composition {
        f.mark(0, "ab");
    }

    f.set_disabled(0, true);
    f.assert_caret(0, false, "disabled while focused");

    f.reset_notifications(0);
    for step in 1..=3 {
        f.advance_and_draw(BLINK);
        f.assert_caret(0, false, &format!("disabled +{step}x500ms"));
        assert_eq!(
            f.notification_count(0),
            0,
            "disabled TextInput (composition={with_composition}) must not notify by time at step {step}"
        );
    }

    f.set_disabled(0, false);
    f.assert_caret(0, true, "re-enabled while still focused");
    f.advance_and_draw(BEFORE_BLINK);
    f.assert_caret(0, true, "re-enabled +499ms");
    f.advance_and_draw(ONE_MS);
    f.assert_caret(0, false, "re-enabled +500ms");
}

fn case_moved_to_window2_draws_caret(cx: &mut TestAppContext, kind: FieldKind) {
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_text_input_keys(cx);
        bind_text_area_keys(cx);
    });
    let window1 = cx.open_window(size(px(640.), px(480.)), move |window, cx| {
        let root = cx.focus_handle();
        let other = cx.focus_handle().tab_stop(true);
        let field = FieldEntity::new(kind, window, cx);
        Host {
            root,
            other,
            fields: vec![(field, "field-0")],
        }
    });
    let (other1, field) = window1
        .read_with(cx, |host, _| (host.other.clone(), host.fields[0].0.clone()))
        .unwrap();
    let mut visual1 = VisualTestContext::from_window(window1.into(), cx);
    visual1.update(|window, cx| {
        window.activate_window();
        other1.focus(window, cx);
    });
    draw_frame(&mut visual1);
    visual1.update(|window, _| window.remove_window());
    drop(visual1);
    cx.update(|_| {});

    let field_for_window2 = field.clone();
    let window2 = cx.open_window(size(px(640.), px(480.)), move |_, cx| {
        let root = cx.focus_handle();
        let other = cx.focus_handle().tab_stop(true);
        Host {
            root,
            other,
            fields: vec![(field_for_window2, "field-0")],
        }
    });
    let (other2, field2) = window2
        .read_with(cx, |host, _| (host.other.clone(), host.fields[0].0.clone()))
        .unwrap();
    let mut visual2 = VisualTestContext::from_window(window2.into(), cx);
    visual2.update(|window, cx| {
        window.activate_window();
        field2.focus_handle(cx).focus(window, cx);
    });
    draw_frame(&mut visual2);

    let mut f = Fixture {
        kind,
        other: other2,
        fields: vec![(field2, "field-0")],
        notifications: vec![Rc::new(Cell::new(0))],
        visual: visual2,
    };
    f.assert_caret(0, true, "focused in window 2 after window 1 closed");
}

fn case_pending_completion_on_same_update_as_focus_opens(cx: &mut TestAppContext, kind: FieldKind) {
    let (provider, shown) = ImmediatePendingProvider::people();
    let mut f = Fixture::open_one_with_provider(cx, kind, provider);
    let field = f.field(0);
    f.visual.update(|window, cx| {
        field.focus_handle(cx).focus(window, cx);
        field.replace_text_in_range(None, "@", window, cx);
    });
    draw_frame(&mut f.visual);
    assert!(
        f.completion_open(),
        "{kind:?}: pending completion triggered in the same update as focus must open (shown={:?})",
        *shown.borrow()
    );
    assert_eq!(*shown.borrow(), Some(2));
}

fn case_blink_notifies_only_focused_field(cx: &mut TestAppContext, kind: FieldKind) {
    let mut f = Fixture::open_two(cx, kind);
    f.focus(0);
    f.reset_notifications(0);
    f.reset_notifications(1);

    for expected in 1..=3 {
        f.advance(BLINK);
        assert_eq!(
            f.notification_count(0),
            expected,
            "{kind:?}: focused field 0 should be notified once per interval"
        );
        assert_eq!(
            f.notification_count(1),
            0,
            "{kind:?}: unfocused field 1 must not be notified by field 0 blink"
        );
    }
}

fn case_focus_moved_while_window_inactive(cx: &mut TestAppContext, kind: FieldKind) {
    let mut f = Fixture::open_two(cx, kind);
    f.focus(0);
    f.assert_caret(0, true, "field 0 focused before deactivate");
    f.assert_caret(1, false, "field 1 unfocused before deactivate");

    f.visual.deactivate_window();

    let field1 = f.field(1);
    f.visual.update(|window, cx| {
        field1.focus_handle(cx).focus(window, cx);
    });
    f.visual.run_until_parked();
    assert!(!f.is_focused(0));
    assert!(f.is_focused(1));

    f.reset_notifications(0);
    f.reset_notifications(1);
    for step in 1..=3 {
        f.advance(BLINK);
        assert_eq!(
            f.notification_count(0),
            0,
            "{kind:?}: previously focused field 0 must not notify while inactive at step {step}"
        );
        assert_eq!(
            f.notification_count(1),
            0,
            "{kind:?}: newly focused field 1 must not notify while inactive at step {step}"
        );
    }

    f.visual.update(|window, _| window.activate_window());
    f.visual.run_until_parked();

    f.draw();
    assert_eq!(
        f.total_carets(),
        1,
        "{kind:?}: only one caret after activation"
    );
    f.assert_caret(0, false, "field 0 lost focus while inactive");
    f.assert_caret(1, true, "field 1 gained focus while inactive");

    f.reset_notifications(0);
    f.reset_notifications(1);
    f.advance_and_draw(BEFORE_BLINK);
    f.assert_caret(0, false, "field 0 at +499ms");
    f.assert_caret(1, true, "field 1 at +499ms");
    assert_eq!(f.notification_count(0), 0);
    assert_eq!(f.notification_count(1), 0);

    f.advance_and_draw(ONE_MS);
    f.assert_caret(0, false, "field 0 at +500ms");
    f.assert_caret(1, false, "field 1 at +500ms");
    assert_eq!(f.notification_count(0), 0);
    assert_eq!(f.notification_count(1), 1);

    f.advance_and_draw(BLINK);
    f.assert_caret(0, false, "field 0 at +1000ms");
    f.assert_caret(1, true, "field 1 at +1000ms");
    assert_eq!(f.notification_count(0), 0);
    assert_eq!(f.notification_count(1), 2);

    f.advance_and_draw(BLINK);
    f.assert_caret(0, false, "field 0 at +1500ms");
    f.assert_caret(1, false, "field 1 at +1500ms");
    assert_eq!(f.notification_count(0), 0);
    assert_eq!(f.notification_count(1), 3);
}

#[gpui::test]
fn text_input_focus_blinks_at_500ms_intervals(cx: &mut TestAppContext) {
    case_focus_blinks_at_500ms_intervals(cx, FieldKind::Input);
}

#[gpui::test]
fn text_area_focus_blinks_at_500ms_intervals(cx: &mut TestAppContext) {
    case_focus_blinks_at_500ms_intervals(cx, FieldKind::Area);
}

#[gpui::test]
fn text_input_typing_at_400ms_keeps_caret_shown_until_900ms(cx: &mut TestAppContext) {
    case_wake_at_400ms(cx, FieldKind::Input, "typing", |f| f.type_text("!"));
}

#[gpui::test]
fn text_area_typing_at_400ms_keeps_caret_shown_until_900ms(cx: &mut TestAppContext) {
    case_wake_at_400ms(cx, FieldKind::Area, "typing", |f| f.type_text("!"));
}

#[gpui::test]
fn text_input_arrow_key_at_400ms_keeps_caret_shown_until_900ms(cx: &mut TestAppContext) {
    case_wake_at_400ms(cx, FieldKind::Input, "arrow", |f| {
        f.key("left");
        assert_eq!(f.selected_utf16(0), 4..4);
    });
}

#[gpui::test]
fn text_area_arrow_key_at_400ms_keeps_caret_shown_until_900ms(cx: &mut TestAppContext) {
    case_wake_at_400ms(cx, FieldKind::Area, "arrow", |f| {
        f.key("left");
        assert_eq!(f.selected_utf16(0), 4..4);
    });
}

#[gpui::test]
fn text_input_select_all_then_arrow_at_400ms_keeps_caret_shown_until_900ms(
    cx: &mut TestAppContext,
) {
    case_wake_at_400ms(cx, FieldKind::Input, "select_all_then_arrow", |f| {
        f.key(SELECT_ALL_KEY);
        assert_eq!(f.selected_utf16(0), 0..5);
        f.assert_caret(0, false, "hidden while text is selected");
        f.key("left");
        assert_eq!(f.selected_utf16(0), 0..0);
    });
}

#[gpui::test]
fn text_area_select_all_then_arrow_at_400ms_keeps_caret_shown_until_900ms(cx: &mut TestAppContext) {
    case_wake_at_400ms(cx, FieldKind::Area, "select_all_then_arrow", |f| {
        f.key(SELECT_ALL_KEY);
        assert_eq!(f.selected_utf16(0), 0..5);
        f.assert_caret(0, false, "hidden while text is selected");
        f.key("left");
        assert_eq!(f.selected_utf16(0), 0..0);
    });
}

#[gpui::test]
fn text_input_mouse_click_at_400ms_keeps_caret_shown_until_900ms(cx: &mut TestAppContext) {
    case_wake_at_400ms(cx, FieldKind::Input, "click", |f| {
        f.click_start(0);
        assert_eq!(f.selected_utf16(0), 0..0);
    });
}

#[gpui::test]
fn text_area_mouse_click_at_400ms_keeps_caret_shown_until_900ms(cx: &mut TestAppContext) {
    case_wake_at_400ms(cx, FieldKind::Area, "click", |f| {
        f.click_start(0);
        assert_eq!(f.selected_utf16(0), 0..0);
    });
}

#[gpui::test]
fn text_input_wake_while_hidden_shows_caret_at_once(cx: &mut TestAppContext) {
    case_wake_while_hidden_shows_at_once(cx, FieldKind::Input);
}

#[gpui::test]
fn text_area_wake_while_hidden_shows_caret_at_once(cx: &mut TestAppContext) {
    case_wake_while_hidden_shows_at_once(cx, FieldKind::Area);
}

#[gpui::test]
fn text_input_blur_hides_caret_and_refocus_shows_it(cx: &mut TestAppContext) {
    case_blur_and_refocus(cx, FieldKind::Input);
}

#[gpui::test]
fn text_area_blur_hides_caret_and_refocus_shows_it(cx: &mut TestAppContext) {
    case_blur_and_refocus(cx, FieldKind::Area);
}

#[gpui::test]
fn text_input_deactivated_window_hides_caret(cx: &mut TestAppContext) {
    case_deactivated_window(cx, FieldKind::Input);
}

#[gpui::test]
fn text_area_deactivated_window_hides_caret(cx: &mut TestAppContext) {
    case_deactivated_window(cx, FieldKind::Area);
}

#[gpui::test]
fn text_input_edit_without_focus_draws_no_caret_and_does_not_blink(cx: &mut TestAppContext) {
    case_edit_without_focus_draws_no_caret_and_starts_no_blinking(cx, FieldKind::Input);
}

#[gpui::test]
fn text_area_edit_without_focus_draws_no_caret_and_does_not_blink(cx: &mut TestAppContext) {
    case_edit_without_focus_draws_no_caret_and_starts_no_blinking(cx, FieldKind::Area);
}

#[gpui::test]
fn text_input_reduced_motion_on_keeps_caret_shown_without_notifications(cx: &mut TestAppContext) {
    case_reduced_motion_on_keeps_caret_shown_without_notifications(cx, FieldKind::Input);
}

#[gpui::test]
fn text_area_reduced_motion_on_keeps_caret_shown_without_notifications(cx: &mut TestAppContext) {
    case_reduced_motion_on_keeps_caret_shown_without_notifications(cx, FieldKind::Area);
}

#[gpui::test]
fn text_input_reduced_motion_switched_on_while_hidden_shows_caret(cx: &mut TestAppContext) {
    case_reduced_motion_switched_on_while_hidden(cx, FieldKind::Input);
}

#[gpui::test]
fn text_area_reduced_motion_switched_on_while_hidden_shows_caret(cx: &mut TestAppContext) {
    case_reduced_motion_switched_on_while_hidden(cx, FieldKind::Area);
}

#[gpui::test]
fn text_input_reduced_motion_switched_off_blinks_at_next_tick(cx: &mut TestAppContext) {
    case_reduced_motion_switched_off_blinks_at_next_tick(cx, FieldKind::Input);
}

#[gpui::test]
fn text_area_reduced_motion_switched_off_blinks_at_next_tick(cx: &mut TestAppContext) {
    case_reduced_motion_switched_off_blinks_at_next_tick(cx, FieldKind::Area);
}

#[gpui::test]
fn text_input_reduced_motion_switched_on_and_off_while_focused_blinks_at_next_tick(
    cx: &mut TestAppContext,
) {
    case_reduced_motion_switched_on_and_off_while_focused_blinks_at_next_tick(cx, FieldKind::Input);
}

#[gpui::test]
fn text_area_reduced_motion_switched_on_and_off_while_focused_blinks_at_next_tick(
    cx: &mut TestAppContext,
) {
    case_reduced_motion_switched_on_and_off_while_focused_blinks_at_next_tick(cx, FieldKind::Area);
}

#[gpui::test]
fn text_input_time_notifies_focused_once_per_interval_and_never_after_blur(
    cx: &mut TestAppContext,
) {
    case_time_notifications(cx, FieldKind::Input);
}

#[gpui::test]
fn text_area_time_notifies_focused_once_per_interval_and_never_after_blur(cx: &mut TestAppContext) {
    case_time_notifications(cx, FieldKind::Area);
}

#[gpui::test]
fn text_input_two_fields_focus_handoff_leaves_one_caret(cx: &mut TestAppContext) {
    case_two_fields_focus_handoff(cx, FieldKind::Input);
}

#[gpui::test]
fn text_area_two_fields_focus_handoff_leaves_one_caret(cx: &mut TestAppContext) {
    case_two_fields_focus_handoff(cx, FieldKind::Area);
}

#[gpui::test]
fn text_input_replace_text_in_range_without_focus_starts_no_caret_blink_or_completion(
    cx: &mut TestAppContext,
) {
    case_replace_text_in_range_without_focus(cx, FieldKind::Input);
}

#[gpui::test]
fn text_area_replace_text_in_range_without_focus_starts_no_caret_blink_or_completion(
    cx: &mut TestAppContext,
) {
    case_replace_text_in_range_without_focus(cx, FieldKind::Area);
}

#[gpui::test]
fn text_input_replace_text_in_range_in_inactive_window_starts_no_caret_blink_or_completion(
    cx: &mut TestAppContext,
) {
    case_replace_text_in_range_in_inactive_window(cx, FieldKind::Input);
}

#[gpui::test]
fn text_area_replace_text_in_range_in_inactive_window_starts_no_caret_blink_or_completion(
    cx: &mut TestAppContext,
) {
    case_replace_text_in_range_in_inactive_window(cx, FieldKind::Area);
}

#[gpui::test]
fn text_input_set_disabled_stops_caret_and_reenable_restarts_it(cx: &mut TestAppContext) {
    case_text_input_set_disabled_stops_and_reenable_restarts(cx, false);
}

#[gpui::test]
fn text_input_set_disabled_with_composition_stops_caret_and_reenable_restarts_it(
    cx: &mut TestAppContext,
) {
    case_text_input_set_disabled_stops_and_reenable_restarts(cx, true);
}

#[gpui::test]
fn text_input_moved_to_window2_draws_caret(cx: &mut TestAppContext) {
    case_moved_to_window2_draws_caret(cx, FieldKind::Input);
}

#[gpui::test]
fn text_area_moved_to_window2_draws_caret(cx: &mut TestAppContext) {
    case_moved_to_window2_draws_caret(cx, FieldKind::Area);
}

#[gpui::test]
fn text_input_pending_completion_on_same_update_as_focus_opens(cx: &mut TestAppContext) {
    case_pending_completion_on_same_update_as_focus_opens(cx, FieldKind::Input);
}

#[gpui::test]
fn text_area_pending_completion_on_same_update_as_focus_opens(cx: &mut TestAppContext) {
    case_pending_completion_on_same_update_as_focus_opens(cx, FieldKind::Area);
}

#[gpui::test]
fn text_input_blink_notifies_only_focused_field(cx: &mut TestAppContext) {
    case_blink_notifies_only_focused_field(cx, FieldKind::Input);
}

#[gpui::test]
fn text_area_blink_notifies_only_focused_field(cx: &mut TestAppContext) {
    case_blink_notifies_only_focused_field(cx, FieldKind::Area);
}

#[gpui::test]
fn text_input_focus_moved_while_window_inactive_blinks_only_focused_after_activation(
    cx: &mut TestAppContext,
) {
    case_focus_moved_while_window_inactive(cx, FieldKind::Input);
}

#[gpui::test]
fn text_area_focus_moved_while_window_inactive_blinks_only_focused_after_activation(
    cx: &mut TestAppContext,
) {
    case_focus_moved_while_window_inactive(cx, FieldKind::Area);
}
