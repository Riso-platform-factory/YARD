//! YARD#166 item 3, guard: with forced colors, text with no color of its own
//! is still drawn in the system's text color.

mod forced_colors_support;

use forced_colors_support::*;
use gpui::{
    AppContext as _, Hsla, IntoElement, ParentElement as _, Styled as _, TestAppContext, div,
};
use serde_json::json;
use std::{cell::Cell, rc::Rc};
use yard_test::TestApp;
use yard_ui::forced_colors::SystemColorRole;

/// The inherited text color the probe was last painted with.
type Seen = Rc<Cell<Option<Hsla>>>;

struct Probe(Seen);

impl gpui::Render for Probe {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let seen = self.0.clone();
        div().size_full().child(
            gpui::canvas(
                |_, _, _| (),
                move |_, _, window, _| seen.set(Some(window.text_style().color)),
            )
            .size_full(),
        )
    }
}

thread_local! {
    static SEEN: Seen = Seen::default();
}

fn probe_extension(cx: &mut gpui::App, ext: &yard_shell::Extension) {
    ext.register(cx, "probe.root", &[], |_, _, _, cx| {
        cx.new(|_| Probe(SEEN.with(Clone::clone))).into()
    });
    ext.place_root(cx, "document", "probe.root");
}

#[gpui::test]
fn forced_colors_still_use_the_system_text_color(cx: &mut TestAppContext) {
    let colors = FakeColors::new(SENTINELS);
    cx.update(|cx| install(cx, Some(true), &colors));
    cx.update(yard::menus::register_catalogs);
    let app = TestApp::builder()
        .application(yard::startup::application())
        .extension("probe", probe_extension)
        .menus(yard::menus::menus)
        .settings(json!({"theme": {"mode": "dark"}}))
        .boot(cx);
    let mut visual = app.visual(cx);
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();

    let text = SEEN.with(|seen| seen.get()).expect("the probe was painted");
    assert_eq!(
        hsla_bytes(text),
        role_bytes(SENTINELS, SystemColorRole::WindowText)
    );
}
