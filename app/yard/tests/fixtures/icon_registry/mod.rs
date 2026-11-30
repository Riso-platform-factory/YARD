use gpui::{AnyElement, App, Context, IntoElement, Render, TestAppContext, Window};
use yard_test::TestApp;

pub const ORIGINAL: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2 3h7v10H2z"/></svg>"#;
pub const REPLACEMENT: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5"/></svg>"#;
pub const OTHER: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2 13L9 2l5 11z"/></svg>"#;
pub const INVALID: &[u8] = b"<svg><";

// A parseable SVG padded with XML whitespace past the size limit.
pub static OVERSIZED: [u8; 16 * 1024 + 1] = {
    let mut bytes = [b' '; 16 * 1024 + 1];
    let mut i = 0;
    while i < ORIGINAL.len() {
        bytes[i] = ORIGINAL[i];
        i += 1;
    }
    bytes
};

struct View<F>(F);

impl<F> Render for View<F>
where
    F: Fn(&mut Window, &mut App) -> AnyElement + 'static,
{
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        (self.0)(window, cx)
    }
}

pub fn mount(
    app: &TestApp,
    cx: &TestAppContext,
    render: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
) {
    app.visual(cx).update(|window, cx| {
        window.replace_root(cx, |_, _| View(render));
    });
}
