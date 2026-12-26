//! Reconstructs logical `gpui::Quad` primitives from the split strip quads
//! emitted by GPUI 0.3's `Window::insert_quad`.
//!
//! In GPUI 0.3, any bordered or rounded quad with a non-empty interior is
//! pushed into the scene as an optional interior background quad followed by up
//! to four consecutive strip quads (top, bottom, left, right) clipped via
//! `content_mask`:
//! - For plain borders (`corner_radii == 0 && border_style == Solid &&
//!   (!has_background || border_color.is_opaque())`), each strip has
//!   `background = border_color` and `border_widths = Edges::default()`.
//! - For rounded, dashed, or translucent borders, or rounded borderless fills,
//!   each strip keeps the full original `Quad` fields and only varies
//!   `content_mask`.
//!
//! Reconstruction validates mask geometry, disjointness, monotonic `(Top,
//! Bottom, Left, Right)` ordering, and interior alignment: duplicate,
//! overlapping, out-of-order, or unrelated strips are left unmerged, and any
//! missing side zeroes its reported `border_width` rather than fabricating
//! coverage from a single retained strip.

use gpui::{BorderStyle, Bounds, ContentMask, Corners, Edges, Hsla, Quad, ScaledPixels, point};

const EPS: f32 = 0.5;

fn approx_eq(a: ScaledPixels, b: ScaledPixels) -> bool {
    (a.as_f32() - b.as_f32()).abs() <= EPS
}

fn is_transparent(color: Hsla) -> bool {
    color.a <= f32::EPSILON
}

fn is_zero_edges(edges: &Edges<ScaledPixels>) -> bool {
    edges.top.as_f32() == 0.0
        && edges.right.as_f32() == 0.0
        && edges.bottom.as_f32() == 0.0
        && edges.left.as_f32() == 0.0
}

fn is_zero_corners(corners: &Corners<ScaledPixels>) -> bool {
    corners.top_left.as_f32() == 0.0
        && corners.top_right.as_f32() == 0.0
        && corners.bottom_right.as_f32() == 0.0
        && corners.bottom_left.as_f32() == 0.0
}

fn same_meta_for_plain(a: &Quad, b: &Quad) -> bool {
    a.bounds == b.bounds
        && a.border_color == b.border_color
        && a.border_style == BorderStyle::Solid
        && b.border_style == BorderStyle::Solid
        && is_zero_edges(&a.border_widths)
        && is_zero_edges(&b.border_widths)
        && is_zero_corners(&a.corner_radii)
        && is_zero_corners(&b.corner_radii)
}

fn same_meta_for_shaded(a: &Quad, b: &Quad) -> bool {
    a.bounds == b.bounds
        && a.background == b.background
        && a.border_color == b.border_color
        && a.border_style == b.border_style
        && a.border_widths == b.border_widths
        && a.corner_radii == b.corner_radii
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StripSide {
    Top,
    Bottom,
    Left,
    Right,
}

fn side_index(side: StripSide) -> usize {
    match side {
        StripSide::Top => 0,
        StripSide::Bottom => 1,
        StripSide::Left => 2,
        StripSide::Right => 3,
    }
}

/// Returns whether `a` and `b` overlap with positive area beyond `EPS`.
fn masks_overlap(a: Bounds<ScaledPixels>, b: Bounds<ScaledPixels>) -> bool {
    let overlap_x =
        a.right().as_f32().min(b.right().as_f32()) - a.left().as_f32().max(b.left().as_f32());
    let overlap_y =
        a.bottom().as_f32().min(b.bottom().as_f32()) - a.top().as_f32().max(b.top().as_f32());
    overlap_x > EPS && overlap_y > EPS
}

/// Returns whether `inner` sits within `outer` up to `EPS`.
fn mask_within(inner: Bounds<ScaledPixels>, outer: Bounds<ScaledPixels>) -> bool {
    inner.left().as_f32() >= outer.left().as_f32() - EPS
        && inner.right().as_f32() <= outer.right().as_f32() + EPS
        && inner.top().as_f32() >= outer.top().as_f32() - EPS
        && inner.bottom().as_f32() <= outer.bottom().as_f32() + EPS
        && !inner.is_empty()
}

/// Mirrors `gpui::Window::largest_border_interior` for shaded/rounded quads.
fn largest_border_interior(quad: &Quad) -> Bounds<ScaledPixels> {
    let size = quad.bounds.size;
    let diagonal = (size.width.as_f32() * size.width.as_f32()
        + size.height.as_f32() * size.height.as_f32())
    .sqrt();
    if diagonal == 0.0 {
        return Bounds::default();
    }
    let cos = size.height.as_f32() / diagonal;
    let sin = size.width.as_f32() / diagonal;
    let corner_inset = |radius: ScaledPixels, width_x: ScaledPixels, width_y: ScaledPixels| {
        let r = radius.as_f32();
        let wx = width_x.as_f32();
        let wy = width_y.as_f32();
        point(
            ScaledPixels::from(wx.max(r - (r - wx) * cos)),
            ScaledPixels::from(wy.max(r - (r - wy) * sin)),
        )
    };
    let radii = &quad.corner_radii;
    let widths = &quad.border_widths;
    let top_left = corner_inset(radii.top_left, widths.left, widths.top);
    let top_right = corner_inset(radii.top_right, widths.right, widths.top);
    let bottom_right = corner_inset(radii.bottom_right, widths.right, widths.bottom);
    let bottom_left = corner_inset(radii.bottom_left, widths.left, widths.bottom);
    let aa = point(ScaledPixels::from(1.0), ScaledPixels::from(1.0));
    Bounds::from_corners(
        quad.bounds.origin + point(top_left.x.max(bottom_left.x), top_left.y.max(top_right.y)) + aa,
        quad.bounds.bottom_right()
            - point(
                top_right.x.max(bottom_right.x),
                bottom_left.y.max(bottom_right.y),
            )
            - aa,
    )
}

fn expected_strips(
    outer: Bounds<ScaledPixels>,
    inner: Bounds<ScaledPixels>,
) -> [Bounds<ScaledPixels>; 4] {
    [
        // Top
        Bounds::from_corners(outer.origin, point(outer.right(), inner.top())),
        // Bottom
        Bounds::from_corners(point(outer.left(), inner.bottom()), outer.bottom_right()),
        // Left
        Bounds::from_corners(point(outer.left(), inner.top()), inner.bottom_left()),
        // Right
        Bounds::from_corners(inner.top_right(), point(outer.right(), inner.bottom())),
    ]
}

fn rect_approx_eq(a: Bounds<ScaledPixels>, b: Bounds<ScaledPixels>) -> bool {
    approx_eq(a.left(), b.left())
        && approx_eq(a.top(), b.top())
        && approx_eq(a.right(), b.right())
        && approx_eq(a.bottom(), b.bottom())
}

fn classify_plain_strip(quad: &Quad) -> Option<(StripSide, ScaledPixels)> {
    if !is_zero_edges(&quad.border_widths)
        || !is_zero_corners(&quad.corner_radii)
        || quad.border_style != BorderStyle::Solid
        || is_transparent(quad.border_color)
        || quad.background.as_solid() != Some(quad.border_color)
    {
        return None;
    }
    let b = quad.bounds;
    let m = quad.content_mask.bounds;
    if !mask_within(m, b) {
        return None;
    }
    let touches_top = approx_eq(m.top(), b.top());
    let touches_bottom = approx_eq(m.bottom(), b.bottom());
    let touches_left = approx_eq(m.left(), b.left());
    let touches_right = approx_eq(m.right(), b.right());

    let clip_top = touches_top && m.bottom().as_f32() < b.bottom().as_f32() - EPS;
    let clip_bottom = touches_bottom && m.top().as_f32() > b.top().as_f32() + EPS;
    let clip_left = touches_left && m.right().as_f32() < b.right().as_f32() - EPS;
    let clip_right = touches_right && m.left().as_f32() > b.left().as_f32() + EPS;

    match (clip_top, clip_bottom, clip_left, clip_right) {
        (true, false, false, false) => Some((StripSide::Top, m.bottom() - b.top())),
        (false, true, false, false) => Some((StripSide::Bottom, b.bottom() - m.top())),
        (false, false, true, false) => Some((StripSide::Left, m.right() - b.left())),
        (false, false, false, true) => Some((StripSide::Right, b.right() - m.left())),
        _ => None,
    }
}

/// Classifies a shaded/rounded strip against the exact strip geometry emitted
/// by `insert_quad` (allowing ancestor clipping so `m` may be a non-empty
/// sub-rectangle of the expected strip, while still rejecting wrong-side or
/// overlapping masks).
fn classify_shaded_strip(quad: &Quad, expected: &[Bounds<ScaledPixels>; 4]) -> Option<StripSide> {
    let m = quad.content_mask.bounds;
    if !mask_within(m, quad.bounds) {
        return None;
    }
    // Prefer exact matches first, then strict sub-rectangles (clipped by an ancestor).
    for side in [
        StripSide::Top,
        StripSide::Bottom,
        StripSide::Left,
        StripSide::Right,
    ] {
        let exp = expected[side_index(side)];
        if !exp.is_empty() && rect_approx_eq(m, exp) {
            return Some(side);
        }
    }
    let matches: Vec<StripSide> = [
        StripSide::Top,
        StripSide::Bottom,
        StripSide::Left,
        StripSide::Right,
    ]
    .into_iter()
    .filter(|side| {
        let exp = expected[side_index(*side)];
        !exp.is_empty() && mask_within(m, exp)
    })
    .collect();
    // Reject ambiguous masks that could fit more than one expected strip.
    (matches.len() == 1).then(|| matches[0])
}

// GPUI intersects each strip and the interior with the very same ancestor
// clip. Their bounding union is the smallest possible such clip. A union on
// its own would invent coverage between unrelated pieces.
struct Frame {
    sample: Quad,
    plain: bool,
    widths: Edges<ScaledPixels>,
    indices: [Option<usize>; 4],
    first: usize,
    last_order: u32,
    last_side: usize,
    clip: Bounds<ScaledPixels>,
}

impl Frame {
    fn inner(&self) -> Bounds<ScaledPixels> {
        if self.plain {
            self.sample.bounds.extend(self.widths.map(|width| -*width))
        } else {
            largest_border_interior(&self.sample)
        }
    }

    fn matches_clip(&self, scene: &[Quad], clip: Bounds<ScaledPixels>) -> bool {
        let expected = expected_strips(self.sample.bounds, self.inner());
        self.indices.iter().zip(expected).all(|(index, strip)| {
            let visible = strip.intersect(&clip);
            match index {
                Some(i) => {
                    !visible.is_empty() && rect_approx_eq(scene[*i].content_mask.bounds, visible)
                }
                None => visible.is_empty(),
            }
        })
    }

    fn matches_interior(&self, interior: &Quad, scene: &[Quad]) -> bool {
        let mask = interior.content_mask.bounds;
        let clip = self.clip.union(&mask);
        interior.bounds == self.sample.bounds
            && (self.plain || interior.background == self.sample.background)
            && !interior.background.is_transparent()
            && interior.border_color == self.sample.border_color
            && interior.border_style == self.sample.border_style
            && is_zero_edges(&interior.border_widths)
            && is_zero_corners(&interior.corner_radii)
            && interior.order <= self.sample.order
            && !mask.is_empty()
            && rect_approx_eq(mask, self.inner().intersect(&clip))
            && self.matches_clip(scene, clip)
    }
}

fn order_compatible(
    q_order: u32,
    side_idx: usize,
    last_order: u32,
    last_same_order_side: usize,
) -> bool {
    // GPUI's `insert_quad` emits strips in `(Top, Bottom, Left, Right)` order,
    // and `Scene::primitive_bounds` may assign a higher `DrawOrder` to any
    // individual strip that overlaps an earlier primitive. `Scene::finish`
    // then sorts stably by `order`. So:
    // - decreasing `order` is never valid for a continuation strip;
    // - equal `order` must stay strictly monotonic in strip side;
    // - strictly higher `order` may carry any missing side that was bumped.
    if q_order < last_order {
        false
    } else if q_order == last_order {
        side_idx > last_same_order_side
    } else {
        true
    }
}

fn set_width(widths: &mut Edges<ScaledPixels>, side: StripSide, width: ScaledPixels) {
    match side {
        StripSide::Top => widths.top = width,
        StripSide::Bottom => widths.bottom = width,
        StripSide::Left => widths.left = width,
        StripSide::Right => widths.right = width,
    }
}

fn classify(q: &Quad) -> Option<(StripSide, ScaledPixels, bool)> {
    if let Some((side, width)) = classify_plain_strip(q) {
        return Some((side, width, true));
    }
    let border = !is_zero_edges(&q.border_widths) && !is_transparent(q.border_color);
    let fill = is_zero_edges(&q.border_widths)
        && !is_zero_corners(&q.corner_radii)
        && !q.background.is_transparent();
    if !border && !fill {
        return None;
    }
    let inner = largest_border_interior(q);
    if inner.is_empty() {
        return None;
    }
    let side = classify_shaded_strip(q, &expected_strips(q.bounds, inner))?;
    let width = match side {
        StripSide::Top => q.border_widths.top,
        StripSide::Bottom => q.border_widths.bottom,
        StripSide::Left => q.border_widths.left,
        StripSide::Right => q.border_widths.right,
    };
    Some((side, width, false))
}

/// Keep each strip in its original draw slot until the entire frame is known.
pub fn reconstruct_quads(scene: &[Quad]) -> Vec<Quad> {
    let mut out: Vec<_> = scene.iter().copied().map(Some).collect();
    let mut frames: Vec<Frame> = Vec::new();
    for (i, q) in scene.iter().enumerate() {
        let Some((side, width, plain)) = classify(q) else {
            continue;
        };
        let idx = side_index(side);
        let mask = q.content_mask.bounds;
        // Even an unmerged shaded strip carries all four original widths.
        // Report just the side whose mask is actually in the scene.
        let mut widths = Edges::default();
        set_width(&mut widths, side, width);
        out[i] = Some(Quad {
            background: if plain {
                gpui::Background::default()
            } else {
                q.background
            },
            border_widths: widths,
            ..*q
        });

        let candidates: Vec<_> = frames
            .iter()
            .enumerate()
            .filter_map(|(n, frame)| {
                let same = if plain {
                    same_meta_for_plain(&frame.sample, q)
                } else {
                    same_meta_for_shaded(&frame.sample, q)
                };
                (frame.plain == plain
                    && same
                    && frame.indices[idx].is_none()
                    && order_compatible(q.order, idx, frame.last_order, frame.last_side)
                    && !frame
                        .indices
                        .iter()
                        .flatten()
                        .any(|j| masks_overlap(mask, scene[*j].content_mask.bounds)))
                .then_some(n)
            })
            .collect();

        // Stacked identical focus rings can have the same side bumped by
        // draw-order sorting. Only pair them when each has a matching strip.
        if candidates.len() > 1 {
            let matching = scene[i..]
                .iter()
                .filter(|other| {
                    same_meta_for_shaded(q, other)
                        && rect_approx_eq(mask, other.content_mask.bounds)
                        && classify(other) == Some((side, width, plain))
                })
                .count();
            if matching != candidates.len() {
                continue;
            }
        }
        let frame = if let Some(&n) = candidates.first() {
            &mut frames[n]
        } else {
            frames.push(Frame {
                sample: *q,
                plain,
                widths: Edges::default(),
                indices: [None; 4],
                first: i,
                last_order: q.order,
                last_side: idx,
                clip: mask,
            });
            frames.last_mut().unwrap()
        };
        frame.indices[idx] = Some(i);
        set_width(&mut frame.widths, side, width);
        frame.last_order = q.order;
        frame.last_side = idx;
        frame.clip = frame.clip.union(&mask);
    }

    for frame in frames {
        if !frame.matches_clip(scene, frame.clip) {
            continue;
        }
        let mut merged = Quad {
            border_widths: frame.widths,
            content_mask: ContentMask { bounds: frame.clip },
            ..out[frame.first].unwrap()
        };
        if let Some(i) = frame.first.checked_sub(1)
            && let Some(interior) = out[i]
            && frame.matches_interior(&interior, scene)
        {
            merged.background = interior.background;
            merged.content_mask.bounds = frame.clip.union(&interior.content_mask.bounds);
            out[i] = None;
        }
        for i in frame.indices.into_iter().flatten() {
            out[i] = None;
        }
        out[frame.first] = Some(merged);
    }
    out.into_iter().flatten().collect()
}
