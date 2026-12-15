use crate::Extension;
use gpui::{App, Pixels, Point, Window};

impl Extension {
    /// Opens a context menu at a position supplied by the extension.
    pub fn show_context_menu(
        &self,
        window: &mut Window,
        cx: &mut App,
        position: Point<Pixels>,
        menu: yard_ui::Menu,
    ) {
        // TODO(context-menu): support contributed items after #59 and #78.
        // https://github.com/Riso-platform-factory/YARD/issues/55
        menu.open(window, cx, position);
    }
}
