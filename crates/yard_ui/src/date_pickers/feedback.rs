use super::{
    Refusal,
    accessibility::{CLEAR, EDIT_STATUS, PICKER, Rendered, Semantic},
    compact_label, named,
    segments::Segmented,
};
use crate::TextColor;
use gpui::{
    App, Div, Entity, FocusHandle, InteractiveElement, ParentElement, SharedString, Stateful,
    Window,
    accesskit::{Action, Invalid, Live, Node, Role},
    div,
    prelude::FluentBuilder,
};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Date,
    Time,
    Range,
}

impl Kind {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Date => "date",
            Self::Time => "time",
            Self::Range => "range",
        }
    }

    pub(super) fn translate(self, cx: &App, key: &str) -> SharedString {
        let catalog = match self {
            Self::Date | Self::Range => "date",
            Self::Time => "time",
        };
        yard_i18n::t(cx, &format!("yard_ui.{catalog}_picker_{key}"))
    }
}

pub(super) fn decorate(
    node: &mut Node,
    kind: Kind,
    reason: Option<Refusal>,
    help: Option<&SharedString>,
    cx: &App,
) {
    if let Some(reason) = reason {
        node.set_invalid(Invalid::True);
        let message = kind.translate(cx, reason.key());
        node.set_description(match help {
            Some(help) => format!("{message} {help}"),
            None => message.to_string(),
        });
    } else if let Some(help) = help {
        node.set_description(help.to_string());
    }
}

pub(super) fn render_error(
    rendered: &Rc<RefCell<Rendered>>,
    selector: String,
    text: SharedString,
    announce: bool,
) -> Stateful<Div> {
    let element = named(div(), selector).child(compact_label(text.clone()).color(TextColor::Error));
    if announce {
        let mut node = Node::new(Role::Status);
        node.set_live(Live::Polite);
        node.set_label(text.to_string());
        node.set_value(text.to_string());
        Semantic::new(rendered, EDIT_STATUS, PICKER, node).render(element)
    } else {
        element
    }
}

pub(super) fn submit<V>(
    kind: Kind,
    value: Result<V, Refusal>,
    via: &'static str,
    commit: impl FnOnce(V),
) -> bool {
    match value {
        Ok(value) => {
            let _span = tracing::info_span!("picker-commit", kind = kind.as_str(), via).entered();
            tracing::debug!("committing picker choice");
            commit(value);
            true
        }
        Err(reason) => {
            record_refusal(kind, reason);
            false
        }
    }
}

pub(super) fn record_refusal(kind: Kind, reason: Refusal) {
    let _span =
        tracing::info_span!("picker-refuse", kind = kind.as_str(), reason = reason.key()).entered();
    tracing::debug!("picker choice refused");
}

pub(super) fn clear_button<S: Segmented>(
    picker: &S,
    state: &Entity<S>,
    group: Option<&FocusHandle>,
    cx: &App,
) -> Stateful<Div> {
    let weak = state.downgrade();
    let clear = move |window: &mut Window, cx: &mut App| {
        // Fails only when the view or window has gone.
        weak.update(cx, |picker, cx| {
            if picker.owned_value().is_some() {
                picker.submit(Ok(None), "clear", window, cx);
            }
        })
        .ok();
    };
    render_clear(
        picker.rendered(),
        picker.selector("clear"),
        S::KIND,
        picker.disabled(),
        group,
        clear,
        cx,
    )
}

pub(super) fn render_clear(
    rendered: &Rc<RefCell<Rendered>>,
    selector: String,
    kind: Kind,
    disabled: bool,
    group: Option<&FocusHandle>,
    clear: impl Fn(&mut Window, &mut App) + Clone + 'static,
    cx: &App,
) -> Stateful<Div> {
    let label = Kind::Date.translate(cx, "clear");
    let mut node = Node::new(Role::Button);
    node.set_label(label.to_string());
    if disabled {
        node.set_disabled();
    }
    let mut semantic = Semantic::new(rendered, CLEAR, PICKER, node);
    if !disabled {
        let clear = clear.clone();
        semantic = semantic.on_action(Action::Click, move |_, window, cx| clear(window, cx));
    }
    semantic
        .record(named(div(), selector))
        .when_some(group, |element, group| element.track_focus(group))
        .child(
            crate::Button::new(format!("{}-clear", kind.as_str()), label)
                .style(crate::ButtonStyle::Transparent)
                .disabled(disabled)
                .on_click(clear),
        )
}
