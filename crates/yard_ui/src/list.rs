//! Wraps Zed's `ui` crate at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use crate::toolbar::{Activate, RovingGroup, RovingKind, WithoutRoving, roving_member};
use gpui::{
    AnyElement, App, Div, ElementId, FocusHandle, InteractiveElement, IntoElement, MouseButton,
    ParentElement, RenderOnce, Role, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Window, div, prelude::FluentBuilder,
};
use std::rc::Rc;
use ui::{Disableable, Toggleable};

#[derive(Default)]
struct ListBoxOptions {
    options: Vec<(usize, SharedString)>,
    selected: Option<usize>,
    ids: Vec<Option<gpui::accesskit::NodeId>>,
}

/// Shared identities of the options published by a listbox.
#[derive(Clone, Default)]
pub struct ListBoxState(Rc<std::cell::RefCell<ListBoxOptions>>);

impl ListBoxState {
    /// Starts a draw with the full result set, including virtualized rows.
    pub fn set_options(&self, options: Vec<(usize, SharedString)>, selected: Option<usize>) {
        let ids = vec![None; options.len()];
        *self.0.borrow_mut() = ListBoxOptions {
            options,
            selected,
            ids,
        };
    }

    pub(crate) fn active_descendant(&self) -> Option<gpui::accesskit::NodeId> {
        let state = self.0.borrow();
        state
            .options
            .iter()
            .position(|(key, _)| Some(*key) == state.selected)
            .and_then(|position| state.ids[position])
    }

    /// Prepares the listbox after its rendered options have registered their identities.
    pub fn element<E: gpui::Element>(&self, element: E) -> impl IntoElement {
        let state = self.clone();
        crate::a11y_producer::produce(element, move |parent, node, _, _| {
            let mut state = state.0.borrow_mut();
            node.set_size_of_set(state.options.len());
            let mut virtualized = Vec::new();
            for position in 0..state.options.len() {
                if state.ids[position].is_some() {
                    continue;
                }
                let (key, label) = &state.options[position];
                let id = crate::a11y_producer::synthetic(parent, ("option", key));
                let mut option = gpui::accesskit::Node::new(Role::ListBoxOption);
                option.set_label(label.as_str());
                option.set_selected(Some(*key) == state.selected);
                option.set_position_in_set(position);
                state.ids[position] = Some(id);
                virtualized.push((id, option));
            }
            node.set_children(state.ids.iter().flatten().copied().collect::<Vec<_>>());
            virtualized
        })
        .with_explicit_child_order()
    }
}

/// Vertical spacing of a [`ListItem`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListItemSpacing {
    #[default]
    Dense,
    ExtraDense,
    Sparse,
}

impl ListItemSpacing {
    fn zed(self) -> ui::ListItemSpacing {
        match self {
            Self::Dense => ui::ListItemSpacing::Dense,
            Self::ExtraDense => ui::ListItemSpacing::ExtraDense,
            Self::Sparse => ui::ListItemSpacing::Sparse,
        }
    }
}

/// A vertical list of items with an optional header and empty message.
#[derive(IntoElement)]
pub struct List {
    id: Option<ElementId>,
    inner: ui::List,
    empty_message: Option<SharedString>,
}

impl Default for List {
    fn default() -> Self {
        Self::new()
    }
}

impl List {
    pub fn new() -> Self {
        Self {
            id: None,
            inner: ui::List::new(),
            empty_message: None,
        }
    }

    /// Gives this list a stable ID and exposes it to assistive technology.
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Adds row navigation to a list with a custom layout or scroll container.
    ///
    /// The container should have a stable ID and contain focusable [`ListItem`] rows.
    /// Set `activate_on_move` to activate each newly focused row during arrow navigation.
    pub fn navigation(container: Stateful<Div>, activate_on_move: bool) -> impl IntoElement {
        RovingGroup::new(container, RovingKind::List, activate_on_move)
    }

    pub fn header(mut self, header: ListHeader) -> Self {
        self.inner = self.inner.header(header.inner);
        self
    }

    pub fn empty_message(mut self, message: impl Into<SharedString>) -> Self {
        self.empty_message = Some(message.into());
        self
    }
}

impl ParentElement for List {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.inner.extend(elements);
    }
}

impl RenderOnce for List {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let message = self
            .empty_message
            .unwrap_or_else(|| yard_i18n::t(cx, "yard_ui.no_items"));
        let list = self.inner.empty_message(ui::EmptyMessage::Text(message));
        match self.id {
            Some(id) => Self::navigation(
                crate::v_flex().id(id).w_full().role(Role::List).child(list),
                false,
            )
            .into_any_element(),
            None => WithoutRoving(list.into_any_element()).into_any_element(),
        }
    }
}

/// A single row in a [`List`].
#[derive(IntoElement)]
pub struct ListItem {
    inner: ui::ListItem,
    id: ElementId,
    disabled: bool,
    on_click: Option<Activate>,
    focus: Option<FocusHandle>,
    aria_role: Option<Role>,
    aria_label: Option<SharedString>,
    aria_description: Option<SharedString>,
    selected: bool,
    listbox: Option<(ListBoxState, usize)>,
}

impl ListItem {
    pub fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            inner: ui::ListItem::new(id.clone()),
            id,
            disabled: false,
            on_click: None,
            focus: None,
            aria_role: None,
            aria_label: None,
            aria_description: None,
            selected: false,
            listbox: None,
        }
    }

    /// Publishes this row at its zero-based position in the supplied listbox.
    pub fn listbox_option(mut self, state: &ListBoxState, position: usize) -> Self {
        self.listbox = Some((state.clone(), position));
        self.aria_role = Some(Role::ListBoxOption);
        self
    }

    pub fn aria_role(mut self, role: Role) -> Self {
        self.aria_role = Some(role);
        self
    }

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.aria_label = Some(label.into());
        self
    }

    pub fn aria_description(mut self, description: impl Into<SharedString>) -> Self {
        self.aria_description = Some(description.into());
        self
    }

    /// Sets selection. Zed exposes the same state visually and to assistive technology.
    pub fn aria_selected(self, selected: bool) -> Self {
        self.toggle_state(selected)
    }

    pub fn toggle_state(mut self, selected: bool) -> Self {
        self.selected = selected;
        self.inner = self.inner.toggle_state(selected);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self.inner = self.inner.disabled(disabled);
        self
    }

    pub fn selectable(mut self, selectable: bool) -> Self {
        self.inner = self.inner.selectable(selectable);
        self
    }

    pub fn spacing(mut self, spacing: ListItemSpacing) -> Self {
        self.inner = self.inner.spacing(spacing.zed());
        self
    }

    pub(crate) fn rounded(mut self) -> Self {
        self.inner = self.inner.rounded();
        self
    }
    pub(crate) fn height(mut self, height: gpui::DefiniteLength) -> Self {
        self.inner = self.inner.height(height);
        self
    }

    pub fn inset(mut self, inset: bool) -> Self {
        self.inner = self.inner.inset(inset);
        self
    }

    pub fn indent_level(mut self, level: usize) -> Self {
        self.inner = self.inner.indent_level(level);
        self
    }

    pub fn start_slot(mut self, element: impl IntoElement) -> Self {
        self.inner = self.inner.start_slot(element);
        self
    }

    pub fn end_slot(mut self, element: impl IntoElement) -> Self {
        self.inner = self.inner.end_slot(element);
        self
    }

    /// Tracks a focus handle on the row for keyboard navigation.
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl ParentElement for ListItem {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.inner.extend(elements);
    }
}

impl RenderOnce for ListItem {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let forced = crate::forced_colors_active(cx);
        let selected = self.selected;
        let disabled = self.disabled;
        let inner = if forced {
            // YARD supplies the forced-color hover, press, and selection styles.
            self.inner.selectable(false)
        } else {
            self.inner
        };
        let activate = self.on_click.filter(|_| !self.disabled);
        let on_click = activate.clone().map(|handler| {
            let id = self.id.clone();
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                let _group = tracing::debug_span!("list-item-click", id = %id).entered();
                handler(window, cx);
            }
        });
        if let Some(focus) = self.focus {
            let focus = roving_member(
                RovingKind::List,
                focus,
                on_click.is_some(),
                self.selected,
                activate,
            );
            let mut row = div()
                .id((self.id, "focusable"))
                .relative()
                .role(self.aria_role.unwrap_or(Role::ListItem))
                .aria_selected(self.selected)
                .track_focus(&focus)
                .child(if forced {
                    forced_list_row(
                        inner.render(window, cx).into_any_element(),
                        forced,
                        selected,
                        disabled,
                        cx,
                    )
                } else {
                    inner.into_any_element()
                });
            if let Some(label) = self.aria_label {
                row = row.aria_label(label);
            }
            if let Some(description) = self.aria_description {
                row = row.aria_description(description);
            }
            if let Some(handler) = on_click {
                row = row
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(move |event, window, cx| {
                        cx.stop_propagation();
                        handler(event, window, cx);
                    });
            }
            if focus.is_focused(window) && window.last_input_was_keyboard() {
                row = row.child(crate::button::focus_ring(cx));
            }
            crate::a11y_producer::produce(row, |_, _, _, _| Vec::new()).into_any_element()
        } else if let Some((state, position)) = self.listbox {
            // Keep Zed's row layout and handlers, with one semantic option on its root.
            let mut element = inner.render(window, cx).into_any_element();
            let root = element
                .downcast_mut::<Stateful<Div>>()
                .expect("Zed list row root");
            let mut row = std::mem::replace(root, div().id("list-option-root"))
                .role(Role::ListBoxOption)
                .aria_selected(selected);
            if let Some(label) = self.aria_label {
                row = row.aria_label(label);
            }
            if let Some(description) = self.aria_description {
                row = row.aria_description(description);
            }
            if let Some(handler) = on_click {
                row = row.on_click(handler);
            }
            *root = row;
            let mut element = forced_list_row(element, forced, selected, disabled, cx);
            let root = element
                .downcast_mut::<Stateful<Div>>()
                .expect("Zed list row root");
            let row = std::mem::replace(root, div().id("list-option-root"));
            crate::a11y_producer::produce(row, move |id, node, _, _| {
                node.set_position_in_set(position);
                state.0.borrow_mut().ids[position] = Some(id);
                Vec::new()
            })
            .into_any_element()
        } else {
            let mut row = forced_list_row(
                inner.render(window, cx).into_any_element(),
                forced,
                selected,
                disabled,
                cx,
            );
            let root = row
                .downcast_mut::<Stateful<Div>>()
                .expect("Zed list row root");
            let mut row = std::mem::replace(root, div().id("list-row-root"));
            // Keep the semantics and activation together on the recorded row,
            // rather than splitting them across Zed's inner item and its root.
            if let Some(role) = self.aria_role {
                row = row.role(role).aria_selected(selected);
            }
            if let Some(label) = self.aria_label {
                row = row.aria_label(label);
            }
            if let Some(description) = self.aria_description {
                row = row.aria_description(description);
            }
            if let Some(handler) = on_click {
                row = row.cursor_pointer().on_click(handler);
            }
            crate::a11y_producer::produce(row, |_, _, _, _| Vec::new()).into_any_element()
        }
    }
}

/// A header row for a [`List`].
#[derive(IntoElement)]
pub struct ListHeader {
    inner: ui::ListHeader,
}

impl ListHeader {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            inner: ui::ListHeader::new(label),
        }
    }

    pub fn start_slot(mut self, element: impl IntoElement) -> Self {
        self.inner = self.inner.start_slot(element);
        self
    }

    pub fn end_slot(mut self, element: impl IntoElement) -> Self {
        self.inner = self.inner.end_slot(element);
        self
    }

    pub fn inset(mut self, inset: bool) -> Self {
        self.inner = self.inner.inset(inset);
        self
    }
}

impl RenderOnce for ListHeader {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.inner
    }
}

/// A thin horizontal line between groups of items in a [`List`].
#[derive(IntoElement)]
pub struct ListSeparator;

impl RenderOnce for ListSeparator {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        ui::ListSeparator
    }
}

fn forced_list_row(
    mut element: AnyElement,
    forced: bool,
    selected: bool,
    disabled: bool,
    cx: &App,
) -> AnyElement {
    if !forced {
        return element;
    }
    // The pinned Zed list row renders this root; retain its handlers and accessibility.
    let target = element
        .downcast_mut::<gpui::Stateful<Div>>()
        .expect("Zed list row root");
    let mut row = std::mem::replace(target, div().id("forced-list-root"));
    if forced {
        let c = crate::palette(cx);
        let fg = gpui::Hsla::from(
            crate::colors::overlay_palette(cx).unwrap()[if disabled {
                6
            } else if selected {
                5
            } else {
                1
            }],
        );
        row = row
            .text_color(fg)
            .bg(if selected && !disabled {
                crate::colors::overlay_palette(cx).unwrap()[4].into()
            } else {
                c.background
            })
            .when(selected, |r| r.border_l_2().border_color(fg));
        if !disabled {
            row = row
                .group("forced-list")
                .group_hover("forced-list", |s| {
                    let style = s
                        .bg(if selected {
                            crate::colors::overlay_palette(cx).unwrap()[4].into()
                        } else {
                            c.background
                        })
                        .text_color(fg)
                        .border_1()
                        .border_color(fg);
                    if selected { style.border_l_2() } else { style }
                })
                .group_active("forced-list", |s| {
                    let palette = crate::colors::overlay_palette(cx).unwrap();
                    s.bg(palette[4])
                        .text_color(palette[5])
                        .border_b_2()
                        .border_color(palette[5])
                });
        }
    }
    *target = row;
    element
}

#[cfg(test)]
mod tests;
