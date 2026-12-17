use gpui::{Bounds, Pixels, VisualTestContext, point, px};

/// Return bounds of visible focused borders inside the control, including its outer edge.
pub fn focused_borders(
    visual: &mut VisualTestContext,
    bounds: Bounds<Pixels>,
) -> Vec<Bounds<Pixels>> {
    visual.update(|window, cx| {
        let color = yard_ui::palette(cx).border_focused;
        let scale = window.scale_factor();
        let bounds = bounds.dilate(px(0.5));
        window
            .painted_quads()
            .iter()
            .filter_map(|quad| {
                let painted = quad.bounds.map(|v| px(v.as_f32() / scale));
                // GPUI may split one border into four quads with disjoint masks.
                // Count its painted top edge once, rather than counting those clips.
                let top_edge = point(
                    quad.bounds.center().x,
                    quad.bounds.top() + quad.border_widths.top / 2.,
                );
                (bounds.contains(&painted.origin)
                    && bounds.contains(&painted.bottom_right())
                    && quad.content_mask.bounds.contains(&top_edge)
                    && quad.border_color == color
                    && (quad.border_widths.top.as_f32() > 0.
                        || quad.border_widths.right.as_f32() > 0.
                        || quad.border_widths.bottom.as_f32() > 0.
                        || quad.border_widths.left.as_f32() > 0.))
                    .then_some(painted)
            })
            .collect()
    })
}

pub fn assert_frame(visual: &mut VisualTestContext, frame: Bounds<Pixels>) {
    assert_eq!(
        focused_borders(visual, frame),
        vec![frame],
        "the only focused border must match the frame's bounds"
    );
}
