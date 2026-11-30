//! Adapts Zed's `platform_title_bar`, `title_bar`, and `ui` crates at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use crate::window_controls::{ButtonSide, WINDOWS_BUTTONS_WIDTH, linux_button_width};
use crate::{
    DrawnSides, Platform, WindowButtons, WindowControlAction, WindowsWindowButtons, drawn_sides,
    draws_windows_buttons, h_flex,
};
use gpui::{
    AnyElement, App, Decorations, ElementId, Hsla, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, RenderOnce, SharedString, StatefulInteractiveElement, Styled,
    TitlebarOptions, Window, WindowControlArea, div, point, prelude::FluentBuilder, px,
};
use std::sync::Arc;
use theme::{ActiveTheme, CLIENT_SIDE_DECORATION_BORDER, CLIENT_SIDE_DECORATION_ROUNDING};

/// Window title-bar options for a custom-drawn transparent bar.
pub fn titlebar_options(title: impl Into<SharedString>) -> TitlebarOptions {
    TitlebarOptions {
        title: Some(title.into()),
        appears_transparent: true,
        traffic_light_position: Some(point(px(9.), px(9.))),
    }
}

/// Caption clearance on the left and right, including the client border when drawn.
pub fn caption_footprint(window: &Window, cx: &App) -> [Pixels; 2] {
    if window.is_fullscreen() || window.is_simple_fullscreen() {
        return [Pixels::ZERO; 2];
    }
    if cfg!(target_os = "macos") {
        return [px(ui::utils::TRAFFIC_LIGHT_PADDING), Pixels::ZERO];
    }
    if draws_windows_buttons(Platform::CURRENT, false) {
        return [Pixels::ZERO, WINDOWS_BUTTONS_WIDTH];
    }
    let decorations = window.window_decorations();
    let DrawnSides { left, right } =
        drawn_sides(Platform::CURRENT, decorations, cx.button_layout());
    [left, right].map(|side| {
        let width = side.map_or(Pixels::ZERO, |buttons| {
            linux_button_width(&buttons, window.window_controls(), window.rem_size())
        });
        if matches!(decorations, Decorations::Client { .. }) {
            width + CLIENT_SIDE_DECORATION_BORDER
        } else {
            width
        }
    })
}

/// A window title bar with `left`, `center`, and `right` item groups.
#[derive(IntoElement)]
pub struct TitleBar {
    id: ElementId,
    protect_caption: bool,
    title_strips: [Pixels; 2],
    strip_on_left: Option<bool>,
    strip_surface: Option<(Hsla, Hsla)>,
    left: Vec<AnyElement>,
    center: Vec<AnyElement>,
    right: Vec<AnyElement>,
    /// The platform, decorations, and button layout a test draws the bar's
    /// window buttons for, in place of the host's.
    #[cfg(test)]
    host: Option<(Platform, Decorations, Option<gpui::WindowButtonLayout>)>,
}

impl TitleBar {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            protect_caption: false,
            title_strips: [Pixels::ZERO; 2],
            strip_on_left: None,
            strip_surface: None,
            left: Vec::new(),
            center: Vec::new(),
            right: Vec::new(),
            #[cfg(test)]
            host: None,
        }
    }

    /// The platform, decorations, and button layout the window buttons are
    /// drawn for.
    fn host(
        &self,
        decorations: Decorations,
        cx: &App,
    ) -> (Platform, Decorations, Option<gpui::WindowButtonLayout>) {
        #[cfg(test)]
        if let Some(host) = self.host {
            return host;
        }
        (Platform::CURRENT, decorations, cx.button_layout())
    }

    pub fn left(mut self, child: impl IntoElement) -> Self {
        self.left.push(child.into_any_element());
        self
    }

    pub fn center(mut self, child: impl IntoElement) -> Self {
        self.center.push(child.into_any_element());
        self
    }

    pub fn right(mut self, child: impl IntoElement) -> Self {
        self.right.push(child.into_any_element());
        self
    }

    /// Uses app-owned caption dragging and reserves control space for an inset arrangement.
    pub fn inset_arrangement(mut self) -> Self {
        self.protect_caption = true;
        self
    }

    /// Widths of the title-area strips that continue the bar at the window edges.
    pub fn title_strips(mut self, widths: [Pixels; 2]) -> Self {
        self.title_strips = widths;
        self
    }

    /// Draws the title area above a flank, with any controls at its window edge.
    pub fn flank_strip(mut self, left: bool) -> Self {
        self.strip_on_left = Some(left);
        self.protect_caption = true;
        self
    }

    /// Continues the flank's background and inner border through its title strip.
    pub fn flank_surface(mut self, background: Hsla, border: Hsla) -> Self {
        self.strip_surface = Some((background, border));
        self
    }
}

impl RenderOnce for TitleBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // GPUI uses a fixed caption height on Windows. Keep it as the minimum
        // while giving the bar contents room to grow with the UI font.
        let height = ui::utils::platform_title_bar_height(window).max(1.75 * window.rem_size());
        let fullscreen = window.is_fullscreen() || window.is_simple_fullscreen();
        let mac_traffic_lights = cfg!(target_os = "macos") && !fullscreen;
        let linux = Platform::CURRENT == Platform::Linux;
        let strip = self.strip_on_left.is_some();
        let protect = self.protect_caption;
        let handles_move = linux || (cfg!(target_os = "macos") && protect && !fullscreen);
        let [left_strip, right_strip] = self.title_strips;
        let [left_edge, right_edge] = self.strip_on_left.map_or(
            [left_strip == Pixels::ZERO, right_strip == Pixels::ZERO],
            |left| [left, !left],
        );
        let decorations = window.window_decorations();
        let supported = window.window_controls();
        let surface = self.strip_on_left.zip(self.strip_surface);
        let color = surface.map_or_else(
            || cx.theme().colors().title_bar_background,
            |(_, (background, _))| background,
        );
        let (platform, button_decorations, layout) = self.host(decorations, cx);
        let DrawnSides { left, right } = if fullscreen {
            DrawnSides::default()
        } else {
            drawn_sides(platform, button_decorations, layout)
        };
        let left = left.filter(|_| left_edge);
        let right = right.filter(|_| right_edge);
        // On Windows the system moves, maximizes, and opens the menu from the
        // bar itself, through its control area.
        let windows_buttons = right_edge && draws_windows_buttons(platform, fullscreen);
        let traffic_light_clearance = if mac_traffic_lights && self.strip_on_left.is_none() {
            (px(ui::utils::TRAFFIC_LIGHT_PADDING) - left_strip).max(Pixels::ZERO)
        } else {
            Pixels::ZERO
        };
        let button_width =
            |buttons: ButtonSide| linux_button_width(&buttons, supported, window.rem_size());
        let left_min = if self.strip_on_left.is_some() {
            Pixels::ZERO
        } else {
            left.map_or(traffic_light_clearance, button_width)
        };
        let right_min = if self.strip_on_left.is_some() {
            Pixels::ZERO
        } else if windows_buttons {
            WINDOWS_BUTTONS_WIDTH
        } else {
            right.map_or(Pixels::ZERO, button_width)
        };
        // The platform moves the window once the pointer moves
        // with the button down, so that a click and a double-click still
        // reach the bar.
        let should_move = handles_move.then(|| {
            window.use_keyed_state(
                ElementId::NamedChild(Arc::new(self.id.clone()), "should-move".into()),
                cx,
                |_, _| false,
            )
        });

        h_flex()
            .id(self.id)
            .tab_group()
            .when(protect && !strip, |bar| bar.overflow_x_hidden())
            .when(strip, |bar| {
                bar.occlude()
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            })
            .window_control_area(WindowControlArea::Drag)
            .w_full()
            .flex_none()
            .map(|bar| if strip { bar.h_full() } else { bar.h(height) })
            .bg(color)
            .when(cfg!(target_os = "macos"), |bar| {
                bar.on_click(|event, window, _| {
                    if event.click_count() == 2 {
                        window.titlebar_double_click();
                    }
                })
            })
            .when_some(should_move, |bar, should_move| {
                let up = should_move.clone();
                let down = should_move.clone();
                let out = should_move.clone();
                bar.on_mouse_down_out(move |_, _, cx| out.update(cx, |state, _| *state = false))
                    .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                        up.update(cx, |state, _| *state = false)
                    })
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        tracing::trace!("title bar pressed, a move starts on the next mouse move");
                        down.update(cx, |state, _| *state = true)
                    })
                    .on_mouse_move(move |event, window, cx| {
                        if *should_move.read(cx) {
                            should_move.update(cx, |state, _| *state = false);
                            if !protect || event.dragging() {
                                WindowControlAction::Move.perform(window);
                            }
                        }
                    })
            })
            .when(
                linux && supported.maximize && window.is_resizable(),
                |bar| {
                    bar.on_click(|event, window, _| {
                        if event.click_count() == 2 {
                            if window.is_maximized() {
                                WindowControlAction::Restore.perform(window);
                            } else {
                                WindowControlAction::Maximize.perform(window);
                            }
                        }
                    })
                },
            )
            .when(
                linux
                    && !fullscreen
                    && matches!(decorations, Decorations::Client { .. })
                    && supported.window_menu,
                |bar| {
                    bar.on_mouse_down(MouseButton::Right, |event, window, _| {
                        WindowControlAction::Menu(event.position).perform(window);
                    })
                },
            )
            .map(|bar| match decorations {
                Decorations::Server => bar,
                Decorations::Client { tiling } => bar
                    .when(right_edge && !(tiling.top || tiling.right), |bar| {
                        bar.rounded_tr(CLIENT_SIDE_DECORATION_ROUNDING)
                    })
                    .when(left_edge && !(tiling.top || tiling.left), |bar| {
                        bar.rounded_tl(CLIENT_SIDE_DECORATION_ROUNDING)
                    })
                    // The bar covers the frame's border, so that the rounded
                    // corners leave no gap.
                    .when(!strip, |bar| {
                        bar.mt(-CLIENT_SIDE_DECORATION_BORDER)
                            .mb(-CLIENT_SIDE_DECORATION_BORDER)
                    })
                    .border_t(CLIENT_SIDE_DECORATION_BORDER)
                    .border_b(CLIENT_SIDE_DECORATION_BORDER)
                    .when(left_edge, |bar| bar.border_l(CLIENT_SIDE_DECORATION_BORDER))
                    .when(right_edge, |bar| {
                        bar.border_r(CLIENT_SIDE_DECORATION_BORDER)
                    })
                    .when(surface.is_none(), |bar| bar.border_color(color)),
            })
            .when_some(surface, |bar, (left, (_, border))| {
                let inset = match decorations {
                    Decorations::Server => Pixels::ZERO,
                    Decorations::Client { .. } => CLIENT_SIDE_DECORATION_BORDER,
                };
                // Paint after the background and before the caption buttons.
                bar.child(
                    div()
                        .absolute()
                        .top(-inset)
                        .bottom(-inset)
                        .w(px(1.))
                        .map(|edge| if left { edge.right_0() } else { edge.left_0() })
                        .bg(border),
                )
            })
            // Reserve the caption buttons before sharing the remaining width
            // between the slots. Long contributions can shrink and clip.
            .child(
                h_flex()
                    .h_full()
                    .flex_1()
                    .when(protect, |side| side.min_w(left_min))
                    .when_some(left, |side, buttons| {
                        side.child(
                            WindowButtons::new("left-window-controls", buttons)
                                .fixed_width(protect),
                        )
                    })
                    .child(
                        h_flex()
                            .h_full()
                            .when(protect, |slot| slot.min_w_0().overflow_x_hidden())
                            .when(traffic_light_clearance > Pixels::ZERO, |bar| {
                                bar.pl(traffic_light_clearance)
                            })
                            .when(
                                traffic_light_clearance == Pixels::ZERO && left.is_none(),
                                |bar| bar.pl_2(),
                            )
                            .when(!self.left.is_empty(), |bar| {
                                bar.child(
                                    h_flex()
                                        .h_full()
                                        .gap_1()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .children(self.left),
                                )
                            }),
                    ),
            )
            .when(!self.center.is_empty(), |bar| {
                bar.child(
                    h_flex()
                        .h_full()
                        .when(protect, |slot| slot.min_w_0().overflow_x_hidden())
                        .gap_1()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .children(self.center),
                )
            })
            .child(
                h_flex()
                    .h_full()
                    .flex_1()
                    .when(protect, |side| side.min_w(right_min))
                    .justify_end()
                    .child(
                        h_flex()
                            .h_full()
                            .when(protect, |slot| slot.min_w_0().overflow_x_hidden())
                            .when(right.is_none() && !windows_buttons, |bar| bar.pr_2())
                            .when(!self.right.is_empty(), |bar| {
                                bar.child(
                                    h_flex()
                                        .h_full()
                                        .gap_1()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .children(self.right),
                                )
                            }),
                    )
                    .when_some(right, |side, buttons| {
                        side.child(
                            WindowButtons::new("right-window-controls", buttons)
                                .fixed_width(protect),
                        )
                    })
                    .when(windows_buttons, |side| {
                        side.child(
                            WindowsWindowButtons::new("windows-window-controls")
                                .fixed_width(protect),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests;
