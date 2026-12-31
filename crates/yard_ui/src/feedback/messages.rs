use super::{Semantics, part};
use crate::{
    Button, ButtonStyle, CardScroll, Headline, HeadlineSize, Icon, IconButton, IconButtonShape,
    IconId, IconName, IconSize, Label, LabelSize, Space, TextColor, Tooltip,
};
use gpui::{
    App, ClipboardItem, Div, ElementId, FocusHandle, Hsla, InteractiveElement, IntoElement,
    ParentElement, RenderOnce, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement,
    Styled, Task, Window,
    accesskit::{Live, Role},
    div,
    prelude::FluentBuilder,
};
use std::{sync::Arc, time::Duration};
use theme::ActiveTheme;

/// Copies the full message and briefly shows a check mark.
pub fn copy_message_button(
    id: ElementId,
    text: SharedString,
    focus: FocusHandle,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let reset = window.use_keyed_state((id.clone(), "copied"), cx, |_, _| None::<Task<()>>);
    let icon = if reset.read(cx).is_some() {
        IconName::Check
    } else {
        IconName::Copy
    };
    let label = yard_i18n::t(cx, "yard_ui.copy_message");
    let copy = move |_: &mut Window, cx: &mut App| {
        cx.stop_propagation();
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
        reset.update(cx, |reset, cx| {
            let deadline = cx.background_executor().timer(Duration::from_secs(2));
            *reset = Some(cx.spawn(async move |state, cx| {
                deadline.await;
                // The message may have left the window.
                state
                    .update(cx, |reset, cx| {
                        *reset = None;
                        cx.notify();
                    })
                    .ok();
            }));
            cx.notify();
        });
    };
    let button = IconButton::new(id, icon)
        .aria_label(label.clone())
        .tooltip(Tooltip::text(label))
        .with_focus_handle(focus.clone())
        .shape(IconButtonShape::Square)
        .icon_size(IconSize::Small)
        .icon_color(TextColor::Muted)
        .on_click(copy.clone());
    // Capture before GPUI arms a key-up click and the toast handles activation.
    div()
        .capture_key_down(move |event, window, cx| {
            if focus.is_focused(window)
                && !event.keystroke.modifiers.modified()
                && matches!(event.keystroke.key.as_str(), "enter" | "space")
            {
                window.prevent_default();
                cx.stop_propagation();
                if !event.is_held {
                    copy(window, cx);
                }
            }
        })
        .child(button)
}

/// Caps a caption at the given line count and lets its parent scroll at either end.
pub fn scrollable_message(
    id: ElementId,
    body: Div,
    lines: usize,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let line_height = window.pixel_snap(
        window
            .text_style()
            .line_height
            .to_pixels(LabelSize::Small.rems().into(), window.rem_size()),
    );
    let scroll = window
        .use_keyed_state((id.clone(), "body-scroll"), cx, |_, _| ScrollHandle::new())
        .read(cx)
        .clone();
    let view = window.current_view();
    body.id(id)
        .max_h(line_height * lines.max(1))
        .overflow_hidden()
        .track_scroll(&scroll)
        .on_scroll(move |event, window, cx| {
            if crate::scroll::scroll_wheel_step(event, window, None, Some(&scroll)).is_some() {
                cx.notify(view);
                cx.stop_propagation();
            }
        })
}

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
    body_max_lines: Option<usize>,
    copyable: bool,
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
            body_max_lines: None,
            copyable: false,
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

    /// Limits the body viewport to this many lines, scrolling any excess.
    /// A limit of zero behaves like one line.
    pub fn body_max_lines(mut self, lines: usize) -> Self {
        self.body_max_lines = Some(lines);
        self
    }

    /// Adds a button to copy the title and full body.
    pub fn copyable(mut self) -> Self {
        self.copyable = true;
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
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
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
        let copy = self.copyable.then(|| {
            let text = match &self.body {
                Some(body) => format!("{}\n{body}", self.title).into(),
                None => self.title.clone(),
            };
            let id = ElementId::from((self.id.clone(), "copy"));
            let focus = crate::button::control_focus(&id, window, cx);
            part(&self.id, "copy").child(CardScroll::focus_target(copy_message_button(
                id, text, focus, window, cx,
            )))
        });
        let content = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(Space::S4.rems(cx))
            .child(Label::new(self.title))
            .children(self.body.map(|body| {
                let body = part(&self.id, "body").child(Label::caption(body));
                let Some(lines) = self.body_max_lines else {
                    return body.into_any_element();
                };
                scrollable_message((self.id.clone(), "body").into(), body, lines, window, cx)
                    .into_any_element()
            }));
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
        if action.is_some() || copy.is_some() || dismiss.is_some() {
            surface = surface.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(spacing)
                    .children(action)
                    .children(copy)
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
