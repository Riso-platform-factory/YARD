//! Wraps Zed's `ui` crate at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use crate::feedback::Spinner;
use crate::{
    Icon, IconId, IconName, IconSize, KeyHint, KeyHintStyle, TextColor, icon::resolved_svg,
};
use gpui::{
    A11ySubtreeBuilder, AnyView, App, Bounds, ClickEvent, Div, Element, ElementId, FocusHandle,
    GlobalElementId, InspectorElementId, InteractiveElement, IntoElement, LayoutId, ParentElement,
    Pixels, Rems, RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window,
    accesskit::{Action, ActionData, Node, Role},
    div,
    prelude::FluentBuilder,
    rems,
};
use std::{rc::Rc, sync::Arc};

use theme::ActiveTheme;
use ui::LabelCommon;
use ui::{
    ButtonCommon, Clickable, Disableable, FixedWidth, SelectableButton, Toggleable, VisibleOnHover,
};

pub(crate) type TooltipBuilder = Box<dyn Fn(&mut Window, &mut App) -> AnyView>;

#[derive(Default)]
pub(crate) struct FieldAccessibility {
    pub(crate) description: Option<SharedString>,
    pub(crate) invalid: bool,
}

impl FieldAccessibility {
    pub(crate) fn write(&self, node: &mut Node) {
        if let Some(description) = &self.description {
            node.set_description(description.to_string());
        }
        if self.invalid {
            node.set_invalid(gpui::accesskit::Invalid::True);
        }
    }
}

type ClickHandler = Rc<dyn Fn(&mut Window, &mut App)>;
type ClickEventHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonStyle {
    Filled,
    Tinted(TintColor),
    Outlined,
    #[default]
    Subtle,
    Transparent,
}

impl ButtonStyle {
    fn zed(self) -> ui::ButtonStyle {
        match self {
            Self::Filled => ui::ButtonStyle::Filled,
            Self::Tinted(tint) => ui::ButtonStyle::Tinted(tint.zed()),
            Self::Outlined => ui::ButtonStyle::Outlined,
            Self::Subtle => ui::ButtonStyle::Subtle,
            Self::Transparent => ui::ButtonStyle::Transparent,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TintColor {
    #[default]
    Accent,
    Error,
    Warning,
    Success,
}

impl TintColor {
    fn zed(self) -> ui::TintColor {
        match self {
            Self::Accent => ui::TintColor::Accent,
            Self::Error => ui::TintColor::Error,
            Self::Warning => ui::TintColor::Warning,
            Self::Success => ui::TintColor::Success,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonSize {
    Large,
    Medium,
    #[default]
    Default,
    Compact,
    None,
}

impl ButtonSize {
    pub fn rems(self) -> Rems {
        match self {
            Self::Large => rems(2.),
            Self::Medium => rems(1.75),
            Self::Default => rems(1.375),
            Self::Compact => rems(1.125),
            Self::None => rems(1.),
        }
    }

    fn zed(self) -> ui::ButtonSize {
        match self {
            Self::Large => ui::ButtonSize::Large,
            Self::Medium => ui::ButtonSize::Medium,
            Self::Default => ui::ButtonSize::Default,
            Self::Compact => ui::ButtonSize::Compact,
            Self::None => ui::ButtonSize::None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IconButtonShape {
    Square,
    #[default]
    Wide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElevationIndex {
    Background,
    Surface,
    ElevatedSurface,
    ModalSurface,
}

impl ElevationIndex {
    fn zed(self) -> ui::ElevationIndex {
        match self {
            Self::Background => ui::ElevationIndex::Background,
            Self::Surface => ui::ElevationIndex::Surface,
            Self::ElevatedSurface => ui::ElevationIndex::ElevatedSurface,
            Self::ModalSurface => ui::ElevationIndex::ModalSurface,
        }
    }
}

pub(crate) fn control_focus(id: &ElementId, window: &mut Window, cx: &mut App) -> FocusHandle {
    window
        .use_keyed_state(
            ElementId::NamedChild(Arc::new(id.clone()), "control-focus".into()),
            cx,
            |_, cx| cx.focus_handle(),
        )
        .read(cx)
        .clone()
}

#[doc(hidden)]
pub fn focus_ring(cx: &App) -> Div {
    let colors = crate::palette(cx);
    div()
        .absolute()
        .inset_0()
        .rounded_sm()
        .border_2()
        .border_color(colors.border_focused)
        .when(crate::forced_colors_active(cx), |ring| {
            ring.border_1().border_color(colors.text).child(
                div()
                    .absolute()
                    .inset(crate::Space::S2.rems(cx) / 2.)
                    .rounded_sm()
                    .border_1()
                    .border_color(colors.background),
            )
        })
}

pub(crate) fn with_focus_ring(
    element: impl IntoElement,
    focus: &FocusHandle,
    window: &Window,
    cx: &App,
) -> Div {
    div().relative().flex_none().child(element).when(
        focus.is_focused(window) && window.last_input_was_keyboard(),
        |element| element.child(focus_ring(cx)),
    )
}

/// A labelled button in Zed's styles and sizes.
#[derive(IntoElement)]
pub struct Button {
    inner: ui::ButtonLike,
    row_control_label: Option<SharedString>,
    field: FieldAccessibility,
    label: SharedString,
    start_icon: Option<IconId>,
    end_icon: Option<IconId>,
    id: ElementId,
    style: ButtonStyle,
    size: ButtonSize,
    layer: Option<ElevationIndex>,
    disabled: bool,
    truncate: bool,
    full_width: bool,
    loading: bool,
    click_handler: Option<ClickEventHandler>,
    key_hint: Option<Box<dyn gpui::Action>>,
    toggled: bool,
    focus: Option<FocusHandle>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        let id = id.into();
        let label = label.into();
        Self {
            inner: ui::ButtonLike::new(id.clone()).aria_label(label.clone()),
            field: FieldAccessibility::default(),
            row_control_label: Some(label.clone()),
            label,
            start_icon: None,
            end_icon: None,
            id,
            style: ButtonStyle::default(),
            size: ButtonSize::default(),
            layer: None,
            disabled: false,
            truncate: false,
            full_width: false,
            loading: false,
            click_handler: None,
            key_hint: None,
            toggled: false,
            focus: None,
        }
    }

    pub fn style(mut self, value: ButtonStyle) -> Self {
        self.style = value;
        self.inner = self.inner.style(value.zed());
        self
    }

    pub fn size(mut self, value: ButtonSize) -> Self {
        self.size = value;
        self.inner = self.inner.size(value.zed());
        self
    }

    pub fn layer(mut self, value: ElevationIndex) -> Self {
        self.layer = Some(value);
        self.inner = self.inner.layer(value.zed());
        self
    }

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        self.row_control_label = Some(label.clone());
        self.inner = self.inner.aria_label(label);
        self
    }

    pub fn aria_description(mut self, description: impl Into<SharedString>) -> Self {
        self.field.description = Some(description.into());
        self
    }

    pub fn field_accessibility(mut self, description: Option<SharedString>, invalid: bool) -> Self {
        self.field = FieldAccessibility {
            description,
            invalid,
        };
        self
    }

    pub fn aria_expanded(mut self, expanded: bool) -> Self {
        self.inner = self.inner.aria_expanded(expanded);
        self
    }

    pub fn disabled(mut self, value: bool) -> Self {
        self.disabled = value;
        self.inner = self.inner.disabled(value);
        self
    }

    pub(crate) fn is_disabled(&self) -> bool {
        self.disabled
    }

    pub fn toggle_state(mut self, value: bool) -> Self {
        self.toggled = value;
        self.inner = self.inner.toggle_state(value);
        self
    }

    pub fn selected_style(mut self, value: ButtonStyle) -> Self {
        self.inner = self.inner.selected_style(value.zed());
        self
    }

    /// Cut a long, dynamic label at the end with an ellipsis.
    pub fn truncate(mut self, value: bool) -> Self {
        self.truncate = value;
        self
    }

    /// Fill the width of a bounded column.
    pub fn full_width(mut self, value: bool) -> Self {
        self.full_width = value;
        self
    }

    /// Show a spinner and refuse activation while retaining focus and the tab stop.
    /// Use the label to describe the pending operation to assistive technology.
    pub fn loading(mut self, value: bool) -> Self {
        self.loading = value;
        self
    }

    pub fn start_icon(mut self, icon: impl Into<IconId>) -> Self {
        self.start_icon = Some(icon.into());
        self
    }

    pub fn end_icon(mut self, icon: impl Into<IconId>) -> Self {
        self.end_icon = Some(icon.into());
        self
    }

    /// Show the action's shortcut after the label when it has a binding.
    pub fn key_hint(mut self, action: &dyn gpui::Action) -> Self {
        self.key_hint = Some(action.boxed_clone());
        self
    }

    pub fn tooltip(mut self, tooltip: impl Fn(&mut Window, &mut App) -> AnyView + 'static) -> Self {
        self.inner = self.inner.tooltip(tooltip);
        self
    }

    /// The text displayed on the button.
    pub fn label(&self) -> SharedString {
        self.label.clone()
    }

    pub fn on_click(self, callback: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click_event(move |_, window, cx| callback(window, cx))
    }

    /// Replace the click handler with one that receives the triggering event.
    /// Accessibility clicks use a default event.
    pub fn on_click_event(
        mut self,
        callback: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.click_handler = Some(Rc::new(callback));
        self
    }

    // GPUI routes pointer, Enter and Space to on_click. Accessibility Click
    // must take the same path even if loading was set after on_click.
    fn activation(&self) -> impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + use<> {
        let handler = self.click_handler.clone();
        let id = self.id.clone();
        let loading = self.loading;
        let disabled = self.disabled;
        move |event, window, cx| {
            if loading {
                tracing::trace!(reason = "loading", "button action refused");
            } else if disabled {
                tracing::trace!(reason = "disabled", "button action refused");
            } else if let Some(handler) = &handler {
                let _group = tracing::debug_span!("button-click", id = %id).entered();
                handler(event, window, cx);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn a11y_click_for_test(&self, window: &mut Window, cx: &mut App) {
        self.activation()(&ClickEvent::default(), window, cx);
    }

    /// Uses a caller-owned handle for this control's keyboard focus.
    pub fn with_focus_handle(mut self, focus: FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }

    pub(crate) fn control_focus(&self, window: &mut Window, cx: &mut App) -> FocusHandle {
        self.focus
            .clone()
            .unwrap_or_else(|| control_focus(&self.id, window, cx))
    }

    pub(crate) fn render_control<E: IntoElement>(
        self,
        window: &mut Window,
        cx: &mut App,
        decorate: impl FnOnce(ButtonControl, &mut Window, &mut App) -> E,
    ) -> impl IntoElement {
        tracing::trace!(
            id = %self.id,
            style = ?self.style,
            size = ?self.size,
            layer = self.layer.map(tracing::field::debug),
            disabled = self.disabled,
            loading = self.loading,
            toggled = self.toggled,
            "rendering button",
        );
        let clickable = self.click_handler.is_some() || self.loading;
        let (focus, toolbar) = crate::toolbar::toolbar_control(
            self.control_focus(window, cx),
            clickable && !self.disabled,
            window,
            cx,
        );
        let label_color = match (self.disabled, self.toggled) {
            (true, _) => ui::Color::Disabled,
            (false, true) => ui::Color::Selected,
            (false, false) => ui::Color::Default,
        };
        let (hint, shortcut) = self
            .key_hint
            .as_deref()
            .and_then(|action| {
                // Match KeyHint's fallback before the focus handle appears in the dispatch tree.
                let binding = window
                    .highest_precedence_binding_for_action_in(action, &focus)
                    .or_else(|| window.highest_precedence_binding_for_action(action))
                    .filter(|binding| !binding.keystrokes().is_empty())?;
                let hint = KeyHint::for_action_in(action, &focus, cx)
                    .style(KeyHintStyle::Label)
                    .label_color(label_color)
                    .disabled(self.disabled);
                Some((hint, crate::menu::binding_shortcut_text(&binding, cx)))
            })
            .unzip();
        let row_control = crate::virtual_list::controls::register(
            &self.id,
            &focus,
            clickable && !self.disabled,
            true,
            window,
            || {
                let mut node =
                    row_button_node(self.row_control_label.as_ref(), self.disabled, &self.field);
                if let Some(keys) = &shortcut {
                    node.set_keyboard_shortcut(keys.clone());
                }
                (node, None)
            },
        );
        let icon_color = if self.disabled {
            TextColor::Disabled
        } else {
            TextColor::Default
        };
        let inner = if clickable {
            let click = self.activation();
            let a11y_click = click.clone();
            self.inner
                .on_click(click)
                .on_a11y_action(Action::Click, move |_, window, cx| {
                    a11y_click(&ClickEvent::default(), window, cx)
                })
        } else {
            self.inner
        };
        let spinner = self
            .loading
            .then(|| Spinner::new((self.id, "loading"), self.label.clone()).decorative());
        let content = labelled_content(
            self.label,
            label_color,
            self.start_icon.map(|id| Icon::new(id).color(icon_color)),
            self.end_icon.map(|id| Icon::new(id).color(icon_color)),
            self.truncate,
            spinner,
            cx,
        )
        .children(hint);
        let control = ButtonControl {
            field: self.field,
            inner: inner
                .when_some(shortcut, |button, keys| button.aria_keyshortcuts(keys))
                .when(self.full_width, |button| button.full_width())
                .track_focus(&focus)
                .child(content),
            disabled: self.disabled,
            style: self.style,
            selected: self.toggled,
        };
        toolbar.wrap(
            with_focus_ring(decorate(control, window, cx), &focus, window, cx)
                .when(self.full_width, |element| element.w_full())
                .when(self.truncate, |element| {
                    element.flex_initial().min_w_0().max_w_full()
                })
                .when_some(row_control, |element, wrap| wrap(element)),
        )
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.render_control(window, cx, |button, _, _| button)
    }
}

#[derive(IntoElement)]
pub(crate) struct ButtonControl {
    field: FieldAccessibility,
    inner: ui::ButtonLike,
    disabled: bool,
    style: ButtonStyle,
    selected: bool,
}

impl ButtonControl {
    pub(crate) fn aria_expanded(mut self, expanded: bool) -> Self {
        self.inner = self.inner.aria_expanded(expanded);
        self
    }

    pub(crate) fn on_a11y_action(
        mut self,
        action: Action,
        listener: impl FnMut(Option<&ActionData>, &mut Window, &mut App) + 'static,
    ) -> Self {
        if !self.disabled || action != Action::Click {
            self.inner = self.inner.on_a11y_action(action, listener);
        }
        self
    }
}

// TODO(accesskit-disabled-buttons-atspi): In accesskit_atspi_common 0.21.2,
// NodeWrapper::state (src/node.rs) now omits Enabled and Sensitive for disabled
// nodes. Keep the workaround until the Linux runner confirms disabled buttons
// are announced as disabled.
// https://github.com/Riso-platform-factory/YARD/issues/27
impl RenderOnce for ButtonControl {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = crate::forced_colors::active_palette(cx);
        let forced = palette.is_some();
        let forced_style = palette.map(|palette| {
            style_forced_button(self.style, self.disabled, self.selected, palette, cx)
        });
        let element = self
            .inner
            // Subtle is set on Zed's builder before render, so it survives a root mismatch.
            .when(forced, |button| {
                button
                    .style(ui::ButtonStyle::Subtle)
                    .selected_style(ui::ButtonStyle::Subtle)
            })
            .render(window, cx)
            .into_element();
        // Preserve the concrete element so callers and GPUI can read its accessibility metadata.
        crate::a11y_producer::produce(
            ButtonAccessibility {
                field: self.field,
                element,
                disabled: self.disabled,
                forced_style,
            },
            |_, _, _, _| Vec::new(),
        )
    }
}

// The pinned ButtonLike handles interaction but does not publish its disabled state.
struct ButtonAccessibility<E, F> {
    field: FieldAccessibility,
    element: E,
    disabled: bool,
    forced_style: Option<F>,
}

impl<E: Element, F: FnOnce(&mut gpui::Stateful<Div>) + 'static> Element
    for ButtonAccessibility<E, F>
{
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.element.id()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.element.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        // Zed's opaque render result borrows the App. Check with layout's fresh
        // borrow so the producer can still expose the concrete button's metadata.
        if let Some(apply_style) = self.forced_style.take()
            && let Some(root) = stateful_div_mut(&mut self.element, "button", cx)
        {
            apply_style(root);
        }
        self.element.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.element
            .prepaint(id, inspector_id, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.element
            .paint(id, inspector_id, bounds, layout, prepaint, window, cx);
    }

    fn a11y_role(&self) -> Option<Role> {
        self.element.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut Node) {
        self.element.write_a11y_info(node);
        self.field.write(node);
        if self.disabled {
            node.set_disabled();
            node.remove_action(Action::Click);
        }
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        self.element.a11y_synthetic_children(prepaint, builder);
    }
}

pub(crate) fn button_content(
    label: SharedString,
    color: ui::Color,
    start: Option<Icon>,
    end: Option<Icon>,
    cx: &App,
) -> Div {
    labelled_content(label, color, start, end, false, None, cx)
}

fn labelled_content(
    label: SharedString,
    color: ui::Color,
    start: Option<Icon>,
    end: Option<Icon>,
    truncate: bool,
    spinner: Option<Spinner>,
    cx: &App,
) -> Div {
    let label = if crate::forced_colors_active(cx) {
        crate::Label::new(label)
            .color(if color == ui::Color::Disabled {
                TextColor::Disabled
            } else {
                TextColor::Default
            })
            .when(truncate, |label| label.truncate())
            .into_any_element()
    } else {
        ui::Label::new(label)
            .color(color)
            .when(truncate, |label| label.single_line().truncate())
            .into_any_element()
    };
    let label = ui::h_flex()
        .when(truncate, |row| row.min_w_0().overflow_hidden())
        .justify_between()
        .child(label);
    let row = ui::h_flex()
        .when(truncate, |row| row.min_w_0().overflow_hidden())
        .gap(ui::DynamicSpacing::Base04.rems(cx));
    let row = match (spinner, start) {
        (Some(spinner), Some(_)) => row.child(spinner).child(label),
        // Without an icon slot, preserve the label's intrinsic width under the spinner.
        (Some(spinner), None) => row.child(
            ui::h_flex()
                .relative()
                .when(truncate, |slot| slot.min_w_0())
                .child(label.invisible())
                .child(
                    ui::h_flex()
                        .absolute()
                        .inset_0()
                        .justify_center()
                        .child(spinner),
                ),
        ),
        (None, start) => row.children(start).child(label),
    };
    row.children(end)
}

/// A compact icon button in Zed's styles and sizes.
#[derive(IntoElement)]
pub struct IconButton {
    inner: ui::ButtonLike,
    row_control_label: Option<SharedString>,
    field: FieldAccessibility,
    icon: IconId,
    icon_size: IconSize,
    icon_color: TextColor,
    shape: IconButtonShape,
    selected_style: Option<ButtonStyle>,
    parent_focus: bool,
    id: ElementId,
    focus: Option<FocusHandle>,
    style: ButtonStyle,
    size: ButtonSize,
    layer: Option<ElevationIndex>,
    disabled: bool,
    clickable: bool,
    click_handler: Option<ClickHandler>,
    toggled: bool,
}

impl IconButton {
    pub fn new(id: impl Into<ElementId>, icon: impl Into<IconId>) -> Self {
        let id = id.into();
        Self {
            inner: ui::ButtonLike::new(id.clone()),
            field: FieldAccessibility::default(),
            row_control_label: None,
            icon: icon.into(),
            icon_size: IconSize::default(),
            icon_color: TextColor::default(),
            shape: IconButtonShape::default(),
            selected_style: None,
            parent_focus: false,
            id,
            focus: None,
            style: ButtonStyle::default(),
            size: ButtonSize::default(),
            layer: None,
            disabled: false,
            clickable: false,
            click_handler: None,
            toggled: false,
        }
    }

    pub fn style(mut self, value: ButtonStyle) -> Self {
        self.style = value;
        self.inner = self.inner.style(value.zed());
        self
    }

    pub fn size(mut self, value: ButtonSize) -> Self {
        self.size = value;
        self.inner = self.inner.size(value.zed());
        self
    }

    pub fn layer(mut self, value: ElevationIndex) -> Self {
        self.layer = Some(value);
        self.inner = self.inner.layer(value.zed());
        self
    }

    pub fn disabled(mut self, value: bool) -> Self {
        self.disabled = value;
        self.inner = self.inner.disabled(value);
        self
    }

    pub fn toggle_state(mut self, value: bool) -> Self {
        self.toggled = value;
        self.inner = self.inner.toggle_state(value);
        self
    }

    pub fn selected_style(mut self, value: ButtonStyle) -> Self {
        self.selected_style = Some(value);
        self.inner = self.inner.selected_style(value.zed());
        self
    }

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        self.row_control_label = Some(label.clone());
        self.inner = self.inner.aria_label(label);
        self
    }

    pub fn aria_description(mut self, description: impl Into<SharedString>) -> Self {
        self.field.description = Some(description.into());
        self
    }

    pub fn field_accessibility(mut self, description: Option<SharedString>, invalid: bool) -> Self {
        self.field = FieldAccessibility {
            description,
            invalid,
        };
        self
    }

    pub fn aria_expanded(mut self, expanded: bool) -> Self {
        self.inner = self.inner.aria_expanded(expanded);
        self
    }

    pub fn icon_size(mut self, value: IconSize) -> Self {
        self.icon_size = value;
        self
    }

    pub fn icon_color(mut self, value: TextColor) -> Self {
        self.icon_color = value;
        self
    }

    pub fn shape(mut self, value: IconButtonShape) -> Self {
        self.shape = value;
        self
    }

    /// Uses a caller-owned handle for this control's keyboard focus.
    pub fn with_focus_handle(mut self, focus: FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }

    pub fn tooltip(mut self, tooltip: impl Fn(&mut Window, &mut App) -> AnyView + 'static) -> Self {
        self.inner = self.inner.tooltip(tooltip);
        self
    }

    pub fn on_click(mut self, callback: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.clickable = true;
        let callback = Rc::new(callback);
        self.click_handler = Some(callback.clone());
        let id = self.id.clone();
        self.inner = self.inner.on_click(move |_, window, cx| {
            let _group = tracing::debug_span!("button-click", id = %id).entered();
            callback(window, cx)
        });
        self
    }

    pub(crate) fn with_parent_focus(mut self) -> Self {
        self.parent_focus = true;
        self
    }

    pub(crate) fn visible_on_hover(mut self) -> Self {
        self.inner = self.inner.visible_on_hover("");
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        tracing::trace!(
            id = %self.id,
            style = ?self.style,
            size = ?self.size,
            layer = self.layer.map(tracing::field::debug),
            disabled = self.disabled,
            toggled = self.toggled,
            "rendering icon button",
        );
        let color = match (self.disabled, self.toggled) {
            (true, _) => TextColor::Disabled.hsla(cx),
            (false, true) => self
                .selected_style
                .map(|style| ui::Color::from(style.zed()))
                .unwrap_or(ui::Color::Selected)
                .color(cx),
            (false, false) => self.icon_color.hsla(cx),
        };
        let size = self.icon_size.rems().to_pixels(window.rem_size());
        let bytes = self.icon.bytes(cx);
        let row_label = self.row_control_label.clone();
        let row_id = self.id.clone();
        let button = a11y_click(
            self.inner,
            self.click_handler,
            self.disabled,
            self.id.clone(),
        )
        .when(self.shape == IconButtonShape::Square, |button| {
            let square = self.icon_size.zed().square(window, cx);
            button.width(square).height(square.into())
        })
        .child(resolved_svg(
            self.icon.clone(),
            bytes,
            size,
            color,
            None,
            std::convert::identity,
        ));
        if self.parent_focus {
            return ButtonControl {
                field: self.field,
                inner: button,
                disabled: self.disabled,
                style: self.style,
                selected: self.toggled,
            }
            .render(window, cx)
            .into_any_element();
        }
        let (focus, toolbar) = crate::toolbar::toolbar_control(
            self.focus
                .unwrap_or_else(|| control_focus(&self.id, window, cx)),
            self.clickable && !self.disabled,
            window,
            cx,
        );
        let row_control = crate::virtual_list::controls::register(
            &row_id,
            &focus,
            self.clickable && !self.disabled,
            true,
            window,
            || {
                (
                    row_button_node(row_label.as_ref(), self.disabled, &self.field),
                    None,
                )
            },
        );
        let button = ButtonControl {
            field: self.field,
            inner: button.track_focus(&focus),
            disabled: self.disabled,
            style: self.style,
            selected: self.toggled,
        }
        .render(window, cx)
        .into_any_element();
        let button = with_focus_ring(button, &focus, window, cx).debug_selector(|| {
            let id = self.icon.as_str();
            match IconName::from_id(id) {
                Some(name) => format!("ICON-{name:?}"),
                None => format!("ICON-{id}"),
            }
        });
        toolbar
            .wrap(button.when_some(row_control, |element, wrap| wrap(element)))
            .into_any_element()
    }
}

mod zed_root;
pub(crate) use zed_root::{stateful_div_any_mut, stateful_div_mut};

pub(crate) fn style_forced_button(
    style: ButtonStyle,
    disabled: bool,
    selected: bool,
    palette: crate::forced_colors::SystemPalette,
    cx: &App,
) -> impl FnOnce(&mut gpui::Stateful<Div>) + use<> {
    let theme = cx.theme().clone();
    move |target| {
        let mut button = std::mem::replace(target, div().id("forced-button-root"));
        let c = theme.colors();
        let filled = matches!(
            style,
            ButtonStyle::Filled | ButtonStyle::Outlined | ButtonStyle::Tinted(_)
        );
        let highlight_text = gpui::Hsla::from(palette.highlight_text);
        let fg = if disabled {
            c.text_disabled
        } else if selected {
            highlight_text
        } else if filled {
            palette.button_text.into()
        } else {
            c.text
        };
        button = button.text_color(fg).bg(if selected && !disabled {
            c.element_selected
        } else if filled {
            c.element_background
        } else {
            c.background
        });
        if filled || disabled {
            button = button.border_1().border_color(fg);
        }
        if selected {
            button = button.border_l_2().border_color(fg);
        }
        if !disabled {
            button = button
                .focus_visible(|s| s.bg(c.element_hover).text_color(highlight_text))
                .group_hover("", move |s| {
                    let style = s
                        .visible()
                        .bg(c.element_hover)
                        .text_color(highlight_text)
                        .border_1()
                        .border_color(highlight_text);
                    if selected { style.border_l_2() } else { style }
                })
                .group_active("", move |s| {
                    s.bg(c.element_active)
                        .text_color(highlight_text)
                        .border_b_2()
                        .border_color(highlight_text)
                });
        }
        *target = button;
    }
}

fn a11y_click(
    button: ui::ButtonLike,
    handler: Option<ClickHandler>,
    disabled: bool,
    id: ElementId,
) -> ui::ButtonLike {
    let Some(handler) = handler else {
        return button;
    };
    button.on_a11y_action(Action::Click, move |_, window, cx| {
        if disabled {
            tracing::trace!(reason = "disabled", "button action refused");
            return;
        }
        let _group = tracing::debug_span!("button-click", id = %id).entered();
        handler(window, cx);
    })
}

#[cfg(test)]
mod tests;

fn row_button_node(
    label: Option<&SharedString>,
    disabled: bool,
    field: &FieldAccessibility,
) -> Node {
    let mut node = Node::new(Role::Button);
    field.write(&mut node);
    if let Some(label) = label {
        node.set_label(label.to_string());
    }
    if disabled {
        node.set_disabled();
    }
    node
}
