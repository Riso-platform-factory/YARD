use futures::channel::oneshot;
use gpui::{
    App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyUpEvent, Keystroke, Modifiers, ParentElement, Render,
    Styled, TestAppContext, VisualTestContext, Window, div, point, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use yard_ui::{
    Dropdown, Modal, ModalHideReason, ModalLayer, ModalView, Section, TextInput, h_flex, v_flex,
};

type AskHook = Rc<dyn Fn(ModalHideReason, Entity<FormModal>, &mut Window, &mut Context<FormModal>)>;

struct FormModal {
    focus: FocusHandle,
    input: Entity<TextInput>,
    asked: Rc<RefCell<Vec<ModalHideReason>>>,
    allow: Rc<Cell<bool>>,
    hidden: Rc<Cell<usize>>,
    on_ask: Option<AskHook>,
}

impl FormModal {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        asked: Rc<RefCell<Vec<ModalHideReason>>>,
        allow: Rc<Cell<bool>>,
        hidden: Rc<Cell<usize>>,
        on_ask: Option<AskHook>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new(window, cx).label("Name"));
        Self {
            focus: cx.focus_handle(),
            input,
            asked,
            allow,
            hidden,
            on_ask,
        }
    }
}

impl EventEmitter<DismissEvent> for FormModal {}

impl Focusable for FormModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ModalView for FormModal {
    fn on_before_dismiss(
        &mut self,
        reason: ModalHideReason,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.asked.borrow_mut().push(reason);
        if let Some(on_ask) = self.on_ask.clone() {
            let entity = cx.entity();
            on_ask(reason, entity, window, cx);
        }
        self.allow.get()
    }

    fn on_hide(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.hidden.set(self.hidden.get() + 1);
    }
}

impl Render for FormModal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Modal::new("form-modal")
            .aria_label("Form modal")
            .track_focus(&self.focus)
            .section(
                Section::new().child(
                    v_flex()
                        .gap_2()
                        .p_4()
                        .child(
                            div()
                                .debug_selector(|| "FORM-INPUT".into())
                                .w(px(220.))
                                .child(self.input.clone()),
                        )
                        .child(
                            h_flex().child(
                                Dropdown::new(
                                    "form-dd",
                                    "Choice",
                                    vec!["Alpha".into(), "Beta".into()],
                                    Some(0),
                                )
                                .on_select(|_, _, _| {}),
                            ),
                        ),
                ),
            )
    }
}

struct OtherModal<const KIND: usize> {
    focus: FocusHandle,
    hidden: Rc<Cell<usize>>,
}

impl<const KIND: usize> OtherModal<KIND> {
    fn new(cx: &mut Context<Self>, hidden: Rc<Cell<usize>>) -> Self {
        Self {
            focus: cx.focus_handle(),
            hidden,
        }
    }
}

impl<const KIND: usize> EventEmitter<DismissEvent> for OtherModal<KIND> {}

impl<const KIND: usize> Focusable for OtherModal<KIND> {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl<const KIND: usize> ModalView for OtherModal<KIND> {
    fn on_hide(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.hidden.set(self.hidden.get() + 1);
    }
}

impl<const KIND: usize> Render for OtherModal<KIND> {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "OTHER-MODAL".into())
            .track_focus(&self.focus)
            .w(px(160.))
            .h(px(60.))
    }
}

struct Host {
    root_focus: FocusHandle,
    background: FocusHandle,
    layer: Entity<ModalLayer>,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .track_focus(&self.root_focus)
            .child(div().track_focus(&self.background).size_full())
            .child(self.layer.clone())
            .child(yard_ui::render_menu_overlay(&self.root_focus, window, cx))
    }
}

struct OpenedForm {
    modal: Entity<FormModal>,
    asked: Rc<RefCell<Vec<ModalHideReason>>>,
    allow: Rc<Cell<bool>>,
    hidden: Rc<Cell<usize>>,
}

struct Fixture {
    layer: Entity<ModalLayer>,
    background: FocusHandle,
    visual: VisualTestContext,
}

impl Fixture {
    fn open(cx: &mut TestAppContext) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            yard_ui::bind_text_input_keys(cx);
        });
        let window = cx.open_window(size(px(800.), px(600.)), |_, cx| Host {
            root_focus: cx.focus_handle(),
            background: cx.focus_handle(),
            layer: cx.new(|_| ModalLayer::new()),
        });
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        let (layer, background) = window
            .read_with(&visual, |host, _| {
                (host.layer.clone(), host.background.clone())
            })
            .unwrap();
        visual.update(|window, cx| background.focus(window, cx));
        Self::draw(&mut visual);
        Self {
            layer,
            background,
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
        for _ in 0..3 {
            Self::draw(&mut self.visual);
        }
    }

    fn open_form(&mut self, allow: bool, on_ask: Option<AskHook>) -> OpenedForm {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let allow_cell = Rc::new(Cell::new(allow));
        let hidden = Rc::new(Cell::new(0));
        let slot = Rc::new(RefCell::new(None));

        let asked_b = asked.clone();
        let allow_b = allow_cell.clone();
        let hidden_b = hidden.clone();
        let slot_b = slot.clone();
        let layer = self.layer.clone();
        self.visual.update(|window, cx| {
            layer.update(cx, |layer, cx| {
                layer.toggle_modal(window, cx, move |window, cx| {
                    let modal = FormModal::new(window, cx, asked_b, allow_b, hidden_b, on_ask);
                    *slot_b.borrow_mut() = Some(cx.entity());
                    modal
                });
            });
        });
        self.settle();
        let modal = slot.borrow_mut().take().expect("form modal built");
        OpenedForm {
            modal,
            asked,
            allow: allow_cell,
            hidden,
        }
    }

    fn focus_and_type(&mut self, modal: &Entity<FormModal>, text: &str) -> FocusHandle {
        let input_focus = self.visual.update(|window, cx| {
            let input = modal.read(cx).input.clone();
            input.update(cx, |input, cx| input.set_text(text, cx));
            let focus = input.read(cx).focus_handle(cx);
            focus.focus(window, cx);
            focus
        });
        self.settle();
        input_focus
    }

    fn open_dropdown_menu(&mut self) -> FocusHandle {
        let trigger = self.visual.debug_bounds("form-dd");
        if let Some(bounds) = trigger {
            self.visual.simulate_click(
                point(bounds.left() + px(16.), bounds.center().y),
                Modifiers::default(),
            );
            self.settle();
        } else {
            self.visual.update(|window, cx| {
                self.layer
                    .update(cx, |layer, cx| layer.move_focus(true, window, cx));
            });
            self.settle();
            let os = self.visual.read(|cx| cx.platform_info().os);
            let keystroke = Keystroke::parse_with_os("space", os)
                .expect("valid keystroke")
                .with_simulated_ime();
            self.visual
                .update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
            self.visual.simulate_event(KeyUpEvent { keystroke });
            self.settle();
        }
        assert!(
            self.visual.debug_bounds("MENU_ITEM-Alpha").is_some(),
            "dropdown menu must be open before testing refusal"
        );
        self.visual
            .update(|window, cx| window.focused(cx))
            .expect("dropdown menu or trigger holds focus")
    }

    fn hide(&mut self, reason: ModalHideReason) -> bool {
        let layer = self.layer.clone();
        let closed = self.visual.update(|window, cx| {
            layer.update(cx, |layer, cx| layer.hide_modal(reason, window, cx))
        });
        self.settle();
        closed
    }

    fn has_modal(&mut self) -> bool {
        let layer = self.layer.clone();
        self.visual.read(|cx| layer.read(cx).has_active_modal())
    }

    fn focused(&mut self) -> Option<FocusHandle> {
        self.visual.update(|window, cx| window.focused(cx))
    }

    fn background_focused(&mut self) -> bool {
        let bg = self.background.clone();
        self.visual.update(|window, _| bg.is_focused(window))
    }
}

fn outside_point() -> gpui::Point<gpui::Pixels> {
    point(px(10.), px(560.))
}

fn assert_form_kept(
    f: &mut Fixture,
    modal: &Entity<FormModal>,
    expected_text: &str,
    expected_focus: &FocusHandle,
    menu_expected_open: bool,
    hidden: &Rc<Cell<usize>>,
) {
    assert!(f.has_modal(), "modal must remain open when refused");
    assert_eq!(hidden.get(), 0, "on_hide must not be called when refused");
    let text = f
        .visual
        .read(|cx| modal.read(cx).input.read(cx).text().to_owned());
    assert_eq!(text, expected_text, "form text must be preserved");
    assert_eq!(
        f.focused().as_ref(),
        Some(expected_focus),
        "focus must remain where it was when refused"
    );
    if menu_expected_open {
        assert!(
            f.visual.debug_bounds("MENU_ITEM-Alpha").is_some(),
            "open menu inside modal must stay open when refused"
        );
    }
}

#[gpui::test]
fn escape_refused_keeps_modal_state_focus_and_menu(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx);
    let OpenedForm {
        modal,
        asked,
        hidden,
        ..
    } = f.open_form(false, None);
    let input_focus = f.focus_and_type(&modal, "draft");

    let closed = f.hide(ModalHideReason::Escape);
    assert!(!closed, "hide_modal(Escape) must return false when refused");
    assert_eq!(*asked.borrow(), vec![ModalHideReason::Escape]);
    assert_form_kept(&mut f, &modal, "draft", &input_focus, false, &hidden);

    // Also verify an open menu inside the modal stays open on refusal.
    let menu_focus = f.open_dropdown_menu();
    let closed = f.hide(ModalHideReason::Escape);
    assert!(!closed, "hide_modal(Escape) must return false when refused");
    assert_eq!(
        *asked.borrow(),
        vec![ModalHideReason::Escape, ModalHideReason::Escape]
    );
    assert_form_kept(&mut f, &modal, "draft", &menu_focus, true, &hidden);
}

#[gpui::test]
fn escape_allowed_closes_once_restores_focus_and_asks_once(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx);
    let OpenedForm { asked, hidden, .. } = f.open_form(true, None);
    let closed = f.hide(ModalHideReason::Escape);
    assert!(closed, "hide_modal(Escape) must return true when allowed");
    assert_eq!(*asked.borrow(), vec![ModalHideReason::Escape]);
    assert_eq!(hidden.get(), 1);
    assert!(!f.has_modal());
    assert!(f.background_focused());
}

#[gpui::test]
fn click_outside_refused_and_allowed(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx);
    let OpenedForm {
        modal,
        asked,
        allow,
        hidden,
    } = f.open_form(false, None);
    let input_focus = f.focus_and_type(&modal, "keep me");

    f.visual
        .simulate_click(outside_point(), Modifiers::default());
    f.settle();
    assert_eq!(*asked.borrow(), vec![ModalHideReason::ClickOutside]);
    assert_form_kept(&mut f, &modal, "keep me", &input_focus, false, &hidden);

    let closed = f.hide(ModalHideReason::ClickOutside);
    assert!(
        !closed,
        "hide_modal(ClickOutside) must return false when refused"
    );
    assert_eq!(
        *asked.borrow(),
        vec![ModalHideReason::ClickOutside, ModalHideReason::ClickOutside]
    );
    assert_form_kept(&mut f, &modal, "keep me", &input_focus, false, &hidden);

    // Open a dropdown menu inside the modal, then click outside while refused.
    // The menu closes by its own on_mouse_down_out rule; the modal is asked and stays.
    let _menu_focus = f.open_dropdown_menu();
    f.visual
        .simulate_click(outside_point(), Modifiers::default());
    f.settle();
    assert_eq!(
        *asked.borrow(),
        vec![
            ModalHideReason::ClickOutside,
            ModalHideReason::ClickOutside,
            ModalHideReason::ClickOutside,
        ]
    );
    assert!(f.has_modal(), "modal must remain open when refused");
    assert_eq!(hidden.get(), 0, "on_hide must not be called when refused");
    let text = f
        .visual
        .read(|cx| modal.read(cx).input.read(cx).text().to_owned());
    assert_eq!(text, "keep me", "form text must be preserved");
    assert!(
        f.visual.debug_bounds("MENU_ITEM-Alpha").is_none(),
        "open menu closes on click outside by its own rule"
    );
    let focus_inside_modal = f
        .visual
        .update(|window, cx| modal.read(cx).focus.contains_focused(window, cx));
    assert!(
        focus_inside_modal,
        "focus must remain inside the modal when refused"
    );

    // Allowing click outside closes once and restores background focus.
    allow.set(true);
    asked.borrow_mut().clear();
    f.visual
        .simulate_click(outside_point(), Modifiers::default());
    f.settle();
    assert_eq!(*asked.borrow(), vec![ModalHideReason::ClickOutside]);
    assert_eq!(hidden.get(), 1);
    assert!(!f.has_modal());
    assert!(f.background_focused());
}

#[gpui::test]
fn toggle_same_type_refused_and_allowed(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx);
    let OpenedForm {
        modal,
        asked,
        allow,
        hidden,
    } = f.open_form(false, None);
    f.focus_and_type(&modal, "stay");
    let menu_focus = f.open_dropdown_menu();

    let built = Rc::new(Cell::new(0usize));
    let built_b = built.clone();
    let layer = f.layer.clone();
    f.visual.update(|window, cx| {
        layer.update(cx, |layer, cx| {
            layer.toggle_modal::<FormModal, _>(window, cx, move |window, cx| {
                built_b.set(built_b.get() + 1);
                FormModal::new(
                    window,
                    cx,
                    Rc::default(),
                    Rc::new(Cell::new(true)),
                    Rc::default(),
                    None,
                )
            });
        });
    });
    f.settle();
    assert_eq!(built.get(), 0, "refused toggle must not run builder");
    assert_eq!(*asked.borrow(), vec![ModalHideReason::Toggle]);
    assert_form_kept(&mut f, &modal, "stay", &menu_focus, true, &hidden);

    let closed = f.hide(ModalHideReason::Toggle);
    assert!(!closed, "hide_modal(Toggle) must return false when refused");
    assert_eq!(
        *asked.borrow(),
        vec![ModalHideReason::Toggle, ModalHideReason::Toggle]
    );

    allow.set(true);
    asked.borrow_mut().clear();
    let built_b = built.clone();
    let layer = f.layer.clone();
    f.visual.update(|window, cx| {
        layer.update(cx, |layer, cx| {
            layer.toggle_modal::<FormModal, _>(window, cx, move |window, cx| {
                built_b.set(built_b.get() + 1);
                FormModal::new(
                    window,
                    cx,
                    Rc::default(),
                    Rc::new(Cell::new(true)),
                    Rc::default(),
                    None,
                )
            });
        });
    });
    f.settle();
    assert_eq!(built.get(), 0, "closing toggle must not run builder");
    assert_eq!(*asked.borrow(), vec![ModalHideReason::Toggle]);
    assert_eq!(hidden.get(), 1);
    assert!(!f.has_modal());
    assert!(f.background_focused());
}

#[gpui::test]
fn replacement_refused_and_allowed(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx);
    let OpenedForm {
        modal,
        asked,
        allow,
        hidden,
    } = f.open_form(false, None);
    f.focus_and_type(&modal, "precious");
    let menu_focus = f.open_dropdown_menu();

    let other_built = Rc::new(Cell::new(0usize));
    let other_hidden = Rc::new(Cell::new(0usize));

    let built_b = other_built.clone();
    let hidden_b = other_hidden.clone();
    let layer = f.layer.clone();
    f.visual.update(|window, cx| {
        layer.update(cx, |layer, cx| {
            layer.toggle_modal::<OtherModal<0>, _>(window, cx, move |_, cx| {
                built_b.set(built_b.get() + 1);
                OtherModal::new(cx, hidden_b)
            });
        });
    });
    f.settle();
    assert_eq!(
        other_built.get(),
        0,
        "refused replacement must not run the new modal's builder"
    );
    assert_eq!(*asked.borrow(), vec![ModalHideReason::Replaced]);
    assert_form_kept(&mut f, &modal, "precious", &menu_focus, true, &hidden);

    let closed = f.hide(ModalHideReason::Replaced);
    assert!(
        !closed,
        "hide_modal(Replaced) must return false when refused"
    );
    assert_eq!(
        *asked.borrow(),
        vec![ModalHideReason::Replaced, ModalHideReason::Replaced]
    );

    // Allow replacement: outgoing closes once, new modal opens once, and focus
    // restoration target passes to the new modal.
    allow.set(true);
    asked.borrow_mut().clear();
    let other_focus = Rc::new(RefCell::new(None));
    let built_b = other_built.clone();
    let hidden_b = other_hidden.clone();
    let focus_b = other_focus.clone();
    let layer = f.layer.clone();
    f.visual.update(|window, cx| {
        layer.update(cx, |layer, cx| {
            layer.toggle_modal::<OtherModal<0>, _>(window, cx, move |_, cx| {
                built_b.set(built_b.get() + 1);
                let modal = OtherModal::new(cx, hidden_b);
                *focus_b.borrow_mut() = Some(modal.focus.clone());
                modal
            });
        });
    });
    f.settle();
    assert_eq!(other_built.get(), 1);
    assert_eq!(*asked.borrow(), vec![ModalHideReason::Replaced]);
    assert_eq!(hidden.get(), 1);
    assert!(f.has_modal());
    assert_eq!(f.focused(), other_focus.borrow().clone());

    assert!(f.hide(ModalHideReason::HideModal));
    assert_eq!(other_hidden.get(), 1);
    assert!(f.background_focused());
}

#[gpui::test]
fn final_closes_never_ask_and_no_modal_returns_false(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx);
    for reason in [
        ModalHideReason::HideModal,
        ModalHideReason::Escape,
        ModalHideReason::ClickOutside,
        ModalHideReason::Toggle,
        ModalHideReason::Replaced,
        ModalHideReason::DismissEvent,
    ] {
        assert!(
            !f.hide(reason),
            "hide_modal({reason:?}) with no modal open must return false"
        );
    }

    // DismissEvent from outside.
    let OpenedForm {
        modal,
        asked,
        hidden,
        ..
    } = f.open_form(false, None);
    f.visual
        .update(|_, cx| modal.update(cx, |_, cx| cx.emit(DismissEvent)));
    f.settle();
    assert!(asked.borrow().is_empty(), "DismissEvent must never ask");
    assert_eq!(hidden.get(), 1);
    assert!(!f.has_modal());
    assert!(f.background_focused());

    // DismissEvent from inside the modal's own update.
    let OpenedForm {
        modal,
        asked,
        hidden,
        ..
    } = f.open_form(false, None);
    f.visual.update(|_, cx| {
        modal.update(cx, |_, cx| {
            cx.emit(DismissEvent);
        });
    });
    f.settle();
    assert!(
        asked.borrow().is_empty(),
        "DismissEvent from own update must never ask"
    );
    assert_eq!(hidden.get(), 1);
    assert!(!f.has_modal());
    assert!(f.background_focused());

    // hide_modal(HideModal) from outside.
    let OpenedForm { asked, hidden, .. } = f.open_form(false, None);
    assert!(f.hide(ModalHideReason::HideModal));
    assert!(asked.borrow().is_empty(), "HideModal must never ask");
    assert_eq!(hidden.get(), 1);
    assert!(!f.has_modal());
    assert!(f.background_focused());

    // hide_modal(HideModal) from inside the modal's own update.
    let OpenedForm {
        modal,
        asked,
        hidden,
        ..
    } = f.open_form(false, None);
    let layer = f.layer.clone();
    let closed = f.visual.update(|window, cx| {
        modal.update(cx, |_, cx| {
            layer.update(cx, |layer, cx| {
                layer.hide_modal(ModalHideReason::HideModal, window, cx)
            })
        })
    });
    f.settle();
    assert!(closed, "HideModal from own update must return true");
    assert!(
        asked.borrow().is_empty(),
        "HideModal from own update must never ask"
    );
    assert_eq!(hidden.get(), 1);
    assert!(!f.has_modal());
    assert!(f.background_focused());
}

#[gpui::test]
fn toggle_modal_with_nothing_open_shows_before_call_returns(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx);
    let layer = f.layer.clone();
    let built = Rc::new(Cell::new(0usize));
    let built_b = built.clone();
    f.visual.update(|window, cx| {
        layer.update(cx, |layer, cx| {
            assert!(!layer.has_active_modal());
            layer.toggle_modal::<OtherModal<0>, _>(window, cx, move |_, cx| {
                built_b.set(built_b.get() + 1);
                OtherModal::new(cx, Rc::default())
            });
            assert_eq!(
                built.get(),
                1,
                "builder must run before toggle_modal returns"
            );
            assert!(
                layer.has_active_modal(),
                "modal must be active before toggle_modal returns"
            );
        });
    });
}

#[gpui::test]
fn toggle_self_from_own_update_refused_and_allowed(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx);
    let OpenedForm {
        modal,
        asked,
        allow,
        hidden,
    } = f.open_form(false, None);
    let input_focus = f.focus_and_type(&modal, "mine");

    // Refused.
    let built = Rc::new(Cell::new(0usize));
    let built_b = built.clone();
    let layer = f.layer.clone();
    f.visual.update(|window, cx| {
        modal.update(cx, |_, cx| {
            layer.update(cx, |layer, cx| {
                layer.toggle_modal::<FormModal, _>(window, cx, move |window, cx| {
                    built_b.set(built_b.get() + 1);
                    FormModal::new(
                        window,
                        cx,
                        Rc::default(),
                        Rc::new(Cell::new(true)),
                        Rc::default(),
                        None,
                    )
                });
            });
        });
    });
    f.settle();
    assert_eq!(built.get(), 0);
    assert_eq!(*asked.borrow(), vec![ModalHideReason::Toggle]);
    assert_form_kept(&mut f, &modal, "mine", &input_focus, false, &hidden);

    // Allowed.
    allow.set(true);
    asked.borrow_mut().clear();
    let built_b = built.clone();
    let layer = f.layer.clone();
    f.visual.update(|window, cx| {
        modal.update(cx, |_, cx| {
            layer.update(cx, |layer, cx| {
                layer.toggle_modal::<FormModal, _>(window, cx, move |window, cx| {
                    built_b.set(built_b.get() + 1);
                    FormModal::new(
                        window,
                        cx,
                        Rc::default(),
                        Rc::new(Cell::new(true)),
                        Rc::default(),
                        None,
                    )
                });
            });
        });
    });
    f.settle();
    assert_eq!(built.get(), 0);
    assert_eq!(*asked.borrow(), vec![ModalHideReason::Toggle]);
    assert_eq!(hidden.get(), 1);
    assert!(!f.has_modal());
    assert!(f.background_focused());
}

#[gpui::test]
fn open_other_type_from_own_update_refused_and_allowed(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx);
    let OpenedForm {
        modal,
        asked,
        allow,
        hidden,
    } = f.open_form(false, None);
    let input_focus = f.focus_and_type(&modal, "keep");

    let other_built = Rc::new(Cell::new(0usize));
    let other_hidden = Rc::new(Cell::new(0usize));

    // Refused.
    let built_b = other_built.clone();
    let hidden_b = other_hidden.clone();
    let layer = f.layer.clone();
    f.visual.update(|window, cx| {
        modal.update(cx, |_, cx| {
            layer.update(cx, |layer, cx| {
                layer.toggle_modal::<OtherModal<0>, _>(window, cx, move |_, cx| {
                    built_b.set(built_b.get() + 1);
                    OtherModal::new(cx, hidden_b)
                });
            });
        });
    });
    f.settle();
    assert_eq!(other_built.get(), 0);
    assert_eq!(*asked.borrow(), vec![ModalHideReason::Replaced]);
    assert_form_kept(&mut f, &modal, "keep", &input_focus, false, &hidden);

    // Allowed.
    allow.set(true);
    asked.borrow_mut().clear();
    let other_focus = Rc::new(RefCell::new(None));
    let built_b = other_built.clone();
    let hidden_b = other_hidden.clone();
    let focus_b = other_focus.clone();
    let layer = f.layer.clone();
    f.visual.update(|window, cx| {
        modal.update(cx, |_, cx| {
            layer.update(cx, |layer, cx| {
                layer.toggle_modal::<OtherModal<0>, _>(window, cx, move |_, cx| {
                    built_b.set(built_b.get() + 1);
                    let other = OtherModal::new(cx, hidden_b);
                    *focus_b.borrow_mut() = Some(other.focus.clone());
                    other
                });
            });
        });
    });
    f.settle();
    assert_eq!(other_built.get(), 1);
    assert_eq!(*asked.borrow(), vec![ModalHideReason::Replaced]);
    assert_eq!(hidden.get(), 1);
    assert!(f.has_modal());
    assert_eq!(f.focused(), other_focus.borrow().clone());

    assert!(f.hide(ModalHideReason::HideModal));
    assert_eq!(other_hidden.get(), 1);
    assert!(f.background_focused());
}

#[gpui::test]
fn two_requests_in_one_update_run_in_order_and_see_what_is_open(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx);

    // Allowed: open OtherModal<0>, then open OtherModal<1> in the same update.
    let OpenedForm {
        modal,
        asked,
        hidden,
        ..
    } = f.open_form(true, None);
    let log = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    let other0_hidden = Rc::new(Cell::new(0usize));
    let other1_hidden = Rc::new(Cell::new(0usize));
    let log_a = log.clone();
    let log_b = log.clone();
    let h0 = other0_hidden.clone();
    let h1 = other1_hidden.clone();
    let layer = f.layer.clone();
    f.visual.update(|window, cx| {
        modal.update(cx, |_, cx| {
            layer.update(cx, |layer, cx| {
                layer.toggle_modal::<OtherModal<0>, _>(window, cx, move |_, cx| {
                    log_a.borrow_mut().push("other-0");
                    OtherModal::new(cx, h0)
                });
                layer.toggle_modal::<OtherModal<1>, _>(window, cx, move |_, cx| {
                    log_b.borrow_mut().push("other-1");
                    OtherModal::new(cx, h1)
                });
            });
        });
    });
    f.settle();
    assert_eq!(*log.borrow(), vec!["other-0", "other-1"]);
    assert_eq!(*asked.borrow(), vec![ModalHideReason::Replaced]);
    assert_eq!(hidden.get(), 1);
    assert_eq!(other0_hidden.get(), 1);
    assert_eq!(other1_hidden.get(), 0);
    assert!(f.has_modal());

    // Clear, then test open OtherModal<0> followed by toggle OtherModal<0>:
    // the second request sees OtherModal<0> is now open and closes it.
    assert!(f.hide(ModalHideReason::HideModal));
    assert_eq!(other1_hidden.get(), 1);
    let OpenedForm { modal, hidden, .. } = f.open_form(true, None);
    let built0 = Rc::new(Cell::new(0usize));
    let built0_second = Rc::new(Cell::new(0usize));
    let b0 = built0.clone();
    let b0s = built0_second.clone();
    let h0 = Rc::new(Cell::new(0usize));
    let layer = f.layer.clone();
    f.visual.update(|window, cx| {
        modal.update(cx, |_, cx| {
            layer.update(cx, |layer, cx| {
                layer.toggle_modal::<OtherModal<0>, _>(window, cx, move |_, cx| {
                    b0.set(b0.get() + 1);
                    OtherModal::new(cx, h0)
                });
                layer.toggle_modal::<OtherModal<0>, _>(window, cx, move |_, cx| {
                    b0s.set(b0s.get() + 1);
                    OtherModal::new(cx, Rc::default())
                });
            });
        });
    });
    f.settle();
    assert_eq!(built0.get(), 1);
    assert_eq!(
        built0_second.get(),
        0,
        "second request must toggle OtherModal<0> closed"
    );
    assert_eq!(hidden.get(), 1);
    assert!(!f.has_modal());
    assert!(f.background_focused());

    // Refused: both requests in one update see FormModal still open and ask it twice.
    let OpenedForm {
        modal,
        asked,
        hidden,
        ..
    } = f.open_form(false, None);
    let built0 = Rc::new(Cell::new(0usize));
    let built1 = Rc::new(Cell::new(0usize));
    let b0 = built0.clone();
    let b1 = built1.clone();
    let layer = f.layer.clone();
    f.visual.update(|window, cx| {
        modal.update(cx, |_, cx| {
            layer.update(cx, |layer, cx| {
                layer.toggle_modal::<OtherModal<0>, _>(window, cx, move |_, cx| {
                    b0.set(b0.get() + 1);
                    OtherModal::new(cx, Rc::default())
                });
                layer.toggle_modal::<OtherModal<1>, _>(window, cx, move |_, cx| {
                    b1.set(b1.get() + 1);
                    OtherModal::new(cx, Rc::default())
                });
            });
        });
    });
    f.settle();
    assert_eq!(built0.get(), 0);
    assert_eq!(built1.get(), 0);
    assert_eq!(
        *asked.borrow(),
        vec![ModalHideReason::Replaced, ModalHideReason::Replaced]
    );
    assert_eq!(hidden.get(), 0);
    assert!(f.has_modal());
}

fn make_async_ask_hook() -> (AskHook, Rc<RefCell<Option<oneshot::Sender<bool>>>>) {
    let sender = Rc::new(RefCell::new(None));
    let sender_slot = sender.clone();
    let hook: AskHook = Rc::new(move |_, entity, _, cx| {
        let (tx, rx) = oneshot::channel::<bool>();
        *sender_slot.borrow_mut() = Some(tx);
        cx.spawn(async move |_, cx| {
            if let Ok(true) = rx.await {
                cx.update(|cx| {
                    entity.update(cx, |_, cx| cx.emit(DismissEvent));
                });
            }
        })
        .detach();
    });
    (hook, sender)
}

#[gpui::test]
fn asking_yes_closes_modal_once_and_restores_focus(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx);
    let (hook, sender) = make_async_ask_hook();
    let OpenedForm { asked, hidden, .. } = f.open_form(false, Some(hook));

    let closed = f.hide(ModalHideReason::Escape);
    assert!(!closed, "asking returns false while waiting for the answer");
    assert_eq!(*asked.borrow(), vec![ModalHideReason::Escape]);
    assert!(f.has_modal());
    assert_eq!(hidden.get(), 0);

    sender
        .borrow_mut()
        .take()
        .expect("ask started")
        .send(true)
        .unwrap();
    f.visual.run_until_parked();
    f.settle();
    assert!(!f.has_modal());
    assert_eq!(hidden.get(), 1);
    assert_eq!(
        *asked.borrow(),
        vec![ModalHideReason::Escape],
        "answering yes emits DismissEvent without asking again"
    );
    assert!(f.background_focused());
}

#[gpui::test]
fn asking_no_keeps_modal_and_its_focus(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx);
    let (hook, sender) = make_async_ask_hook();
    let OpenedForm {
        modal,
        asked,
        hidden,
        ..
    } = f.open_form(false, Some(hook));
    let input_focus = f.focus_and_type(&modal, "unsaved");

    let closed = f.hide(ModalHideReason::Escape);
    assert!(!closed);
    assert_eq!(*asked.borrow(), vec![ModalHideReason::Escape]);

    sender
        .borrow_mut()
        .take()
        .expect("ask started")
        .send(false)
        .unwrap();
    f.visual.run_until_parked();
    f.settle();
    assert_form_kept(&mut f, &modal, "unsaved", &input_focus, false, &hidden);
}

#[gpui::test]
fn late_yes_answer_after_replacement_does_not_close_new_modal(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx);
    let (hook, sender) = make_async_ask_hook();
    let OpenedForm {
        asked,
        allow,
        hidden,
        ..
    } = f.open_form(false, Some(hook));

    assert!(!f.hide(ModalHideReason::Escape));
    assert_eq!(*asked.borrow(), vec![ModalHideReason::Escape]);
    let tx = sender.borrow_mut().take().expect("ask started");

    // Replace FormModal with OtherModal<0>.
    allow.set(true);
    let other_hidden = Rc::new(Cell::new(0usize));
    let other_focus = Rc::new(RefCell::new(None));
    let h_b = other_hidden.clone();
    let f_b = other_focus.clone();
    let layer = f.layer.clone();
    f.visual.update(|window, cx| {
        layer.update(cx, |layer, cx| {
            layer.toggle_modal::<OtherModal<0>, _>(window, cx, move |_, cx| {
                let other = OtherModal::new(cx, h_b);
                *f_b.borrow_mut() = Some(other.focus.clone());
                other
            });
        });
    });
    f.settle();
    assert_eq!(hidden.get(), 1);
    assert_eq!(other_hidden.get(), 0);
    assert!(f.has_modal());

    // Now the stale prompt answers yes.
    tx.send(true).unwrap();
    f.visual.run_until_parked();
    f.settle();
    assert!(
        f.has_modal(),
        "late answer must not close the replacement modal"
    );
    assert_eq!(other_hidden.get(), 0);
    assert_eq!(f.focused(), other_focus.borrow().clone());
}

#[gpui::test]
fn window_closed_while_waiting_for_answer_does_not_panic(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx);
    let (hook, sender) = make_async_ask_hook();
    let OpenedForm { asked, .. } = f.open_form(false, Some(hook));

    assert!(!f.hide(ModalHideReason::Escape));
    assert_eq!(*asked.borrow(), vec![ModalHideReason::Escape]);
    let tx = sender.borrow_mut().take().expect("ask started");

    f.visual.update(|window, _| window.remove_window());
    f.visual.run_until_parked();
    let _ = tx.send(true);
    cx.run_until_parked();
}
