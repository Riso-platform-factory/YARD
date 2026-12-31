use super::{BLINK, TextArea, bind_text_area_keys};
use crate::v_flex;
use gpui::{
    AppContext, Entity, Focusable, ParentElement, Styled, TestAppContext, VisualTestContext, div,
    px, size,
};

struct Host {
    area: Entity<TextArea>,
}

impl gpui::Render for Host {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        v_flex()
            .size_full()
            .child(div().w(px(320.)).child(self.area.clone()))
    }
}

fn open_area(cx: &mut TestAppContext) -> (Entity<TextArea>, VisualTestContext) {
    cx.update(|cx| {
        crate::init(cx);
        bind_text_area_keys(cx);
    });
    let window = cx.open_window(size(px(400.), px(400.)), |window, cx| Host {
        area: cx.new(|cx| TextArea::new(window, cx).rows(4)),
    });
    let area = window
        .root(cx)
        .expect("the window has a root view")
        .read_with(cx, |host, _| host.area.clone());
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.activate_window();
        area.focus_handle(cx).focus(window, cx);
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
    (area, visual)
}

#[gpui::test]
fn select_all_wakes_the_caret_after_blink_off(cx: &mut TestAppContext) {
    let (area, mut cx) = open_area(cx);
    area.update(&mut cx, |area, cx| area.set_text("alpha", cx));
    cx.run_until_parked();

    // First tick clears `active` set by `set_text`; second tick turns the caret off.
    cx.executor().advance_clock(BLINK);
    cx.run_until_parked();
    cx.executor().advance_clock(BLINK);
    cx.run_until_parked();
    assert!(
        !area.read_with(&cx, |area, _| area.blink_on),
        "caret blinked off after two blink intervals"
    );

    let select_all = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
    cx.simulate_keystrokes(select_all);
    cx.run_until_parked();

    assert_eq!(area.read_with(&cx, |area, _| area.selection()), 0..5);
    assert!(
        area.read_with(&cx, |area, _| area.blink_on),
        "select all must wake the caret after it blinked off"
    );
    assert!(
        area.read_with(&cx, |area, _| area.active),
        "select all must reset the caret blink pause"
    );
}
