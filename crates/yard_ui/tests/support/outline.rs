//! What a raised surface paints over its own outline, read from the painted
//! quads of a frame in paint order, whatever elements drew them.

use super::quads::reconstruct_quads;
use gpui::{Bounds, Hsla, Point, Quad, ScaledPixels, point};

/// Quads that draw a border of `color` on all four sides around `at`.
pub fn outlines_around(scene: &[Quad], at: Point<ScaledPixels>, color: Hsla) -> Vec<Quad> {
    reconstruct_quads(scene)
        .into_iter()
        .filter(|quad| {
            let widths = quad.border_widths;
            quad.border_color == color
                && [widths.top, widths.right, widths.bottom, widths.left]
                    .iter()
                    .all(|width| width.as_f32() > 0.)
                && quad.bounds.contains(&at)
        })
        .collect()
}

/// Quads that fill the bounds of `outline` with an opaque background.
pub fn surfaces_of(scene: &[Quad], outline: &Quad) -> Vec<Quad> {
    reconstruct_quads(scene)
        .into_iter()
        .filter(|quad| quad.bounds == outline.bounds && !quad.background.is_transparent())
        .collect()
}

/// The outline is one pixel wide on every side, over one surface with
/// `background` and the outline's corners.
pub fn assert_one_frame(scene: &[Quad], outline: &Quad, background: Hsla, scale: f32) {
    let widths = outline.border_widths;
    for width in [widths.top, widths.right, widths.bottom, widths.left] {
        assert_eq!(
            width.as_f32() / scale,
            1.,
            "the outline is one pixel wide: {outline:?}"
        );
    }
    let surfaces: Vec<_> = surfaces_of(scene, outline)
        .into_iter()
        .map(|surface| (surface.background, surface.corner_radii))
        .collect();
    assert_eq!(
        surfaces,
        [(background.into(), outline.corner_radii)],
        "one surface fills the outline with its background and corners"
    );
}

/// Some of `rows` cross the top edge inside the outline, and some the bottom.
pub fn assert_rows_cut_by_edges(rows: &[Quad], outline: &Quad) {
    let cut = |y: ScaledPixels| {
        rows.iter()
            .any(|row| row.bounds.top() < y && y < row.bounds.bottom())
    };
    let inside = inside(outline);
    assert!(
        cut(inside.top()) && cut(inside.bottom()),
        "rows must be cut by the top and bottom edges of {:?}",
        outline.bounds
    );
}

/// The area inside the border of `outline`.
pub fn inside(outline: &Quad) -> Bounds<ScaledPixels> {
    let (bounds, widths) = (outline.bounds, outline.border_widths);
    Bounds::from_corners(
        point(bounds.left() + widths.left, bounds.top() + widths.top),
        point(
            bounds.right() - widths.right,
            bounds.bottom() - widths.bottom,
        ),
    )
}

/// Whether `inner` lies within `outer`, to half a device pixel.
pub fn within(inner: Bounds<ScaledPixels>, outer: Bounds<ScaledPixels>) -> bool {
    inner.left().as_f32() >= outer.left().as_f32() - 0.5
        && inner.top().as_f32() >= outer.top().as_f32() - 0.5
        && inner.right().as_f32() <= outer.right().as_f32() + 0.5
        && inner.bottom().as_f32() <= outer.bottom().as_f32() + 0.5
}

/// The outline stays inside `room`, and the lowest of `rows` is painted whole
/// inside the outline.
pub fn assert_inside_with_last_row_whole(
    rows: &[Quad],
    outline: &Quad,
    room: Bounds<ScaledPixels>,
) {
    assert!(
        within(outline.bounds, room),
        "the outline {:?} must stay inside the window's margin {room:?}",
        outline.bounds
    );
    let last = rows
        .iter()
        .max_by(|a, b| {
            a.bounds
                .bottom()
                .as_f32()
                .total_cmp(&b.bounds.bottom().as_f32())
        })
        .expect("rows are painted");
    assert!(
        within(last.bounds, last.content_mask.bounds) && within(last.bounds, inside(outline)),
        "scrolled to the end, the last row {:?} (mask {:?}) must be whole inside the outline {:?}",
        last.bounds,
        last.content_mask.bounds,
        inside(outline)
    );
}

/// The last quad painted over `at` with a visible colour, and that colour.
pub fn topmost_at(scene: &[Quad], at: Point<ScaledPixels>) -> Option<(Quad, Hsla)> {
    scene.iter().rev().find_map(|quad| {
        if !quad
            .bounds
            .intersect(&quad.content_mask.bounds)
            .contains(&at)
        {
            return None;
        }
        if !inside(quad).contains(&at) && quad.border_color.a > 0. {
            return Some((*quad, quad.border_color));
        }
        quad.background
            .as_solid()
            .filter(|color| color.a > 0.)
            .map(|color| (*quad, color))
    })
}

/// Points in the middle of the outline's stroke along each edge, away from
/// the rounded corners.
fn stroke_points(outline: &Quad) -> Vec<(&'static str, Point<ScaledPixels>)> {
    let (bounds, widths) = (outline.bounds, outline.border_widths);
    let along = |start: ScaledPixels, length: ScaledPixels| {
        [0.25, 0.5, 0.75].map(|fraction| start + length * fraction)
    };
    let mut points = Vec::new();
    for x in along(bounds.left(), bounds.size.width) {
        points.push(("top", point(x, bounds.top() + widths.top * 0.5)));
        points.push(("bottom", point(x, bounds.bottom() - widths.bottom * 0.5)));
    }
    for y in along(bounds.top(), bounds.size.height) {
        points.push(("left", point(bounds.left() + widths.left * 0.5, y)));
        points.push(("right", point(bounds.right() - widths.right * 0.5, y)));
    }
    points
}

/// Along each edge, the last quad painted over the stroke is the outline.
pub fn assert_outline_on_top(scene: &[Quad], outline: &Quad, label: &str) {
    for (edge, at) in stroke_points(outline) {
        let (quad, color) = topmost_at(scene, at)
            .unwrap_or_else(|| panic!("{label}: nothing is painted on the {edge} edge at {at:?}"));
        assert!(
            quad.bounds == outline.bounds && color == outline.border_color,
            "{label}: on the {edge} edge at {at:?} the last quad painted is {color:?} \
             from a quad at {:?} (mask {:?}), not the outline {:?} at {:?}",
            quad.bounds,
            quad.content_mask.bounds,
            outline.border_color,
            outline.bounds,
        );
    }
}
