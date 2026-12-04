//! Wraps Zed's `ui` crate at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use crate::{Icon, IconId, IconName, IconSize, TextColor, icon::resolved_svg};
use gpui::{
    AnyView, App, Div, ElementId, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    Rems, RenderOnce, SharedString, Styled, Window, div, prelude::FluentBuilder, rems,
};
use std::sync::Arc;
use ui::{
    ButtonCommon, Clickable, Disableable, FixedWidth, LabelCommon, SelectableButton, Toggleable,
    VisibleOnHover,
};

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
    div()
        .absolute()
        .inset_0()
        .rounded_sm()
        .border_2()
        .border_color(crate::palette(cx).border_focused)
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
    label: SharedString,
    start_icon: Option<IconId>,
    end_icon: Option<IconId>,
    id: ElementId,
    style: ButtonStyle,
    size: ButtonSize,
    layer: Option<ElevationIndex>,
    disabled: bool,
    clickable: bool,
    toggled: bool,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        let id = id.into();
        let label = label.into();
        Self {
            inner: ui::ButtonLike::new(id.clone()).aria_label(label.clone()),
            label,
            start_icon: None,
            end_icon: None,
            id,
            style: ButtonStyle::default(),
            size: ButtonSize::default(),
            layer: None,
            disabled: false,
            clickable: false,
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

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.inner = self.inner.aria_label(label);
        self
    }

    pub fn aria_description(mut self, description: impl Into<SharedString>) -> Self {
        self.inner = self.inner.aria_description(description);
        self
    }

    pub fn aria_expanded(mut self, expanded: bool) -> Self {
        self.inner = self.inner.aria_expanded(expanded);
        self
    }

    // TODO(accessibility): Expose disabled buttons as disabled. Update GPUI once it provides aria_disabled.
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

    pub fn start_icon(mut self, icon: impl Into<IconId>) -> Self {
        self.start_icon = Some(icon.into());
        self
    }

    pub fn end_icon(mut self, icon: impl Into<IconId>) -> Self {
        self.end_icon = Some(icon.into());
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

    pub fn on_click(mut self, callback: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.clickable = true;
        let id = self.id.clone();
        self.inner = self.inner.on_click(move |_, window, cx| {
            let _group = tracing::debug_span!("button-click", id = %id).entered();
            callback(window, cx)
        });
        self
    }

    pub(crate) fn control_focus(&self, window: &mut Window, cx: &mut App) -> FocusHandle {
        control_focus(&self.id, window, cx)
    }

    pub(crate) fn render_control<E: IntoElement>(
        self,
        window: &mut Window,
        cx: &mut App,
        decorate: impl FnOnce(ui::ButtonLike, &mut Window, &mut App) -> E,
    ) -> impl IntoElement {
        tracing::trace!(
            id = %self.id,
            style = ?self.style,
            size = ?self.size,
            layer = self.layer.map(tracing::field::debug),
            disabled = self.disabled,
            toggled = self.toggled,
            "rendering button",
        );
        let (focus, toolbar) = crate::toolbar::toolbar_control(
            self.control_focus(window, cx),
            self.clickable && !self.disabled,
            window,
            cx,
        );
        let label_color = match (self.disabled, self.toggled) {
            (true, _) => ui::Color::Disabled,
            (false, true) => ui::Color::Selected,
            (false, false) => ui::Color::Default,
        };
        let icon_color = if self.disabled {
            TextColor::Disabled
        } else {
            TextColor::Default
        };
        let content = button_content(
            self.label,
            label_color,
            self.start_icon.map(|id| Icon::new(id).color(icon_color)),
            self.end_icon.map(|id| Icon::new(id).color(icon_color)),
            cx,
        );
        toolbar.wrap(with_focus_ring(
            decorate(self.inner.track_focus(&focus).child(content), window, cx),
            &focus,
            window,
            cx,
        ))
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.render_control(window, cx, |button, _, _| button)
    }
}

pub(crate) fn button_content(
    label: SharedString,
    color: ui::Color,
    start: Option<Icon>,
    end: Option<Icon>,
    cx: &App,
) -> Div {
    ui::h_flex()
        .gap(ui::DynamicSpacing::Base04.rems(cx))
        .children(start)
        .child(
            ui::h_flex()
                .justify_between()
                .child(ui::Label::new(label).color(color)),
        )
        .children(end)
}

/// A compact icon button in Zed's styles and sizes.
#[derive(IntoElement)]
pub struct IconButton {
    inner: ui::ButtonLike,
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
    toggled: bool,
}

impl IconButton {
    pub fn new(id: impl Into<ElementId>, icon: impl Into<IconId>) -> Self {
        let id = id.into();
        Self {
            inner: ui::ButtonLike::new(id.clone()),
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
        self.inner = self.inner.aria_label(label);
        self
    }

    pub fn aria_description(mut self, description: impl Into<SharedString>) -> Self {
        self.inner = self.inner.aria_description(description);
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

    pub(crate) fn with_focus_handle(mut self, focus: FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }

    pub fn tooltip(mut self, tooltip: impl Fn(&mut Window, &mut App) -> AnyView + 'static) -> Self {
        self.inner = self.inner.tooltip(tooltip);
        self
    }

    pub fn on_click(mut self, callback: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.clickable = true;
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
        let button = self
            .inner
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
            return button.into_any_element();
        }
        let (focus, toolbar) = crate::toolbar::toolbar_control(
            self.focus
                .unwrap_or_else(|| control_focus(&self.id, window, cx)),
            self.clickable && !self.disabled,
            window,
            cx,
        );
        let button = with_focus_ring(button.track_focus(&focus), &focus, window, cx)
            .debug_selector(|| {
                let id = self.icon.as_str();
                match IconName::ALL.iter().find(|name| name.id() == id) {
                    Some(name) => format!("ICON-{name:?}"),
                    None => format!("ICON-{id}"),
                }
            });
        toolbar.wrap(button).into_any_element()
    }
}

#[cfg(test)]
mod tests;
