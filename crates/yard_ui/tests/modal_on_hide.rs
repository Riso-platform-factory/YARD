use gpui::{
    App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Render, Styled, TestAppContext,
    VisualTestContext, Window, div,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
yard_log_capture::install_before_main!();
use yard_ui::{ModalHideReason, ModalLayer, ModalView};

struct CountingModal<const KIND: usize> {
    focus: FocusHandle,
    hidden: Rc<Cell<usize>>,
}

impl<const KIND: usize> CountingModal<KIND> {
    fn new(hidden: Rc<Cell<usize>>, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            hidden,
        }
    }
}

impl<const KIND: usize> EventEmitter<DismissEvent> for CountingModal<KIND> {}
impl<const KIND: usize> Focusable for CountingModal<KIND> {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl<const KIND: usize> ModalView for CountingModal<KIND> {
    fn on_hide(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.hidden.set(self.hidden.get() + 1);
    }
}
impl<const KIND: usize> Render for CountingModal<KIND> {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .w(gpui::px(100.))
            .h(gpui::px(40.))
    }
}

struct Host {
    background: FocusHandle,
    layer: Entity<ModalLayer>,
}
impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .child(div().track_focus(&self.background).size_full())
            .child(self.layer.clone())
    }
}

fn setup(cx: &mut TestAppContext) -> (Entity<ModalLayer>, FocusHandle, &mut VisualTestContext) {
    cx.update(yard_ui::init);
    let (host, visual) = cx.add_window_view(|_, cx| Host {
        background: cx.focus_handle(),
        layer: cx.new(|_| ModalLayer::new()),
    });
    let (layer, background) = visual.update(|window, cx| {
        let host = host.read(cx);
        let result = (host.layer.clone(), host.background.clone());
        result.1.focus(window, cx);
        result
    });
    draw(visual);
    (layer, background, visual)
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn show<const KIND: usize>(
    layer: &Entity<ModalLayer>,
    hidden: &Rc<Cell<usize>>,
    cx: &mut VisualTestContext,
) -> Entity<CountingModal<KIND>> {
    let modal = Rc::new(RefCell::new(None));
    let modal_slot = modal.clone();
    let hidden = hidden.clone();
    cx.update(|window, cx| {
        layer.update(cx, |layer, cx| {
            layer.toggle_modal(window, cx, move |_, cx| {
                *modal_slot.borrow_mut() = Some(cx.entity());
                CountingModal::<KIND>::new(hidden, cx)
            });
        })
    });
    draw(cx);
    modal
        .borrow_mut()
        .take()
        .expect("the opening toggle builds a modal")
}

#[gpui::test]
fn hide_modal_calls_on_hide_once_for_each_reason(cx: &mut TestAppContext) {
    yard_log_capture::capture_trace(|_trace| {
        let (layer, background, cx) = setup(cx);
        for reason in [
            ModalHideReason::HideModal,
            ModalHideReason::Escape,
            ModalHideReason::ClickOutside,
        ] {
            let hidden = Rc::new(Cell::new(0));
            let _modal = show::<0>(&layer, &hidden, cx);
            assert_eq!(hidden.get(), 0);
            cx.update(|window, cx| {
                layer.update(cx, |layer, cx| {
                    layer.hide_modal(reason, window, cx);
                    layer.hide_modal(reason, window, cx);
                    assert!(!layer.has_active_modal());
                })
            });
            assert_eq!(hidden.get(), 1, "{reason:?}");
            cx.update(|window, _| assert!(background.is_focused(window)));
        }
    });
}

#[gpui::test]
fn dismiss_event_calls_on_hide_once_and_unsubscribes(cx: &mut TestAppContext) {
    yard_log_capture::capture_trace(|_trace| {
        let (layer, background, cx) = setup(cx);
        let hidden = Rc::new(Cell::new(0));
        let modal = show::<0>(&layer, &hidden, cx);
        assert_eq!(hidden.get(), 0);
        cx.update(|_, cx| modal.update(cx, |_, cx| cx.emit(DismissEvent)));
        assert_eq!(hidden.get(), 1);
        cx.update(|window, cx| {
            assert!(!layer.read(cx).has_active_modal());
            assert!(background.is_focused(window));
            modal.update(cx, |_, cx| cx.emit(DismissEvent));
        });
        assert_eq!(hidden.get(), 1);
    });
}

#[gpui::test]
fn same_type_toggle_closes_once_without_building_an_incoming_modal(cx: &mut TestAppContext) {
    yard_log_capture::capture_trace(|_trace| {
        let (layer, background, cx) = setup(cx);
        let hidden = Rc::new(Cell::new(0));
        let _modal = show::<0>(&layer, &hidden, cx);
        cx.update(|window, cx| {
            layer.update(cx, |layer, cx| {
                layer.toggle_modal::<CountingModal<0>, _>(window, cx, |_, _| {
                    panic!("a closing toggle must not build an incoming modal")
                });
            });
        });
        cx.update(|window, cx| {
            layer.update(cx, |layer, cx| {
                assert!(!layer.has_active_modal());
                layer.hide_modal(ModalHideReason::HideModal, window, cx);
            })
        });
        assert_eq!(hidden.get(), 1);
        cx.update(|window, _| assert!(background.is_focused(window)));
    });
}

#[gpui::test]
fn hide_modal_from_own_update_calls_on_hide_once_before_draw(cx: &mut TestAppContext) {
    yard_log_capture::capture_trace(|_trace| {
        let (layer, background, cx) = setup(cx);
        let hidden = Rc::new(Cell::new(0));
        let modal = show::<0>(&layer, &hidden, cx);

        // Like CommandPalette::run_match and RecentPicker::key_down -> choose:
        // the modal entity is still being updated when the layer is hidden.
        cx.update(|window, cx| {
            modal.update(cx, |_, cx| {
                layer.update(cx, |layer, cx| {
                    layer.hide_modal(ModalHideReason::HideModal, window, cx);
                    layer.hide_modal(ModalHideReason::HideModal, window, cx);
                    assert!(!layer.has_active_modal());
                });
            });
        });
        // VisualTestContext::update flushes effects; do not draw to deliver on_hide.
        assert_eq!(hidden.get(), 1);
        cx.update(|window, cx| {
            assert!(!layer.read(cx).has_active_modal());
            assert!(background.is_focused(window));
            modal.update(cx, |_, cx| cx.emit(DismissEvent));
        });
        draw(cx);
        assert_eq!(hidden.get(), 1);
    });
}

#[gpui::test]
fn dismiss_from_own_update_calls_on_hide_once_before_draw(cx: &mut TestAppContext) {
    yard_log_capture::capture_trace(|_trace| {
        let (layer, background, cx) = setup(cx);
        let hidden = Rc::new(Cell::new(0));
        let modal = show::<0>(&layer, &hidden, cx);
        cx.update(|_, cx| {
            modal.update(cx, |_, cx| {
                cx.emit(DismissEvent);
                cx.emit(DismissEvent);
            });
        });
        assert_eq!(hidden.get(), 1);
        cx.update(|window, cx| {
            assert!(!layer.read(cx).has_active_modal());
            assert!(background.is_focused(window));
            modal.update(cx, |_, cx| cx.emit(DismissEvent));
        });
        draw(cx);
        assert_eq!(hidden.get(), 1);
    });
}

#[gpui::test]
fn replacement_from_own_update_calls_on_hide_once_before_draw(cx: &mut TestAppContext) {
    yard_log_capture::capture_trace(|_trace| {
        let (layer, background, cx) = setup(cx);
        let outgoing = Rc::new(Cell::new(0));
        let incoming = Rc::new(Cell::new(0));
        let old_modal = show::<0>(&layer, &outgoing, cx);
        let new_modal = Rc::new(RefCell::new(None));
        let new_modal_slot = new_modal.clone();
        let incoming_for_build = incoming.clone();
        cx.update(|window, cx| {
            old_modal.update(cx, |_, cx| {
                layer.update(cx, |layer, cx| {
                    layer.toggle_modal(window, cx, move |_, cx| {
                        *new_modal_slot.borrow_mut() = Some(cx.entity());
                        CountingModal::<1>::new(incoming_for_build, cx)
                    });
                    assert!(layer.has_active_modal());
                });
            });
        });
        assert_eq!(outgoing.get(), 1);
        assert_eq!(incoming.get(), 0);
        let new_modal = new_modal
            .borrow_mut()
            .take()
            .expect("replacement builds the incoming modal");
        cx.update(|window, cx| {
            assert!(new_modal.read(cx).focus.is_focused(window));
            old_modal.update(cx, |_, cx| cx.emit(DismissEvent));
        });
        assert_eq!(incoming.get(), 0);
        // A same-type toggle must close the replacement without building another.
        cx.update(|window, cx| {
            layer.update(cx, |layer, cx| {
                assert!(layer.has_active_modal());
                layer.toggle_modal::<CountingModal<1>, _>(window, cx, |_, _| {
                    panic!("the incoming modal must still be active")
                });
            });
        });
        assert_eq!(outgoing.get(), 1);
        assert_eq!(incoming.get(), 1);
        cx.update(|window, cx| {
            assert!(!layer.read(cx).has_active_modal());
            assert!(background.is_focused(window));
        });
        draw(cx);
        assert_eq!(outgoing.get(), 1);
        assert_eq!(incoming.get(), 1);
    });
}

#[gpui::test]
fn closing_window_cancels_pending_on_hide_without_affecting_other_layers(cx: &mut TestAppContext) {
    yard_log_capture::capture_trace(|_trace| {
        let hidden = Rc::new(Cell::new(0));
        let (layer, modal, closed_window) = {
            let (layer, _, visual) = setup(cx);
            let modal = show::<0>(&layer, &hidden, visual);
            let window = visual.update(|window, _| window.window_handle());
            (layer, modal, window)
        };
        let (host, visual) = cx.add_window_view(|_, cx| Host {
            background: cx.focus_handle(),
            layer: cx.new(|_| ModalLayer::new()),
        });
        let other_layer = visual.update(|_, cx| host.read(cx).layer.clone());
        let other_hidden = Rc::new(Cell::new(0));
        let other_modal = show::<0>(&other_layer, &other_hidden, visual);

        closed_window
            .update(cx, |_, window, cx| {
                layer.update(cx, |layer, cx| {
                    layer.hide_modal(ModalHideReason::HideModal, window, cx);
                    assert!(!layer.has_active_modal());
                });
                assert_eq!(hidden.get(), 0, "hook is still deferred");
                window.remove_window();
            })
            .unwrap();
        cx.run_until_parked();
        assert!(!cx.windows().contains(&closed_window));
        assert_eq!(hidden.get(), 0, "closing the window cancels the hook");
        cx.update(|cx| {
            assert_eq!(modal.read(cx).hidden.get(), 0);
            assert!(!layer.read(cx).has_active_modal());
        });

        let other_window = cx.windows()[0];
        let mut visual = VisualTestContext::from_window(other_window, cx);
        draw(&mut visual);
        visual.update(|window, cx| {
            assert!(other_layer.read(cx).has_active_modal());
            assert!(other_modal.read(cx).focus.is_focused(window));
            assert_eq!(other_hidden.get(), 0);
            other_layer.update(cx, |layer, cx| {
                layer.hide_modal(ModalHideReason::HideModal, window, cx);
            });
        });
        assert_eq!(
            other_hidden.get(),
            1,
            "the live window still delivers hooks"
        );
        assert_eq!(hidden.get(), 0);
    });
}

#[gpui::test]
fn replacement_calls_outgoing_once_and_emits_one_replaced_group(cx: &mut TestAppContext) {
    yard_log_capture::capture_trace(|_trace| {
        let (layer, background, cx) = setup(cx);
        let outgoing = Rc::new(Cell::new(0));
        let incoming = Rc::new(Cell::new(0));
        let old_modal = show::<0>(&layer, &outgoing, cx);
        let new_modal = show::<1>(&layer, &incoming, cx);
        assert_eq!(outgoing.get(), 1);
        assert_eq!(incoming.get(), 0);
        assert_eq!(
            _trace
                .groups()
                .iter()
                .filter(|g| g.name == "modal-hide")
                .map(|g| g.fields["reason"].clone())
                .collect::<Vec<_>>(),
            ["replaced"]
        );
        cx.update(|window, cx| {
            assert!(layer.read(cx).has_active_modal());
            assert!(new_modal.read(cx).focus.is_focused(window));
            // A retained outgoing entity must no longer dismiss the incoming modal.
            old_modal.update(cx, |_, cx| cx.emit(DismissEvent));
        });
        assert_eq!(incoming.get(), 0);
        cx.update(|window, cx| {
            layer.update(cx, |layer, cx| {
                assert!(layer.has_active_modal());
                layer.hide_modal(ModalHideReason::HideModal, window, cx);
                layer.hide_modal(ModalHideReason::HideModal, window, cx);
            })
        });
        assert_eq!(outgoing.get(), 1);
        assert_eq!(incoming.get(), 1);
        cx.update(|window, _| assert!(background.is_focused(window)));
    });
}

#[gpui::test]
fn replacement_closes_overlay_once_and_preserves_focus_restore(cx: &mut TestAppContext) {
    yard_log_capture::capture_trace(|_trace| {
        let (layer, background, cx) = setup(cx);
        let outgoing = Rc::new(Cell::new(0));
        let incoming = Rc::new(Cell::new(0));
        let _old_modal = show::<0>(&layer, &outgoing, cx);
        let closed = Rc::new(RefCell::new(Vec::new()));
        cx.update(|window, cx| {
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            let closed = closed.clone();
            yard_ui::set_window_overlay(
                window,
                cx,
                yard_ui::WindowOverlay {
                    owner: "test-overlay",
                    pending: false,
                    origin: Some(background.clone()),
                    focus: vec![focus],
                    render: None,
                    close: Rc::new(move |_, _, reason| closed.borrow_mut().push(reason.as_str())),
                },
            );
        });
        let new_modal = show::<1>(&layer, &incoming, cx);
        assert_eq!(outgoing.get(), 1);
        assert_eq!(incoming.get(), 0);
        assert_eq!(*closed.borrow(), ["modal"]);
        cx.update(|window, cx| {
            assert!(new_modal.read(cx).focus.is_focused(window));
            layer.update(cx, |layer, cx| {
                layer.hide_modal(ModalHideReason::HideModal, window, cx)
            });
            assert!(background.is_focused(window));
        });
        assert_eq!(outgoing.get(), 1);
        assert_eq!(incoming.get(), 1);
        assert_eq!(*closed.borrow(), ["modal"]);
    });
}
