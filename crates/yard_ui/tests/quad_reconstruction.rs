#[path = "support/quads.rs"]
mod quads;

use gpui::{
    Background, BorderStyle, Bounds, ContentMask, Corners, Edges, Hsla, Quad, ScaledPixels, hsla,
    point,
};

fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<ScaledPixels> {
    Bounds::from_corners(
        point(ScaledPixels::from(x), ScaledPixels::from(y)),
        point(ScaledPixels::from(x + w), ScaledPixels::from(y + h)),
    )
}

fn plain_quad(
    order: u32,
    bounds: Bounds<ScaledPixels>,
    mask: Bounds<ScaledPixels>,
    bg: Hsla,
    border: Hsla,
) -> Quad {
    Quad {
        order,
        bounds,
        content_mask: ContentMask { bounds: mask },
        background: Background::from(bg),
        border_color: border,
        corner_radii: Corners::default(),
        border_widths: Edges::default(),
        border_style: BorderStyle::Solid,
    }
}

fn rounded_quad(
    order: u32,
    bounds: Bounds<ScaledPixels>,
    mask: Bounds<ScaledPixels>,
    bg: Hsla,
    border: Hsla,
    width: f32,
    radius: f32,
) -> Quad {
    Quad {
        order,
        bounds,
        content_mask: ContentMask { bounds: mask },
        background: Background::from(bg),
        border_color: border,
        corner_radii: Corners::all(ScaledPixels::from(radius)),
        border_widths: Edges::all(ScaledPixels::from(width)),
        border_style: BorderStyle::Solid,
    }
}

fn rounded_strips(
    bounds: Bounds<ScaledPixels>,
    width: f32,
    radius: f32,
) -> [Bounds<ScaledPixels>; 4] {
    let diag = (bounds.size.width.as_f32().powi(2) + bounds.size.height.as_f32().powi(2)).sqrt();
    let cos = bounds.size.height.as_f32() / diag;
    let sin = bounds.size.width.as_f32() / diag;
    let inset_x = width.max(radius - (radius - width) * cos) + 1.0;
    let inset_y = width.max(radius - (radius - width) * sin) + 1.0;
    let inner = Bounds::from_corners(
        point(
            ScaledPixels::from(bounds.left().as_f32() + inset_x),
            ScaledPixels::from(bounds.top().as_f32() + inset_y),
        ),
        point(
            ScaledPixels::from(bounds.right().as_f32() - inset_x),
            ScaledPixels::from(bounds.bottom().as_f32() - inset_y),
        ),
    );
    [
        Bounds::from_corners(bounds.origin, point(bounds.right(), inner.top())),
        Bounds::from_corners(point(bounds.left(), inner.bottom()), bounds.bottom_right()),
        Bounds::from_corners(point(bounds.left(), inner.top()), inner.bottom_left()),
        Bounds::from_corners(inner.top_right(), point(bounds.right(), inner.bottom())),
    ]
}

#[test]
fn merges_complete_plain_and_rounded_quads() {
    let bg = hsla(0.5, 0.5, 0.5, 1.0);
    let border = hsla(0.1, 0.8, 0.4, 1.0);
    let b = rect(10.0, 20.0, 100.0, 60.0);

    let plain = [
        plain_quad(1, b, rect(12.0, 22.0, 96.0, 56.0), bg, border),
        plain_quad(2, b, rect(10.0, 20.0, 100.0, 2.0), border, border),
        plain_quad(3, b, rect(10.0, 78.0, 100.0, 2.0), border, border),
        plain_quad(4, b, rect(10.0, 22.0, 2.0, 56.0), border, border),
        plain_quad(5, b, rect(108.0, 22.0, 2.0, 56.0), border, border),
    ];
    let merged = quads::reconstruct_quads(&plain);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].background, Background::from(bg));
    assert_eq!(merged[0].border_color, border);
    assert_eq!(merged[0].border_widths, Edges::all(ScaledPixels::from(2.0)));

    let strips = rounded_strips(b, 2.0, 8.0);
    let inner = Bounds::from_corners(
        point(strips[2].right(), strips[0].bottom()),
        point(strips[3].left(), strips[1].top()),
    );
    let rounded = [
        plain_quad(10, b, inner, bg, border),
        rounded_quad(11, b, strips[0], bg, border, 2.0, 8.0),
        rounded_quad(12, b, strips[1], bg, border, 2.0, 8.0),
        rounded_quad(13, b, strips[2], bg, border, 2.0, 8.0),
        rounded_quad(14, b, strips[3], bg, border, 2.0, 8.0),
    ];
    let merged = quads::reconstruct_quads(&rounded);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].border_widths, Edges::all(ScaledPixels::from(2.0)));
    assert_eq!(
        merged[0].corner_radii,
        Corners::all(ScaledPixels::from(8.0))
    );
}

#[test]
fn rejects_duplicate_strips() {
    let bg = hsla(0.5, 0.5, 0.5, 1.0);
    let border = hsla(0.1, 0.8, 0.4, 1.0);
    let b = rect(10.0, 20.0, 100.0, 60.0);
    let strips = rounded_strips(b, 2.0, 8.0);

    // Two identical top strips for a shaded/rounded quad must not collapse to one.
    let dup_shaded = [
        rounded_quad(1, b, strips[0], bg, border, 2.0, 8.0),
        rounded_quad(2, b, strips[0], bg, border, 2.0, 8.0),
    ];
    assert_eq!(quads::reconstruct_quads(&dup_shaded).len(), 2);

    // Two identical top strips for a plain border must not collapse to one.
    let dup_plain = [
        plain_quad(1, b, rect(10.0, 20.0, 100.0, 2.0), border, border),
        plain_quad(2, b, rect(10.0, 20.0, 100.0, 2.0), border, border),
    ];
    assert_eq!(quads::reconstruct_quads(&dup_plain).len(), 2);
}

#[test]
fn zeroes_missing_sides_on_incomplete_rounded_frame() {
    let bg = hsla(0.5, 0.5, 0.5, 1.0);
    let border = hsla(0.1, 0.8, 0.4, 1.0);
    let b = rect(10.0, 20.0, 100.0, 60.0);
    let strips = rounded_strips(b, 2.0, 8.0);

    // Only the top strip is retained; bottom, left, and right must be zeroed.
    let only_top = [rounded_quad(1, b, strips[0], bg, border, 2.0, 8.0)];
    let merged = quads::reconstruct_quads(&only_top);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].border_widths.top, ScaledPixels::from(2.0));
    assert_eq!(merged[0].border_widths.bottom, ScaledPixels::from(0.0));
    assert_eq!(merged[0].border_widths.left, ScaledPixels::from(0.0));
    assert_eq!(merged[0].border_widths.right, ScaledPixels::from(0.0));
}

#[test]
fn leaves_partial_rounded_fill_unmerged() {
    let bg = hsla(0.5, 0.5, 0.5, 1.0);
    let transparent = hsla(0.0, 0.0, 0.0, 0.0);
    let b = rect(10.0, 20.0, 100.0, 60.0);
    let strips = rounded_strips(b, 0.0, 8.0);
    let inner = Bounds::from_corners(
        point(strips[2].right(), strips[0].bottom()),
        point(strips[3].left(), strips[1].top()),
    );

    let partial = [
        plain_quad(1, b, inner, bg, transparent),
        rounded_quad(2, b, strips[0], bg, transparent, 0.0, 8.0),
        rounded_quad(3, b, strips[1], bg, transparent, 0.0, 8.0),
    ];
    assert_eq!(quads::reconstruct_quads(&partial).len(), 3);
}

#[test]
fn rejects_overlapping_out_of_order_and_unrelated_strips_and_interiors() {
    let bg = hsla(0.5, 0.5, 0.5, 1.0);
    let border = hsla(0.1, 0.8, 0.4, 1.0);
    let b = rect(10.0, 20.0, 100.0, 60.0);

    // Overlapping top and left strips on a plain border must not merge.
    let overlapping = [
        plain_quad(1, b, rect(10.0, 20.0, 100.0, 4.0), border, border),
        plain_quad(2, b, rect(10.0, 20.0, 4.0, 56.0), border, border),
    ];
    assert_eq!(quads::reconstruct_quads(&overlapping).len(), 2);

    // Out-of-order strips at the same draw order (bottom before top) must not merge.
    let out_of_order = [
        plain_quad(1, b, rect(10.0, 78.0, 100.0, 2.0), border, border),
        plain_quad(1, b, rect(10.0, 20.0, 100.0, 2.0), border, border),
    ];
    assert_eq!(quads::reconstruct_quads(&out_of_order).len(), 2);

    // Unrelated preceding interior quad whose mask leaves a gap must not be absorbed.
    let unrelated_interior = [
        plain_quad(1, b, rect(20.0, 30.0, 80.0, 40.0), bg, border),
        plain_quad(2, b, rect(10.0, 20.0, 100.0, 2.0), border, border),
    ];
    let merged = quads::reconstruct_quads(&unrelated_interior);
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].background, Background::from(bg));
    assert_eq!(merged[1].border_widths.top, ScaledPixels::from(2.0));

    // Shaded strips with non-monotonic draw order must not merge.
    let strips = rounded_strips(b, 2.0, 8.0);
    let reversed_order = [
        rounded_quad(5, b, strips[0], bg, border, 2.0, 8.0),
        rounded_quad(4, b, strips[1], bg, border, 2.0, 8.0),
    ];
    assert_eq!(quads::reconstruct_quads(&reversed_order).len(), 2);

    // Clipped/ambiguous strip overlapping both top and bottom regions stays unmerged.
    let ambiguous = [
        rounded_quad(1, b, strips[0], bg, border, 2.0, 8.0),
        rounded_quad(2, b, b, bg, border, 2.0, 8.0),
    ];
    assert_eq!(quads::reconstruct_quads(&ambiguous).len(), 2);
}

#[test]
fn merges_gpui_scene_sorted_split_order_strips_and_rejects_ambiguous_frames() {
    let bg = hsla(0.5, 0.5, 0.5, 0.0);
    let border = hsla(0.1, 0.8, 0.4, 1.0);
    let b = rect(32.0, 32.0, 240.0, 100.0);
    let strips = rounded_strips(b, 2.0, 16.0);

    // Matches GPUI's `Scene::finish()` output when an earlier overlapping
    // element bumps only the Left strip's DrawOrder from 2 to 3.
    let split = [
        rounded_quad(2, b, strips[0], bg, border, 2.0, 16.0),
        rounded_quad(2, b, strips[1], bg, border, 2.0, 16.0),
        rounded_quad(2, b, strips[3], bg, border, 2.0, 16.0),
        rounded_quad(3, b, strips[2], bg, border, 2.0, 16.0),
    ];
    let merged = quads::reconstruct_quads(&split);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].border_widths, Edges::all(ScaledPixels::from(2.0)));

    // Two identical open frames both missing Left make a later Left strip
    // ambiguous; it must not silently attach to either frame.
    let ambiguous_two_frames = [
        rounded_quad(1, b, strips[0], bg, border, 2.0, 16.0),
        rounded_quad(2, b, strips[0], bg, border, 2.0, 16.0),
        rounded_quad(3, b, strips[2], bg, border, 2.0, 16.0),
    ];
    assert_eq!(quads::reconstruct_quads(&ambiguous_two_frames).len(), 3);
}

#[test]
fn rejects_a_sliver_with_three_complete_sides() {
    let b = rect(10., 20., 100., 60.);
    let mut strips = rounded_strips(b, 2., 8.);
    strips[0].size.width = ScaledPixels::from(1.);
    let frame = strips.map(|mask| {
        rounded_quad(
            1,
            b,
            mask,
            hsla(0., 0., 0., 0.),
            hsla(0., 0., 0., 1.),
            2.,
            8.,
        )
    });
    let merged = quads::reconstruct_quads(&frame);
    assert!(merged.len() > 1);
    assert!(
        merged
            .iter()
            .all(|q| q.border_widths != Edges::all(ScaledPixels::from(2.)))
    );
}

#[test]
fn rejects_an_interior_aligned_only_with_the_top() {
    let b = rect(10., 20., 100., 60.);
    let bg = hsla(0.5, 0.5, 0.5, 1.);
    let border = hsla(0., 0., 0., 1.);
    let strips = rounded_strips(b, 2., 8.);
    let interior = rect(30., strips[0].bottom().as_f32(), 50., 20.);
    let mut frame = vec![plain_quad(1, b, interior, bg, border)];
    frame.extend(strips.map(|mask| rounded_quad(2, b, mask, bg, border, 2., 8.)));
    let merged = quads::reconstruct_quads(&frame);
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].content_mask.bounds, interior);
}

#[test]
fn merges_strips_and_interior_clipped_by_one_rectangle() {
    let b = rect(10., 20., 100., 60.);
    let clip = rect(12., 21., 96., 58.);
    let bg = hsla(0.5, 0.5, 0.5, 1.);
    let border = hsla(0., 0., 0., 1.);
    let strips = rounded_strips(b, 2., 8.);
    let inner = Bounds::from_corners(strips[2].top_right(), strips[3].bottom_left());
    let mut frame = vec![plain_quad(1, b, inner.intersect(&clip), bg, border)];
    frame.extend(strips.map(|mask| rounded_quad(2, b, mask.intersect(&clip), bg, border, 2., 8.)));
    let merged = quads::reconstruct_quads(&frame);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].content_mask.bounds, clip);
}
