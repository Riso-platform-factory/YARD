#[path = "support/focus_frame.rs"]
mod focus_frame;
#[path = "support/menu.rs"]
#[allow(dead_code)]
mod support;

use gpui::{
    AppContext, Entity, EntityInputHandler, Focusable, InteractiveElement, IntoElement,
    ParentElement, Styled, TestAppContext, div, px,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use theme::ActiveTheme;
use yard_ui::{TextArea, TextField, TextInput};

type InputSlot<T> = Rc<RefCell<Option<Entity<T>>>>;

fn editor_style() -> gpui::StyleRefinement {
    let mut style = gpui::StyleRefinement::default();
    style.size.width = Some(gpui::relative(1.).into());
    style.size.height = Some(px(80.).into());
    style
}

#[gpui::test]
fn cached_framed_text_input_keeps_only_the_frame_border(cx: &mut TestAppContext) {
    check_text_input(cx, true, true);
}

#[gpui::test]
fn cached_framed_text_area_keeps_frame_border_and_single_inset(cx: &mut TestAppContext) {
    check_text_area(cx, true);
}

#[gpui::test]
fn framed_text_input_has_one_keyboard_focus_border_and_keeps_text_inset(cx: &mut TestAppContext) {
    check_text_input(cx, true, false);
}

#[gpui::test]
fn standalone_text_input_keeps_its_keyboard_focus_ring(cx: &mut TestAppContext) {
    check_text_input(cx, false, false);
}

fn check_text_input(cx: &mut TestAppContext, framed: bool, cached: bool) {
    let slot: InputSlot<TextInput> = Rc::default();
    let capture = slot.clone();
    let mut fixture = support::Fixture::open(cx, move |_, window, cx| {
        let input = capture
            .borrow_mut()
            .get_or_insert_with(|| {
                cx.new(|cx| TextInput::new(window, cx).placeholder("Search settings"))
            })
            .clone();
        let focused = input.focus_handle(cx).is_focused(window);
        if framed {
            TextField::frame(focused, cx)
                .debug_selector(|| "focus-specimen".into())
                .child(if cached {
                    input.cached(editor_style()).into_any_element()
                } else {
                    input.into_any_element()
                })
                .into_any_element()
        } else {
            div()
                .debug_selector(|| "focus-specimen".into())
                .child(input)
                .into_any_element()
        }
    });
    let input = slot.borrow().clone().unwrap();
    fixture
        .visual
        .update(|window, cx| input.focus_handle(cx).focus(window, cx));
    fixture.key("right");
    assert!(fixture.visual.update(|window, cx| {
        input.focus_handle(cx).is_focused(window) && window.last_input_was_keyboard()
    }));
    let frame = fixture.bounds("focus-specimen");
    if framed {
        let text = fixture.visual.update(|window, cx| {
            let cursor = gpui::Background::from(cx.theme().players().local().cursor);
            let scale = window.scale_factor();
            window
                .painted_quads()
                .iter()
                .find_map(|quad| {
                    let bounds = quad.bounds.map(|v| px(v.as_f32() / scale));
                    (quad.background == cursor && frame.contains(&bounds.origin)).then_some(bounds)
                })
                .expect("painted text cursor")
        });
        assert_eq!(
            text.left() - frame.left(),
            px(1. + 8.),
            "1px border + 8px text inset"
        );
    }
    if framed {
        focus_frame::assert_frame(&mut fixture.visual, frame);
    } else {
        assert_eq!(
            focus_frame::focused_borders(&mut fixture.visual, frame).len(),
            1
        );
    }
}

#[gpui::test]
fn framed_text_area_has_one_keyboard_focus_border_and_keeps_text_inset(cx: &mut TestAppContext) {
    check_text_area(cx, false);
}

fn check_text_area(cx: &mut TestAppContext, cached: bool) {
    let slot: InputSlot<TextArea> = Rc::default();
    let capture = slot.clone();
    let mut fixture = support::Fixture::open(cx, move |_, window, cx| {
        let area = capture
            .borrow_mut()
            .get_or_insert_with(|| cx.new(|cx| TextArea::new(window, cx).placeholder("Notes")))
            .clone();
        TextField::frame(area.focus_handle(cx).is_focused(window), cx)
            .debug_selector(|| "focus-specimen".into())
            .child(if cached {
                area.cached(editor_style()).into_any_element()
            } else {
                area.into_any_element()
            })
            .into_any_element()
    });
    let area = slot.borrow().clone().unwrap();
    fixture
        .visual
        .update(|window, cx| area.focus_handle(cx).focus(window, cx));
    fixture.key("right");
    assert!(fixture.visual.update(|window, cx| {
        area.focus_handle(cx).is_focused(window) && window.last_input_was_keyboard()
    }));
    let frame = fixture.bounds("focus-specimen");
    let viewport = fixture.bounds("yard-text-area-viewport");
    let text = fixture.visual.update(|window, cx| {
        area.update(cx, |area, cx| {
            area.bounds_for_range(0..0, viewport, window, cx)
        })
        .expect("painted text origin")
    });
    assert_eq!(
        (
            focus_frame::focused_borders(&mut fixture.visual, frame),
            text.left() - frame.left()
        ),
        (vec![frame], px(1. + 8.)),
        "only the frame border, with 1px border + 8px text inset"
    );
}

#[gpui::test]
fn standalone_sibling_after_a_framed_input_keeps_its_ring(cx: &mut TestAppContext) {
    let slot: InputSlot<TextInput> = Rc::default();
    let capture = slot.clone();
    let mut fixture = support::Fixture::open(cx, move |_, window, cx| {
        let sibling = capture
            .borrow_mut()
            .get_or_insert_with(|| cx.new(|cx| TextInput::new(window, cx)))
            .clone();
        // Recreate the unfocused framed editor before laying out the standalone sibling.
        let framed = cx.new(|cx| TextInput::new(window, cx));
        yard_ui::v_flex()
            .gap(px(16.))
            .child(TextField::frame(false, cx).child(framed))
            .child(
                div()
                    .debug_selector(|| "standalone-sibling".into())
                    .child(sibling),
            )
            .into_any_element()
    });
    let sibling = slot.borrow().clone().unwrap();
    fixture
        .visual
        .update(|window, cx| sibling.focus_handle(cx).focus(window, cx));
    fixture.key("right");
    let bounds = fixture.bounds("standalone-sibling");
    assert!(
        fixture
            .visual
            .update(|window, cx| sibling.focus_handle(cx).is_focused(window)
                && window.last_input_was_keyboard())
    );
    assert_eq!(
        focus_frame::focused_borders(&mut fixture.visual, bounds).len(),
        1,
        "field scope must not leak into the following sibling"
    );
}

#[gpui::test]
fn nested_field_frames_leave_only_the_inner_frame_focused(cx: &mut TestAppContext) {
    let slot: InputSlot<TextInput> = Rc::default();
    let capture = slot.clone();
    let mut fixture = support::Fixture::open(cx, move |_, window, cx| {
        let input = capture
            .borrow_mut()
            .get_or_insert_with(|| cx.new(|cx| TextInput::new(window, cx)))
            .clone();
        TextField::frame(false, cx)
            .debug_selector(|| "outer-frame".into())
            .child(
                TextField::frame(input.focus_handle(cx).is_focused(window), cx)
                    .debug_selector(|| "inner-frame".into())
                    .child(input),
            )
            .into_any_element()
    });
    let input = slot.borrow().clone().unwrap();
    fixture
        .visual
        .update(|window, cx| input.focus_handle(cx).focus(window, cx));
    fixture.key("right");
    let outer = fixture.bounds("outer-frame");
    let inner = fixture.bounds("inner-frame");
    assert_eq!(
        focus_frame::focused_borders(&mut fixture.visual, outer),
        vec![inner]
    );
}

struct CountedInput {
    input: Entity<TextInput>,
    renders: Rc<Cell<usize>>,
}

impl gpui::Render for CountedInput {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        self.renders.set(self.renders.get() + 1);
        self.input.clone()
    }
}

// Notify the parent so its focused frame updates, but let cached descendants reuse
// their prepaint/paint ranges. Fixture::draw/key call refresh and cannot prove this.
fn draw_without_refresh(fixture: &mut support::Fixture) {
    fixture
        .visual
        .update(|_, cx| fixture.root.update(cx, |_, cx| cx.notify()));
    fixture.visual.run_until_parked();
    fixture.visual.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
}

#[gpui::test]
fn cached_any_view_survives_keyboard_focus_blur_refocus_and_reuses_cache(cx: &mut TestAppContext) {
    let slot: InputSlot<TextInput> = Rc::default();
    let wrapper_slot: InputSlot<CountedInput> = Rc::default();
    let renders = Rc::new(Cell::new(0));
    let (capture, wrapper_capture, count) = (slot.clone(), wrapper_slot.clone(), renders.clone());
    let mut fixture = support::Fixture::open(cx, move |_, window, cx| {
        let input = capture
            .borrow_mut()
            .get_or_insert_with(|| cx.new(|cx| TextInput::new(window, cx)))
            .clone();
        let wrapper = wrapper_capture
            .borrow_mut()
            .get_or_insert_with(|| {
                cx.new(|_| CountedInput {
                    input: input.clone(),
                    renders: count.clone(),
                })
            })
            .clone();
        TextField::frame(input.focus_handle(cx).is_focused(window), cx)
            .debug_selector(|| "cached-cycle-frame".into())
            .child(gpui::AnyView::from(wrapper).cached(editor_style()))
            .into_any_element()
    });
    let input = slot.borrow().clone().unwrap();
    let mut observed = Vec::new();
    let mut expected = Vec::new();
    for focused in [true, false, true] {
        fixture.visual.update(|window, cx| {
            let focus = if focused {
                input.focus_handle(cx)
            } else {
                fixture.root.read(cx).outside.clone()
            };
            focus.focus(window, cx);
            let key = gpui::Keystroke::parse_with_os("right", cx.platform_info().os).unwrap();
            window.dispatch_keystroke(key, cx);
        });
        draw_without_refresh(&mut fixture);
        assert!(fixture.visual.update(|window, cx| {
            input.focus_handle(cx).is_focused(window) == focused && window.last_input_was_keyboard()
        }));
        let frame = fixture.bounds("cached-cycle-frame");
        observed.push(focus_frame::focused_borders(&mut fixture.visual, frame));
        expected.push(if focused { vec![frame] } else { vec![] });
        let before = renders.get();
        draw_without_refresh(&mut fixture);
        assert_eq!(
            renders.get(),
            before,
            "unchanged cached AnyView must reuse its rendered content"
        );
        assert_eq!(
            focus_frame::focused_borders(&mut fixture.visual, frame),
            *observed.last().unwrap(),
            "cached paint reuse must preserve focus geometry"
        );
    }
    assert_eq!(
        observed, expected,
        "focus, blur and refocus each keep only the frame border"
    );
}

fn inline_input_popup(input: Entity<TextInput>, defer: bool) -> gpui::AnyElement {
    let popup = gpui::anchored()
        .position(gpui::point(px(30.), px(140.)))
        .child(
            div()
                .w(px(180.))
                .debug_selector(|| "independent-popup-input".into())
                .child(input),
        );
    if defer {
        gpui::deferred(popup).into_any_element()
    } else {
        popup.into_any_element()
    }
}

struct FieldWithInlinePopup {
    field: Entity<TextInput>,
    popup: Entity<TextInput>,
    defer: bool,
}

impl gpui::Render for FieldWithInlinePopup {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .child(self.field.clone())
            .child(inline_input_popup(self.popup.clone(), self.defer))
    }
}

#[gpui::test]
fn anchored_popup_input_under_frame_keeps_its_own_keyboard_ring(cx: &mut TestAppContext) {
    check_independent_popup_ring(cx, false, false);
}

#[gpui::test]
fn deferred_anchored_popup_input_under_frame_keeps_its_own_keyboard_ring(cx: &mut TestAppContext) {
    check_independent_popup_ring(cx, true, false);
}

#[gpui::test]
fn anchored_popup_input_in_cached_frame_child_keeps_its_own_keyboard_ring(cx: &mut TestAppContext) {
    check_independent_popup_ring(cx, false, true);
}

#[gpui::test]
fn deferred_anchored_popup_input_in_cached_frame_child_keeps_its_own_keyboard_ring(
    cx: &mut TestAppContext,
) {
    check_independent_popup_ring(cx, true, true);
}

fn check_independent_popup_ring(cx: &mut TestAppContext, defer: bool, cached: bool) {
    let field_slot: InputSlot<TextInput> = Rc::default();
    let popup_slot: InputSlot<TextInput> = Rc::default();
    let wrapper_slot: InputSlot<FieldWithInlinePopup> = Rc::default();
    let (field_capture, popup_capture) = (field_slot.clone(), popup_slot.clone());
    let mut fixture = support::Fixture::open(cx, move |_, window, cx| {
        let field = field_capture
            .borrow_mut()
            .get_or_insert_with(|| cx.new(|cx| TextInput::new(window, cx).placeholder("Field")))
            .clone();
        let popup = popup_capture
            .borrow_mut()
            .get_or_insert_with(|| cx.new(|cx| TextInput::new(window, cx).placeholder("Popup")))
            .clone();
        let frame = TextField::frame(field.focus_handle(cx).is_focused(window), cx)
            .debug_selector(|| "popup-owner-frame".into());
        if cached {
            let wrapper = wrapper_slot
                .borrow_mut()
                .get_or_insert_with(|| {
                    cx.new(|_| FieldWithInlinePopup {
                        field,
                        popup,
                        defer,
                    })
                })
                .clone();
            frame
                .child(gpui::AnyView::from(wrapper).cached(editor_style()))
                .into_any_element()
        } else {
            frame
                .child(field)
                .child(inline_input_popup(popup, defer))
                .into_any_element()
        }
    });
    let field = field_slot.borrow().clone().unwrap();
    let popup = popup_slot.borrow().clone().unwrap();
    fixture
        .visual
        .update(|window, cx| popup.focus_handle(cx).focus(window, cx));
    fixture.key("right");
    assert!(fixture.visual.update(|window, cx| {
        popup.focus_handle(cx).is_focused(window)
            && !field.focus_handle(cx).is_focused(window)
            && window.last_input_was_keyboard()
    }));
    let frame = fixture.bounds("popup-owner-frame");
    let popup_bounds = fixture.bounds("independent-popup-input");
    assert!(
        popup_bounds.top() > frame.bottom(),
        "popup is outside its owning field"
    );
    assert!(
        focus_frame::focused_borders(&mut fixture.visual, frame).is_empty(),
        "the unfocused field must not supply a focus border for the popup"
    );
    assert_eq!(
        focus_frame::focused_borders(&mut fixture.visual, popup_bounds),
        vec![popup_bounds],
        "standalone popup input keeps its own ring (deferred={defer}, cached={cached})"
    );
}

struct PopoverInput(Entity<TextInput>);

impl gpui::EventEmitter<gpui::DismissEvent> for PopoverInput {}

impl Focusable for PopoverInput {
    fn focus_handle(&self, cx: &gpui::App) -> gpui::FocusHandle {
        self.0.focus_handle(cx)
    }
}

impl gpui::Render for PopoverInput {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().pt(px(8.)).child(
            div()
                .w(px(180.))
                .debug_selector(|| "yard-popover-input".into())
                .child(self.0.clone()),
        )
    }
}

struct InlinePopoverHost {
    root: gpui::FocusHandle,
    field: Entity<TextInput>,
    popup: InputSlot<TextInput>,
}

impl gpui::Render for InlinePopoverHost {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        let popup = self.popup.clone();
        div().size_full().track_focus(&self.root).child(
            TextField::frame(self.field.focus_handle(cx).is_focused(window), cx)
                .debug_selector(|| "yard-popover-owner-frame".into())
                .child(self.field.clone())
                .child(
                    yard_ui::Popover::new(
                        "field-popover",
                        yard_ui::Button::new("field-popover-trigger", "Open popup"),
                        move |window, cx| {
                            let input = cx.new(|cx| TextInput::new(window, cx));
                            *popup.borrow_mut() = Some(input.clone());
                            cx.new(|_| PopoverInput(input))
                        },
                    )
                    .initially_open(),
                )
                // Use the public overlay renderer exactly once in this host.
                // The standard Shell places it outside the field subtree.
                .child(yard_ui::render_menu_overlay(&self.root, window, cx)),
        )
    }
}

#[gpui::test]
fn yard_popover_input_rendered_under_frame_keeps_its_own_keyboard_ring(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let popup: InputSlot<TextInput> = Rc::default();
    let capture = popup.clone();
    let window = cx.open_window(gpui::size(px(430.), px(260.)), |window, cx| {
        InlinePopoverHost {
            root: cx.focus_handle(),
            field: cx.new(|cx| TextInput::new(window, cx)),
            popup: capture,
        }
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, _| window.activate_window());
    for _ in 0..3 {
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    let popup = popup
        .borrow()
        .clone()
        .expect("Popover opened through public API");
    visual.update(|window, cx| popup.focus_handle(cx).focus(window, cx));
    visual.simulate_keystrokes("right");
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert!(
        visual.update(|window, cx| popup.focus_handle(cx).is_focused(window)
            && window.last_input_was_keyboard())
    );
    let frame = visual
        .debug_bounds("yard-popover-owner-frame")
        .expect("owning frame");
    let bounds = visual
        .debug_bounds("yard-popover-input")
        .expect("popover input drawn");
    assert!(
        bounds.top() >= frame.bottom(),
        "Popover is outside the field: frame={frame:?}, popup={bounds:?}"
    );
    assert_eq!(
        focus_frame::focused_borders(&mut visual, bounds),
        vec![bounds],
        "YARD Popover's standalone input keeps its own keyboard ring"
    );
}
