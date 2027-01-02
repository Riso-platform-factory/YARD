use gpui::{
    Action, AppContext, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement,
    KeyUpEvent, Keystroke, ParentElement, Styled, TestAppContext, VisualTestContext, div, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use yard_shell::{Extension, FocusNext, FocusPrevious};
use yard_ui::{
    Button, Dropdown, Label, Modal, ModalView, Section, TextInput, Toolbar, h_flex, v_flex,
};

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .expect("valid keystroke")
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
}

fn draw(window: gpui::WindowHandle<yard_shell::Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn step_frames(window: gpui::WindowHandle<yard_shell::Shell>, cx: &mut TestAppContext, n: usize) {
    for _ in 0..n {
        draw(window, cx);
    }
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
}

fn focused_handle(visual: &mut VisualTestContext) -> Option<FocusHandle> {
    visual.update(|window, cx| window.focused(cx))
}

fn has_modal(visual: &mut VisualTestContext) -> bool {
    visual.update(|window, cx| yard_shell::has_modal(window, cx))
}

fn show<V: ModalView>(
    ext: &Extension,
    window: gpui::WindowHandle<yard_shell::Shell>,
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut gpui::Window, &mut gpui::Context<V>) -> V + 'static,
) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.toggle_modal::<V>(window, cx, build))
        .unwrap();
}

struct BackgroundPane {
    node: String,
    clicks: Rc<Cell<usize>>,
}

impl gpui::Render for BackgroundPane {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let clicks_a = self.clicks.clone();
        let clicks_b = self.clicks.clone();
        let node = self.node.clone();
        v_flex()
            .debug_selector(move || format!("CARD-{node}"))
            .size_full()
            .gap_2()
            .p_2()
            .child(
                Button::new(format!("bg-first-{}", self.node), "Bg First").on_click(move |_, _| {
                    clicks_a.set(clicks_a.get() + 1);
                }),
            )
            .child(
                Button::new(format!("bg-second-{}", self.node), "Bg Second").on_click(
                    move |_, _| {
                        clicks_b.set(clicks_b.get() + 1);
                    },
                ),
            )
    }
}

struct TrapModal {
    focus: FocusHandle,
    input: Entity<TextInput>,
    first_clicks: Rc<Cell<usize>>,
    last_clicks: Rc<Cell<usize>>,
}

impl TrapModal {
    fn new(
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
        first_clicks: Rc<Cell<usize>>,
        last_clicks: Rc<Cell<usize>>,
    ) -> Self {
        Self {
            focus: cx.focus_handle(),
            input: cx.new(|cx| TextInput::new(window, cx).label("Field")),
            first_clicks,
            last_clicks,
        }
    }
}

impl gpui::EventEmitter<gpui::DismissEvent> for TrapModal {}
impl Focusable for TrapModal {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl ModalView for TrapModal {}
impl gpui::Render for TrapModal {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let first = self.first_clicks.clone();
        let last = self.last_clicks.clone();
        Modal::new("trap-modal")
            .aria_label("Trap modal")
            .track_focus(&self.focus)
            .section(
                Section::new().child(
                    v_flex()
                        .gap_2()
                        .p_4()
                        .child(Button::new("modal-first", "First").on_click(move |_, _| {
                            first.set(first.get() + 1);
                        }))
                        .child(div().w(px(180.)).child(self.input.clone()))
                        .child(Button::new("modal-last", "Last").on_click(move |_, _| {
                            last.set(last.get() + 1);
                        })),
                ),
            )
    }
}

struct NoTabStopModal {
    focus: FocusHandle,
}

impl NoTabStopModal {
    fn new(cx: &mut gpui::Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
        }
    }
}

impl gpui::EventEmitter<gpui::DismissEvent> for NoTabStopModal {}
impl Focusable for NoTabStopModal {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl ModalView for NoTabStopModal {}
impl gpui::Render for NoTabStopModal {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        Modal::new("no-stop-modal")
            .aria_label("Read only modal")
            .track_focus(&self.focus)
            .section(Section::new().child(Label::new("Nothing focusable here.")))
    }
}

struct DropdownModal {
    focus: FocusHandle,
    chosen: Rc<Cell<Option<usize>>>,
}

impl DropdownModal {
    fn new(cx: &mut gpui::Context<Self>, chosen: Rc<Cell<Option<usize>>>) -> Self {
        Self {
            focus: cx.focus_handle(),
            chosen,
        }
    }
}

impl gpui::EventEmitter<gpui::DismissEvent> for DropdownModal {}
impl Focusable for DropdownModal {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl ModalView for DropdownModal {}
impl gpui::Render for DropdownModal {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let chosen = self.chosen.clone();
        Modal::new("dropdown-modal")
            .aria_label("Dropdown modal")
            .track_focus(&self.focus)
            .section(
                Section::new().child(
                    Dropdown::new(
                        "modal-dd",
                        "Order",
                        vec!["Alpha".into(), "Beta".into(), "Gamma".into()],
                        Some(0),
                    )
                    .on_select(move |index, _, _| chosen.set(Some(index))),
                ),
            )
    }
}

struct NestedGroupModal {
    focus: FocusHandle,
    plain_clicks: Rc<Cell<usize>>,
    nested_a_clicks: Rc<Cell<usize>>,
    nested_b_clicks: Rc<Cell<usize>>,
}

impl NestedGroupModal {
    fn new(
        cx: &mut gpui::Context<Self>,
        plain_clicks: Rc<Cell<usize>>,
        nested_a_clicks: Rc<Cell<usize>>,
        nested_b_clicks: Rc<Cell<usize>>,
    ) -> Self {
        Self {
            focus: cx.focus_handle(),
            plain_clicks,
            nested_a_clicks,
            nested_b_clicks,
        }
    }
}

impl gpui::EventEmitter<gpui::DismissEvent> for NestedGroupModal {}
impl Focusable for NestedGroupModal {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl ModalView for NestedGroupModal {}
impl gpui::Render for NestedGroupModal {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let plain = self.plain_clicks.clone();
        let nested_a = self.nested_a_clicks.clone();
        let nested_b = self.nested_b_clicks.clone();
        Modal::new("nested-group-modal")
            .aria_label("Nested group modal")
            .track_focus(&self.focus)
            .section(
                Section::new().child(
                    v_flex()
                        .gap_2()
                        .p_4()
                        .child(Button::new("modal-plain", "Plain").on_click(move |_, _| {
                            plain.set(plain.get() + 1);
                        }))
                        .child(
                            h_flex()
                                .id("modal-nested-group")
                                .tab_group()
                                .gap_2()
                                .child(Button::new("modal-nested-a", "Nested A").on_click(
                                    move |_, _| {
                                        nested_a.set(nested_a.get() + 1);
                                    },
                                ))
                                .child(Button::new("modal-nested-b", "Nested B").on_click(
                                    move |_, _| {
                                        nested_b.set(nested_b.get() + 1);
                                    },
                                )),
                        ),
                ),
            )
    }
}

struct OnlyNestedGroupModal {
    focus: FocusHandle,
    nested_a_clicks: Rc<Cell<usize>>,
    nested_b_clicks: Rc<Cell<usize>>,
}

impl OnlyNestedGroupModal {
    fn new(
        cx: &mut gpui::Context<Self>,
        nested_a_clicks: Rc<Cell<usize>>,
        nested_b_clicks: Rc<Cell<usize>>,
    ) -> Self {
        Self {
            focus: cx.focus_handle(),
            nested_a_clicks,
            nested_b_clicks,
        }
    }
}

impl gpui::EventEmitter<gpui::DismissEvent> for OnlyNestedGroupModal {}
impl Focusable for OnlyNestedGroupModal {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl ModalView for OnlyNestedGroupModal {}
impl gpui::Render for OnlyNestedGroupModal {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let nested_a = self.nested_a_clicks.clone();
        let nested_b = self.nested_b_clicks.clone();
        Modal::new("only-nested-modal")
            .aria_label("Only nested modal")
            .track_focus(&self.focus)
            .section(
                Section::new().child(
                    h_flex()
                        .id("only-nested-group")
                        .tab_group()
                        .gap_2()
                        .p_4()
                        .child(
                            Button::new("only-nested-a", "Only A").on_click(move |_, _| {
                                nested_a.set(nested_a.get() + 1);
                            }),
                        )
                        .child(
                            Button::new("only-nested-b", "Only B").on_click(move |_, _| {
                                nested_b.set(nested_b.get() + 1);
                            }),
                        ),
                ),
            )
    }
}

fn open_two_panes(
    cx: &mut TestAppContext,
) -> (
    Extension,
    gpui::WindowHandle<yard_shell::Shell>,
    VisualTestContext,
    Rc<Cell<usize>>,
) {
    let bg_clicks = Rc::new(Cell::new(0));
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);
        let ext = Extension::new(cx, "modal_nav").unwrap();
        let clicks = bg_clicks.clone();
        ext.register(cx, "modal_nav.pane", &[], move |node, _, _, cx| {
            let clicks = clicks.clone();
            cx.new(|_| BackgroundPane {
                node: node.to_string(),
                clicks,
            })
            .into()
        });
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "modal_nav.pane", "root", "children");
        ext.place(cx, "b", "modal_nav.pane", "root", "children");
        ext
    });
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    draw(window, cx);
    let visual = VisualTestContext::from_window(window.into(), cx);
    (ext, window, visual, bg_clicks)
}

#[gpui::test]
fn bind_default_keys_binds_tab_and_shift_tab_to_focus_next_and_previous(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_shell::bind_default_keys(cx);
        assert_eq!(FocusNext::name_for_type(), "yard::FocusNext");
        assert_eq!(FocusPrevious::name_for_type(), "yard::FocusPrevious");

        let os = cx.platform_info().os;
        let shell = gpui::KeyBindingContextPredicate::parse("Shell").unwrap();
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();

        for (action, expected_key) in [
            (&FocusNext as &dyn Action, "tab"),
            (&FocusPrevious as &dyn Action, "shift-tab"),
        ] {
            let bindings: Vec<_> = keymap.bindings_for_action(action).collect();
            let keys: Vec<String> = bindings
                .iter()
                .map(|binding| {
                    binding
                        .keystrokes()
                        .iter()
                        .map(|stroke| stroke.unparse(os))
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect();
            assert_eq!(
                keys,
                vec![expected_key],
                "{} must bind to `{expected_key}`",
                action.name()
            );
            assert!(
                bindings
                    .iter()
                    .all(|binding| binding.predicate().as_deref() == Some(&shell)),
                "{} must be bound in the Shell context",
                action.name()
            );
        }
    });
}

#[gpui::test]
fn modal_traps_tab_and_shift_tab_forward_and_backward(cx: &mut TestAppContext) {
    let (ext, window, mut visual, bg_clicks) = open_two_panes(cx);
    click(&mut visual, "CARD-a");
    draw(window, cx);

    let first_clicks = Rc::new(Cell::new(0));
    let last_clicks = Rc::new(Cell::new(0));
    let input_focus_slot: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
    let input_slot_for_build = input_focus_slot.clone();
    let first_for_build = first_clicks.clone();
    let last_for_build = last_clicks.clone();

    show::<TrapModal>(&ext, window, cx, move |window, cx| {
        let modal = TrapModal::new(window, cx, first_for_build, last_for_build);
        *input_slot_for_build.borrow_mut() = Some(modal.input.focus_handle(cx));
        modal
    });
    step_frames(window, cx, 2);

    let input_focus = input_focus_slot.borrow().clone().expect("input handle");

    // Tab enters the first control in the modal.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    let first_focus = focused_handle(&mut visual).expect("first modal button focused");
    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(first_clicks.get(), 1, "first Tab stop is modal-first");
    assert_eq!(bg_clicks.get(), 0);

    // Tab moves to the middle TextInput.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    assert_eq!(
        focused_handle(&mut visual),
        Some(input_focus.clone()),
        "second Tab stop is modal input"
    );

    // Tab moves to the last control in the modal.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    let last_focus = focused_handle(&mut visual).expect("last modal button focused");
    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(last_clicks.get(), 1, "third Tab stop is modal-last");
    assert_eq!(bg_clicks.get(), 0);

    // Tab past the last stop wraps to the first stop inside the modal, never escaping behind it.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    assert_eq!(
        focused_handle(&mut visual),
        Some(first_focus.clone()),
        "Tab from the last stop in a modal must wrap to its first stop"
    );
    assert_eq!(
        visual.update(|window, cx| yard_shell::focused_node(window, cx)),
        None,
        "focus must remain inside the modal"
    );

    // Shift+Tab from the first stop wraps backward to the last stop inside the modal.
    visual.simulate_keystrokes("shift-tab");
    draw(window, cx);
    assert_eq!(
        focused_handle(&mut visual),
        Some(last_focus),
        "Shift+Tab from the first stop in a modal must wrap to its last stop"
    );
    visual.simulate_keystrokes("shift-tab");
    draw(window, cx);
    assert_eq!(focused_handle(&mut visual), Some(input_focus));
    visual.simulate_keystrokes("shift-tab");
    draw(window, cx);
    assert_eq!(focused_handle(&mut visual), Some(first_focus));
    assert_eq!(bg_clicks.get(), 0);
}

#[gpui::test]
fn modal_with_no_tab_stop_keeps_focus_and_does_not_loop(cx: &mut TestAppContext) {
    let (ext, window, mut visual, bg_clicks) = open_two_panes(cx);
    click(&mut visual, "CARD-a");
    draw(window, cx);

    let modal_focus_slot: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
    let slot_for_build = modal_focus_slot.clone();
    show::<NoTabStopModal>(&ext, window, cx, move |_, cx| {
        let modal = NoTabStopModal::new(cx);
        *slot_for_build.borrow_mut() = Some(modal.focus.clone());
        modal
    });
    step_frames(window, cx, 2);

    let modal_focus = modal_focus_slot.borrow().clone().expect("modal handle");
    assert_eq!(focused_handle(&mut visual), Some(modal_focus.clone()));

    for _ in 0..3 {
        visual.simulate_keystrokes("tab");
        draw(window, cx);
        assert_eq!(
            focused_handle(&mut visual),
            Some(modal_focus.clone()),
            "Tab in a modal with no tab stop must keep focus on the modal without looping"
        );
    }
    for _ in 0..3 {
        visual.simulate_keystrokes("shift-tab");
        draw(window, cx);
        assert_eq!(
            focused_handle(&mut visual),
            Some(modal_focus.clone()),
            "Shift+Tab in a modal with no tab stop must keep focus on the modal without looping"
        );
    }

    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(
        bg_clicks.get(),
        0,
        "background controls must never receive focus or activation"
    );
}

#[gpui::test]
fn modal_restores_focus_on_close(cx: &mut TestAppContext) {
    let (ext, window, mut visual, _) = open_two_panes(cx);

    // Move keyboard focus onto a background button inside pane `a`.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    let prior_focus = focused_handle(&mut visual).expect("background button focused");

    show::<TrapModal>(&ext, window, cx, |window, cx| {
        TrapModal::new(window, cx, Rc::new(Cell::new(0)), Rc::new(Cell::new(0)))
    });
    step_frames(window, cx, 2);
    assert!(has_modal(&mut visual));

    // Move focus inside the modal before closing it.
    visual.simulate_keystrokes("tab");
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    assert_ne!(focused_handle(&mut visual), Some(prior_focus.clone()));

    visual.simulate_keystrokes("escape");
    draw(window, cx);
    assert!(!has_modal(&mut visual));
    assert_eq!(
        focused_handle(&mut visual),
        Some(prior_focus),
        "closing a modal must restore focus to what had it before"
    );
}

#[gpui::test]
fn modal_falls_back_to_shell_root_when_earlier_focus_is_gone(cx: &mut TestAppContext) {
    let (ext, window, mut visual, _) = open_two_panes(cx);

    // Right after the shell opens, its root focus handle has the focus.
    let shell_root = focused_handle(&mut visual).expect("shell root focused on open");

    click(&mut visual, "CARD-a");
    draw(window, cx);
    assert_eq!(
        visual.update(|window, cx| yard_shell::focused_node(window, cx).map(|n| n.to_string())),
        Some(String::from("a"))
    );
    let card_a_focus = focused_handle(&mut visual).expect("card a focused");
    assert_ne!(card_a_focus, shell_root);

    show::<TrapModal>(&ext, window, cx, |window, cx| {
        TrapModal::new(window, cx, Rc::new(Cell::new(0)), Rc::new(Cell::new(0)))
    });
    step_frames(window, cx, 2);
    assert!(has_modal(&mut visual));

    // Remove the previously focused node while the modal is open.
    window
        .update(cx, |_, window, cx| ext.remove(window, cx, "a"))
        .unwrap();
    step_frames(window, cx, 2);

    visual.simulate_keystrokes("escape");
    step_frames(window, cx, 2);
    assert!(!has_modal(&mut visual));
    assert_eq!(
        focused_handle(&mut visual),
        Some(shell_root),
        "when earlier focus is gone, closing the modal must fall back to the shell's root"
    );

    // Tabbing from the shell root still reaches the remaining pane `b`.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    assert_eq!(
        visual.update(|window, cx| yard_shell::focused_node(window, cx).map(|n| n.to_string())),
        Some(String::from("b")),
        "focus remains navigable after falling back to the shell root"
    );
}

#[gpui::test]
fn escape_closes_open_dropdown_menu_before_modal(cx: &mut TestAppContext) {
    let (ext, window, mut visual, _) = open_two_panes(cx);
    click(&mut visual, "CARD-a");
    draw(window, cx);

    let chosen = Rc::new(Cell::new(None));
    let chosen_for_build = chosen.clone();
    show::<DropdownModal>(&ext, window, cx, move |_, cx| {
        DropdownModal::new(cx, chosen_for_build)
    });
    step_frames(window, cx, 2);
    assert!(has_modal(&mut visual));

    // Tab onto the Dropdown trigger inside the modal and open its menu with Space.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    let trigger_focus = focused_handle(&mut visual).expect("dropdown trigger focused");

    press_key(&mut visual, "space");
    step_frames(window, cx, 3);
    assert!(
        visual.debug_bounds("MENU_ITEM-Alpha").is_some(),
        "dropdown menu opened inside modal"
    );

    // First Escape closes only the dropdown menu; the modal stays open.
    visual.simulate_keystrokes("escape");
    step_frames(window, cx, 2);
    assert!(
        visual.debug_bounds("MENU_ITEM-Alpha").is_none(),
        "first Escape closes the open dropdown menu"
    );
    assert!(
        has_modal(&mut visual),
        "first Escape must leave the modal open when a menu was open"
    );
    assert_eq!(
        focused_handle(&mut visual),
        Some(trigger_focus),
        "closing the menu returns focus to its trigger inside the modal"
    );

    // Second Escape closes the modal itself.
    visual.simulate_keystrokes("escape");
    step_frames(window, cx, 2);
    assert!(!has_modal(&mut visual), "second Escape closes the modal");
    assert_eq!(chosen.get(), None);
}

fn assert_escape_while_opening_dropdown_in_modal(
    cx: &mut TestAppContext,
    frames_before_escape: usize,
) {
    let (ext, window, mut visual, _) = open_two_panes(cx);
    click(&mut visual, "CARD-a");
    draw(window, cx);

    let chosen = Rc::new(Cell::new(None));
    let chosen_for_build = chosen.clone();
    show::<DropdownModal>(&ext, window, cx, move |_, cx| {
        DropdownModal::new(cx, chosen_for_build)
    });
    step_frames(window, cx, 2);
    assert!(has_modal(&mut visual));

    // Focus the Dropdown trigger inside the modal.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    let trigger_focus = focused_handle(&mut visual).expect("dropdown trigger focused");

    // Open the menu with Space and draw only `frames_before_escape` frames so the
    // menu has not yet taken focus.
    press_key(&mut visual, "space");
    step_frames(window, cx, frames_before_escape);
    assert_eq!(
        focused_handle(&mut visual),
        Some(trigger_focus.clone()),
        "menu must not have taken focus yet after {frames_before_escape} frame(s)"
    );

    // First Escape closes only the opening menu; the modal stays open and focus
    // remains on the trigger across several subsequent frames (never transferring
    // to a detached menu).
    visual.simulate_keystrokes("escape");
    for frame in 1..=5 {
        draw(window, cx);
        assert!(
            has_modal(&mut visual),
            "first Escape after {frames_before_escape} frame(s) must keep the modal open (checked after frame {frame})"
        );
        assert!(
            visual.debug_bounds("MENU_ITEM-Alpha").is_none(),
            "dropdown menu must be closed after Escape ({frames_before_escape} frame(s) before Escape, checked after frame {frame})"
        );
        assert_eq!(
            focused_handle(&mut visual),
            Some(trigger_focus.clone()),
            "focus must stay on the trigger and never move to a detached menu ({frames_before_escape} frame(s) before Escape, checked after frame {frame})"
        );
    }

    // Second Escape closes the modal itself.
    visual.simulate_keystrokes("escape");
    step_frames(window, cx, 2);
    assert!(!has_modal(&mut visual), "second Escape closes the modal");
    assert_eq!(chosen.get(), None);
}

#[gpui::test]
fn escape_zero_frames_after_opening_dropdown_in_modal_closes_only_menu(cx: &mut TestAppContext) {
    assert_escape_while_opening_dropdown_in_modal(cx, 0);
}

#[gpui::test]
fn escape_one_frame_after_opening_dropdown_in_modal_closes_only_menu(cx: &mut TestAppContext) {
    assert_escape_while_opening_dropdown_in_modal(cx, 1);
}

struct GroupedBackgroundPane {
    clicks: Rc<Cell<usize>>,
}

impl gpui::Render for GroupedBackgroundPane {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let plain_clicks = self.clicks.clone();
        let group_clicks = self.clicks.clone();
        v_flex()
            .debug_selector(|| "CARD-grouped-bg".into())
            .size_full()
            .gap_2()
            .p_2()
            .child(Button::new("bg-plain", "Bg Plain").on_click(move |_, _| {
                plain_clicks.set(plain_clicks.get() + 1);
            }))
            .child(h_flex().id("bg-nested-group").tab_group().child(
                Button::new("bg-nested", "Bg Nested").on_click(move |_, _| {
                    group_clicks.set(group_clicks.get() + 1);
                }),
            ))
    }
}

fn open_grouped_background(
    cx: &mut TestAppContext,
) -> (
    Extension,
    gpui::WindowHandle<yard_shell::Shell>,
    VisualTestContext,
    Rc<Cell<usize>>,
) {
    let bg_clicks = Rc::new(Cell::new(0));
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);
        let ext = Extension::new(cx, "modal_nav_grouped").unwrap();
        let clicks = bg_clicks.clone();
        ext.register(cx, "modal_nav_grouped.pane", &[], move |_, _, _, cx| {
            let clicks = clicks.clone();
            cx.new(|_| GroupedBackgroundPane { clicks }).into()
        });
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "modal_nav_grouped.pane", "root", "children");
        ext
    });
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    draw(window, cx);
    let visual = VisualTestContext::from_window(window.into(), cx);
    (ext, window, visual, bg_clicks)
}

#[gpui::test]
fn modal_traps_tab_and_shift_tab_with_nested_tab_group(cx: &mut TestAppContext) {
    let (ext, window, mut visual, bg_clicks) = open_grouped_background(cx);
    click(&mut visual, "CARD-grouped-bg");
    draw(window, cx);

    let plain_clicks = Rc::new(Cell::new(0));
    let nested_a_clicks = Rc::new(Cell::new(0));
    let nested_b_clicks = Rc::new(Cell::new(0));
    let plain_for_build = plain_clicks.clone();
    let nested_a_for_build = nested_a_clicks.clone();
    let nested_b_for_build = nested_b_clicks.clone();

    show::<NestedGroupModal>(&ext, window, cx, move |_, cx| {
        NestedGroupModal::new(cx, plain_for_build, nested_a_for_build, nested_b_for_build)
    });
    step_frames(window, cx, 2);

    // Tab enters the plain button, then both buttons in the nested tab_group.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    let plain_focus = focused_handle(&mut visual).expect("plain button focused");
    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(plain_clicks.get(), 1, "first Tab stop is modal-plain");

    visual.simulate_keystrokes("tab");
    draw(window, cx);
    let nested_a_focus = focused_handle(&mut visual).expect("nested A focused");
    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(
        nested_a_clicks.get(),
        1,
        "second Tab stop is modal-nested-a"
    );

    visual.simulate_keystrokes("tab");
    draw(window, cx);
    let nested_b_focus = focused_handle(&mut visual).expect("nested B focused");
    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(nested_b_clicks.get(), 1, "third Tab stop is modal-nested-b");
    assert_eq!(bg_clicks.get(), 0);

    // Tab from the last nested stop wraps to the first stop of the modal.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    assert_eq!(
        focused_handle(&mut visual),
        Some(plain_focus.clone()),
        "Tab from the last nested stop must wrap to the first stop of the modal"
    );
    assert_eq!(
        visual.update(|window, cx| yard_shell::focused_node(window, cx)),
        None,
        "focus must remain inside the modal"
    );

    // Shift+Tab from the first stop wraps to the last nested stop.
    visual.simulate_keystrokes("shift-tab");
    draw(window, cx);
    assert_eq!(
        focused_handle(&mut visual),
        Some(nested_b_focus.clone()),
        "Shift+Tab from the first stop must wrap to the last nested stop"
    );
    visual.simulate_keystrokes("shift-tab");
    draw(window, cx);
    assert_eq!(focused_handle(&mut visual), Some(nested_a_focus));
    visual.simulate_keystrokes("shift-tab");
    draw(window, cx);
    assert_eq!(focused_handle(&mut visual), Some(plain_focus));
    assert_eq!(bg_clicks.get(), 0);
}

#[gpui::test]
fn modal_with_only_nested_tab_stops_is_not_stuck_on_its_own_focus(cx: &mut TestAppContext) {
    let (ext, window, mut visual, bg_clicks) = open_grouped_background(cx);
    click(&mut visual, "CARD-grouped-bg");
    draw(window, cx);

    let nested_a_clicks = Rc::new(Cell::new(0));
    let nested_b_clicks = Rc::new(Cell::new(0));
    let modal_focus_slot: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
    let nested_a_for_build = nested_a_clicks.clone();
    let nested_b_for_build = nested_b_clicks.clone();
    let slot_for_build = modal_focus_slot.clone();

    show::<OnlyNestedGroupModal>(&ext, window, cx, move |_, cx| {
        let modal = OnlyNestedGroupModal::new(cx, nested_a_for_build, nested_b_for_build);
        *slot_for_build.borrow_mut() = Some(modal.focus.clone());
        modal
    });
    step_frames(window, cx, 2);

    let modal_focus = modal_focus_slot.borrow().clone().expect("modal handle");
    assert_eq!(focused_handle(&mut visual), Some(modal_focus.clone()));

    // Tab leaves the modal's own focus and enters the first nested button.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    let nested_a_focus = focused_handle(&mut visual).expect("only-nested-a focused");
    assert_ne!(
        nested_a_focus, modal_focus,
        "Tab must not stay stuck on the modal's own focus"
    );
    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(nested_a_clicks.get(), 1, "first Tab stop is only-nested-a");

    // Tab moves to the second nested button.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    let nested_b_focus = focused_handle(&mut visual).expect("only-nested-b focused");
    assert_ne!(nested_b_focus, modal_focus);
    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(nested_b_clicks.get(), 1, "second Tab stop is only-nested-b");

    // Tab wraps back to the first nested button without getting stuck on modal_focus.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    assert_eq!(
        focused_handle(&mut visual),
        Some(nested_a_focus.clone()),
        "Tab from last nested stop wraps to first nested stop"
    );

    // Shift+Tab wraps back to the last nested button without getting stuck on modal_focus.
    visual.simulate_keystrokes("shift-tab");
    draw(window, cx);
    assert_eq!(
        focused_handle(&mut visual),
        Some(nested_b_focus.clone()),
        "Shift+Tab from first nested stop wraps to last nested stop"
    );

    // Starting directly from the modal's own focus, Shift+Tab also enters the last nested button.
    visual.update(|window, cx| window.focus(&modal_focus, cx));
    draw(window, cx);
    assert_eq!(focused_handle(&mut visual), Some(modal_focus.clone()));
    visual.simulate_keystrokes("shift-tab");
    draw(window, cx);
    assert_eq!(
        focused_handle(&mut visual),
        Some(nested_b_focus),
        "Shift+Tab from the modal's own focus must enter the last nested stop, not stay stuck"
    );
    assert_eq!(bg_clicks.get(), 0);
}

struct OnlyToolbarModal {
    focus: FocusHandle,
    clicks: [Rc<Cell<usize>>; 3],
}

impl OnlyToolbarModal {
    fn new(cx: &mut gpui::Context<Self>, clicks: [Rc<Cell<usize>>; 3]) -> Self {
        Self {
            focus: cx.focus_handle(),
            clicks,
        }
    }
}

impl gpui::EventEmitter<gpui::DismissEvent> for OnlyToolbarModal {}
impl Focusable for OnlyToolbarModal {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl ModalView for OnlyToolbarModal {}
impl gpui::Render for OnlyToolbarModal {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let c0 = self.clicks[0].clone();
        let c1 = self.clicks[1].clone();
        let c2 = self.clicks[2].clone();
        Modal::new("only-toolbar-modal")
            .aria_label("Toolbar modal")
            .track_focus(&self.focus)
            .section(
                Section::new().child(
                    Toolbar::new("modal-only-toolbar")
                        .aria_label("Modal actions")
                        .child(Button::new("mtb-a", "Alpha").on_click(move |_, _| {
                            c0.set(c0.get() + 1);
                        }))
                        .child(Button::new("mtb-b", "Beta").on_click(move |_, _| {
                            c1.set(c1.get() + 1);
                        }))
                        .child(Button::new("mtb-c", "Gamma").on_click(move |_, _| {
                            c2.set(c2.get() + 1);
                        })),
                ),
            )
    }
}

#[gpui::test]
fn modal_with_only_toolbar_controls_enters_wraps_and_closes_on_escape(cx: &mut TestAppContext) {
    let (ext, window, mut visual, bg_clicks) = open_two_panes(cx);

    // Park keyboard focus on a background button so we can verify Escape restores it.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    let prior_focus = focused_handle(&mut visual).expect("background button focused");

    let clicks = [
        Rc::new(Cell::new(0)),
        Rc::new(Cell::new(0)),
        Rc::new(Cell::new(0)),
    ];
    let clicks_for_build = clicks.clone();
    let modal_focus_slot: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
    let slot_for_build = modal_focus_slot.clone();

    show::<OnlyToolbarModal>(&ext, window, cx, move |_, cx| {
        let modal = OnlyToolbarModal::new(cx, clicks_for_build);
        *slot_for_build.borrow_mut() = Some(modal.focus.clone());
        modal
    });
    step_frames(window, cx, 2);
    assert!(has_modal(&mut visual));

    let modal_focus = modal_focus_slot.borrow().clone().expect("modal handle");
    assert_eq!(focused_handle(&mut visual), Some(modal_focus.clone()));

    // Entry: Tab from modal focus enters the first toolbar button.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    let tb_a = focused_handle(&mut visual).expect("mtb-a focused");
    assert_ne!(tb_a, modal_focus);
    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(clicks[0].get(), 1, "first Tab stop is mtb-a");

    visual.simulate_keystrokes("tab");
    draw(window, cx);
    let tb_b = focused_handle(&mut visual).expect("mtb-b focused");
    assert_ne!(tb_b, tb_a);
    assert_ne!(tb_b, modal_focus);
    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(clicks[1].get(), 1, "second Tab stop is mtb-b");

    visual.simulate_keystrokes("tab");
    draw(window, cx);
    let tb_c = focused_handle(&mut visual).expect("mtb-c focused");
    assert_ne!(tb_c, tb_b);
    assert_ne!(tb_c, modal_focus);
    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(clicks[2].get(), 1, "third Tab stop is mtb-c");

    // Forward wrap: Tab past the last toolbar button wraps back to mtb-a inside the modal.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    assert_eq!(
        focused_handle(&mut visual),
        Some(tb_a.clone()),
        "Tab past last toolbar control in modal must wrap to first toolbar control"
    );
    assert_eq!(
        visual.update(|window, cx| yard_shell::focused_node(window, cx)),
        None,
        "focus must remain inside the modal"
    );

    // Backward wrap: Shift+Tab from mtb-a wraps to mtb-c -> mtb-b -> mtb-a.
    visual.simulate_keystrokes("shift-tab");
    draw(window, cx);
    assert_eq!(
        focused_handle(&mut visual),
        Some(tb_c.clone()),
        "Shift+Tab from first toolbar control in modal must wrap to last toolbar control"
    );
    visual.simulate_keystrokes("shift-tab");
    draw(window, cx);
    assert_eq!(focused_handle(&mut visual), Some(tb_b.clone()));
    visual.simulate_keystrokes("shift-tab");
    draw(window, cx);
    assert_eq!(focused_handle(&mut visual), Some(tb_a.clone()));

    // Backward entry from the modal's own focus lands on mtb-c.
    visual.update(|window, cx| window.focus(&modal_focus, cx));
    draw(window, cx);
    visual.simulate_keystrokes("shift-tab");
    draw(window, cx);
    assert_eq!(
        focused_handle(&mut visual),
        Some(tb_c.clone()),
        "Shift+Tab from modal focus must enter last toolbar control"
    );

    // Arrows work inside the modal's toolbar and clamp at both ends.
    visual.simulate_keystrokes("left");
    draw(window, cx);
    assert_eq!(focused_handle(&mut visual), Some(tb_b));
    visual.simulate_keystrokes("left");
    draw(window, cx);
    assert_eq!(focused_handle(&mut visual), Some(tb_a.clone()));
    visual.simulate_keystrokes("left");
    draw(window, cx);
    assert_eq!(focused_handle(&mut visual), Some(tb_a));

    // Escape closes the modal and restores prior background focus.
    visual.simulate_keystrokes("escape");
    step_frames(window, cx, 2);
    assert!(
        !has_modal(&mut visual),
        "Escape must close toolbar-only modal"
    );
    assert_eq!(
        focused_handle(&mut visual),
        Some(prior_focus),
        "Escape must restore prior focus after closing toolbar-only modal"
    );
    assert_eq!(
        bg_clicks.get(),
        0,
        "background controls were never activated"
    );
}
