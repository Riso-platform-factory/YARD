#![cfg(feature = "test-support")]

#[path = "support/outline.rs"]
mod outline;
#[path = "support/forced_colors.rs"]
mod support;

use gpui::{
    AppContext, Bounds, Context, DismissEvent, EventEmitter, FocusHandle, Focusable, Hsla,
    InteractiveElement, IntoElement, MouseMoveEvent, ParentElement, Pixels, PlatformInput, Point,
    Quad, Render, ScrollDelta, ScrollEvent, Size, Styled, Window, div, point, px, size,
};
use support::{SENTINELS, SceneHarness, probe_box, quads};
use yard_ui::{Button, Popover, Space};

const ROW: f32 = 24.;
const ROWS: usize = 30;

struct Rows(FocusHandle);

impl EventEmitter<DismissEvent> for Rows {}

impl Focusable for Rows {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.0.clone()
    }
}

impl Render for Rows {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fill = row_color(cx);
        div()
            .track_focus(&self.0)
            .w(px(240.))
            .flex()
            .flex_col()
            .children((0..ROWS).map(|_| div().w_full().h(px(ROW)).flex_shrink_0().bg(fill)))
    }
}

fn row_color(cx: &gpui::App) -> Hsla {
    yard_ui::color("element_selected", cx).expect("element_selected color")
}

struct Painted {
    quads: Vec<Quad>,
    scale: f32,
    rows: Vec<Quad>,
    outline: Quad,
    viewport: Size<Pixels>,
    margin: Pixels,
}

impl Painted {
    fn read(harness: &mut SceneHarness) -> Self {
        harness.update_window(|window, cx| {
            let quads = window.painted_quads();
            let row = row_color(cx);
            let border = yard_ui::palette(cx).text;
            assert_eq!(row.a, 1., "rows must be opaque");
            assert_ne!(row, border, "rows must not share the outline's color");
            let rows: Vec<_> = quads
                .iter()
                .filter(|quad| {
                    quad.background.as_solid() == Some(row)
                        && quad.bounds.size.height == px(ROW).scale(window.scale_factor())
                })
                .copied()
                .collect();
            assert!(!rows.is_empty(), "the popover's rows must be painted");
            let center = rows[0].content_mask.bounds.center();
            let outlines = outline::outlines_around(&quads, center, border);
            assert_eq!(
                outlines.len(),
                1,
                "the popover must paint one outline around its rows, got {outlines:#?}"
            );
            Self {
                scale: window.scale_factor(),
                outline: outlines[0],
                rows,
                quads,
                viewport: window.viewport_size(),
                margin: Space::S8.px(window, cx),
            }
        })
    }
}

fn open_popover(viewport_height: f32) -> SceneHarness {
    let mut harness = SceneHarness::open_forced(
        SENTINELS,
        size(px(420.), px(viewport_height)),
        |bounds, _, _| {
            probe_box(
                bounds,
                "trigger",
                Popover::new(
                    "outline-popover",
                    Button::new("outline-trigger", "Open"),
                    |_, cx| cx.new(|cx| Rows(cx.focus_handle())),
                ),
            )
            .into_any_element()
        },
    );
    harness.click_box("trigger");
    harness.settle();
    harness
}

fn scroll(harness: &mut SceneHarness, at: Point<Pixels>, by: Pixels) {
    harness.update_window(|window, cx| {
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: at,
                ..Default::default()
            }),
            cx,
        );
    });
    harness.draw();
    harness.update_window(|window, cx| {
        window.dispatch_event(
            PlatformInput::Scroll(ScrollEvent {
                position: at,
                delta: ScrollDelta::Pixels(point(px(0.), -by)),
                ..Default::default()
            }),
            cx,
        );
    });
    harness.settle();
}

fn center(painted: &Painted) -> Point<Pixels> {
    painted
        .outline
        .bounds
        .center()
        .map(|value| px(value.as_f32() / painted.scale))
}

#[test]
fn popover_outline_is_one_frame_painted_over_its_scrolled_rows() {
    let mut harness = open_popover(240.);
    let before = Painted::read(&mut harness);
    let surface_background = harness
        .update_window(|_, cx| yard_ui::color("elevated_surface_background", cx))
        .expect("elevated surface color");
    outline::assert_one_frame(
        &before.quads,
        &before.outline,
        surface_background,
        before.scale,
    );
    outline::assert_outline_on_top(&before.quads, &before.outline, "before scrolling");

    scroll(&mut harness, center(&before), px(ROW / 2.));
    let after = Painted::read(&mut harness);
    outline::assert_rows_cut_by_edges(&after.rows, &after.outline);
    outline::assert_outline_on_top(&after.quads, &after.outline, "after scrolling");
}

#[test]
fn popover_in_a_short_window_keeps_its_outline_inside_and_shows_its_last_row_whole() {
    let mut harness = open_popover(160.);
    let opened = Painted::read(&mut harness);
    scroll(&mut harness, center(&opened), px(ROW * ROWS as f32));
    let end = Painted::read(&mut harness);

    let room = Bounds::from_corners(
        point(end.margin, end.margin),
        point(
            end.viewport.width - end.margin,
            end.viewport.height - end.margin,
        ),
    )
    .scale(end.scale);
    outline::assert_inside_with_last_row_whole(&end.rows, &end.outline, room);
}
