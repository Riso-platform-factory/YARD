use gpui::{
    App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Render, Styled, TestAppContext,
    VisualTestContext, Window, WindowHandle, div, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use yard_shell::{Extension, Shell};
use yard_ui::{Modal, ModalHideReason, ModalView, Section, TextInput, v_flex};

struct Card {
    node: String,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
    }
}

struct DraftModal {
    focus: FocusHandle,
    input: Entity<TextInput>,
    allow_dismiss: bool,
    asked: Rc<RefCell<Vec<ModalHideReason>>>,
    hidden: Rc<Cell<usize>>,
}

impl DraftModal {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        allow_dismiss: bool,
        asked: Rc<RefCell<Vec<ModalHideReason>>>,
        hidden: Rc<Cell<usize>>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new(window, cx).label("Draft"));
        Self {
            focus: cx.focus_handle(),
            input,
            allow_dismiss,
            asked,
            hidden,
        }
    }
}

impl EventEmitter<DismissEvent> for DraftModal {}

impl Focusable for DraftModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ModalView for DraftModal {
    fn on_before_dismiss(
        &mut self,
        reason: ModalHideReason,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> bool {
        self.asked.borrow_mut().push(reason);
        self.allow_dismiss
    }

    fn on_hide(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.hidden.set(self.hidden.get() + 1);
    }
}

impl Render for DraftModal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Modal::new("draft-modal")
            .aria_label("Draft modal")
            .track_focus(&self.focus)
            .section(
                Section::new().child(
                    v_flex()
                        .p_4()
                        .child(div().w(px(220.)).child(self.input.clone())),
                ),
            )
    }
}

fn draw(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let open =
        cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    draw(window, cx);
    window
}

fn setup_extension(cx: &mut TestAppContext) -> Extension {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);
        let ext = Extension::new(cx, "modal_request").unwrap();
        ext.register(cx, "modal_request.card", &[], |node, _, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
            })
            .into()
        });
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "modal_request.card", "root", "children");
        ext
    })
}

fn focus_card_a(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let bounds = visual.debug_bounds("CARD-a").expect("CARD-a has bounds");
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
    draw(window, cx);
    assert_eq!(
        visual
            .update(|window, cx| yard_shell::focused_node(window, cx).map(|n| n.to_string()))
            .as_deref(),
        Some("a")
    );
}

struct ModalHandle {
    field_focus: FocusHandle,
    input: Entity<TextInput>,
    asked: Rc<RefCell<Vec<ModalHideReason>>>,
    hidden: Rc<Cell<usize>>,
}

fn open_modal(
    ext: &Extension,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    allow_dismiss: bool,
) -> ModalHandle {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let hidden = Rc::new(Cell::new(0usize));
    let input_slot = Rc::new(RefCell::new(None));
    let asked_b = asked.clone();
    let hidden_b = hidden.clone();
    let slot_b = input_slot.clone();
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.toggle_modal::<DraftModal>(window, cx, move |window, cx| {
                let modal = DraftModal::new(window, cx, allow_dismiss, asked_b, hidden_b);
                *slot_b.borrow_mut() = Some(modal.input.clone());
                modal
            });
        })
        .unwrap();
    draw(window, cx);
    let input = input_slot.borrow_mut().take().expect("draft modal built");
    let field_focus = gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            let focus = input.read(cx).focus_handle(cx);
            focus.focus(window, cx);
            focus
        })
        .unwrap();
    draw(window, cx);
    ModalHandle {
        field_focus,
        input,
        asked,
        hidden,
    }
}

#[gpui::test]
fn request_modal_close_returns_true_when_no_modal_is_open(cx: &mut TestAppContext) {
    let ext = setup_extension(cx);
    let window = open_window(cx);
    focus_card_a(window, cx);

    let closed = gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.request_modal_close(window, cx))
        .unwrap();
    assert!(closed, "must return true when no modal is open");
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert!(!visual.update(|window, cx| yard_shell::has_modal(window, cx)));
    assert_eq!(
        visual
            .update(|window, cx| yard_shell::focused_node(window, cx).map(|n| n.to_string()))
            .as_deref(),
        Some("a")
    );
}

#[gpui::test]
fn request_modal_close_returns_true_and_closes_agreeing_modal_immediately(cx: &mut TestAppContext) {
    let ext = setup_extension(cx);
    let window = open_window(cx);
    focus_card_a(window, cx);

    let modal = open_modal(&ext, window, cx, true);

    let (closed, has_modal_after) = gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            let closed = ext.request_modal_close(window, cx);
            let still_open = yard_shell::has_modal(window, cx);
            (closed, still_open)
        })
        .unwrap();

    assert!(closed, "must return true when the modal agrees to close");
    assert!(
        !has_modal_after,
        "an agreeing modal must be closed right after request_modal_close returns"
    );
    assert_eq!(
        modal.asked.borrow().as_slice(),
        &[ModalHideReason::Replaced]
    );

    draw(window, cx);
    assert_eq!(modal.hidden.get(), 1);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert_eq!(
        visual
            .update(|window, cx| yard_shell::focused_node(window, cx).map(|n| n.to_string()))
            .as_deref(),
        Some("a")
    );
}

#[gpui::test]
fn request_modal_close_returns_false_and_keeps_refusing_modal_focused(cx: &mut TestAppContext) {
    let ext = setup_extension(cx);
    let window = open_window(cx);
    focus_card_a(window, cx);

    let modal = open_modal(&ext, window, cx, false);
    {
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.simulate_input("ab");
    }
    draw(window, cx);

    let (closed, has_modal_after, focused_after) = gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            let closed = ext.request_modal_close(window, cx);
            let still_open = yard_shell::has_modal(window, cx);
            let focused = window.focused(cx);
            (closed, still_open, focused)
        })
        .unwrap();

    assert!(!closed, "must return false when the modal refuses to close");
    assert!(has_modal_after, "a refusing modal must stay open");
    assert_eq!(
        focused_after,
        Some(modal.field_focus.clone()),
        "focus must remain inside the refusing modal"
    );
    assert_eq!(
        modal.asked.borrow().as_slice(),
        &[ModalHideReason::Replaced]
    );
    assert_eq!(modal.hidden.get(), 0);

    draw(window, cx);
    assert_eq!(cx.read(|cx| modal.input.read(cx).text().to_owned()), "ab");
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(modal.field_focus)
    );
}
