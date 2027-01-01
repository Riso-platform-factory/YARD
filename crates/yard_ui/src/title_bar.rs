//! Adapts Zed's `platform_title_bar`, `title_bar`, and `ui` crates at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use crate::window_controls::{
    ButtonSide, WINDOWS_BUTTONS_WIDTH, linux_button_width, window_menu_area,
};
use crate::{
    DrawnSides, Platform, WindowButtons, WindowControlAction, WindowsWindowButtons, drawn_sides,
    draws_windows_buttons, h_flex,
};
use gpui::{
    AnyElement, App, Decorations, Div, ElementId, InteractiveElement, IntoElement, MouseButton,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, RenderOnce, SharedString, Stateful,
    StatefulInteractiveElement, Styled, TitlebarOptions, Window, WindowControlArea, canvas, point,
    prelude::FluentBuilder, px,
};
use std::{cell::Cell, rc::Rc, sync::Arc};

type LeftRoom = Box<dyn Fn(Pixels, &mut Window, &mut App)>;
use theme::{ActiveTheme, CLIENT_SIDE_DECORATION_BORDER, CLIENT_SIDE_DECORATION_ROUNDING};

/// Window title-bar options for a custom-drawn transparent bar.
pub fn titlebar_options(title: impl Into<SharedString>) -> TitlebarOptions {
    TitlebarOptions {
        title: Some(title.into()),
        appears_transparent: true,
        // ui-rules: platform geometry for the native macOS traffic lights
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
        if width > Pixels::ZERO && matches!(decorations, Decorations::Client { .. }) {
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
    joined_groups: Option<[Pixels; 2]>,
    left: Vec<AnyElement>,
    left_prefix: Option<(AnyElement, LeftRoom)>,
    center: Vec<AnyElement>,
    right: Vec<AnyElement>,
    zone: Option<AnyElement>,
    zone_min_width: Pixels,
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
            joined_groups: None,
            left: Vec::new(),
            left_prefix: None,
            center: Vec::new(),
            right: Vec::new(),
            zone: None,
            zone_min_width: Pixels::ZERO,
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

    /// Adds a leading control and measures its available width. The compact control must fit in 1.75 rem.
    #[doc(hidden)]
    pub fn left_prefix(
        mut self,
        child: impl IntoElement,
        room: impl Fn(Pixels, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.left_prefix = Some((child.into_any_element(), Box::new(room)));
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

    /// Fills the middle with `zone`, in place of the center children. The side
    /// groups then keep only their own width, and the zone takes the rest.
    pub fn zone(mut self, zone: impl IntoElement) -> Self {
        self.zone = Some(zone.into_any_element());
        self
    }

    /// Reserves space for the zone's selected control before the application
    /// menu bar decides whether to collapse.
    pub fn zone_min_width(mut self, width: Pixels) -> Self {
        self.zone_min_width = width;
        self
    }

    /// Draws the three window-bar groups with the given joined segment widths.
    pub fn window_groups(mut self, widths: [Pixels; 2], joined: bool) -> Self {
        self.joined_groups = Some(widths);
        self.protect_caption = joined;
        self
    }
}

impl RenderOnce for TitleBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // GPUI uses a fixed caption height on Windows. Keep it as the minimum
        // while giving the bar contents room to grow with the UI font.
        let height = ui::utils::platform_title_bar_height(window)
            .max(1.75 * window.rem_size())
            .max(crate::tab_bar_height(cx));
        let fullscreen = window.is_fullscreen() || window.is_simple_fullscreen();
        let protect = self.protect_caption;
        let decorations = window.window_decorations();
        let supported = window.window_controls();
        let (platform, button_decorations, layout) = self.host(decorations, cx);
        let color = if platform == Platform::Linux && !window.is_window_active() {
            cx.theme().colors().title_bar_inactive_background
        } else {
            cx.theme().colors().title_bar_background
        };
        let zone = self.zone;
        let zone_min_width = self.zone_min_width;
        let claimed = zone.is_some();
        let DrawnSides { left, right } = if fullscreen {
            DrawnSides::default()
        } else {
            drawn_sides(platform, button_decorations, layout)
        };
        let windows = draws_windows_buttons(platform, fullscreen);
        let left_controls = |buttons| {
            WindowButtons::new("left-window-controls", buttons)
                .fixed_width(self.joined_groups.is_some())
                .caption_hit_areas()
        };
        let right_controls = |buttons| {
            WindowButtons::new("right-window-controls", buttons)
                .fixed_width(self.joined_groups.is_some())
                .caption_hit_areas()
        };
        let windows_controls = || {
            WindowsWindowButtons::new("windows-window-controls")
                .height(height)
                .fixed_width(self.joined_groups.is_some())
        };
        // On Windows the system moves, maximizes, and opens the menu from the
        // bar itself, through its control area.
        let windows_buttons = windows;
        let traffic_light_clearance =
            if cfg!(target_os = "macos") && platform == Platform::Mac && !fullscreen {
                px(ui::utils::TRAFFIC_LIGHT_PADDING)
            } else {
                Pixels::ZERO
            };
        let button_width =
            |buttons: ButtonSide| linux_button_width(&buttons, supported, window.rem_size());
        let has_prefix = self.left_prefix.is_some();
        let left_caption = left.map_or(traffic_light_clearance, button_width);
        let left_padding = traffic_light_clearance == Pixels::ZERO && left.is_none();
        let compact_prefix = if has_prefix {
            1.75 * window.rem_size()
        } else {
            Pixels::ZERO
        };
        let left_min = left_caption
            + compact_prefix
            + if has_prefix && left_padding {
                window.rem_size() / if self.joined_groups.is_some() { 4. } else { 2. }
            } else {
                Pixels::ZERO
            };
        let right_min = if windows_buttons {
            WINDOWS_BUTTONS_WIDTH
        } else {
            right.map_or(Pixels::ZERO, button_width)
        };
        let bar = h_flex()
            .id(self.id.clone())
            .tab_group()
            .when(protect, |bar| bar.overflow_x_hidden())
            .w_full()
            .flex_none()
            .h(height)
            .bg(color);
        let group_widths = self.joined_groups;
        let bar =
            window_drag_area(bar, self.id, protect, window, cx).map(|bar| match decorations {
                Decorations::Server => bar,
                Decorations::Client { tiling } => bar
                    .when(!(tiling.top || tiling.right), |bar| {
                        bar.rounded_tr(CLIENT_SIDE_DECORATION_ROUNDING)
                    })
                    .when(!(tiling.top || tiling.left), |bar| {
                        bar.rounded_tl(CLIENT_SIDE_DECORATION_ROUNDING)
                    })
                    // The bar covers the frame's border, so that the rounded
                    // corners leave no gap.
                    .mt(-CLIENT_SIDE_DECORATION_BORDER)
                    .mb(-CLIENT_SIDE_DECORATION_BORDER)
                    .border_t(CLIENT_SIDE_DECORATION_BORDER)
                    .border_b(CLIENT_SIDE_DECORATION_BORDER)
                    .border_l(CLIENT_SIDE_DECORATION_BORDER)
                    .border_r(CLIENT_SIDE_DECORATION_BORDER)
                    .border_color(color),
            });
        if let Some([mut left_width, mut right_width]) = group_widths {
            use crate::status_bar::window_bar_group;
            let edge_border = match decorations {
                Decorations::Client { .. } => CLIENT_SIDE_DECORATION_BORDER,
                Decorations::Server => Pixels::ZERO,
            };
            let room = crate::client_decorations::client_content_width(window) - edge_border * 2.;
            // The frame and content row have the same outer edges. Each
            // title segment starts inside the title's border, so remove that
            // outer border from its width to put its inner edge on the sash.
            left_width = (left_width - edge_border).max(Pixels::ZERO);
            right_width = (right_width - edge_border).max(Pixels::ZERO);
            if left_width < left_min || left_width + right_min > room {
                left_width = Pixels::ZERO;
            }
            if right_width < right_min || right_width + left_min > room {
                right_width = Pixels::ZERO;
            }
            if left_width + right_width > room {
                left_width = Pixels::ZERO;
            }

            let plain = [left_width, right_width] == [Pixels::ZERO; 2];
            let items = |children: Vec<AnyElement>| {
                h_flex()
                    .h_full()
                    .min_w_0()
                    .overflow_x_hidden()
                    .gap_1()
                    .children(children)
            };
            let measure_left = has_prefix;
            // The middle group gets the spare width when an unjoined left
            // group is content-sized. Include that space even while collapsed.
            let share_middle = measure_left && left_width == Pixels::ZERO && (!plain || claimed);
            let middle_room = Rc::new(Cell::new(Pixels::ZERO));
            let left_items = h_flex()
                .h_full()
                .min_w_0()
                .when(
                    measure_left && (left_width > Pixels::ZERO || plain && !claimed),
                    |group| group.flex_1(),
                )
                .overflow_x_hidden()
                .pl(traffic_light_clearance)
                .when(
                    traffic_light_clearance == Pixels::ZERO && left.is_none(),
                    |group| group.pl_1(),
                )
                .child(match self.left_prefix {
                    Some((prefix, room)) => {
                        measured_left(prefix, self.left, room, middle_room.clone())
                            .into_any_element()
                    }
                    None => items(self.left).into_any_element(),
                });
            let right_items =
                items(self.right).when(!windows_buttons && right.is_none(), |group| group.pr_2());
            return bar
                .overflow_x_hidden()
                .child(
                    window_bar_group("yard-title-left", left_width, true, cx)
                        .h_full()
                        .when(plain && !claimed, |group| group.flex_1())
                        .min_w(left_min)
                        .children(left.map(left_controls))
                        .child(left_items),
                )
                .child(
                    window_bar_group("yard-title-middle", Pixels::ZERO, true, cx)
                        .h_full()
                        .min_w(zone_min_width)
                        .when(!plain || claimed, |group| group.flex_1())
                        .justify_center()
                        .when(share_middle, |group| {
                            group.relative().child(
                                canvas(
                                    move |bounds, _, _| {
                                        middle_room.set(
                                            (bounds.size.width - zone_min_width).max(Pixels::ZERO),
                                        );
                                    },
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                        })
                        .map(|group| match zone {
                            Some(zone) => group.child(zone),
                            None => group.child(items(self.center)),
                        }),
                )
                .child(
                    window_bar_group("yard-title-right", right_width, false, cx)
                        .h_full()
                        .when(plain && !claimed, |group| group.flex_1())
                        .min_w(right_min)
                        .justify_end()
                        .child(right_items)
                        .children(right.map(right_controls))
                        .children(windows_buttons.then(windows_controls)),
                )
                .into_any_element();
        }
        let bar = bar
            // Reserve the caption buttons before sharing the remaining width
            // between the slots. Long contributions can shrink and clip.
            .child(
                h_flex()
                    .h_full()
                    .flex_1()
                    .when(protect || has_prefix, |side| side.min_w(left_min))
                    .children(left.map(left_controls))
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
                            .map(|bar| match self.left_prefix {
                                Some((prefix, room)) => bar
                                    .flex_1()
                                    .min_w_0()
                                    .child(measured_left(prefix, self.left, room, Rc::default())),
                                None if !self.left.is_empty() => bar.child(
                                    h_flex()
                                        .h_full()
                                        .gap_1()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .children(self.left),
                                ),
                                None => bar,
                            }),
                    ),
            )
            .when(!self.center.is_empty() || zone.is_some(), |bar| {
                bar.child(
                    h_flex()
                        .h_full()
                        .when(protect || has_prefix, |slot| {
                            slot.min_w_0().overflow_x_hidden()
                        })
                        .when(claimed, |slot| slot.min_w(zone_min_width))
                        .gap_1()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .children(self.center)
                        .children(zone),
                )
            })
            .child(
                h_flex()
                    .h_full()
                    .flex_1()
                    .when(protect || has_prefix, |side| side.min_w(right_min))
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
                    .children(right.map(right_controls))
                    .children(windows_buttons.then(windows_controls)),
            );
        bar.into_any_element()
    }
}

fn measured_left(
    prefix: AnyElement,
    rest: Vec<AnyElement>,
    room: LeftRoom,
    middle_room: Rc<Cell<Pixels>>,
) -> Div {
    let occupied = Rc::new(Cell::new(Pixels::ZERO));
    let siblings = occupied.clone();
    let gutter = !rest.is_empty();
    h_flex()
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .gap_1()
        .child(prefix)
        .when(gutter, |row| {
            row.child(
                h_flex()
                    .relative()
                    .flex_none()
                    .h_full()
                    .gap_1()
                    .children(rest)
                    .child(
                        canvas(
                            move |bounds, _, _| siblings.set(bounds.size.width),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    ),
            )
        })
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, cx| {
                    let gap = if gutter {
                        window.rem_size() / 4.
                    } else {
                        Pixels::ZERO
                    };
                    room(
                        (bounds.size.width + middle_room.get() - occupied.get() - gap)
                            .max(Pixels::ZERO),
                        window,
                        cx,
                    );
                },
            )
            .absolute()
            .inset_0(),
        )
}

/// Applies the platform caption behavior to a window drag hit area.
pub(crate) fn window_drag_area(
    area: Stateful<Div>,
    id: ElementId,
    protect: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let fullscreen = window.is_fullscreen() || window.is_simple_fullscreen();
    let linux = Platform::CURRENT == Platform::Linux;
    let handles_move = linux || (cfg!(target_os = "macos") && !fullscreen);
    let supported = window.window_controls();
    // The platform moves the window once the pointer moves
    // with the button down, so that a click and a double-click still
    // reach the bar.
    let should_move = handles_move.then(|| {
        window.use_keyed_state(
            ElementId::NamedChild(Arc::new(id), "should-move".into()),
            cx,
            |_, _| false,
        )
    });

    area.window_control_area(WindowControlArea::Drag)
        .when(cfg!(target_os = "macos"), |bar| {
            bar.on_click(|event, window, _| {
                if event.click_count() == 2 {
                    window.titlebar_double_click();
                }
            })
        })
        .when_some(should_move, |bar, should_move| {
            let down = should_move.clone();
            let out = should_move.clone();
            let bar = bar
                .on_mouse_down_out(move |_, _, cx| out.update(cx, |state, _| *state = false))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    tracing::trace!("title bar pressed, a move starts on the next mouse move");
                    down.update(cx, |state, _| *state = true)
                });
            let up = should_move.clone();
            if protect {
                // Capture the next mouse event even if it is over a different element.
                bar.child(
                    canvas(
                        |_, _, _| (),
                        move |_, (), window, _| {
                            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                                if phase.capture()
                                    && event.button == MouseButton::Left
                                    && *up.read(cx)
                                {
                                    up.update(cx, |state, _| *state = false);
                                }
                            });
                            window.on_mouse_event(
                                move |event: &MouseMoveEvent, phase, window, cx| {
                                    if phase.capture() && *should_move.read(cx) {
                                        should_move.update(cx, |state, _| *state = false);
                                        if event.dragging() {
                                            WindowControlAction::Move.perform(window);
                                            cx.stop_propagation();
                                        }
                                    }
                                },
                            );
                        },
                    )
                    .absolute()
                    .size_0(),
                )
            } else {
                bar.on_mouse_up(MouseButton::Left, move |_, _, cx| {
                    up.update(cx, |state, _| *state = false)
                })
                .on_mouse_move(move |event, window, cx| {
                    if *should_move.read(cx) {
                        should_move.update(cx, |state, _| *state = false);
                        if event.dragging() {
                            WindowControlAction::Move.perform(window);
                        }
                    }
                })
            }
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
        .map(|bar| window_menu_area(bar, window))
}

#[cfg(test)]
mod tests;
