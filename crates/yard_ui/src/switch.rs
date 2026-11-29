//! Adapts Zed's switch at revision ddb90e5, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use gpui::{
    App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, Role, SharedString,
    StatefulInteractiveElement, Styled, Toggled, Window, div, prelude::FluentBuilder, px,
};
use theme::ActiveTheme;
use ui::DynamicSpacing;

type OnToggle = Box<dyn Fn(bool, &mut Window, &mut App)>;

/// A named on/off switch. The caller supplies its current state.
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    label: SharedString,
    on: bool,
    disabled: bool,
    on_toggle: Option<OnToggle>,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            on,
            disabled: false,
            on_toggle: None,
        }
    }

    pub fn disabled(mut self, value: bool) -> Self {
        self.disabled = value;
        self
    }

    pub fn on_toggle(mut self, callback: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Box::new(callback));
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        tracing::trace!(id = %self.id, "rendering switch");
        let enabled = self.on_toggle.is_some() && !self.disabled;
        let (focus, toolbar) = crate::toolbar::toolbar_control(
            crate::button::control_focus(&self.id, window, cx),
            enabled,
            window,
            cx,
        );
        let theme = cx.theme();
        let colors = theme.colors();
        let (track, border) = if self.on {
            (
                theme.status().info.opacity(0.4),
                colors.text_accent.opacity(0.2),
            )
        } else {
            (colors.element_disabled, colors.border)
        };
        let hover_opacity = if self.on { 0.16 } else { 0.05 };
        let hover = track.blend(colors.text.opacity(
            hover_opacity
                * if theme.appearance().is_light() {
                    1.5
                } else {
                    1.0
                },
        ));
        let thumb_opacity = if self.disabled {
            0.2
        } else if self.on {
            1.0
        } else {
            0.5
        };
        let border_focused = colors.border_focused;
        let group = format!("switch_group_{:?}", self.id);
        let on = self.on;

        let switch = crate::h_flex()
            .id(self.id.clone())
            .role(Role::Switch)
            .aria_label(self.label)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .track_focus(&focus)
            .group(group.clone())
            .p(px(1.))
            .rounded_full()
            .border_2()
            .border_color(colors.border_transparent)
            .focus_visible(|style| style.border_color(border_focused))
            .when_some(self.on_toggle.filter(|_| enabled), |switch, callback| {
                switch.cursor_pointer().on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    callback(!on, window, cx);
                })
            })
            .child(
                crate::h_flex()
                    .w(DynamicSpacing::Base32.rems(cx))
                    .h(DynamicSpacing::Base20.rems(cx))
                    .when(on, |track| track.justify_end())
                    .rounded_full()
                    .px(DynamicSpacing::Base02.px(cx))
                    .bg(track)
                    .when(enabled, |track| {
                        track.group_hover(group, |style| style.bg(hover))
                    })
                    .border_1()
                    .border_color(border)
                    .child(
                        div()
                            .size(DynamicSpacing::Base12.rems(cx))
                            .rounded_full()
                            .bg(colors.text)
                            .opacity(thumb_opacity),
                    ),
            );
        toolbar.wrap(div().debug_selector(|| self.id.to_string()).child(switch))
    }
}
