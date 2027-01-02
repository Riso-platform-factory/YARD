use gpui::{
    App, AppContext, Context, DismissEvent, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, Modifiers, ParentElement, Render, Styled, TestAppContext,
    VisualTestContext, Window, div, point, prelude::FluentBuilder, px, size,
};
use std::{cell::Cell, rc::Rc};
use yard_shell::{Bar, Click, Extension, Item, Shell, Side};
use yard_ui::{Button, ContextMenuExt, Menu, Popover};

struct Surface {
    selector: &'static str,
    focus: FocusHandle,
}

impl Surface {
    fn new(selector: &'static str, cx: &mut Context<Self>) -> Self {
        Self {
            selector,
            focus: cx.focus_handle(),
        }
    }
}

impl EventEmitter<DismissEvent> for Surface {}
impl Focusable for Surface {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Render for Surface {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| self.selector.to_owned())
            .track_focus(&self.focus)
            .w(px(180.))
            .h(px(80.))
            .child("Overlay content")
    }
}

struct Content;
impl Render for Content {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().p_4().child(
            div()
                .debug_selector(|| "shell-popover-trigger".into())
                .child(Popover::new(
                    "shell-popover",
                    Button::new("preview", "Preview"),
                    |_, cx| cx.new(|cx| Surface::new("shell-popover-content", cx)),
                )),
        )
    }
}

struct Modal {
    focus: FocusHandle,
    ran: Rc<Cell<bool>>,
}
impl EventEmitter<DismissEvent> for Modal {}
impl Focusable for Modal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl yard_ui::ModalView for Modal {
    fn dims_background(&self) -> bool {
        true
    }
}
impl Render for Modal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let ran = self.ran.clone();
        div()
            .id("modal-menu-target")
            .debug_selector(|| "modal-menu-target".into())
            .track_focus(&self.focus)
            .w(px(350.))
            .h(px(100.))
            .context_menu(move |_, _, _| {
                let ran = ran.clone();
                Menu::new("inside-modal").entry("Run above modal", move |_, _| ran.set(true))
            })
            .child("Modal")
            .child(
                div()
                    .debug_selector(|| "modal-popover-trigger".into())
                    .child(Popover::new(
                        "modal-popover",
                        Button::new("modal-preview", "Preview"),
                        |_, cx| cx.new(|cx| Surface::new("modal-popover-content", cx)),
                    )),
            )
    }
}

fn draw(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let target = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is visible"));
    visual.simulate_click(target.center(), Modifiers::default());
    draw(visual);
}

fn setup(cx: &mut TestAppContext) -> (Extension, VisualTestContext, VisualTestContext) {
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::configure_bars(cx, yard_shell::Bars::default());
        let ext = Extension::new(cx, "context-overlay-test").unwrap();
        ext.register(cx, "context-overlay-test.content", &[], |_, _, _, cx| {
            cx.new(|_| Content).into()
        });
        ext.place_root(cx, "context-overlay-root", "yard.row");
        ext.place(
            cx,
            "overlay-content",
            "context-overlay-test.content",
            "context-overlay-root",
            "children",
        );
        ext.register_item(
            cx,
            Item::new("preview-popup")
                .at(Bar::Status(Side::Left))
                .text("Popup")
                .on_click(Click::popup(|_, cx| {
                    cx.new(|cx| Surface::new("bar-popup-content", cx)).into()
                })),
        );
        ext
    });
    let open = || {
        let window = {
            let __yard_open = cx
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
        let window: gpui::WindowHandle<Shell> = window;
        cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        draw(&mut visual);
        visual
    };
    let first = open();
    let second = open();
    (ext, first, second)
}

fn extension_menu(visual: &mut VisualTestContext, ext: &Extension) {
    visual.update(|window, cx| {
        ext.show_context_menu(
            window,
            cx,
            point(px(400.), px(240.)),
            Menu::new("extension-menu").entry("From extension", |_, _| {}),
        );
    });
    draw(visual);
}

fn show_modal(visual: &mut VisualTestContext, ext: &Extension) -> Rc<Cell<bool>> {
    let ran = Rc::new(Cell::new(false));
    let handler = ran.clone();
    visual.update(|window, cx| {
        ext.toggle_modal::<Modal>(window, cx, move |_, cx| Modal {
            focus: cx.focus_handle().tab_stop(true),
            ran: handler,
        })
    });
    draw(visual);
    ran
}

#[gpui::test]
fn overlays_replace_one_another_in_the_same_window_only(cx: &mut TestAppContext) {
    let (ext, mut first, mut second) = setup(cx);
    extension_menu(&mut second, &ext);
    assert!(second.debug_bounds("menu-surface").is_some());
    assert!(first.debug_bounds("menu-surface").is_none());

    click(&mut first, "yard-item-preview-popup");
    assert!(first.debug_bounds("bar-popup-content").is_some());
    extension_menu(&mut first, &ext);
    assert!(first.debug_bounds("menu-surface").is_some());
    assert!(first.debug_bounds("bar-popup-content").is_none());
    click(&mut first, "yard-item-preview-popup");
    assert!(first.debug_bounds("bar-popup-content").is_some());
    assert!(first.debug_bounds("menu-surface").is_none());

    click(&mut first, "shell-popover-trigger");
    assert!(first.debug_bounds("shell-popover-content").is_some());
    assert!(first.debug_bounds("bar-popup-content").is_none());
    click(&mut first, "yard-item-preview-popup");
    assert!(first.debug_bounds("bar-popup-content").is_some());
    assert!(first.debug_bounds("shell-popover-content").is_none());

    draw(&mut second);
    assert!(second.debug_bounds("menu-surface").is_some());
}

#[gpui::test]
fn modal_dismisses_each_overlay_and_its_own_menu_gets_escape_first(cx: &mut TestAppContext) {
    let (ext, mut visual, _) = setup(cx);
    for overlay in ["menu-surface", "shell-popover-content", "bar-popup-content"] {
        match overlay {
            "menu-surface" => extension_menu(&mut visual, &ext),
            "shell-popover-content" => click(&mut visual, "shell-popover-trigger"),
            _ => click(&mut visual, "yard-item-preview-popup"),
        }
        assert!(visual.debug_bounds(overlay).is_some());
        show_modal(&mut visual, &ext);
        assert!(visual.debug_bounds(overlay).is_none());
        assert!(visual.debug_bounds("modal-menu-target").is_some());
        visual.update(|window, cx| ext.hide_modal(window, cx));
        draw(&mut visual);
        assert!(visual.debug_bounds(overlay).is_none());
    }

    let ran = show_modal(&mut visual, &ext);
    visual.simulate_keystrokes("shift-f10");
    draw(&mut visual);
    assert!(visual.debug_bounds("menu-surface").is_some());
    visual.simulate_keystrokes("escape");
    draw(&mut visual);
    assert!(visual.debug_bounds("menu-surface").is_none());
    assert!(visual.debug_bounds("modal-menu-target").is_some());
    assert!(!ran.get());

    visual.simulate_keystrokes("shift-f10");
    draw(&mut visual);
    click(&mut visual, "menu-row-0");
    assert!(ran.get(), "menu received a click over the modal");
    assert!(visual.debug_bounds("modal-menu-target").is_some());
    visual.simulate_keystrokes("escape");
    draw(&mut visual);
    assert!(visual.debug_bounds("modal-menu-target").is_none());
}

fn focused(visual: &mut VisualTestContext) -> Option<FocusHandle> {
    visual.update(|window, cx| window.focused(cx))
}

fn focus_preview_trigger(visual: &mut VisualTestContext) -> FocusHandle {
    click(visual, "shell-popover-trigger");
    visual.simulate_keystrokes("escape");
    draw(visual);
    assert!(visual.debug_bounds("shell-popover-content").is_none());
    focused(visual).expect("Preview trigger was refocused")
}

fn open_modal_menu(visual: &mut VisualTestContext, ext: &Extension) -> FocusHandle {
    let previous = focus_preview_trigger(visual);
    show_modal(visual, ext);
    visual.simulate_keystrokes("shift-f10");
    draw(visual);
    assert!(visual.debug_bounds("menu-surface").is_some());
    previous
}

#[gpui::test]
fn hiding_modal_dismisses_its_menu_and_restores_focus(cx: &mut TestAppContext) {
    let (ext, mut visual, _) = setup(cx);
    let previous = open_modal_menu(&mut visual, &ext);
    visual.update(|window, cx| ext.hide_modal(window, cx));
    draw(&mut visual);
    assert!(visual.debug_bounds("modal-menu-target").is_none());
    assert!(
        visual.debug_bounds("menu-surface").is_none(),
        "modal menu stayed open"
    );
    assert_eq!(focused(&mut visual), Some(previous));
}

#[gpui::test]
fn modal_dismiss_event_dismisses_its_popover_and_restores_focus(cx: &mut TestAppContext) {
    let (ext, mut visual, _) = setup(cx);
    let previous = focus_preview_trigger(&mut visual);
    let modal = Rc::new(Cell::new(None));
    let slot = modal.clone();
    visual.update(|window, cx| {
        ext.toggle_modal::<Modal>(window, cx, move |_, cx| {
            slot.set(Some(cx.entity()));
            Modal {
                focus: cx.focus_handle().tab_stop(true),
                ran: Rc::default(),
            }
        });
    });
    draw(&mut visual);
    click(&mut visual, "modal-popover-trigger");
    assert!(visual.debug_bounds("modal-popover-content").is_some());
    visual.update(|_, cx| {
        modal
            .take()
            .unwrap()
            .update(cx, |_, cx| cx.emit(DismissEvent))
    });
    draw(&mut visual);
    assert!(visual.debug_bounds("modal-menu-target").is_none());
    assert!(
        visual.debug_bounds("modal-popover-content").is_none(),
        "modal popover stayed open"
    );
    assert_eq!(focused(&mut visual), Some(previous));
}

#[gpui::test]
fn clicking_backdrop_with_modal_menu_open_restores_previous_focus(cx: &mut TestAppContext) {
    let (ext, mut visual, _) = setup(cx);
    let previous = open_modal_menu(&mut visual, &ext);
    visual.simulate_click(point(px(20.), px(300.)), Modifiers::default());
    draw(&mut visual);
    assert!(visual.debug_bounds("modal-menu-target").is_none());
    assert!(visual.debug_bounds("menu-surface").is_none());
    assert_eq!(focused(&mut visual), Some(previous));
}

#[gpui::test]
fn shift_tab_dismisses_menu_and_restores_its_origin(cx: &mut TestAppContext) {
    let (ext, mut visual, _) = setup(cx);
    let previous = focus_preview_trigger(&mut visual);
    extension_menu(&mut visual, &ext);
    assert!(visual.debug_bounds("menu-surface").is_some());
    visual.simulate_keystrokes("shift-tab");
    draw(&mut visual);
    assert!(visual.debug_bounds("menu-surface").is_none());
    assert_eq!(focused(&mut visual), Some(previous));
}

#[gpui::test]
fn tab_leaving_popover_dismisses_it(cx: &mut TestAppContext) {
    let (_, mut visual, _) = setup(cx);
    click(&mut visual, "shell-popover-trigger");
    assert!(visual.debug_bounds("shell-popover-content").is_some());
    let before = focused(&mut visual).expect("focus inside popover");
    visual.simulate_keystrokes("tab");
    draw(&mut visual);
    assert_ne!(focused(&mut visual), Some(before), "focus left the popover");
    assert!(visual.debug_bounds("shell-popover-content").is_none());
}

struct PopoverControls {
    root: FocusHandle,
    first: FocusHandle,
    second: FocusHandle,
}

impl EventEmitter<DismissEvent> for PopoverControls {}

impl Focusable for PopoverControls {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.root.clone()
    }
}

impl Render for PopoverControls {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("modal-popover-controls")
            .debug_selector(|| "modal-popover-controls".into())
            .track_focus(&self.root)
            .w(px(180.))
            .h(px(80.))
            .child(
                div()
                    .id("popover-control-first")
                    .track_focus(&self.first)
                    .child("First"),
            )
            .child(
                div()
                    .id("popover-control-second")
                    .track_focus(&self.second)
                    .child("Second"),
            )
    }
}

struct ModalWithPopoverControls {
    focus: FocusHandle,
    controls: Rc<std::cell::RefCell<Option<(FocusHandle, FocusHandle)>>>,
}

impl EventEmitter<DismissEvent> for ModalWithPopoverControls {}

impl Focusable for ModalWithPopoverControls {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl yard_ui::ModalView for ModalWithPopoverControls {
    fn dims_background(&self) -> bool {
        true
    }
}

impl Render for ModalWithPopoverControls {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let controls = self.controls.clone();
        div()
            .id("modal-controls-host")
            .debug_selector(|| "modal-controls-host".into())
            .track_focus(&self.focus)
            .w(px(350.))
            .h(px(100.))
            .child("Modal")
            .child(
                div()
                    .debug_selector(|| "modal-controls-popover-trigger".into())
                    .child(Popover::new(
                        "modal-controls-popover",
                        Button::new("modal-controls-preview", "Preview"),
                        move |window, cx| {
                            let controls = controls.clone();
                            cx.new(|cx| {
                                let first = cx.focus_handle().tab_stop(true);
                                let second = cx.focus_handle().tab_stop(true);
                                first.focus(window, cx);
                                *controls.borrow_mut() = Some((first.clone(), second.clone()));
                                PopoverControls {
                                    root: cx.focus_handle(),
                                    first,
                                    second,
                                }
                            })
                        },
                    )),
            )
    }
}

#[gpui::test]
fn tab_navigates_popover_controls_inside_modal_and_leaving_returns_to_modal(
    cx: &mut TestAppContext,
) {
    let (ext, mut visual, _) = setup(cx);
    let controls = Rc::new(std::cell::RefCell::new(None));
    let modal_focus = Rc::new(Cell::new(None));
    let focus_slot = modal_focus.clone();
    let slot = controls.clone();
    visual.update(|window, cx| {
        ext.toggle_modal::<ModalWithPopoverControls>(window, cx, move |_, cx| {
            let focus = cx.focus_handle().tab_stop(true);
            focus_slot.set(Some(focus.clone()));
            ModalWithPopoverControls {
                focus,
                controls: slot,
            }
        });
    });
    draw(&mut visual);
    let modal_focus = modal_focus.take().expect("modal opened");

    click(&mut visual, "modal-controls-popover-trigger");
    assert!(visual.debug_bounds("modal-popover-controls").is_some());
    let (first, second) = controls.borrow().clone().expect("popover controls built");
    assert_eq!(focused(&mut visual), Some(first.clone()));

    visual.simulate_keystrokes("tab");
    draw(&mut visual);
    assert!(
        visual.debug_bounds("modal-popover-controls").is_some(),
        "tab inside modal popover should not close it"
    );
    assert_eq!(
        focused(&mut visual),
        Some(second.clone()),
        "tab should move to the second control inside the modal popover"
    );

    visual.simulate_keystrokes("shift-tab");
    draw(&mut visual);
    assert!(
        visual.debug_bounds("modal-popover-controls").is_some(),
        "shift-tab inside modal popover should not close it"
    );
    assert_eq!(
        focused(&mut visual),
        Some(first.clone()),
        "shift-tab should move back to the first control inside the modal popover"
    );

    visual.simulate_keystrokes("tab");
    draw(&mut visual);
    assert_eq!(focused(&mut visual), Some(second));

    visual.simulate_keystrokes("tab");
    draw(&mut visual);
    assert!(
        visual.debug_bounds("modal-popover-controls").is_none(),
        "tab leaving the last popover control should close the popover"
    );
    assert!(
        visual.debug_bounds("modal-controls-host").is_some(),
        "modal should remain open after popover closes"
    );
    assert!(
        visual.update(|window, cx| modal_focus.contains_focused(window, cx)),
        "focus should land inside the modal after leaving the popover"
    );
}

#[gpui::test]
fn f6_while_menu_is_open_closes_menu(cx: &mut TestAppContext) {
    let (ext, mut visual, _) = setup(cx);
    extension_menu(&mut visual, &ext);
    assert!(visual.debug_bounds("menu-surface").is_some());
    let menu_focus = focused(&mut visual).expect("menu focused");
    visual.simulate_keystrokes("f6");
    draw(&mut visual);
    assert_ne!(
        focused(&mut visual),
        Some(menu_focus),
        "f6 should move focus off the menu"
    );
    assert!(
        visual.debug_bounds("menu-surface").is_none(),
        "menu stayed open after f6 moved focus behind it"
    );
}

#[gpui::test]
fn bar_popup_factory_opening_context_menu_draws_only_one_overlay(cx: &mut TestAppContext) {
    let (ext, mut visual, _) = setup(cx);
    let menu_ext = ext.clone();
    cx.update(|cx| {
        ext.register_item(
            cx,
            Item::new("menu-opening-popup")
                .at(Bar::Status(Side::Left))
                .text("MenuPopup")
                .on_click(Click::popup(move |window, cx| {
                    menu_ext.show_context_menu(
                        window,
                        cx,
                        point(px(400.), px(240.)),
                        Menu::new("from-bar-popup").entry("From factory", |_, _| {}),
                    );
                    cx.new(|cx| Surface::new("factory-bar-popup", cx)).into()
                })),
        );
    });
    draw(&mut visual);
    let target = visual
        .debug_bounds("yard-item-menu-opening-popup")
        .expect("bar item is visible");
    visual.simulate_click(target.center(), Modifiers::default());
    assert!(
        visual.debug_bounds("menu-surface").is_some(),
        "expected context menu opened by bar popup factory to be drawn"
    );
    assert!(
        visual.debug_bounds("factory-bar-popup").is_none(),
        "expected opening context menu to close the bar popup"
    );
}

#[gpui::test]
fn bar_popup_factory_focusing_before_opening_context_menu_restores_bar_item_on_escape(
    cx: &mut TestAppContext,
) {
    let (ext, mut visual, _) = setup(cx);
    let shell_root = focused(&mut visual).expect("shell root initially focused");
    let bar_item_focus = Rc::new(std::cell::RefCell::new(None));
    let captured = bar_item_focus.clone();
    let menu_ext = ext.clone();
    cx.update(|cx| {
        ext.register_item(
            cx,
            Item::new("focus-then-menu-popup")
                .at(Bar::Status(Side::Left))
                .text("FocusMenuPopup")
                .on_click(Click::popup(move |window, cx| {
                    *captured.borrow_mut() = window.focused(cx);
                    let view = cx.new(|cx| Surface::new("focus-then-menu-bar-popup", cx));
                    let view_focus = view.read(cx).focus.clone();
                    view_focus.focus(window, cx);
                    menu_ext.show_context_menu(
                        window,
                        cx,
                        point(px(400.), px(240.)),
                        Menu::new("from-focused-bar-popup").entry("From factory", |_, _| {}),
                    );
                    view.into()
                })),
        );
    });
    draw(&mut visual);
    click(&mut visual, "yard-item-focus-then-menu-popup");
    let expected_item = bar_item_focus
        .borrow()
        .clone()
        .expect("bar item should be focused when popup factory starts");
    assert_ne!(
        expected_item, shell_root,
        "clicking the bar item should focus the bar item, not the shell root"
    );
    assert!(
        visual.debug_bounds("menu-surface").is_some(),
        "expected context menu opened by bar popup factory to be drawn"
    );
    assert!(
        visual.debug_bounds("focus-then-menu-bar-popup").is_none(),
        "expected opening context menu to close the bar popup"
    );

    visual.simulate_keystrokes("escape");
    draw(&mut visual);
    assert!(visual.debug_bounds("menu-surface").is_none());
    assert_eq!(
        focused(&mut visual),
        Some(expected_item),
        "escape should return focus to the bar item that launched the popup, not the shell fallback"
    );
}

#[gpui::test]
fn bar_popup_factory_focusing_mounted_control_before_opening_context_menu_restores_control_on_escape(
    cx: &mut TestAppContext,
) {
    let (ext, mut visual, _) = setup(cx);
    let shell_root = focused(&mut visual).expect("shell root initially focused");
    let mounted_control = focus_preview_trigger(&mut visual);
    assert_ne!(
        mounted_control, shell_root,
        "mounted control should have its own focus handle distinct from the shell root"
    );
    let bar_item_focus = Rc::new(std::cell::RefCell::new(None));
    let captured = bar_item_focus.clone();
    let target_control = mounted_control.clone();
    let menu_ext = ext.clone();
    cx.update(|cx| {
        ext.register_item(
            cx,
            Item::new("focus-mounted-then-menu-popup")
                .at(Bar::Status(Side::Left))
                .text("FocusMountedMenuPopup")
                .on_click(Click::popup(move |window, cx| {
                    *captured.borrow_mut() = window.focused(cx);
                    target_control.focus(window, cx);
                    menu_ext.show_context_menu(
                        window,
                        cx,
                        point(px(400.), px(240.)),
                        Menu::new("from-mounted-control-bar-popup")
                            .entry("From factory", |_, _| {}),
                    );
                    cx.new(|cx| Surface::new("focus-mounted-then-menu-bar-popup", cx))
                        .into()
                })),
        );
    });
    draw(&mut visual);
    click(&mut visual, "yard-item-focus-mounted-then-menu-popup");
    let clicked_item = bar_item_focus
        .borrow()
        .clone()
        .expect("bar item should be focused when popup factory starts");
    assert_ne!(
        clicked_item, mounted_control,
        "clicking the bar item should focus the bar item, not the mounted control"
    );
    assert!(
        visual.debug_bounds("menu-surface").is_some(),
        "expected context menu opened by bar popup factory to be drawn"
    );
    assert!(
        visual
            .debug_bounds("focus-mounted-then-menu-bar-popup")
            .is_none(),
        "expected opening context menu to close the bar popup"
    );

    visual.simulate_keystrokes("escape");
    draw(&mut visual);
    assert!(visual.debug_bounds("menu-surface").is_none());
    assert_eq!(
        focused(&mut visual),
        Some(mounted_control),
        "escape should return focus to the mounted control focused before the menu opened, not the bar item"
    );
}

struct MouseUpBubbleProbe {
    painted: Rc<Cell<bool>>,
    factory_ran: Rc<Cell<bool>>,
    later_listener_ran: Rc<Cell<bool>>,
}

impl Render for MouseUpBubbleProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let painted = self.painted.clone();
        let factory_ran = self.factory_ran.clone();
        let later_listener_ran = self.later_listener_ran.clone();
        gpui::canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                painted.set(true);
                let factory_ran = factory_ran.clone();
                let later_listener_ran = later_listener_ran.clone();
                window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, _, _| {
                    if phase == gpui::DispatchPhase::Bubble
                        && event.button == gpui::MouseButton::Left
                        && factory_ran.get()
                    {
                        later_listener_ran.set(true);
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }
}

#[gpui::test]
fn bar_popup_factory_stopping_propagation_before_opening_context_menu_blocks_later_mouse_up_and_restores_control_on_escape(
    cx: &mut TestAppContext,
) {
    let (ext, mut visual, _) = setup(cx);
    let mounted_control = focus_preview_trigger(&mut visual);
    let probe_painted = Rc::new(Cell::new(false));
    let factory_ran = Rc::new(Cell::new(false));
    let later_listener_ran = Rc::new(Cell::new(false));
    let painted_in_probe = probe_painted.clone();
    let factory_ran_in_probe = factory_ran.clone();
    let later_in_probe = later_listener_ran.clone();
    let factory_ran_in_popup = factory_ran.clone();
    let target_control = mounted_control.clone();
    let menu_ext = ext.clone();
    cx.update(|cx| {
        // Placed in the body, which paints before the status bar, so its MouseUp
        // bubble listener runs after the status-bar item's click handler.
        ext.register(
            cx,
            "context-overlay-test.mouse-up-probe",
            &[],
            move |_, _, _, cx| {
                let painted = painted_in_probe.clone();
                let factory_ran = factory_ran_in_probe.clone();
                let later_listener_ran = later_in_probe.clone();
                cx.new(|_| MouseUpBubbleProbe {
                    painted,
                    factory_ran,
                    later_listener_ran,
                })
                .into()
            },
        );
        ext.register_item(
            cx,
            Item::new("focus-mounted-stop-propagation-menu-popup")
                .at(Bar::Status(Side::Left))
                .text("StopPropMenuPopup")
                .on_click(Click::popup(move |window, cx| {
                    factory_ran_in_popup.set(true);
                    target_control.focus(window, cx);
                    cx.stop_propagation();
                    menu_ext.show_context_menu(
                        window,
                        cx,
                        point(px(400.), px(240.)),
                        Menu::new("from-mounted-control-stop-propagation")
                            .entry("From factory", |_, _| {}),
                    );
                    cx.new(|cx| Surface::new("focus-mounted-stop-propagation-bar-popup", cx))
                        .into()
                })),
        );
    });
    visual.update(|window, cx| {
        ext.add(
            window,
            cx,
            "mouse-up-probe",
            "context-overlay-test.mouse-up-probe",
            "context-overlay-root",
            "children",
        );
    });
    draw(&mut visual);
    assert!(
        probe_painted.get(),
        "expected MouseUp bubble probe to paint before clicking the bar item"
    );

    click(
        &mut visual,
        "yard-item-focus-mounted-stop-propagation-menu-popup",
    );
    assert!(factory_ran.get(), "bar popup factory should have run");
    assert!(
        !later_listener_ran.get(),
        "stopping propagation in the bar popup factory before opening a context menu should keep later MouseUp bubble listeners from running"
    );
    assert!(
        visual.debug_bounds("menu-surface").is_some(),
        "expected context menu opened by bar popup factory to be drawn"
    );
    assert!(
        visual
            .debug_bounds("focus-mounted-stop-propagation-bar-popup")
            .is_none(),
        "expected opening context menu to close the bar popup"
    );

    visual.simulate_keystrokes("escape");
    draw(&mut visual);
    assert!(visual.debug_bounds("menu-surface").is_none());
    assert_eq!(
        focused(&mut visual),
        Some(mounted_control),
        "escape should still return focus to the mounted control focused before the menu opened"
    );
}

struct RemovableTarget(FocusHandle);
impl Render for RemovableTarget {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("removable-menu-target")
            .debug_selector(|| "removable-menu-target".into())
            .track_focus(&self.0)
            .w(px(140.))
            .h(px(40.))
            .context_menu(|_, _, _| Menu::new("removable-source").entry("Action", |_, _| {}))
            .child("Removable")
    }
}

#[gpui::test]
fn removing_source_view_while_menu_is_open_falls_back_to_live_focus_on_escape(
    cx: &mut TestAppContext,
) {
    let target_focus = Rc::new(std::cell::RefCell::new(None));
    let slot = target_focus.clone();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::configure_bars(cx, yard_shell::Bars::default());
        let ext = Extension::new(cx, "context-overlay-removable-test").unwrap();
        ext.register(
            cx,
            "context-overlay-removable-test.target",
            &[],
            move |_, _, _, cx| {
                let slot = slot.clone();
                cx.new(|cx| {
                    let focus = cx.focus_handle().tab_stop(true);
                    *slot.borrow_mut() = Some(focus.clone());
                    RemovableTarget(focus)
                })
                .into()
            },
        );
        ext.place_root(cx, "removable-root", "yard.row");
        ext.place(
            cx,
            "removable-node",
            "context-overlay-removable-test.target",
            "removable-root",
            "children",
        );
        ext
    });
    let window: gpui::WindowHandle<Shell> = {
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
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    draw(&mut visual);
    let shell_root = focused(&mut visual).expect("shell root initially focused");
    assert!(visual.debug_bounds("removable-menu-target").is_some());
    let removed_focus = target_focus
        .borrow()
        .clone()
        .expect("removable target built");

    visual.update(|window, cx| removed_focus.focus(window, cx));
    draw(&mut visual);
    visual.simulate_keystrokes("shift-f10");
    draw(&mut visual);
    assert!(visual.debug_bounds("menu-surface").is_some());

    // Remove the source view while its menu is still open.
    visual.update(|window, cx| ext.remove(window, cx, "removable-node"));
    draw(&mut visual);
    assert!(visual.debug_bounds("removable-menu-target").is_none());
    assert!(visual.debug_bounds("menu-surface").is_some());

    // Dispatch escape and inspect focus synchronously before a later focus-lost
    // draw cycle can mask a dead handle.
    let immediate = visual.update(|window, cx| {
        let os = cx.platform_info().os;
        let keystroke = gpui::Keystroke::parse_with_os("escape", os).unwrap();
        window.dispatch_keystroke(keystroke, cx);
        window.focused(cx)
    });
    assert_eq!(
        immediate,
        Some(shell_root.clone()),
        "escape should immediately fall back to the shell root when the source view was removed"
    );
    draw(&mut visual);
    assert!(visual.debug_bounds("menu-surface").is_none());
    let after = focused(&mut visual).expect("focus must land on a live fallback after escape");
    assert_ne!(
        after, removed_focus,
        "escape restored the removed source view's dead focus handle"
    );
    assert!(
        visual.update(|window, _| shell_root.contains(&after, window)),
        "focus after escape ({after:?}) is not mounted in the shell"
    );
}

struct ModalWithRemovableTarget {
    focus: FocusHandle,
    target: FocusHandle,
    show_target: Rc<Cell<bool>>,
}

impl EventEmitter<DismissEvent> for ModalWithRemovableTarget {}

impl Focusable for ModalWithRemovableTarget {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl yard_ui::ModalView for ModalWithRemovableTarget {
    fn dims_background(&self) -> bool {
        true
    }
}

impl Render for ModalWithRemovableTarget {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let show = self.show_target.get();
        let target = self.target.clone();
        div()
            .id("removable-modal-host")
            .debug_selector(|| "removable-modal-host".into())
            .track_focus(&self.focus)
            .w(px(350.))
            .h(px(100.))
            .child("Modal")
            .when(show, |el| {
                el.child(
                    div()
                        .id("removable-modal-target")
                        .debug_selector(|| "removable-modal-target".into())
                        .track_focus(&target)
                        .w(px(140.))
                        .h(px(40.))
                        .context_menu(|_, _, _| {
                            Menu::new("removable-modal-source").entry("Action", |_, _| {})
                        })
                        .child("Removable in modal"),
                )
            })
    }
}

#[gpui::test]
fn removing_source_view_inside_modal_while_menu_is_open_immediately_falls_back_to_modal_on_escape(
    cx: &mut TestAppContext,
) {
    let (ext, mut visual, _) = setup(cx);
    let shell_root = focused(&mut visual).expect("shell root initially focused");
    let show_target = Rc::new(Cell::new(true));
    let modal_view_focus = Rc::new(Cell::new(None));
    let removed_focus = Rc::new(Cell::new(None));
    let focus_slot = modal_view_focus.clone();
    let target_slot = removed_focus.clone();
    let show_in_modal = show_target.clone();
    visual.update(|window, cx| {
        ext.toggle_modal::<ModalWithRemovableTarget>(window, cx, move |_, cx| {
            let focus = cx.focus_handle().tab_stop(true);
            let target = cx.focus_handle().tab_stop(true);
            focus_slot.set(Some(focus.clone()));
            target_slot.set(Some(target.clone()));
            ModalWithRemovableTarget {
                focus,
                target,
                show_target: show_in_modal,
            }
        });
    });
    draw(&mut visual);
    let modal_view_focus = modal_view_focus.take().expect("modal built");
    let removed_focus = removed_focus.take().expect("removable modal target built");
    assert!(visual.debug_bounds("removable-modal-target").is_some());

    visual.update(|window, cx| removed_focus.focus(window, cx));
    draw(&mut visual);
    visual.simulate_keystrokes("shift-f10");
    draw(&mut visual);
    assert!(visual.debug_bounds("menu-surface").is_some());

    // Remove the source target inside the modal while its menu is still open.
    show_target.set(false);
    draw(&mut visual);
    assert!(visual.debug_bounds("removable-modal-target").is_none());
    assert!(visual.debug_bounds("menu-surface").is_some());

    // Dispatch escape and inspect focus synchronously before a later draw cycle.
    let (immediate, modal_contains_view) = visual.update(|window, cx| {
        let os = cx.platform_info().os;
        let keystroke = gpui::Keystroke::parse_with_os("escape", os).unwrap();
        window.dispatch_keystroke(keystroke, cx);
        let focused = window.focused(cx);
        let contains = focused
            .as_ref()
            .is_some_and(|handle| handle.contains(&modal_view_focus, window));
        (focused, contains)
    });
    let immediate =
        immediate.expect("escape should immediately fall back to the active modal, not blur");
    assert_ne!(
        immediate, removed_focus,
        "escape immediately restored the removed modal target's dead focus handle"
    );
    assert_ne!(
        immediate, shell_root,
        "escape immediately fell back to the shell root instead of the active modal"
    );
    assert!(
        modal_contains_view,
        "immediate fallback ({immediate:?}) is not the active modal's focus root"
    );

    draw(&mut visual);
    assert!(visual.debug_bounds("menu-surface").is_none());
    assert!(visual.debug_bounds("removable-modal-host").is_some());
    assert_eq!(focused(&mut visual), Some(immediate));

    // A second escape should close the modal since focus is on the modal fallback.
    visual.simulate_keystrokes("escape");
    draw(&mut visual);
    assert!(visual.debug_bounds("removable-modal-host").is_none());
}

#[derive(Debug, PartialEq, Eq)]
struct LiveBinding {
    keys: Vec<gpui::KeybindingKeystroke>,
    action: &'static str,
    context: Option<String>,
}

fn live_bindings(cx: &App) -> Vec<LiveBinding> {
    cx.key_bindings()
        .borrow()
        .bindings()
        .map(|binding| LiveBinding {
            keys: binding.keystrokes().to_vec(),
            action: binding.action().name(),
            context: binding.predicate().map(|context| context.to_string()),
        })
        .collect()
}

#[gpui::test]
fn opening_and_rendering_shell_with_overlay_does_not_change_live_bindings(cx: &mut TestAppContext) {
    let rebuilds = Rc::new(Cell::new(0usize));
    let rebuilds_in_hook = rebuilds.clone();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::configure_bars(cx, yard_shell::Bars::default());
        let ext = Extension::new(cx, "context-overlay-bindings-test").unwrap();
        ext.register(
            cx,
            "context-overlay-bindings-test.content",
            &[],
            |_, _, _, cx| cx.new(|_| Content).into(),
        );
        ext.place_root(cx, "context-overlay-bindings-root", "yard.row");
        ext.place(
            cx,
            "overlay-bindings-content",
            "context-overlay-bindings-test.content",
            "context-overlay-bindings-root",
            "children",
        );
        yard_keymap::on_bindings_rebuilt(cx, move |cx| {
            rebuilds_in_hook.set(rebuilds_in_hook.get() + 1);
            yard_keymap::menus_installed(cx);
        });
        yard_keymap::menus_installed(cx);
        ext
    });

    let before = cx.read(live_bindings);

    let window: gpui::WindowHandle<Shell> = {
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
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    draw(&mut visual);

    let after_shell = cx.read(live_bindings);
    assert_eq!(
        after_shell, before,
        "opening and rendering a Shell changed the app's live binding inventory"
    );

    extension_menu(&mut visual, &ext);
    assert!(visual.debug_bounds("menu-surface").is_some());
    let after_overlay = cx.read(live_bindings);
    assert_eq!(
        after_overlay, before,
        "opening and rendering a Shell overlay changed the app's live binding inventory"
    );

    visual.simulate_keystrokes("escape");
    draw(&mut visual);
    assert!(visual.debug_bounds("menu-surface").is_none());
    let after_close = cx.read(live_bindings);
    assert_eq!(
        after_close, before,
        "closing a Shell overlay changed the app's live binding inventory"
    );
    assert!(
        after_close.iter().all(|binding| !binding.keys.is_empty()),
        "live keymap should not contain empty-keystroke marker bindings"
    );

    cx.update(yard_keymap::rebuild_bindings);
    assert_eq!(
        rebuilds.get(),
        0,
        "rebuilding bindings after Shell and overlay render should not see a changed binding baseline"
    );
}

gpui::actions!(context_overlay_tests, [CompetingEmptyBinding]);

#[gpui::test]
fn competing_empty_global_binding_does_not_break_menu_focus_restoration(cx: &mut TestAppContext) {
    let target_focus = Rc::new(std::cell::RefCell::new(None));
    let slot = target_focus.clone();
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::configure_bars(cx, yard_shell::Bars::default());
        let ext = Extension::new(cx, "context-overlay-empty-binding-test").unwrap();
        ext.register(
            cx,
            "context-overlay-empty-binding-test.target",
            &[],
            move |_, _, _, cx| {
                let slot = slot.clone();
                cx.new(|cx| {
                    let focus = cx.focus_handle().tab_stop(true);
                    *slot.borrow_mut() = Some(focus.clone());
                    RemovableTarget(focus)
                })
                .into()
            },
        );
        ext.place_root(cx, "empty-binding-root", "yard.row");
        ext.place(
            cx,
            "empty-binding-target",
            "context-overlay-empty-binding-test.target",
            "empty-binding-root",
            "children",
        );
    });

    let window: gpui::WindowHandle<Shell> = {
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
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    draw(&mut visual);

    let mounted_control = target_focus.borrow().clone().expect("mounted target built");
    visual.update(|window, cx| mounted_control.focus(window, cx));
    draw(&mut visual);
    assert_eq!(focused(&mut visual), Some(mounted_control.clone()));

    cx.update(|cx| {
        cx.bind_keys([gpui::KeyBinding::new("", CompetingEmptyBinding, None)]);
    });

    visual.simulate_keystrokes("shift-f10");
    draw(&mut visual);
    assert!(visual.debug_bounds("menu-surface").is_some());
    assert_ne!(focused(&mut visual), Some(mounted_control.clone()));

    visual.simulate_keystrokes("escape");
    draw(&mut visual);
    assert!(visual.debug_bounds("menu-surface").is_none());
    assert_eq!(
        focused(&mut visual),
        Some(mounted_control),
        "escape should return focus to the mounted control even when an unrelated empty global binding exists"
    );
}
