use crate::toolbar::{Activate, ToolbarMember, toolbar_control};
use crate::virtual_list::controls::WrapControl;
use crate::{Space, button::control_focus};
use gpui::{
    AnyElement, App, Div, ElementId, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    Stateful, StatefulInteractiveElement, Styled, Window,
    accesskit::{Action, Node},
    div,
    prelude::FluentBuilder,
};
use std::rc::Rc;

/// Focus ring drawn around a control row, outset by `Space::S2`.
pub(crate) fn control_row_focus_ring(cx: &App) -> Div {
    let outset = -Space::S2.rems(cx);
    crate::button::focus_ring(cx)
        .top(outset)
        .bottom(outset)
        .left(outset)
        .right(outset)
}

/// Shared focus, toolbar membership, list-row registration, and focus-ring query.
pub(crate) struct ControlShell {
    focus: FocusHandle,
    enabled: bool,
    toolbar: Option<ToolbarMember>,
    row_control: Option<WrapControl>,
}

impl ControlShell {
    pub(crate) fn new(
        id: &ElementId,
        focus: Option<FocusHandle>,
        enabled: bool,
        window: &mut Window,
        cx: &mut App,
        row_payload: impl FnOnce() -> (Node, Option<(ElementId, Rc<Node>)>),
    ) -> Self {
        let focus = focus.unwrap_or_else(|| control_focus(id, window, cx));
        let (focus, toolbar) = toolbar_control(focus, enabled, window, cx);
        let row_control =
            crate::virtual_list::controls::register(id, &focus, enabled, true, window, row_payload);
        Self {
            focus,
            enabled,
            toolbar: Some(toolbar),
            row_control,
        }
    }

    /// For a radio option that brings its own roving focus handle and joins no toolbar.
    pub(crate) fn roving(
        id: &ElementId,
        focus: FocusHandle,
        enabled: bool,
        entry: bool,
        window: &Window,
        row_payload: impl FnOnce() -> (Node, Option<(ElementId, Rc<Node>)>),
    ) -> Self {
        let row_control = crate::virtual_list::controls::register(
            id,
            &focus,
            enabled,
            entry || focus.is_focused(window),
            window,
            row_payload,
        );
        Self {
            focus,
            enabled,
            toolbar: None,
            row_control,
        }
    }

    pub(crate) fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    pub(crate) fn show_focus_ring(&self, window: &Window) -> bool {
        self.enabled && self.focus.is_focused(window) && window.last_input_was_keyboard()
    }

    pub(crate) fn wrap(self, element: Div) -> Div {
        let element = element.when_some(self.row_control, |element, wrap| wrap(element));
        match self.toolbar {
            Some(toolbar) => toolbar.wrap(element),
            None => element,
        }
    }

    pub(crate) fn wrap_child(self, element: impl IntoElement) -> AnyElement {
        if self.row_control.is_none() && self.toolbar.is_none() {
            element.into_any_element()
        } else {
            self.wrap(div().child(element)).into_any_element()
        }
    }
}

/// Shared pointer, key, and accessibility click wiring plus disabled refusals for form controls.
pub(crate) struct FormInteraction {
    control: &'static str,
    disabled: bool,
    activate: Option<Activate>,
}

impl FormInteraction {
    pub(crate) fn new(control: &'static str, disabled: bool, activate: Option<Activate>) -> Self {
        Self {
            control,
            disabled,
            activate,
        }
    }

    pub(crate) fn run_a11y_click(
        control: &'static str,
        disabled: bool,
        activate: impl FnOnce(&mut Window, &mut App),
        window: &mut Window,
        cx: &mut App,
    ) {
        if disabled {
            tracing::trace!(
                control,
                action = "click",
                reason = "disabled",
                "form control action refused"
            );
            return;
        }
        let _span = tracing::info_span!("form-control-a11y", control, action = "click").entered();
        activate(window, cx);
    }

    pub(crate) fn attach(self, element: Stateful<Div>) -> Stateful<Div> {
        let control = self.control;
        let disabled = self.disabled;
        let activate = self.activate;
        element
            .on_a11y_action(Action::Click, {
                let activate = activate.clone();
                move |_, window, cx| {
                    Self::run_a11y_click(
                        control,
                        disabled,
                        |window, cx| {
                            if let Some(activate) = &activate {
                                activate(window, cx);
                            }
                        },
                        window,
                        cx,
                    );
                }
            })
            .when(disabled, |element| {
                element
                    .capture_any_mouse_down(move |_, window, _| {
                        window.prevent_default();
                        tracing::trace!(
                            control,
                            action = "pointer",
                            reason = "disabled",
                            "form control action refused"
                        );
                    })
                    .on_a11y_action(Action::Focus, move |_, _, _| {
                        tracing::trace!(
                            control,
                            action = "focus",
                            reason = "disabled",
                            "form control action refused"
                        );
                    })
            })
            .when_some(activate.filter(|_| !disabled), |element, activate| {
                element.cursor_pointer().on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    activate(window, cx);
                })
            })
    }
}
