//! Adapts Zed's `workspace` crate at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use crate::{Platform, WindowControlAction};
#[cfg(test)]
use gpui::px;
use gpui::{
    App, Bounds, Corners, CursorStyle, Decorations, Div, HitboxBehavior, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels, Point, ResizeEdge, Size,
    Stateful, Styled, Tiling, Window, WindowBackgroundAppearance, canvas, div, point,
    prelude::FluentBuilder, size, transparent_black,
};
use theme::{
    ActiveTheme, CLIENT_SIDE_DECORATION_BORDER, CLIENT_SIDE_DECORATION_ROUNDING,
    CLIENT_SIDE_DECORATION_SHADOW, ClientDecorationsExt,
};

/// The background appearance for a Linux compositor. GPUI keeps client-decorated
/// Wayland surfaces transparent regardless of this value, so Wayland gets opaque
/// (enabling subpixel text); X11 reads transparency only from this value.
fn background_for(compositor: &str) -> WindowBackgroundAppearance {
    if compositor == "X11" {
        WindowBackgroundAppearance::Transparent
    } else {
        WindowBackgroundAppearance::Opaque
    }
}

/// The background a window asks of the platform. On Linux it matches the
/// compositor (see [`background_for`]); elsewhere it stays opaque.
pub fn window_background(cx: &App) -> WindowBackgroundAppearance {
    if Platform::CURRENT == Platform::Linux {
        background_for(cx.compositor_name())
    } else {
        WindowBackgroundAppearance::Opaque
    }
}

/// Width inside the frame and shadow in a client-decorated window.
pub fn client_content_width(window: &Window) -> Pixels {
    let mut width = window.viewport_size().width;
    if let Decorations::Client { tiling } = window.window_decorations() {
        let edge = CLIENT_SIDE_DECORATION_BORDER + CLIENT_SIDE_DECORATION_SHADOW;
        width -= edge
            * [tiling.left, tiling.right]
                .into_iter()
                .filter(|tiled| !tiled)
                .count() as f32;
    }
    width.max(Pixels::ZERO)
}

/// A full-window overlay inside the client shadow, matching the frame's corners.
pub fn client_backdrop(window: &Window) -> Div {
    let backdrop = div().absolute().inset_0();
    let Decorations::Client { tiling } = window.window_decorations() else {
        return backdrop;
    };
    let inset = window.client_inset().unwrap_or_default();
    backdrop
        .rounded_client_corners(tiling)
        .when(!tiling.top, |div| div.top(inset))
        .when(!tiling.bottom, |div| div.bottom(inset))
        .when(!tiling.left, |div| div.left(inset))
        .when(!tiling.right, |div| div.right(inset))
}

/// Wraps a window's root. With client decorations it draws the window's
/// frame, as Zed does: a shadow and rounded corners on the edges that are not
/// tiled, a border, and resizing from the edges and corners, with their
/// cursors. With server decorations it only paints the background.
pub fn client_decorations(
    element: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    client_decorations_with_caption_resize(element, window, cx, false)
}

/// Uses capture-phase edge resizing when the title bar owns caption dragging.
pub fn client_decorations_with_caption_resize(
    element: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
    caption_resize: bool,
) -> Stateful<Div> {
    let decorations = window.window_decorations();
    let is_resizable = window.is_resizable();
    let tiling = match decorations {
        Decorations::Server => Tiling::default(),
        Decorations::Client { tiling } => tiling,
    };
    tracing::trace!(?decorations, "rendering client decorations");

    match decorations {
        Decorations::Client { .. } => {
            window.set_client_inset(CLIENT_SIDE_DECORATION_SHADOW);
            let radius = |rounded| {
                if rounded {
                    CLIENT_SIDE_DECORATION_ROUNDING
                } else {
                    Pixels::ZERO
                }
            };
            window.set_client_corner_radii(Corners {
                top_left: radius(!tiling.top && !tiling.left),
                top_right: radius(!tiling.top && !tiling.right),
                bottom_left: radius(!tiling.bottom && !tiling.left),
                bottom_right: radius(!tiling.bottom && !tiling.right),
            });
        }
        Decorations::Server => {
            window.set_client_inset(Pixels::ZERO);
            window.set_client_corner_radii(Corners::default());
        }
    }

    div()
        .id("window-backdrop")
        .bg(transparent_black())
        .map(|div| match decorations {
            Decorations::Server => div,
            Decorations::Client { .. } => div
                .rounded_client_corners(tiling)
                .when(!tiling.top, |div| div.pt(CLIENT_SIDE_DECORATION_SHADOW))
                .when(!tiling.bottom, |div| div.pb(CLIENT_SIDE_DECORATION_SHADOW))
                .when(!tiling.left, |div| div.pl(CLIENT_SIDE_DECORATION_SHADOW))
                .when(!tiling.right, |div| div.pr(CLIENT_SIDE_DECORATION_SHADOW))
                .when(is_resizable, |div| {
                    div.on_mouse_down(MouseButton::Left, move |event, window, _| {
                        if caption_resize {
                            return;
                        }
                        let size = window.window_bounds().get_bounds().size;
                        if let Some(edge) =
                            resize_edge(event.position, CLIENT_SIDE_DECORATION_SHADOW, size, tiling)
                        {
                            WindowControlAction::Resize(edge).perform(window);
                        }
                    })
                }),
        })
        .size_full()
        .child(
            div()
                .cursor(CursorStyle::Arrow)
                .bg(cx.theme().colors().background)
                .map(|div| match decorations {
                    Decorations::Server => div,
                    Decorations::Client { .. } => div
                        .border_color(cx.theme().colors().border)
                        .rounded_client_corners(tiling)
                        .when(!tiling.top, |div| {
                            div.border_t(CLIENT_SIDE_DECORATION_BORDER)
                        })
                        .when(!tiling.bottom, |div| {
                            div.border_b(CLIENT_SIDE_DECORATION_BORDER)
                        })
                        .when(!tiling.left, |div| {
                            div.border_l(CLIENT_SIDE_DECORATION_BORDER)
                        })
                        .when(!tiling.right, |div| {
                            div.border_r(CLIENT_SIDE_DECORATION_BORDER)
                        })
                        .when(!tiling.is_tiled(), |div| {
                            div.shadow(vec![
                                gpui::BoxShadow::new(
                                    Pixels::ZERO,
                                    Pixels::ZERO,
                                    gpui::black().opacity(0.4), // ui-rules: client decoration window shadow, as Zed draws it
                                )
                                .blur_radius(CLIENT_SIDE_DECORATION_SHADOW / 2.),
                            ])
                        }),
                })
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .size_full()
                .child(element),
        )
        .map(|div| match decorations {
            Decorations::Client { tiling } if is_resizable => div.child(
                // One hitbox per region keeps cursor updates immediate on every mouse move
                // without storing a shown edge or repainting.
                canvas(
                    move |_, window, _| {
                        let size = resize_size(window, caption_resize);
                        resize_edge_regions(size, CLIENT_SIDE_DECORATION_SHADOW, tiling)
                            .into_iter()
                            .map(|(bounds, edge)| {
                                let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                                (hitbox, resize_edge_cursor(edge))
                            })
                            .collect::<Vec<_>>()
                    },
                    move |_, resize_hitboxes, window, _| {
                        if caption_resize {
                            window.on_mouse_event(
                                move |event: &MouseDownEvent, phase, window, cx| {
                                    let viewport =
                                        Bounds::new(Point::default(), window.viewport_size());
                                    if phase.capture()
                                        && event.button == MouseButton::Left
                                        && viewport.contains(&event.position)
                                        && let Some(edge) = resize_edge(
                                            event.position,
                                            CLIENT_SIDE_DECORATION_SHADOW,
                                            viewport.size,
                                            tiling,
                                        )
                                    {
                                        cx.stop_propagation();
                                        WindowControlAction::Resize(edge).perform(window);
                                    }
                                },
                            );
                        }
                        for (hitbox, cursor) in resize_hitboxes {
                            window.set_cursor_style(cursor, &hitbox);
                        }
                    },
                )
                .size_full()
                .absolute(),
            ),
            _ => div,
        })
}

fn resize_size(window: &Window, inset: bool) -> Size<Pixels> {
    if inset {
        window.viewport_size()
    } else {
        window.window_bounds().get_bounds().size
    }
}

fn resize_edge_cursor(edge: ResizeEdge) -> CursorStyle {
    match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
        ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}

/// Regions in hitbox registration order: edges first, then corners so corners win
/// for both hover and drag.
fn resize_edge_regions(
    window_size: Size<Pixels>,
    shadow_size: Pixels,
    tiling: Tiling,
) -> Vec<(Bounds<Pixels>, ResizeEdge)> {
    [
        (ResizeEdge::Top, !tiling.top),
        (ResizeEdge::Bottom, !tiling.bottom),
        (ResizeEdge::Left, !tiling.left),
        (ResizeEdge::Right, !tiling.right),
        (ResizeEdge::TopLeft, !tiling.top),
        (ResizeEdge::TopRight, !tiling.top),
        (ResizeEdge::BottomLeft, !tiling.bottom),
        (ResizeEdge::BottomRight, !tiling.bottom),
    ]
    .into_iter()
    .filter(|(_, enabled)| *enabled)
    .map(|(edge, _)| (resize_edge_bounds(edge, window_size, shadow_size), edge))
    .collect()
}

fn resize_edge_bounds(
    edge: ResizeEdge,
    window_size: Size<Pixels>,
    shadow_size: Pixels,
) -> Bounds<Pixels> {
    let corner_size = size(shadow_size * 1.5, shadow_size * 1.5);
    match edge {
        ResizeEdge::Top => Bounds::new(Point::default(), size(window_size.width, shadow_size)),
        ResizeEdge::Bottom => Bounds::new(
            point(Pixels::ZERO, window_size.height - shadow_size),
            size(window_size.width, shadow_size),
        ),
        ResizeEdge::Left => Bounds::new(Point::default(), size(shadow_size, window_size.height)),
        ResizeEdge::Right => Bounds::new(
            point(window_size.width - shadow_size, Pixels::ZERO),
            size(shadow_size, window_size.height),
        ),
        ResizeEdge::TopLeft => Bounds::new(Point::default(), corner_size),
        ResizeEdge::TopRight => Bounds::new(
            point(window_size.width - corner_size.width, Pixels::ZERO),
            corner_size,
        ),
        ResizeEdge::BottomLeft => Bounds::new(
            point(Pixels::ZERO, window_size.height - corner_size.height),
            corner_size,
        ),
        ResizeEdge::BottomRight => Bounds::new(
            point(
                window_size.width - corner_size.width,
                window_size.height - corner_size.height,
            ),
            corner_size,
        ),
    }
}

/// The edge or corner a point at `pos` resizes, in a window of `window_size`
/// whose shadow is `shadow_size` wide. Corners reach one and a half shadows
/// in; tiled edges do not resize.
pub(crate) fn resize_edge(
    pos: Point<Pixels>,
    shadow_size: Pixels,
    window_size: Size<Pixels>,
    tiling: Tiling,
) -> Option<ResizeEdge> {
    resize_edge_regions(window_size, shadow_size, tiling)
        .into_iter()
        .rfind(|(bounds, _)| bounds.contains(&pos))
        .map(|(_, edge)| edge)
}

#[cfg(test)]
mod tests;
