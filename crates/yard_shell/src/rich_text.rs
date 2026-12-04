use gpui::{App, Global};

struct LinkOpenerRegistered;
impl Global for LinkOpenerRegistered {}

/// Initializes the shell and connects rich text to checked external opening.
pub fn init(cx: &mut App) {
    crate::shell::init(cx);
    if cx.has_global::<LinkOpenerRegistered>() {
        return;
    }
    cx.set_global(LinkOpenerRegistered);
    let extension = crate::Extension::shell();
    yard_ui::set_link_opener(cx, move |url, cx| {
        extension
            .open_url(url, cx)
            .map_err(|error| error.to_string())
    });
}
