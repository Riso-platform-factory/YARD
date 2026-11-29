//! Wraps Zed's `ui` crate at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use crate::{IconName, IconSize, TextColor};
use gpui::{
    AnyView, App, Div, ElementId, FocusHandle, IntoElement, ParentElement, Rems, RenderOnce,
    SharedString, Styled, Window, div, prelude::FluentBuilder, rems,
};
use std::sync::Arc;
use ui::{ButtonCommon, Clickable, Disableable, SelectableButton, Toggleable};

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

impl IconButtonShape {
    fn zed(self) -> ui::IconButtonShape {
        match self {
            Self::Square => ui::IconButtonShape::Square,
            Self::Wide => ui::IconButtonShape::Wide,
        }
    }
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

fn zed_icon_name(value: IconName) -> ui::IconName {
    match value {
        IconName::Check => ui::IconName::Check,
        IconName::ChevronDown => ui::IconName::ChevronDown,
        IconName::ChevronRight => ui::IconName::ChevronRight,
        IconName::Close => ui::IconName::Close,
        IconName::GenericClose => ui::IconName::GenericClose,
        IconName::GenericMaximize => ui::IconName::GenericMaximize,
        IconName::GenericMinimize => ui::IconName::GenericMinimize,
        IconName::GenericRestore => ui::IconName::GenericRestore,
        IconName::Info => ui::IconName::Info,
        IconName::Plus => ui::IconName::Plus,
        IconName::Warning => ui::IconName::Warning,
        IconName::XCircle => ui::IconName::XCircle,
    }
}

fn zed_icon_size(value: IconSize) -> ui::IconSize {
    match value {
        IconSize::Indicator => ui::IconSize::Indicator,
        IconSize::XSmall => ui::IconSize::XSmall,
        IconSize::Small => ui::IconSize::Small,
        IconSize::Medium => ui::IconSize::Medium,
        IconSize::XLarge => ui::IconSize::XLarge,
    }
}

fn zed_color(value: TextColor) -> ui::Color {
    match value {
        TextColor::Default => ui::Color::Default,
        TextColor::Muted => ui::Color::Muted,
        TextColor::Accent => ui::Color::Accent,
        TextColor::Disabled => ui::Color::Disabled,
        TextColor::Placeholder => ui::Color::Placeholder,
        TextColor::Error => ui::Color::Error,
        TextColor::Warning => ui::Color::Warning,
        TextColor::Success => ui::Color::Success,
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

pub(crate) fn focus_ring(cx: &App) -> Div {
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
    inner: ui::Button,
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
        Self {
            inner: ui::Button::new(id.clone(), label),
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

    pub fn toggle_state(mut self, value: bool) -> Self {
        self.toggled = value;
        self.inner = self.inner.toggle_state(value);
        self
    }

    pub fn selected_style(mut self, value: ButtonStyle) -> Self {
        self.inner = self.inner.selected_style(value.zed());
        self
    }

    pub fn start_icon(mut self, icon: IconName) -> Self {
        self.inner = self.inner.start_icon(ui::Icon::new(zed_icon_name(icon)));
        self
    }

    pub fn end_icon(mut self, icon: IconName) -> Self {
        self.inner = self.inner.end_icon(ui::Icon::new(zed_icon_name(icon)));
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
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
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
            control_focus(&self.id, window, cx),
            self.clickable && !self.disabled,
            window,
            cx,
        );
        toolbar.wrap(with_focus_ring(
            self.inner.track_focus(&focus),
            &focus,
            window,
            cx,
        ))
    }
}

/// A compact icon button in Zed's styles and sizes.
#[derive(IntoElement)]
pub struct IconButton {
    inner: ui::IconButton,
    aria_description: Option<SharedString>,
    id: ElementId,
    style: ButtonStyle,
    size: ButtonSize,
    layer: Option<ElevationIndex>,
    disabled: bool,
    clickable: bool,
    toggled: bool,
}

impl IconButton {
    pub fn new(id: impl Into<ElementId>, icon: IconName) -> Self {
        let id = id.into();
        Self {
            inner: ui::IconButton::new(id.clone(), zed_icon_name(icon)),
            aria_description: None,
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
        self.inner = self.inner.selected_style(value.zed());
        self
    }

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.inner = self.inner.aria_label(label);
        self
    }

    pub fn aria_description(mut self, description: impl Into<SharedString>) -> Self {
        self.aria_description = Some(description.into());
        self
    }

    pub fn aria_expanded(mut self, expanded: bool) -> Self {
        self.inner = self.inner.aria_expanded(expanded);
        self
    }

    pub fn icon_size(mut self, value: IconSize) -> Self {
        self.inner = self.inner.icon_size(zed_icon_size(value));
        self
    }

    pub fn icon_color(mut self, value: TextColor) -> Self {
        self.inner = self.inner.icon_color(zed_color(value));
        self
    }

    pub fn shape(mut self, value: IconButtonShape) -> Self {
        self.inner = self.inner.shape(value.zed());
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
        let (focus, toolbar) = crate::toolbar::toolbar_control(
            control_focus(&self.id, window, cx),
            self.clickable && !self.disabled,
            window,
            cx,
        );
        let button = self.inner.track_focus(&focus).render(window, cx);
        let button = match self.aria_description {
            Some(description) => button.aria_description(description),
            None => button,
        };
        toolbar.wrap(with_focus_ring(button, &focus, window, cx))
    }
}

#[cfg(test)]
mod tests;
