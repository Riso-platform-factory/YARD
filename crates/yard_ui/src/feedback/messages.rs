use super::{Semantics, part};
use crate::{
    Button, ButtonStyle, CardScroll, Headline, HeadlineSize, Icon, IconButton, IconId, IconName,
    IconSize, Label, LabelSize, Space, Tooltip,
};
use gpui::{
    App, ElementId, Hsla, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    Styled, Window,
    accesskit::{Live, Role},
    div,
    prelude::FluentBuilder,
};
use std::sync::Arc;
use theme::ActiveTheme;

/// The status conveyed by a callout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Info,
    Success,
    Warning,
    Error,
}

impl Severity {
    fn appearance(self, cx: &App) -> (IconName, Hsla, Hsla, Hsla) {
        let status = cx.theme().status();
        match self {
            Self::Info => (
                IconName::Info,
                status.info,
                status.info_background,
                status.info_border,
            ),
            Self::Success => (
                IconName::Check,
                status.success,
                status.success_background,
                status.success_border,
            ),
            Self::Warning => (
                IconName::Warning,
                status.warning,
                status.warning_background,
                status.warning_border,
            ),
            Self::Error => (
                IconName::XCircle,
                status.error,
                status.error_background,
                status.error_border,
            ),
        }
    }
}

type Dismiss = Box<dyn Fn(&mut Window, &mut App)>;

/// A persistent inline status message with optional action and dismissal.
#[derive(IntoElement)]
pub struct Callout {
    id: ElementId,
    severity: Severity,
    title: SharedString,
    body: Option<SharedString>,
    action: Option<Button>,
    action_selector: Option<&'static str>,
    dismiss: Option<Dismiss>,
    live: Option<Live>,
}

impl Callout {
    pub fn new(
        id: impl Into<ElementId>,
        severity: Severity,
        title: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            severity,
            title: title.into(),
            body: None,
            action: None,
            action_selector: None,
            dismiss: None,
            live: None,
        }
    }

    pub fn body(mut self, body: impl Into<SharedString>) -> Self {
        self.body = Some(body.into());
        self
    }

    pub fn action(mut self, action: Button) -> Self {
        self.action = Some(action);
        self
    }

    pub fn debug_action_selector(mut self, selector: &'static str) -> Self {
        self.action_selector = Some(selector);
        self
    }

    /// The caller removes the message when ready.
    pub fn on_dismiss(mut self, dismiss: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.dismiss = Some(Box::new(dismiss));
        self
    }

    pub fn announce_politely(mut self) -> Self {
        self.live = Some(Live::Polite);
        self
    }

    pub fn announce_urgently(mut self) -> Self {
        self.live = Some(Live::Assertive);
        self
    }

    #[cfg(any(debug_assertions, feature = "test-support"))]
    #[doc(hidden)]
    pub fn debug_paint(
        id: impl Into<ElementId>,
        window: &Window,
        cx: &App,
    ) -> Option<super::debug::CalloutPaint> {
        super::debug::callout_paint(&id.into(), window, cx)
    }
}

impl RenderOnce for Callout {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (icon, icon_color, background, border) = self.severity.appearance(cx);
        let icon_id = IconId::from(icon);
        let spacing = Space::S8.rems(cx);
        let mut semantics = Semantics::new(Role::Group, self.title.clone());
        semantics.description = self.body.clone();
        semantics.live = self.live;
        let dismiss_id = ElementId::NamedChild(Arc::new(self.id.clone()), "dismiss".into());
        let dismiss_label = self
            .dismiss
            .as_ref()
            .map(|_| yard_i18n::t(cx, "yard_ui.dismiss"));
        #[cfg(any(debug_assertions, feature = "test-support"))]
        let (action, action_control) = self.action.map(super::debug::button).unzip();
        #[cfg(not(any(debug_assertions, feature = "test-support")))]
        let action = self.action;
        let content = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(Space::S4.rems(cx))
            .child(Label::new(self.title))
            .children(
                self.body
                    .map(|body| part(&self.id, "body").child(Label::caption(body))),
            );
        let header = div()
            .w_full()
            .flex()
            .items_start()
            .gap(spacing)
            .child(
                Icon::new(icon_id.clone())
                    .size(IconSize::XSmall)
                    .tint(icon_color),
            )
            .child(content);
        let action = action.map(|button| {
            part(&self.id, "action")
                .when_some(self.action_selector, |part, selector| {
                    part.debug_selector(|| selector.into())
                })
                .child(CardScroll::focus_target(button))
        });
        let dismiss = self.dismiss.zip(dismiss_label).map(|(dismiss, label)| {
            let button = IconButton::new(dismiss_id.clone(), IconName::Close)
                .style(ButtonStyle::Transparent)
                .aria_label(label.clone())
                .tooltip(Tooltip::text(label.clone()))
                .on_click(dismiss);
            #[cfg(any(debug_assertions, feature = "test-support"))]
            let button = super::debug::dismiss(button, dismiss_id, label);
            button
        });
        #[cfg(any(debug_assertions, feature = "test-support"))]
        let (dismiss, dismiss_control) = dismiss.unzip();
        let dismiss =
            dismiss.map(|button| part(&self.id, "dismiss").child(CardScroll::focus_target(button)));
        let mut surface = part(&self.id, "surface")
            .id(self.id.clone())
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .gap(spacing)
            .p(spacing)
            .rounded_md()
            .border_t_1()
            .border_color(border)
            .bg(background)
            .when(crate::forced_colors_active(cx), |surface| {
                surface.text_color(crate::palette(cx).text)
            })
            .child(header);
        if action.is_some() || dismiss.is_some() {
            surface = surface.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(spacing)
                    .children(action)
                    .children(dismiss),
            );
        }
        #[cfg(any(debug_assertions, feature = "test-support"))]
        let surface = surface.child(super::debug::record(
            Some(semantics.clone()),
            None,
            Some(super::debug::Paint::Callout(
                self.id,
                super::debug::CalloutPaint {
                    icon_id,
                    icon_color,
                    background,
                    border,
                },
            )),
            action_control.into_iter().chain(dismiss_control),
        ));
        semantics.attach(surface)
    }
}

/// A compact count with the full amount available to assistive technology.
#[derive(IntoElement)]
pub struct Badge {
    id: ElementId,
    count: usize,
    label: SharedString,
}

impl Badge {
    /// Pass the localized label appropriate for the full count.
    pub fn count(id: impl Into<ElementId>, count: usize, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            count,
            label: label.into(),
        }
    }
}

impl RenderOnce for Badge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let count = self.count.to_string();
        let name = yard_i18n::t_with(
            cx,
            "yard_ui.badge_count",
            &[("count", &count), ("label", &self.label)],
        );
        let semantics = Semantics::new(Role::Label, name);
        let visible: SharedString = if self.count > 99 {
            "99+".into()
        } else {
            count.into()
        };
        let theme = cx.theme();
        let badge = div()
            .id(self.id.clone())
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .min_h(Space::S16.rems(cx))
            .min_w(Space::S16.rems(cx))
            .px(Space::S4.rems(cx))
            .rounded_full()
            .border_1()
            .border_color(theme.colors().border_variant)
            .bg(theme.status().error_background)
            .when(crate::forced_colors_active(cx), |badge| {
                badge.text_color(crate::palette(cx).text)
            })
            .child(
                part(&self.id, "count").child(Label::new(visible.clone()).size(LabelSize::XSmall)),
            );
        #[cfg(any(debug_assertions, feature = "test-support"))]
        let badge = badge.child(super::debug::record(
            Some(semantics.clone()),
            Some((format!("{}/count", self.id), visible)),
            None,
            [],
        ));
        semantics.attach(badge)
    }
}

/// Centered, width-bounded content for an empty pane.
#[derive(IntoElement)]
pub struct EmptyState {
    id: ElementId,
    title: SharedString,
    icon: Option<IconId>,
    body: Option<SharedString>,
    button: Option<Button>,
}

impl EmptyState {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            icon: None,
            body: None,
            button: None,
        }
    }

    pub fn icon(mut self, icon: impl Into<IconId>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn body(mut self, body: impl Into<SharedString>) -> Self {
        self.body = Some(body.into());
        self
    }

    pub fn button(mut self, button: Button) -> Self {
        self.button = Some(button);
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut semantics = Semantics::new(Role::Group, self.title.clone());
        semantics.description = self.body.clone();
        #[cfg(any(debug_assertions, feature = "test-support"))]
        let (button, button_control) = self.button.map(super::debug::button).unzip();
        #[cfg(not(any(debug_assertions, feature = "test-support")))]
        let button = self.button;

        let content = part(&self.id, "content")
            .w_full()
            .max_w(Space::S40.rems(cx) * 8.)
            .flex()
            .flex_col()
            .items_center()
            .text_center()
            .gap(Space::S8.rems(cx))
            .children(self.icon.map(|id| {
                part(&self.id, "icon").child(Icon::new(id).tint(cx.theme().colors().icon_muted))
            }))
            .child(
                Headline::new(self.title)
                    .id(self.id.clone())
                    .size(HeadlineSize::Small),
            )
            .children(self.body.map(|body| {
                part(&self.id, "body")
                    .w_full()
                    .child(Label::new(body).color(crate::TextColor::Muted))
            }))
            .children(
                button
                    .map(|button| part(&self.id, "button").child(CardScroll::focus_target(button))),
            );
        let empty = div()
            .id(self.id)
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(Space::S16.rems(cx))
            .child(content);
        #[cfg(any(debug_assertions, feature = "test-support"))]
        let empty = empty.child(super::debug::record(
            Some(semantics.clone()),
            None,
            None,
            button_control,
        ));
        semantics.attach(empty)
    }
}
