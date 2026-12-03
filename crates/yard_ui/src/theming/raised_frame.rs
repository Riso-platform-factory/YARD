//! Wraps Zed's GPL-3.0-or-later UI elevation styles.

use gpui::{App, Styled};
use ui::StyledExt;

/// Applies the shared level-two frame for transient surfaces.
pub fn raised_frame<E: Styled>(element: E, cx: &App) -> E {
    element.elevation_2(cx)
}
