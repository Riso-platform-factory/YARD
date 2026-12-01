use super::{bounds, populated, text_item};
use gpui::{App, Bounds, Pixels, VisualTestContext, point, px};
use yard_app::{Bar, Side};
use yard_shell::Extension;

pub(super) fn wide_items(cx: &mut App, ext: &Extension) {
    populated(cx, ext);
    let wide = "W".repeat(100);
    for (id, at) in [
        ("wide-title-left", Bar::Title(Side::Left)),
        ("wide-title-right", Bar::Title(Side::Right)),
        ("wide-status-left", Bar::Status(Side::Left)),
        ("wide-status-right", Bar::Status(Side::Right)),
    ] {
        text_item(cx, ext, id, at, &wide);
    }
}

pub(super) fn paint(
    visual: &mut VisualTestContext,
    selector: &'static str,
    group: Bounds<Pixels>,
) -> (Bounds<Pixels>, Bounds<Pixels>) {
    let item = bounds(visual, selector);
    let visible = item.intersect(&group);
    assert!(visible.size.width > px(0.), "{selector}: {item:?}");
    // Hover paints the button's background quad. Take the mask on that quad
    // from GPUI rather than assuming the intersection was actually clipped.
    let mut sample = visible;
    if selector.contains("title") {
        let title = bounds(visual, super::TITLE);
        let [left, right] = visual.update(|window, cx| yard_ui::caption_footprint(window, cx));
        if selector.ends_with("left") {
            let toggle = bounds(visual, super::TOGGLE_LEFT);
            sample = sample.intersect(&super::rect(
                title.left() + left,
                title.top(),
                toggle.left(),
                title.bottom(),
            ));
        } else {
            let toggle = bounds(visual, super::TOGGLE_RIGHT);
            sample = sample.intersect(&super::rect(
                group.left(),
                title.top(),
                toggle.left().min(title.right() - right),
                title.bottom(),
            ));
        }
    }
    assert!(sample.size.width > px(0.), "{selector}: {sample:?}");
    let x = sample.center().x;
    let cursor = point(x, visible.center().y);
    visual.simulate_mouse_move(cursor, None, Default::default());
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .find_map(|quad| {
                let unscale = |edge: gpui::ScaledPixels| px(edge.as_f32() / scale);
                let drawn = quad.bounds.map(unscale);
                if drawn.contains(&cursor)
                    && (drawn.size.width - item.size.width).abs() <= px(4.)
                    && drawn.size.height <= item.size.height + px(4.)
                {
                    Some((
                        drawn,
                        drawn.intersect(&quad.content_mask.bounds.map(unscale)),
                    ))
                } else {
                    None
                }
            })
            .unwrap_or_else(|| panic!("no background quad for {selector} at {cursor:?}"))
    })
}
