use crate::Extension;
use gpui::{Action, App};

impl Extension {
    /// Hides an action from the command palette.
    pub fn hide_action<A: Action>(&self, cx: &mut App) {
        yard_ui::hide_action::<A>(cx);
    }
}
