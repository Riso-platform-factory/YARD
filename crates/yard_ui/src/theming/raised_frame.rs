//! Wraps Zed's GPL-3.0-or-later UI elevation styles.

use gpui::{App, Styled};
use ui::StyledExt;

/// Applies the shared level-two frame for transient surfaces.
pub fn raised_frame<E: Styled>(element: E, cx: &App) -> E {
    let mut element = element.elevation_2(cx);
    if crate::forced_colors_active(cx) {
        element.style().box_shadow = Some(Vec::new());
        element = element
            .border_1()
            .border_color(crate::palette(cx).text)
            .text_color(crate::palette(cx).text);
    }
    element
}
