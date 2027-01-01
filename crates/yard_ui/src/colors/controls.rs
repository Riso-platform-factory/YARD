use crate::{TextColor, h_flex};
use gpui::{
    App, BorderStyle, Bounds, Corners, Div, Hsla, IntoElement, ParentElement, Pixels, Styled,
    Window, canvas, prelude::FluentBuilder, quad,
};
use theme::{ActiveTheme, Appearance};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ToggleRole {
    Checkbox,
    Radio,
    Switch,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ToggleState {
    pub role: ToggleRole,
    pub on: bool,
    pub disabled: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ForcedToggleLooks {
    pub row_border: Hsla,
    pub row_text: Option<Hsla>,
    pub indicator_hover_border: Option<Hsla>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ToggleColors {
    pub fill: Hsla,
    pub border: Hsla,
    pub mark: Hsla,
    pub mark_opacity: f32,
    pub row_opacity: f32,
    pub label: TextColor,
    pub forced: Option<ForcedToggleLooks>,
    pub hover_fill: Option<Hsla>,
}

pub(crate) fn toggle_colors(state: ToggleState, cx: &App) -> ToggleColors {
    let theme = cx.theme();
    let colors = theme.colors();
    if let Some(palette) = crate::forced_colors::active_palette(cx) {
        let button_text: Hsla = palette.button_text.into();
        let active_fg = if state.on {
            palette.highlight_text.into()
        } else {
            button_text
        };
        let fg = if state.disabled {
            colors.text_disabled
        } else {
            colors.text
        };
        return ToggleColors {
            fill: if state.on && !state.disabled {
                colors.element_selected
            } else {
                colors.element_background
            },
            border: if state.disabled {
                colors.text_disabled
            } else if state.role == ToggleRole::Switch {
                colors.text
            } else {
                button_text
            },
            mark: if state.disabled {
                colors.text_disabled
            } else {
                active_fg
            },
            mark_opacity: 1.0,
            row_opacity: 1.0,
            label: if state.disabled {
                TextColor::Disabled
            } else {
                TextColor::Default
            },
            forced: Some(ForcedToggleLooks {
                row_border: colors.text,
                row_text: (state.role == ToggleRole::Switch).then_some(fg),
                indicator_hover_border: (state.role == ToggleRole::Radio).then_some(active_fg),
            }),
            hover_fill: None,
        };
    }

    let label = if state.disabled {
        TextColor::Muted
    } else {
        TextColor::Default
    };
    let row_opacity = if state.disabled { 0.5 } else { 1.0 };
    match state.role {
        ToggleRole::Checkbox => ToggleColors {
            fill: if state.on {
                colors.element_selected
            } else {
                colors.element_background
            },
            border: colors.border,
            mark: if state.disabled {
                colors.icon_disabled
            } else {
                colors.icon
            },
            mark_opacity: 1.0,
            row_opacity,
            label,
            forced: None,
            hover_fill: None,
        },
        ToggleRole::Radio => ToggleColors {
            fill: colors.element_background,
            border: colors.border,
            mark: colors.text_accent,
            mark_opacity: 1.0,
            row_opacity,
            label,
            forced: None,
            hover_fill: None,
        },
        ToggleRole::Switch => {
            let (fill, border) = if state.on {
                (
                    theme.status().info.opacity(0.4),
                    colors.text_accent.opacity(0.2),
                )
            } else {
                (colors.element_disabled, colors.border)
            };
            let hover_opacity = if state.on { 0.16 } else { 0.05 };
            // From Zed's switch.
            let hover_scale = match theme.appearance() {
                Appearance::Light => 1.5,
                Appearance::Dark => 1.0,
            };
            ToggleColors {
                fill,
                border,
                mark: colors.text,
                mark_opacity: if state.disabled {
                    0.2
                } else if state.on {
                    1.0
                } else {
                    0.5
                },
                row_opacity: 1.0,
                label,
                forced: None,
                hover_fill: Some(fill.blend(colors.text.opacity(hover_opacity * hover_scale))),
            }
        }
    }
}

pub(crate) fn indicator_box(
    look: &ToggleColors,
    radius: impl Fn(Bounds<Pixels>, &Window, &App) -> Pixels + 'static,
) -> Div {
    h_flex().relative().map(|indicator| match look.forced {
        Some(_) => indicator.text_color(look.mark).child(indicator_surface(
            look.fill,
            look.border,
            gpui::px(1.), // ui-rules: 1 px control outline
            radius,
        )),
        // ui-rules: 1 px control outline
        None => indicator.bg(look.fill).border_1().border_color(look.border),
    })
}

fn indicator_surface(
    fill: Hsla,
    border: Hsla,
    width: Pixels,
    radius: impl Fn(Bounds<Pixels>, &Window, &App) -> Pixels + 'static,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            window.paint_quad(quad(
                bounds,
                Corners::all(radius(bounds, window, cx)),
                fill,
                width,
                border,
                BorderStyle::Solid,
            ));
        },
    )
    .absolute()
    .inset_0()
}
