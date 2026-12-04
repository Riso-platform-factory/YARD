use gpui::{
    AppContext, Bounds, InteractiveElement, IntoElement, Modifiers, MouseButton, ParentElement,
    Pixels, Point, ScrollDelta, ScrollEvent, ScrollHandle, Styled, TestAppContext, TouchPhase,
    VisualTestContext, WindowHandle, div, point, px, size,
};
use yard_ui::{CardScroll, ScrollArea, ScrollAxes, h_flex, v_flex};

fn open_window(
    width: f32,
    height: f32,
    view: impl gpui::Render + 'static,
    cx: &mut TestAppContext,
) -> VisualTestContext {
    let window = cx.open_window(size(px(width), px(height)), |_, _| view);
    VisualTestContext::from_window(window.into(), cx)
}

fn draw_a_frame(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn wheel(
    cx: &mut VisualTestContext,
    position: gpui::Point<Pixels>,
    delta: ScrollDelta,
    touch_phase: TouchPhase,
) {
    cx.simulate_event(ScrollEvent {
        position,
        delta,
        touch_phase,
        ..Default::default()
    });
    draw_a_frame(cx);
}

fn assert_near(actual: Pixels, expected: Pixels, message: &str) {
    assert!(
        (f32::from(actual) - f32::from(expected)).abs() <= 0.5,
        "{message}: actual {actual:?} vs expected {expected:?}"
    );
}

// Painted quad bounds converted back from device pixels to logical pixels,
// matching `crates/yard_ui/tests/scroll.rs`.
fn painted_bounds(cx: &mut VisualTestContext) -> Vec<Bounds<Pixels>> {
    let (quads, scale_factor) =
        cx.update(|window, _| (window.painted_quads(), window.scale_factor()));
    quads
        .iter()
        .map(|quad| quad.bounds.map(|edge| px(edge.as_f32() / scale_factor)))
        .collect()
}

// Narrow quads inside `area`'s right-edge track strip (Zed's regular scrollbar
// paints a 6px thumb inside a 14px track).
fn vertical_thumbs(area: Bounds<Pixels>, painted: &[Bounds<Pixels>]) -> Vec<Bounds<Pixels>> {
    painted
        .iter()
        .copied()
        .filter(|bounds| {
            bounds.size.width <= px(14.)
                && bounds.size.height >= px(10.)
                && bounds.origin.x >= area.right() - px(15.)
                && bounds.origin.x + bounds.size.width <= area.right() + px(0.5)
                && bounds.origin.y >= area.top() - px(0.5)
                && bounds.origin.y + bounds.size.height <= area.bottom() + px(0.5)
        })
        .collect()
}

// Narrow quads inside `area`'s bottom-edge track strip.
fn horizontal_thumbs(area: Bounds<Pixels>, painted: &[Bounds<Pixels>]) -> Vec<Bounds<Pixels>> {
    painted
        .iter()
        .copied()
        .filter(|bounds| {
            bounds.size.height <= px(14.)
                && bounds.size.width >= px(10.)
                && bounds.origin.y >= area.bottom() - px(15.)
                && bounds.origin.y + bounds.size.height <= area.bottom() + px(0.5)
                && bounds.origin.x >= area.left() - px(0.5)
                && bounds.origin.x + bounds.size.width <= area.right() + px(0.5)
        })
        .collect()
}

fn thumbs_overlap(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let overlap_x = a.right().min(b.right()) - a.left().max(b.left());
    let overlap_y = a.bottom().min(b.bottom()) - a.top().max(b.top());
    overlap_x > px(0.5) && overlap_y > px(0.5)
}

fn corner_marked_content(width: f32, height: f32) -> impl IntoElement {
    v_flex()
        .w(px(width))
        .h(px(height))
        .flex_none()
        .justify_between()
        .child(
            div().flex().flex_row().w_full().child(
                div()
                    .debug_selector(|| "TOP_LEFT".into())
                    .w(px(10.))
                    .h(px(10.)),
            ),
        )
        .child(
            div().flex().flex_row().justify_end().w_full().child(
                div()
                    .debug_selector(|| "BOTTOM_RIGHT".into())
                    .w(px(10.))
                    .h(px(10.)),
            ),
        )
}

#[test]
fn scroll_axes_is_yard_type_with_vertical_default() {
    assert_eq!(ScrollAxes::default(), ScrollAxes::Vertical);
    assert!(
        std::any::type_name::<ScrollAxes>().starts_with("yard_ui::"),
        "ScrollAxes must be YARD's own type, not a re-export of Zed's: {}",
        std::any::type_name::<ScrollAxes>(),
    );

    let all = [
        ScrollAxes::Vertical,
        ScrollAxes::Horizontal,
        ScrollAxes::Both,
    ];
    for axes in all {
        let copy = axes;
        let label = match copy {
            ScrollAxes::Vertical => "vertical",
            ScrollAxes::Horizontal => "horizontal",
            ScrollAxes::Both => "both",
        };
        assert!(!label.is_empty());
        assert_eq!(copy, axes);
        assert!(!format!("{axes:?}").is_empty());
    }
    assert_ne!(ScrollAxes::Vertical, ScrollAxes::Horizontal);
    assert_ne!(ScrollAxes::Vertical, ScrollAxes::Both);
    assert_ne!(ScrollAxes::Horizontal, ScrollAxes::Both);
}

struct ConfiguredArea {
    handle: ScrollHandle,
    axes: Option<ScrollAxes>,
    viewport: (f32, f32),
    content: (f32, f32),
}

impl gpui::Render for ConfiguredArea {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let mut area = ScrollArea::new("area", &self.handle)
            .w(px(self.viewport.0))
            .h(px(self.viewport.1))
            .child(corner_marked_content(self.content.0, self.content.1));
        if let Some(axes) = self.axes {
            area = area.axes(axes);
        }
        v_flex().size_full().items_start().child(
            div()
                .debug_selector(|| "AREA".into())
                .w(px(self.viewport.0))
                .h(px(self.viewport.1))
                .child(area),
        )
    }
}

#[gpui::test]
fn default_scroll_area_scrolls_vertically_only(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let handle = ScrollHandle::new();
    let mut cx = open_window(
        400.,
        400.,
        ConfiguredArea {
            handle: handle.clone(),
            axes: None,
            viewport: (150., 100.),
            content: (500., 500.),
        },
        cx,
    );
    draw_a_frame(&mut cx);
    let area = cx.debug_bounds("AREA").expect("the area draws");
    assert_eq!(handle.offset(), point(px(0.), px(0.)));

    // Horizontal wheel input does not scroll a default (vertical-only) area.
    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(-60.), px(0.))),
        TouchPhase::Moved,
    );
    assert_eq!(
        handle.offset(),
        point(px(0.), px(0.)),
        "default ScrollArea ignores horizontal wheel events"
    );

    // Vertical wheel input scrolls and clamps to the vertical edges only.
    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(0.), px(-60.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset(), point(px(0.), px(-60.)));

    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(0.), px(-10_000.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset(), point(px(0.), px(-400.)));

    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(0.), px(10_000.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset(), point(px(0.), px(0.)));
}

#[gpui::test]
fn horizontal_scroll_area_scrolls_horizontally_only_and_clamps_to_edges(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let handle = ScrollHandle::new();
    let mut cx = open_window(
        400.,
        400.,
        ConfiguredArea {
            handle: handle.clone(),
            axes: Some(ScrollAxes::Horizontal),
            viewport: (150., 100.),
            content: (500., 500.),
        },
        cx,
    );
    draw_a_frame(&mut cx);
    let area = cx.debug_bounds("AREA").expect("the area draws");
    let top_left = cx.debug_bounds("TOP_LEFT").expect("top-left marker draws");
    assert_eq!(handle.offset(), point(px(0.), px(0.)));
    assert_near(
        top_left.left(),
        area.left(),
        "content starts aligned to left edge",
    );

    // Vertical wheel input does not move either axis on a Horizontal area.
    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(0.), px(-60.))),
        TouchPhase::Moved,
    );
    assert_eq!(
        handle.offset(),
        point(px(0.), px(0.)),
        "horizontal ScrollArea ignores vertical wheel events"
    );

    // Horizontal wheel moves x and shifts the painted content left.
    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(-60.), px(0.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset(), point(px(-60.), px(0.)));
    let top_left = cx.debug_bounds("TOP_LEFT").expect("top-left marker draws");
    assert_near(
        top_left.left(),
        area.left() - px(60.),
        "content moved left by the horizontal wheel delta",
    );

    // 500px wide content in a 150px viewport clamps at -350px.
    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(-10_000.), px(0.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset(), point(px(-350.), px(0.)));
    let bottom_right = cx
        .debug_bounds("BOTTOM_RIGHT")
        .expect("bottom-right marker draws");
    assert_near(
        bottom_right.right(),
        area.right(),
        "content right edge meets area right edge at clamp",
    );

    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(-10_000.), px(0.))),
        TouchPhase::Moved,
    );
    assert_eq!(
        handle.offset(),
        point(px(-350.), px(0.)),
        "further horizontal scrolling does not pass the right edge"
    );

    // Scrolling back right clamps at 0.
    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(10_000.), px(0.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset(), point(px(0.), px(0.)));
    let top_left = cx.debug_bounds("TOP_LEFT").expect("top-left marker draws");
    assert_near(
        top_left.left(),
        area.left(),
        "content returns to the left edge",
    );

    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(10_000.), px(0.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset(), point(px(0.), px(0.)));
}

#[gpui::test]
fn both_axes_scroll_area_scrolls_and_clamps_along_both_axes(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let handle = ScrollHandle::new();
    let mut cx = open_window(
        400.,
        400.,
        ConfiguredArea {
            handle: handle.clone(),
            axes: Some(ScrollAxes::Both),
            viewport: (150., 100.),
            content: (500., 400.),
        },
        cx,
    );
    draw_a_frame(&mut cx);
    let area = cx.debug_bounds("AREA").expect("the area draws");

    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(-80.), px(0.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset(), point(px(-80.), px(0.)));
    let top_left = cx.debug_bounds("TOP_LEFT").expect("top-left marker draws");
    assert_near(top_left.left(), area.left() - px(80.), "moved horizontally");
    assert_near(top_left.top(), area.top(), "vertical position unchanged");

    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(0.), px(-50.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset(), point(px(-80.), px(-50.)));
    let top_left = cx.debug_bounds("TOP_LEFT").expect("top-left marker draws");
    assert_near(
        top_left.left(),
        area.left() - px(80.),
        "horizontal offset kept",
    );
    assert_near(top_left.top(), area.top() - px(50.), "moved vertically");

    // Clamp to bottom-right edge (500 - 150 = 350, 400 - 100 = 300).
    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(-10_000.), px(0.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset(), point(px(-350.), px(-50.)));

    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(0.), px(-10_000.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset(), point(px(-350.), px(-300.)));
    let bottom_right = cx
        .debug_bounds("BOTTOM_RIGHT")
        .expect("bottom-right marker draws");
    assert_near(
        bottom_right.right(),
        area.right(),
        "right edge aligned at horizontal clamp",
    );
    assert_near(
        bottom_right.bottom(),
        area.bottom(),
        "bottom edge aligned at vertical clamp",
    );

    // Clamp back to origin along each axis.
    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(10_000.), px(0.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset(), point(px(0.), px(-300.)));

    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(0.), px(10_000.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset(), point(px(0.), px(0.)));
}

struct FourOverflowAreas {
    fits: ScrollHandle,
    v_only: ScrollHandle,
    h_only: ScrollHandle,
    both: ScrollHandle,
}

impl gpui::Render for FourOverflowAreas {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let cell =
            |selector: &'static str, id: &'static str, handle: &ScrollHandle, w: f32, h: f32| {
                div()
                    .debug_selector(move || selector.into())
                    .w(px(150.))
                    .h(px(100.))
                    .flex_none()
                    .child(
                        ScrollArea::new(id, handle)
                            .axes(ScrollAxes::Both)
                            .w(px(150.))
                            .h(px(100.))
                            .child(div().w(px(w)).h(px(h)).flex_none().bg(gpui::blue())),
                    )
            };
        v_flex()
            .size_full()
            .items_start()
            .gap(px(20.))
            .child(
                h_flex()
                    .gap(px(20.))
                    .child(cell("FITS", "fits", &self.fits, 100., 60.))
                    .child(cell("V_ONLY", "v-only", &self.v_only, 100., 400.)),
            )
            .child(
                h_flex()
                    .gap(px(20.))
                    .child(cell("H_ONLY", "h-only", &self.h_only, 400., 60.))
                    .child(cell("BOTH", "both", &self.both, 400., 400.)),
            )
    }
}

// Observed headlessly through `ScrollHandle::max_offset()` and the painted quad
// bounds from `window.painted_quads()` with reduced motion enabled so scrollbar
// visibility settles in a single frame.
#[gpui::test]
fn scrollbars_show_only_on_overflowing_axes_and_do_not_overlap_at_corner(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let fits = ScrollHandle::new();
    let v_only = ScrollHandle::new();
    let h_only = ScrollHandle::new();
    let both = ScrollHandle::new();
    let mut cx = open_window(
        400.,
        300.,
        FourOverflowAreas {
            fits: fits.clone(),
            v_only: v_only.clone(),
            h_only: h_only.clone(),
            both: both.clone(),
        },
        cx,
    );
    cx.update(|_, cx| cx.set_reduce_motion(true));
    draw_a_frame(&mut cx);

    let fits_bounds = cx.debug_bounds("FITS").expect("FITS draws");
    let v_only_bounds = cx.debug_bounds("V_ONLY").expect("V_ONLY draws");
    let h_only_bounds = cx.debug_bounds("H_ONLY").expect("H_ONLY draws");
    let both_bounds = cx.debug_bounds("BOTH").expect("BOTH draws");
    let painted = painted_bounds(&mut cx);

    assert_eq!(fits.max_offset(), point(px(0.), px(0.)));
    assert!(
        vertical_thumbs(fits_bounds, &painted).is_empty(),
        "fitting content paints no vertical thumb"
    );
    assert!(
        horizontal_thumbs(fits_bounds, &painted).is_empty(),
        "fitting content paints no horizontal thumb"
    );

    assert_eq!(v_only.max_offset().x, px(0.));
    assert!(v_only.max_offset().y > px(0.));
    assert!(
        !vertical_thumbs(v_only_bounds, &painted).is_empty(),
        "vertically overflowing area paints a vertical thumb"
    );
    assert!(
        horizontal_thumbs(v_only_bounds, &painted).is_empty(),
        "vertically-only overflowing area paints no horizontal thumb"
    );

    assert!(h_only.max_offset().x > px(0.));
    assert_eq!(h_only.max_offset().y, px(0.));
    assert!(
        vertical_thumbs(h_only_bounds, &painted).is_empty(),
        "horizontally-only overflowing area paints no vertical thumb"
    );
    assert!(
        !horizontal_thumbs(h_only_bounds, &painted).is_empty(),
        "horizontally overflowing area paints a horizontal thumb"
    );

    assert!(both.max_offset().x > px(0.) && both.max_offset().y > px(0.));
    assert!(
        !vertical_thumbs(both_bounds, &painted).is_empty(),
        "two-axis overflowing area paints a vertical thumb"
    );
    assert!(
        !horizontal_thumbs(both_bounds, &painted).is_empty(),
        "two-axis overflowing area paints a horizontal thumb"
    );

    // Scroll BOTH to its bottom-right corner so both thumbs reach their far ends
    // and check that they still do not overlap at the corner.
    wheel(
        &mut cx,
        both_bounds.center(),
        ScrollDelta::Pixels(point(px(-10_000.), px(0.))),
        TouchPhase::Moved,
    );
    wheel(
        &mut cx,
        both_bounds.center(),
        ScrollDelta::Pixels(point(px(0.), px(-10_000.))),
        TouchPhase::Moved,
    );
    let painted_corner = painted_bounds(&mut cx);
    let v_thumbs = vertical_thumbs(both_bounds, &painted_corner);
    let h_thumbs = horizontal_thumbs(both_bounds, &painted_corner);
    let v_thumb = v_thumbs
        .first()
        .copied()
        .expect("vertical thumb still paints at bottom-right corner");
    let h_thumb = h_thumbs
        .first()
        .copied()
        .expect("horizontal thumb still paints at bottom-right corner");
    assert!(
        !thumbs_overlap(v_thumb, h_thumb),
        "vertical and horizontal scrollbar thumbs must not overlap at the corner: v={v_thumb:?}, h={h_thumb:?}"
    );
}

struct SingleAxisScrollbarAreas {
    h_overflow: ScrollHandle,
    h_fits: ScrollHandle,
    v_overflow: ScrollHandle,
    v_fits: ScrollHandle,
}

impl gpui::Render for SingleAxisScrollbarAreas {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let cell = |selector: &'static str,
                    id: &'static str,
                    handle: &ScrollHandle,
                    axes: ScrollAxes,
                    w: f32,
                    h: f32| {
            div()
                .debug_selector(move || selector.into())
                .w(px(150.))
                .h(px(100.))
                .flex_none()
                .child(
                    ScrollArea::new(id, handle)
                        .axes(axes)
                        .w(px(150.))
                        .h(px(100.))
                        .child(div().w(px(w)).h(px(h)).flex_none().bg(gpui::green())),
                )
        };
        v_flex()
            .size_full()
            .items_start()
            .gap(px(20.))
            .child(
                h_flex()
                    .gap(px(20.))
                    .child(cell(
                        "H_OVERFLOW",
                        "h-overflow",
                        &self.h_overflow,
                        ScrollAxes::Horizontal,
                        400.,
                        400.,
                    ))
                    .child(cell(
                        "H_FITS",
                        "h-fits",
                        &self.h_fits,
                        ScrollAxes::Horizontal,
                        100.,
                        400.,
                    )),
            )
            .child(
                h_flex()
                    .gap(px(20.))
                    .child(cell(
                        "V_OVERFLOW",
                        "v-overflow",
                        &self.v_overflow,
                        ScrollAxes::Vertical,
                        400.,
                        400.,
                    ))
                    .child(cell(
                        "V_FITS",
                        "v-fits",
                        &self.v_fits,
                        ScrollAxes::Vertical,
                        400.,
                        60.,
                    )),
            )
    }
}

#[gpui::test]
fn single_axis_areas_show_scrollbar_only_on_their_enabled_overflowing_axis(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    let mut cx = open_window(
        400.,
        300.,
        SingleAxisScrollbarAreas {
            h_overflow: ScrollHandle::new(),
            h_fits: ScrollHandle::new(),
            v_overflow: ScrollHandle::new(),
            v_fits: ScrollHandle::new(),
        },
        cx,
    );
    cx.update(|_, cx| cx.set_reduce_motion(true));
    draw_a_frame(&mut cx);

    let painted = painted_bounds(&mut cx);
    let h_overflow = cx.debug_bounds("H_OVERFLOW").expect("H_OVERFLOW draws");
    let h_fits = cx.debug_bounds("H_FITS").expect("H_FITS draws");
    let v_overflow = cx.debug_bounds("V_OVERFLOW").expect("V_OVERFLOW draws");
    let v_fits = cx.debug_bounds("V_FITS").expect("V_FITS draws");

    assert!(
        !horizontal_thumbs(h_overflow, &painted).is_empty(),
        "Horizontal area with wide content paints a horizontal thumb"
    );
    assert!(
        vertical_thumbs(h_overflow, &painted).is_empty(),
        "Horizontal area paints no vertical thumb even when content is tall"
    );

    assert!(
        horizontal_thumbs(h_fits, &painted).is_empty()
            && vertical_thumbs(h_fits, &painted).is_empty(),
        "Horizontal area whose width fits paints no scrollbars"
    );

    assert!(
        !vertical_thumbs(v_overflow, &painted).is_empty(),
        "Vertical area with tall content paints a vertical thumb"
    );
    assert!(
        horizontal_thumbs(v_overflow, &painted).is_empty(),
        "Vertical area paints no horizontal thumb even when content is wide"
    );

    assert!(
        vertical_thumbs(v_fits, &painted).is_empty()
            && horizontal_thumbs(v_fits, &painted).is_empty(),
        "Vertical area whose height fits paints no scrollbars"
    );
}

#[gpui::test]
fn diagonal_wheel_events_move_only_the_dominant_axis_on_both(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let handle = ScrollHandle::new();
    let mut cx = open_window(
        400.,
        400.,
        ConfiguredArea {
            handle: handle.clone(),
            axes: Some(ScrollAxes::Both),
            viewport: (150., 100.),
            content: (500., 500.),
        },
        cx,
    );
    draw_a_frame(&mut cx);
    let area = cx.debug_bounds("AREA").expect("the area draws");

    for (delta, expect_horizontal) in [
        (ScrollDelta::Pixels(point(px(-48.), px(-16.))), true),
        (ScrollDelta::Pixels(point(px(-16.), px(-48.))), false),
        (ScrollDelta::Lines(point(-3., -1.)), true),
        (ScrollDelta::Lines(point(-1., -3.)), false),
    ] {
        let before = handle.offset();
        wheel(&mut cx, area.center(), delta, TouchPhase::Moved);
        let after = handle.offset();
        if expect_horizontal {
            assert!(
                after.x < before.x,
                "horizontal-dominant {delta:?} should move x: {before:?} -> {after:?}"
            );
            assert_eq!(
                after.y, before.y,
                "horizontal-dominant {delta:?} must not move y: {before:?} -> {after:?}"
            );
        } else {
            assert_eq!(
                after.x, before.x,
                "vertical-dominant {delta:?} must not move x: {before:?} -> {after:?}"
            );
            assert!(
                after.y < before.y,
                "vertical-dominant {delta:?} should move y: {before:?} -> {after:?}"
            );
        }
    }
}

#[gpui::test]
fn wheel_keeps_no_gesture_state_between_events(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let handle = ScrollHandle::new();
    let mut cx = open_window(
        400.,
        400.,
        ConfiguredArea {
            handle: handle.clone(),
            axes: Some(ScrollAxes::Both),
            viewport: (150., 100.),
            content: (500., 500.),
        },
        cx,
    );
    draw_a_frame(&mut cx);
    let area = cx.debug_bounds("AREA").expect("the area draws");

    let horizontal = ScrollDelta::Pixels(point(px(-32.), px(-8.)));
    let vertical = ScrollDelta::Pixels(point(px(-8.), px(-32.)));

    // Start a horizontal gesture without sending TouchPhase::Ended; the next
    // mostly-vertical event must still move vertically right away.
    wheel(&mut cx, area.center(), horizontal, TouchPhase::Started);
    assert_eq!(handle.offset(), point(px(-32.), px(0.)));

    wheel(&mut cx, area.center(), horizontal, TouchPhase::Moved);
    assert_eq!(handle.offset(), point(px(-64.), px(0.)));

    wheel(&mut cx, area.center(), vertical, TouchPhase::Moved);
    assert_eq!(
        handle.offset(),
        point(px(-64.), px(-32.)),
        "mostly-vertical event right after a horizontal gesture moves vertically"
    );

    wheel(&mut cx, area.center(), horizontal, TouchPhase::Moved);
    assert_eq!(handle.offset(), point(px(-96.), px(-32.)));

    // A vertical line notch right after an unfinished horizontal pixel gesture
    // also moves vertically.
    let before_notch = handle.offset();
    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(-20.), px(0.))),
        TouchPhase::Started,
    );
    assert_eq!(
        handle.offset(),
        point(before_notch.x - px(20.), before_notch.y)
    );
    let after_h = handle.offset();
    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Lines(point(0., -1.)),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset().x, after_h.x);
    assert!(handle.offset().y < after_h.y);
}

struct NestedCard {
    handle: ScrollHandle,
    axes: Option<ScrollAxes>,
}

impl gpui::Render for NestedCard {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let mut inner = ScrollArea::new("nested-area", &self.handle)
            .w(px(200.))
            .h(px(100.))
            .child(div().w(px(500.)).h(px(300.)).flex_none());
        if let Some(axes) = self.axes {
            inner = inner.axes(axes);
        }
        v_flex()
            .w_full()
            .items_start()
            .child(div().h(px(100.)))
            .child(
                div()
                    .debug_selector(|| "INNER_AREA".into())
                    .w(px(200.))
                    .h(px(100.))
                    .child(inner),
            )
            .child(div().h(px(700.)))
    }
}

fn assert_nested_vertical_chaining(axes: Option<ScrollAxes>, cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let handle = ScrollHandle::new();
    let card = cx.update(|cx| {
        cx.new(|_| NestedCard {
            handle: handle.clone(),
            axes,
        })
    });
    let mut cx = open_window(400., 400., CardScroll::new(card), cx);
    draw_a_frame(&mut cx);

    let initial = cx.debug_bounds("INNER_AREA").expect("inner area draws");
    assert_eq!(handle.offset(), point(px(0.), px(0.)));

    // Wheel step consumed by the inner area does not scroll CardScroll.
    wheel(
        &mut cx,
        initial.center(),
        ScrollDelta::Pixels(point(px(0.), px(-60.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset().y, px(-60.));
    let after_step = cx.debug_bounds("INNER_AREA").expect("inner area draws");
    assert_near(
        after_step.origin.y,
        initial.origin.y,
        "CardScroll must not move while the inner ScrollArea consumes the wheel",
    );

    if axes == Some(ScrollAxes::Both) {
        wheel(
            &mut cx,
            after_step.center(),
            ScrollDelta::Pixels(point(px(-60.), px(0.))),
            TouchPhase::Moved,
        );
        assert_eq!(handle.offset(), point(px(-60.), px(-60.)));
        let after_h = cx.debug_bounds("INNER_AREA").expect("inner area draws");
        assert_near(
            after_h.origin.y,
            initial.origin.y,
            "CardScroll must not move when Both consumes a horizontal wheel event",
        );
    }

    // Reaching the inner area's bottom edge (-200) is still consumed by the area.
    wheel(
        &mut cx,
        after_step.center(),
        ScrollDelta::Pixels(point(px(0.), px(-10_000.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset().y, px(-200.));
    let at_bottom = cx.debug_bounds("INNER_AREA").expect("inner area draws");
    assert_near(
        at_bottom.origin.y,
        initial.origin.y,
        "the event that reaches the area's bottom edge does not also scroll CardScroll",
    );

    // Already at the bottom edge: the next downward wheel scrolls CardScroll.
    wheel(
        &mut cx,
        at_bottom.center(),
        ScrollDelta::Pixels(point(px(0.), px(-80.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset().y, px(-200.));
    let scrolled_card = cx.debug_bounds("INNER_AREA").expect("inner area draws");
    assert!(
        scrolled_card.origin.y < initial.origin.y - px(10.),
        "at the inner area's bottom edge, downward wheel must scroll CardScroll: {initial:?} -> {scrolled_card:?}"
    );

    // Scrolling back up is consumed by the inner area first (CardScroll stays put).
    wheel(
        &mut cx,
        scrolled_card.center(),
        ScrollDelta::Pixels(point(px(0.), px(60.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset().y, px(-140.));
    let after_up = cx.debug_bounds("INNER_AREA").expect("inner area draws");
    assert_near(
        after_up.origin.y,
        scrolled_card.origin.y,
        "CardScroll must not scroll while inner area scrolls back up",
    );

    // Reach the inner area's top edge (0); still consumed by the inner area.
    wheel(
        &mut cx,
        after_up.center(),
        ScrollDelta::Pixels(point(px(0.), px(10_000.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset().y, px(0.));
    let at_top = cx.debug_bounds("INNER_AREA").expect("inner area draws");
    assert_near(
        at_top.origin.y,
        scrolled_card.origin.y,
        "the event that reaches the area's top edge does not also scroll CardScroll",
    );

    // Already at the top edge: the next upward wheel scrolls CardScroll back up.
    wheel(
        &mut cx,
        at_top.center(),
        ScrollDelta::Pixels(point(px(0.), px(80.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset().y, px(0.));
    let restored = cx.debug_bounds("INNER_AREA").expect("inner area draws");
    assert!(
        restored.origin.y > scrolled_card.origin.y + px(10.),
        "at the inner area's top edge, upward wheel must scroll CardScroll: {scrolled_card:?} -> {restored:?}"
    );
}

#[gpui::test]
fn nested_vertical_scroll_area_inside_card_scroll_chains_at_edges(cx: &mut TestAppContext) {
    assert_nested_vertical_chaining(None, cx);
}

#[gpui::test]
fn nested_both_scroll_area_inside_card_scroll_chains_at_edges(cx: &mut TestAppContext) {
    assert_nested_vertical_chaining(Some(ScrollAxes::Both), cx);
}

#[gpui::test]
fn nested_horizontal_scroll_area_inside_card_scroll_passes_vertical_wheel_to_card(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    let handle = ScrollHandle::new();
    let card = cx.update(|cx| {
        cx.new(|_| NestedCard {
            handle: handle.clone(),
            axes: Some(ScrollAxes::Horizontal),
        })
    });
    let mut cx = open_window(400., 400., CardScroll::new(card), cx);
    draw_a_frame(&mut cx);

    let initial = cx.debug_bounds("INNER_AREA").expect("inner area draws");
    wheel(
        &mut cx,
        initial.center(),
        ScrollDelta::Pixels(point(px(-60.), px(0.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset(), point(px(-60.), px(0.)));
    let after_h = cx.debug_bounds("INNER_AREA").expect("inner area draws");
    assert_near(
        after_h.origin.y,
        initial.origin.y,
        "horizontal wheel consumed by Horizontal area does not scroll CardScroll",
    );

    wheel(
        &mut cx,
        after_h.center(),
        ScrollDelta::Pixels(point(px(0.), px(-80.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset(), point(px(-60.), px(0.)));
    let after_v = cx.debug_bounds("INNER_AREA").expect("inner area draws");
    assert!(
        after_v.origin.y < initial.origin.y - px(10.),
        "vertical wheel over a Horizontal area must pass through to CardScroll: {initial:?} -> {after_v:?}"
    );
}

struct VerticalItemsArea {
    handle: ScrollHandle,
}

impl gpui::Render for VerticalItemsArea {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        v_flex().size_full().items_start().child(
            div()
                .debug_selector(|| "AREA".into())
                .w(px(200.))
                .h(px(100.))
                .child(
                    ScrollArea::new("vertical-items", &self.handle)
                        .w(px(200.))
                        .h(px(100.))
                        .children((0..20).map(|ix| {
                            div()
                                .h(px(40.))
                                .debug_selector(move || format!("V_ITEM_{ix}"))
                        })),
                ),
        )
    }
}

#[gpui::test]
fn scroll_to_item_reveals_child_in_vertical_scroll_area(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let handle = ScrollHandle::new();
    let mut cx = open_window(
        400.,
        400.,
        VerticalItemsArea {
            handle: handle.clone(),
        },
        cx,
    );
    draw_a_frame(&mut cx);
    let area = cx.debug_bounds("AREA").expect("area draws");
    let before = cx.debug_bounds("V_ITEM_15").expect("item 15 draws");
    assert!(
        before.bottom() > area.bottom(),
        "item 15 starts below the viewport: {before:?} vs {area:?}"
    );

    handle.scroll_to_item(15);
    draw_a_frame(&mut cx);
    assert!(
        handle.offset().y < px(0.),
        "scroll_to_item moved vertical offset"
    );
    let revealed = cx.debug_bounds("V_ITEM_15").expect("item 15 draws");
    assert!(
        revealed.top() >= area.top() - px(0.5) && revealed.bottom() <= area.bottom() + px(0.5),
        "item 15 is revealed inside the vertical viewport: {revealed:?} vs {area:?}"
    );

    handle.scroll_to_item(0);
    draw_a_frame(&mut cx);
    let first = cx.debug_bounds("V_ITEM_0").expect("item 0 draws");
    assert!(
        first.top() >= area.top() - px(0.5) && first.bottom() <= area.bottom() + px(0.5),
        "item 0 is revealed again inside the vertical viewport: {first:?} vs {area:?}"
    );
}

struct BothItemsArea {
    handle: ScrollHandle,
}

impl gpui::Render for BothItemsArea {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        v_flex().size_full().items_start().child(
            div()
                .debug_selector(|| "AREA".into())
                .w(px(150.))
                .h(px(100.))
                .child(
                    ScrollArea::new("both-items", &self.handle)
                        .axes(ScrollAxes::Both)
                        .w(px(150.))
                        .h(px(100.))
                        .children((0..20).map(|ix| {
                            div()
                                .h(px(40.))
                                .w(px(80.))
                                .ml(px(ix as f32 * 25.))
                                .debug_selector(move || format!("B_ITEM_{ix}"))
                        })),
                ),
        )
    }
}

#[gpui::test]
fn scroll_to_item_reveals_child_in_both_axes_scroll_area(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let handle = ScrollHandle::new();
    let mut cx = open_window(
        400.,
        400.,
        BothItemsArea {
            handle: handle.clone(),
        },
        cx,
    );
    draw_a_frame(&mut cx);
    let area = cx.debug_bounds("AREA").expect("area draws");
    let before = cx.debug_bounds("B_ITEM_15").expect("item 15 draws");
    assert!(
        before.bottom() > area.bottom() && before.right() > area.right(),
        "item 15 starts outside the viewport on both axes: {before:?} vs {area:?}"
    );

    handle.scroll_to_item(15);
    draw_a_frame(&mut cx);
    assert!(
        handle.offset().y < px(0.) && handle.offset().x < px(0.),
        "scroll_to_item moved both axes: {:?}",
        handle.offset()
    );
    let revealed = cx.debug_bounds("B_ITEM_15").expect("item 15 draws");
    assert!(
        revealed.top() >= area.top() - px(0.5)
            && revealed.bottom() <= area.bottom() + px(0.5)
            && revealed.left() >= area.left() - px(0.5)
            && revealed.right() <= area.right() + px(0.5),
        "item 15 is revealed on both axes: {revealed:?} vs {area:?}"
    );

    handle.scroll_to_item(0);
    draw_a_frame(&mut cx);
    let first = cx.debug_bounds("B_ITEM_0").expect("item 0 draws");
    assert!(
        first.top() >= area.top() - px(0.5)
            && first.bottom() <= area.bottom() + px(0.5)
            && first.left() >= area.left() - px(0.5)
            && first.right() <= area.right() + px(0.5),
        "item 0 is revealed back on both axes: {first:?} vs {area:?}"
    );
}

fn open_mounted_configured_area(
    handle: &ScrollHandle,
    axes: ScrollAxes,
    cx: &mut TestAppContext,
) -> (WindowHandle<ConfiguredArea>, VisualTestContext) {
    let window = cx.open_window(size(px(400.), px(400.)), |_, _| ConfiguredArea {
        handle: handle.clone(),
        axes: Some(axes),
        viewport: (150., 100.),
        content: (500., 500.),
    });
    let mut visual_cx = VisualTestContext::from_window(window.into(), cx);
    visual_cx.update(|_, cx| cx.set_reduce_motion(true));
    draw_a_frame(&mut visual_cx);
    (window, visual_cx)
}

fn set_axes(window: WindowHandle<ConfiguredArea>, axes: ScrollAxes, cx: &mut VisualTestContext) {
    window
        .update(cx, |view, _, cx| {
            view.axes = Some(axes);
            cx.notify();
        })
        .expect("mounted view stays open");
    draw_a_frame(cx);
}

fn drag(cx: &mut VisualTestContext, start: Point<Pixels>, delta: Point<Pixels>) {
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    let end = start + delta;
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    draw_a_frame(cx);
}

#[gpui::test]
fn mounted_area_switching_vertical_to_horizontal_updates_scrollbar_resets_vertical_offset_and_scrolls_horizontally(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    let handle = ScrollHandle::new();
    let (window, mut cx) = open_mounted_configured_area(&handle, ScrollAxes::Vertical, cx);

    let area = cx.debug_bounds("AREA").expect("the area draws");
    let initial_painted = painted_bounds(&mut cx);
    assert!(
        !vertical_thumbs(area, &initial_painted).is_empty(),
        "initial Vertical area paints a vertical thumb"
    );
    assert!(
        horizontal_thumbs(area, &initial_painted).is_empty(),
        "initial Vertical area paints no horizontal thumb"
    );

    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(0.), px(-60.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset(), point(px(0.), px(-60.)));

    set_axes(window, ScrollAxes::Horizontal, &mut cx);

    let painted = painted_bounds(&mut cx);
    assert!(
        vertical_thumbs(area, &painted).is_empty(),
        "vertical thumb must not paint after switching to Horizontal: {painted:?}"
    );
    assert!(
        !horizontal_thumbs(area, &painted).is_empty(),
        "horizontal thumb must paint after switching to Horizontal: {painted:?}"
    );
    assert_eq!(
        handle.offset(),
        point(px(0.), px(0.)),
        "switching Vertical -> Horizontal must reset the vertical offset to zero"
    );
    let top_left = cx.debug_bounds("TOP_LEFT").expect("top-left marker draws");
    assert_near(
        top_left.top(),
        area.top(),
        "content returns to the top edge after vertical axis is turned off",
    );

    // Vertical wheel no longer scrolls; horizontal wheel scrolls horizontally.
    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(0.), px(-60.))),
        TouchPhase::Moved,
    );
    assert_eq!(
        handle.offset(),
        point(px(0.), px(0.)),
        "vertical wheel does not move a Horizontal area after switching"
    );

    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(-60.), px(0.))),
        TouchPhase::Moved,
    );
    assert_eq!(
        handle.offset(),
        point(px(-60.), px(0.)),
        "horizontal wheel moves horizontally after switching to Horizontal"
    );
}

#[gpui::test]
fn mounted_area_switching_both_to_vertical_resets_horizontal_offset_keeps_vertical_and_updates_scrollbars(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    let handle = ScrollHandle::new();
    let (window, mut cx) = open_mounted_configured_area(&handle, ScrollAxes::Both, cx);

    let area = cx.debug_bounds("AREA").expect("the area draws");
    let initial_painted = painted_bounds(&mut cx);
    assert!(
        !vertical_thumbs(area, &initial_painted).is_empty(),
        "initial Both area paints a vertical thumb"
    );
    assert!(
        !horizontal_thumbs(area, &initial_painted).is_empty(),
        "initial Both area paints a horizontal thumb"
    );

    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(-80.), px(0.))),
        TouchPhase::Moved,
    );
    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(0.), px(-60.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset(), point(px(-80.), px(-60.)));

    set_axes(window, ScrollAxes::Vertical, &mut cx);

    let painted = painted_bounds(&mut cx);
    assert!(
        !vertical_thumbs(area, &painted).is_empty(),
        "vertical thumb remains painted after switching Both -> Vertical"
    );
    assert!(
        horizontal_thumbs(area, &painted).is_empty(),
        "horizontal thumb must not paint after switching Both -> Vertical: {painted:?}"
    );
    assert_eq!(
        handle.offset(),
        point(px(0.), px(-60.)),
        "switching Both -> Vertical must reset horizontal offset to zero while keeping vertical offset"
    );
    let top_left = cx.debug_bounds("TOP_LEFT").expect("top-left marker draws");
    assert_near(
        top_left.left(),
        area.left(),
        "content returns to the left edge after horizontal axis is turned off",
    );
    assert_near(
        top_left.top(),
        area.top() - px(60.),
        "vertical content position is kept after switching Both -> Vertical",
    );

    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(-40.), px(0.))),
        TouchPhase::Moved,
    );
    assert_eq!(
        handle.offset(),
        point(px(0.), px(-60.)),
        "horizontal wheel does not move after switching Both -> Vertical"
    );

    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(0.), px(-40.))),
        TouchPhase::Moved,
    );
    assert_eq!(
        handle.offset(),
        point(px(0.), px(-100.)),
        "vertical wheel continues scrolling vertically after switching Both -> Vertical"
    );
}

#[gpui::test]
fn mounted_area_switching_vertical_to_both_shows_both_scrollbars_and_scrolls_both_axes(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    let handle = ScrollHandle::new();
    let (window, mut cx) = open_mounted_configured_area(&handle, ScrollAxes::Vertical, cx);

    let area = cx.debug_bounds("AREA").expect("the area draws");
    let initial_painted = painted_bounds(&mut cx);
    assert!(
        !vertical_thumbs(area, &initial_painted).is_empty(),
        "initial Vertical area paints a vertical thumb"
    );
    assert!(
        horizontal_thumbs(area, &initial_painted).is_empty(),
        "initial Vertical area paints no horizontal thumb"
    );

    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(0.), px(-60.))),
        TouchPhase::Moved,
    );
    assert_eq!(handle.offset(), point(px(0.), px(-60.)));

    set_axes(window, ScrollAxes::Both, &mut cx);

    let painted = painted_bounds(&mut cx);
    assert!(
        !vertical_thumbs(area, &painted).is_empty(),
        "vertical thumb remains painted after switching Vertical -> Both"
    );
    assert!(
        !horizontal_thumbs(area, &painted).is_empty(),
        "horizontal thumb must appear after switching Vertical -> Both: {painted:?}"
    );
    assert_eq!(
        handle.offset(),
        point(px(0.), px(-60.)),
        "switching Vertical -> Both keeps the existing vertical offset"
    );

    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(-50.), px(0.))),
        TouchPhase::Moved,
    );
    assert_eq!(
        handle.offset(),
        point(px(-50.), px(-60.)),
        "horizontal wheel scrolls horizontally after switching Vertical -> Both"
    );

    wheel(
        &mut cx,
        area.center(),
        ScrollDelta::Pixels(point(px(0.), px(-40.))),
        TouchPhase::Moved,
    );
    assert_eq!(
        handle.offset(),
        point(px(-50.), px(-100.)),
        "vertical wheel continues scrolling vertically after switching Vertical -> Both"
    );
}

#[gpui::test]
fn dragging_old_vertical_thumb_does_nothing_after_switching_to_horizontal(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let handle = ScrollHandle::new();
    let (window, mut cx) = open_mounted_configured_area(&handle, ScrollAxes::Vertical, cx);

    let area = cx.debug_bounds("AREA").expect("the area draws");
    let initial_painted = painted_bounds(&mut cx);
    let initial_v_thumb = vertical_thumbs(area, &initial_painted)
        .first()
        .copied()
        .expect("initial Vertical area paints a vertical thumb");

    // Verify headless thumb dragging works before the axis switch.
    drag(&mut cx, initial_v_thumb.center(), point(px(0.), px(15.)));
    assert!(
        handle.offset().y < px(0.),
        "dragging the active vertical thumb moves the vertical offset: {:?}",
        handle.offset()
    );
    let scrolled_painted = painted_bounds(&mut cx);
    let old_v_thumb = vertical_thumbs(area, &scrolled_painted)
        .first()
        .copied()
        .expect("vertical thumb still paints after drag");

    set_axes(window, ScrollAxes::Horizontal, &mut cx);

    let offset_after_switch = handle.offset();
    drag(&mut cx, old_v_thumb.center(), point(px(0.), px(40.)));
    assert_eq!(
        handle.offset(),
        offset_after_switch,
        "dragging where the old vertical thumb was must do nothing after switching to Horizontal"
    );

    drag(&mut cx, initial_v_thumb.center(), point(px(0.), px(40.)));
    assert_eq!(
        handle.offset(),
        offset_after_switch,
        "dragging at the top of the old vertical track must do nothing after switching to Horizontal"
    );
}

#[gpui::test]
fn dragging_old_horizontal_thumb_does_nothing_after_switching_both_to_vertical(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    let handle = ScrollHandle::new();
    let (window, mut cx) = open_mounted_configured_area(&handle, ScrollAxes::Both, cx);

    let area = cx.debug_bounds("AREA").expect("the area draws");
    let initial_painted = painted_bounds(&mut cx);
    let initial_h_thumb = horizontal_thumbs(area, &initial_painted)
        .first()
        .copied()
        .expect("initial Both area paints a horizontal thumb");

    // Verify headless horizontal thumb dragging works before the axis switch.
    drag(&mut cx, initial_h_thumb.center(), point(px(15.), px(0.)));
    assert!(
        handle.offset().x < px(0.),
        "dragging the active horizontal thumb moves the horizontal offset: {:?}",
        handle.offset()
    );
    let scrolled_painted = painted_bounds(&mut cx);
    let old_h_thumb = horizontal_thumbs(area, &scrolled_painted)
        .first()
        .copied()
        .expect("horizontal thumb still paints after drag");

    set_axes(window, ScrollAxes::Vertical, &mut cx);

    let offset_after_switch = handle.offset();
    drag(&mut cx, old_h_thumb.center(), point(px(40.), px(0.)));
    assert_eq!(
        handle.offset(),
        offset_after_switch,
        "dragging where the old horizontal thumb was must do nothing after switching Both -> Vertical"
    );

    drag(&mut cx, initial_h_thumb.center(), point(px(40.), px(0.)));
    assert_eq!(
        handle.offset(),
        offset_after_switch,
        "dragging at the start of the old horizontal track must do nothing after switching Both -> Vertical"
    );
}
