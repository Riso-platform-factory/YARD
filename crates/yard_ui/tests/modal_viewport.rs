use gpui::{
    App, AppContext, Bounds, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyBinding, KeyUpEvent, Keystroke, Modifiers, ParentElement,
    Pixels, Render, ScrollDelta, ScrollEvent, ScrollHandle, StatefulInteractiveElement, Styled,
    TestAppContext, TouchPhase, VisualTestContext, Window, div, point, px, size,
};
use std::{cell::Cell, rc::Rc};
use yard_ui::{
    Button, CardScroll, Modal, ModalFooter, ModalHeader, ModalLayer, ModalSurface, ModalView,
    Section, TextInput, v_flex,
};

gpui::actions!(modal_viewport_test, [FocusNext, FocusPrevious]);

const FIELD_COUNT: usize = 20;

struct LongFormModal {
    focus: FocusHandle,
    focus_last_on_open: bool,
    fields: Vec<Entity<TextInput>>,
    header_clicks: Rc<Cell<usize>>,
    footer_clicks: Rc<Cell<usize>>,
}

impl LongFormModal {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        focus_last_on_open: bool,
        header_clicks: Rc<Cell<usize>>,
        footer_clicks: Rc<Cell<usize>>,
    ) -> Self {
        let fields = (0..FIELD_COUNT)
            .map(|i| cx.new(|cx| TextInput::new(window, cx).label(format!("Field {i}"))))
            .collect();
        Self {
            focus: cx.focus_handle(),
            focus_last_on_open,
            fields,
            header_clicks,
            footer_clicks,
        }
    }
}

impl EventEmitter<DismissEvent> for LongFormModal {}

impl Focusable for LongFormModal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.focus_last_on_open {
            self.fields[FIELD_COUNT - 1].read(cx).focus_handle(cx)
        } else {
            self.focus.clone()
        }
    }
}

impl ModalView for LongFormModal {}

impl Render for LongFormModal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let header_clicks = self.header_clicks.clone();
        let footer_clicks = self.footer_clicks.clone();
        // First section: plain children of Section with no focus_target mark.
        let mut first_section = Section::new();
        for (i, field) in self.fields[..10].iter().enumerate() {
            first_section = first_section.child(
                div()
                    .w_full()
                    .debug_selector(move || format!("FIELD-{i}"))
                    .child(field.clone()),
            );
        }
        // Second section: one tall v_flex as the sole child, each field marked with focus_target.
        let mut second_group = v_flex()
            .w_full()
            .gap_2()
            .debug_selector(|| "SECOND-SECTION-GROUP".into());
        for (offset, field) in self.fields[10..].iter().enumerate() {
            let i = offset + 10;
            second_group = second_group.child(
                div()
                    .w_full()
                    .debug_selector(move || format!("FIELD-{i}"))
                    .child(CardScroll::focus_target(field.clone())),
            );
        }
        let second_section = Section::new().child(second_group);
        let modal = Modal::new("long-form")
            .track_focus(&self.focus)
            .header(
                ModalHeader::new()
                    .headline("Long form")
                    .on_dismiss(move |_, _| header_clicks.set(header_clicks.get() + 1)),
            )
            .section(first_section)
            .section(second_section)
            .footer(ModalFooter::new().end_slot(
                div().debug_selector(|| "FOOTER-BUTTON".into()).child(
                    Button::new("save", "Save").on_click(move |_, _| {
                        footer_clicks.set(footer_clicks.get() + 1);
                    }),
                ),
            ));
        div()
            .flex()
            .min_w_0()
            .debug_selector(|| "LONG-FORM-MODAL".into())
            .child(modal)
    }
}

struct SmallBoxModal {
    focus: FocusHandle,
}

impl SmallBoxModal {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
        }
    }
}

impl EventEmitter<DismissEvent> for SmallBoxModal {}
impl Focusable for SmallBoxModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl ModalView for SmallBoxModal {}
impl Render for SmallBoxModal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "SMALL-BOX".into())
            .track_focus(&self.focus)
            .w(px(240.))
            .h(px(120.))
    }
}

struct SmallSurfaceModal {
    focus: FocusHandle,
}

impl SmallSurfaceModal {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
        }
    }
}

impl EventEmitter<DismissEvent> for SmallSurfaceModal {}
impl Focusable for SmallSurfaceModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl ModalView for SmallSurfaceModal {}
impl Render for SmallSurfaceModal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        ModalSurface::new().id("surface-modal").child(
            div()
                .debug_selector(|| "SURFACE-CONTENT".into())
                .track_focus(&self.focus)
                .w(px(200.))
                .h(px(120.)),
        )
    }
}

struct Host {
    root_focus: FocusHandle,
    bg_scroll: ScrollHandle,
    layer: Entity<ModalLayer>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let layer_next = self.layer.clone();
        let layer_prev = self.layer.clone();
        div()
            .size_full()
            .relative()
            .track_focus(&self.root_focus)
            .key_context("ModalViewportHost")
            .on_action(move |_: &FocusNext, window, cx| {
                layer_next.update(cx, |layer, cx| layer.move_focus(true, window, cx));
            })
            .on_action(move |_: &FocusPrevious, window, cx| {
                layer_prev.update(cx, |layer, cx| layer.move_focus(false, window, cx));
            })
            .child(
                v_flex()
                    .id("bg-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.bg_scroll)
                    .child(div().w_full().h(px(3000.)).flex_none()),
            )
            .child(self.layer.clone())
    }
}

struct Fixture {
    window: gpui::AnyWindowHandle,
    layer: Entity<ModalLayer>,
    bg_scroll: ScrollHandle,
    visual: VisualTestContext,
}

struct OpenedLongForm {
    modal: Entity<LongFormModal>,
    header_clicks: Rc<Cell<usize>>,
    footer_clicks: Rc<Cell<usize>>,
}

impl Fixture {
    fn open(cx: &mut TestAppContext, width: f32, height: f32, rem_size: f32) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            yard_ui::bind_text_input_keys(cx);
            cx.bind_keys([
                KeyBinding::new("tab", FocusNext, Some("ModalViewportHost")),
                KeyBinding::new("shift-tab", FocusPrevious, Some("ModalViewportHost")),
            ]);
        });
        let bg_scroll = ScrollHandle::new();
        let scroll_for_host = bg_scroll.clone();
        let window = cx.open_window(size(px(width), px(height)), move |window, cx| {
            window.set_rem_size(px(rem_size));
            Host {
                root_focus: cx.focus_handle(),
                bg_scroll: scroll_for_host,
                layer: cx.new(|_| ModalLayer::new()),
            }
        });
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        let (layer, root_focus) = window
            .read_with(&visual, |host, _| {
                (host.layer.clone(), host.root_focus.clone())
            })
            .unwrap();
        visual.update(|window, cx| root_focus.focus(window, cx));
        Self::draw(&mut visual);
        Self {
            window: window.into(),
            layer,
            bg_scroll,
            visual,
        }
    }

    fn draw(visual: &mut VisualTestContext) {
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    }

    fn settle(&mut self) {
        for _ in 0..8 {
            Self::draw(&mut self.visual);
        }
    }

    fn open_long_form(&mut self, focus_last_on_open: bool) -> OpenedLongForm {
        let header_clicks = Rc::new(Cell::new(0usize));
        let footer_clicks = Rc::new(Cell::new(0usize));
        let modal_slot = Rc::new(std::cell::RefCell::new(None));
        let hc = header_clicks.clone();
        let fc = footer_clicks.clone();
        let slot = modal_slot.clone();
        let layer = self.layer.clone();
        self.visual.update(|window, cx| {
            layer.update(cx, |layer, cx| {
                layer.toggle_modal::<LongFormModal, _>(window, cx, move |window, cx| {
                    *slot.borrow_mut() = Some(cx.entity());
                    LongFormModal::new(window, cx, focus_last_on_open, hc, fc)
                });
            });
        });
        self.settle();
        let modal = modal_slot
            .borrow_mut()
            .take()
            .expect("long form modal built");
        OpenedLongForm {
            modal,
            header_clicks,
            footer_clicks,
        }
    }

    fn field_focus(&mut self, modal: &Entity<LongFormModal>, index: usize) -> FocusHandle {
        self.visual
            .read(|cx| modal.read(cx).fields[index].read(cx).focus_handle(cx))
    }

    fn focused(&mut self) -> Option<FocusHandle> {
        self.visual.update(|window, cx| window.focused(cx))
    }

    fn press_key(&mut self, key: &str) {
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .expect("valid keystroke")
            .with_simulated_ime();
        self.visual
            .update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
        self.visual.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }

    fn bounds(&mut self, selector: &str) -> Bounds<Pixels> {
        let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} must have bounds"))
    }

    fn window_size(&mut self) -> gpui::Size<Pixels> {
        self.visual.update(|window, _| window.viewport_size())
    }

    fn wheel(&mut self, position: gpui::Point<Pixels>, delta_y: f32) {
        self.visual.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(delta_y))),
            touch_phase: TouchPhase::Moved,
            ..Default::default()
        });
        self.settle();
    }

    fn assert_header_footer_inside(&mut self, label: &str) {
        let win = self.window_size();
        let header = self.bounds("ICON-Close");
        let footer = self.bounds("FOOTER-BUTTON");
        assert!(
            header.left() >= px(0.)
                && header.right() <= win.width
                && header.top() >= px(0.)
                && header.bottom() <= win.height,
            "{label}: header {header:?} must lie inside window {win:?}"
        );
        assert!(
            footer.left() >= px(0.)
                && footer.right() <= win.width
                && footer.top() >= px(0.)
                && footer.bottom() <= win.height,
            "{label}: footer {footer:?} must lie inside window {win:?}"
        );
        assert!(
            header.bottom() <= footer.top(),
            "{label}: header {header:?} must sit above footer {footer:?}"
        );
    }

    fn body_band(&mut self) -> (Pixels, Pixels, Pixels) {
        let header = self.bounds("ICON-Close");
        let footer = self.bounds("FOOTER-BUTTON");
        let body = self.bounds("modal-body");
        assert!(
            body.top() >= header.bottom() && body.bottom() <= footer.top(),
            "body {body:?} must fit between header {header:?} and footer {footer:?}"
        );
        (
            body.top(),
            body.bottom(),
            header.center().x.min(footer.center().x),
        )
    }

    fn assert_field_visible(&mut self, index: usize, label: &str) {
        let field = self.bounds(&format!("FIELD-{index}"));
        let (body_top, body_bottom, _) = self.body_band();
        assert!(
            field.top() >= body_top - px(1.) && field.bottom() <= body_bottom + px(1.),
            "{label}: FIELD-{index} {field:?} must lie inside body band [{body_top:?}, {body_bottom:?}]"
        );
    }
}

fn assert_near(actual: Pixels, expected: Pixels, label: &str) {
    assert!(
        (f32::from(actual) - f32::from(expected)).abs() <= 0.5,
        "{label}: actual {actual:?} vs expected {expected:?}"
    );
}

#[gpui::test]
fn header_and_footer_stay_inside_window_clickable_and_fixed_across_sizes_and_fonts(
    cx: &mut TestAppContext,
) {
    for (height, rem_size) in [
        (400., 16.),
        (300., 16.),
        (700., 16.),
        (400., 22.),
        (300., 22.),
        (700., 22.),
    ] {
        let mut f = Fixture::open(cx, 800., height, rem_size);
        let label = format!("h={height} rem={rem_size}");
        let OpenedLongForm {
            header_clicks,
            footer_clicks,
            ..
        } = f.open_long_form(false);

        f.assert_header_footer_inside(&label);

        let header_before = f.bounds("ICON-Close");
        let footer_before = f.bounds("FOOTER-BUTTON");

        // Header and footer are hit by a click.
        f.visual
            .simulate_click(header_before.center(), Modifiers::default());
        f.settle();
        assert_eq!(
            header_clicks.get(),
            1,
            "{label}: header click must register"
        );

        f.visual
            .simulate_click(footer_before.center(), Modifiers::default());
        f.settle();
        assert_eq!(
            footer_clicks.get(),
            1,
            "{label}: footer click must register"
        );

        // Wheel over the body scrolls fields while header and footer do not move.
        let field0_before = f.bounds("FIELD-0");
        let (body_top, body_bottom, _) = f.body_band();
        let body_point = point(
            (header_before.left() + footer_before.right()) / 2.,
            (body_top + body_bottom) / 2.,
        );
        f.wheel(body_point, -140.);
        let field0_after = f.bounds("FIELD-0");
        assert!(
            field0_after.top() < field0_before.top(),
            "{label}: wheel must scroll the body (before={field0_before:?}, after={field0_after:?})"
        );
        let header_after = f.bounds("ICON-Close");
        let footer_after = f.bounds("FOOTER-BUTTON");
        assert_near(
            header_after.top(),
            header_before.top(),
            &format!("{label}: header top"),
        );
        assert_near(
            footer_after.top(),
            footer_before.top(),
            &format!("{label}: footer top"),
        );
    }
}

#[gpui::test]
fn tab_order_in_tall_window_visits_close_all_fields_and_save_without_moving(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::open(cx, 800., 1400., 16.);
    let OpenedLongForm {
        modal,
        header_clicks,
        footer_clicks,
    } = f.open_long_form(false);
    f.assert_header_footer_inside("tall window");

    let header_initial = f.bounds("ICON-Close");
    let footer_initial = f.bounds("FOOTER-BUTTON");
    let fields_initial: Vec<_> = (0..FIELD_COUNT)
        .map(|i| f.bounds(&format!("FIELD-{i}")))
        .collect();

    // Forward: Close -> FIELD-0..19 -> Save.
    f.visual.simulate_keystrokes("tab");
    f.settle();
    f.press_key("space");
    assert_eq!(header_clicks.get(), 1, "first Tab must focus Close");

    for i in 0..FIELD_COUNT {
        f.visual.simulate_keystrokes("tab");
        f.settle();
        let expected = f.field_focus(&modal, i);
        assert_eq!(
            f.focused(),
            Some(expected),
            "Tab must visit FIELD-{i} after Close"
        );
    }

    f.visual.simulate_keystrokes("tab");
    f.settle();
    f.press_key("space");
    assert_eq!(footer_clicks.get(), 1, "Tab after FIELD-19 must focus Save");

    // Backward: FIELD-19..0 -> Close.
    for i in (0..FIELD_COUNT).rev() {
        f.visual.simulate_keystrokes("shift-tab");
        f.settle();
        let expected = f.field_focus(&modal, i);
        assert_eq!(
            f.focused(),
            Some(expected),
            "Shift+Tab must visit FIELD-{i}"
        );
    }

    f.visual.simulate_keystrokes("shift-tab");
    f.settle();
    f.press_key("space");
    assert_eq!(
        header_clicks.get(),
        2,
        "Shift+Tab before FIELD-0 must return to Close"
    );

    // Nothing moved in the tall window.
    assert_near(
        f.bounds("ICON-Close").top(),
        header_initial.top(),
        "Close must not move in tall window",
    );
    assert_near(
        f.bounds("FOOTER-BUTTON").top(),
        footer_initial.top(),
        "Save must not move in tall window",
    );
    for (i, initial) in fields_initial.iter().enumerate() {
        assert_near(
            f.bounds(&format!("FIELD-{i}")).top(),
            initial.top(),
            &format!("FIELD-{i} must not move in tall window"),
        );
    }
}

#[gpui::test]
fn tab_and_shift_tab_reveal_each_field_without_jumping_visible_ones(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx, 800., 400., 16.);
    let OpenedLongForm {
        modal,
        header_clicks,
        footer_clicks,
    } = f.open_long_form(false);
    f.assert_header_footer_inside("initial");

    // Verify the marked group in the second section is taller than the body.
    let (body_top, body_bottom, _) = f.body_band();
    let second_group = f.bounds("SECOND-SECTION-GROUP");
    assert!(
        second_group.size.height > body_bottom - body_top,
        "second section group {second_group:?} must be taller than body band [{body_top:?}, {body_bottom:?}]"
    );

    // Tab 1 visits Close in the header.
    f.visual.simulate_keystrokes("tab");
    f.settle();
    f.press_key("space");
    assert_eq!(header_clicks.get(), 1, "first Tab must focus Close");

    // Forward Tab through all 20 fields (10 unmarked plain children, then 10 marked in one tall group).
    for i in 0..FIELD_COUNT {
        let before = f.bounds(&format!("FIELD-{i}"));
        let (body_top, body_bottom, _) = f.body_band();
        let was_visible =
            before.top() >= body_top - px(1.) && before.bottom() <= body_bottom + px(1.);

        f.visual.simulate_keystrokes("tab");
        f.settle();

        let expected = f.field_focus(&modal, i);
        assert_eq!(f.focused(), Some(expected), "Tab must focus FIELD-{i}");
        let after = f.bounds(&format!("FIELD-{i}"));
        f.assert_field_visible(i, &format!("Tab -> FIELD-{i}"));
        if was_visible {
            assert_near(
                after.top(),
                before.top(),
                &format!("Tab -> FIELD-{i} was already visible and must not jump"),
            );
        }
    }

    // Tab after FIELD-19 visits Save in the footer.
    f.visual.simulate_keystrokes("tab");
    f.settle();
    f.press_key("space");
    assert_eq!(footer_clicks.get(), 1, "Tab after FIELD-19 must focus Save");

    // Shift+Tab back through all 20 fields.
    for i in (0..FIELD_COUNT).rev() {
        let before = f.bounds(&format!("FIELD-{i}"));
        let (body_top, body_bottom, _) = f.body_band();
        let was_visible =
            before.top() >= body_top - px(1.) && before.bottom() <= body_bottom + px(1.);

        f.visual.simulate_keystrokes("shift-tab");
        f.settle();

        let expected = f.field_focus(&modal, i);
        assert_eq!(
            f.focused(),
            Some(expected),
            "Shift+Tab must focus FIELD-{i}"
        );
        let after = f.bounds(&format!("FIELD-{i}"));
        f.assert_field_visible(i, &format!("Shift+Tab -> FIELD-{i}"));
        if was_visible {
            assert_near(
                after.top(),
                before.top(),
                &format!("Shift+Tab -> FIELD-{i} was already visible and must not jump"),
            );
        }
    }

    // Shift+Tab before FIELD-0 returns to Close.
    f.visual.simulate_keystrokes("shift-tab");
    f.settle();
    f.press_key("space");
    assert_eq!(
        header_clicks.get(),
        2,
        "Shift+Tab before FIELD-0 must return to Close"
    );
}

#[gpui::test]
fn field_focused_at_opening_is_visible(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx, 800., 400., 16.);
    f.open_long_form(true);
    f.assert_header_footer_inside("open with last field focused");
    f.assert_field_visible(FIELD_COUNT - 1, "last field focused at open");
}

#[gpui::test]
fn wheel_moves_view_away_and_it_stays_until_next_tab(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx, 800., 400., 16.);
    f.open_long_form(true);
    f.assert_header_footer_inside("initial");
    f.assert_field_visible(FIELD_COUNT - 1, "last field initially visible");

    let header = f.bounds("ICON-Close");
    let footer = f.bounds("FOOTER-BUTTON");
    let (body_top, body_bottom, _) = f.body_band();
    let body_point = point(
        (header.left() + footer.right()) / 2.,
        (body_top + body_bottom) / 2.,
    );

    let last_before = f.bounds(&format!("FIELD-{}", FIELD_COUNT - 1));
    f.wheel(body_point, 400.);
    let last_after_wheel = f.bounds(&format!("FIELD-{}", FIELD_COUNT - 1));
    assert!(
        last_after_wheel.top() > last_before.top(),
        "wheel up must move the last field away: before={last_before:?} after={last_after_wheel:?}"
    );

    // Drawing more frames must NOT snap the view back.
    f.settle();
    let last_settled = f.bounds(&format!("FIELD-{}", FIELD_COUNT - 1));
    assert_near(
        last_settled.top(),
        last_after_wheel.top(),
        "view must stay where the wheel moved it until focus moves",
    );

    // Next Shift+Tab moves focus to FIELD-18 and reveals it.
    f.visual.simulate_keystrokes("shift-tab");
    f.settle();
    f.assert_field_visible(FIELD_COUNT - 2, "Shift+Tab after wheel reveals FIELD-18");
}

#[gpui::test]
fn resizing_keeps_focused_field_visible(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx, 800., 700., 16.);
    let OpenedLongForm { modal, .. } = f.open_long_form(false);

    // Tab to a field near the bottom: Close (1) + FIELD-0..15 (16) = 17 presses.
    for _ in 0..17 {
        f.visual.simulate_keystrokes("tab");
        f.settle();
    }
    let expected = f.field_focus(&modal, 15);
    assert_eq!(f.focused(), Some(expected), "Tab must reach FIELD-15");
    f.assert_field_visible(15, "FIELD-15 at 700px");

    cx.simulate_window_resize(f.window, size(px(800.), px(300.)));
    f.settle();
    f.assert_header_footer_inside("shrunk to 300px");
    f.assert_field_visible(15, "FIELD-15 after shrink to 300px");

    cx.simulate_window_resize(f.window, size(px(800.), px(700.)));
    f.settle();
    f.assert_header_footer_inside("grown back to 700px");
    f.assert_field_visible(15, "FIELD-15 after grow back to 700px");
}

#[gpui::test]
fn page_behind_does_not_scroll_at_body_end(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx, 800., 400., 16.);

    // Positive control: without a modal, the background scrolls.
    assert_eq!(f.bg_scroll.offset(), point(px(0.), px(0.)));
    f.wheel(point(px(400.), px(200.)), -120.);
    assert!(
        f.bg_scroll.offset().y < px(0.),
        "background must scroll when no modal is open"
    );
    f.bg_scroll.set_offset(point(px(0.), px(0.)));
    f.settle();
    assert_eq!(f.bg_scroll.offset(), point(px(0.), px(0.)));

    f.open_long_form(false);

    let header = f.bounds("ICON-Close");
    let footer = f.bounds("FOOTER-BUTTON");
    let (body_top, body_bottom, _) = f.body_band();
    let body_point = point(
        (header.left() + footer.right()) / 2.,
        (body_top + body_bottom) / 2.,
    );

    assert_eq!(f.bg_scroll.offset(), point(px(0.), px(0.)));

    // Try scrolling past the top edge.
    f.wheel(body_point, 300.);
    assert_eq!(
        f.bg_scroll.offset(),
        point(px(0.), px(0.)),
        "background must not scroll when wheeling up at body top"
    );

    // Scroll to the bottom edge and keep wheeling down.
    for _ in 0..10 {
        f.wheel(body_point, -500.);
    }
    assert_eq!(
        f.bg_scroll.offset(),
        point(px(0.), px(0.)),
        "background must not scroll at body bottom edge"
    );

    // Also wheel over the header and footer.
    f.wheel(header.center(), -300.);
    f.wheel(footer.center(), -300.);
    assert_eq!(
        f.bg_scroll.offset(),
        point(px(0.), px(0.)),
        "background must not scroll when wheeling over header or footer"
    );
}

#[gpui::test]
fn narrow_window_keeps_modal_inside_with_margins(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx, 300., 500., 16.);
    f.open_long_form(false);

    let modal = f.bounds("LONG-FORM-MODAL");
    assert!(
        modal.left() >= px(16.) && modal.right() <= px(300. - 16.),
        "modal {modal:?} must stay within 16px horizontal margins of 300px window"
    );
    let header = f.bounds("ICON-Close");
    let footer = f.bounds("FOOTER-BUTTON");
    assert!(
        header.left() >= px(16.) && header.right() <= px(300. - 16.),
        "header {header:?} must stay within 16px horizontal margins of 300px window"
    );
    assert!(
        footer.left() >= px(16.) && footer.right() <= px(300. - 16.),
        "footer {footer:?} must stay within 16px horizontal margins of 300px window"
    );
}

#[gpui::test]
fn small_modal_keeps_todays_bounds_in_windows_480_and_taller(cx: &mut TestAppContext) {
    // Today's baseline measured before c5-modals viewport changes:
    // top offset = 5 rem = 80 px, horizontally centered in 800 px window -> x = 280 px.
    for height in [480., 600., 700.] {
        let mut f = Fixture::open(cx, 800., height, 16.);
        let layer = f.layer.clone();
        f.visual.update(|window, cx| {
            layer.update(cx, |layer, cx| {
                layer.toggle_modal::<SmallBoxModal, _>(window, cx, |_, cx| SmallBoxModal::new(cx));
            });
        });
        f.settle();
        let bounds = f.bounds("SMALL-BOX");
        assert_eq!(
            bounds,
            Bounds::new(point(px(280.), px(80.)), size(px(240.), px(120.))),
            "small modal bounds must match today's baseline in 800x{height} window"
        );
    }
}

#[gpui::test]
fn modal_surface_content_keeps_its_natural_size_when_it_fits(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx, 800., 600., 16.);
    let layer = f.layer.clone();
    f.visual.update(|window, cx| {
        layer.update(cx, |layer, cx| {
            layer.toggle_modal::<SmallSurfaceModal, _>(window, cx, |_, cx| {
                SmallSurfaceModal::new(cx)
            });
        });
    });
    f.settle();
    let content = f.bounds("SURFACE-CONTENT");
    assert_eq!(
        content.size,
        size(px(200.), px(120.)),
        "ModalSurface content must keep its natural size when it fits"
    );
}
