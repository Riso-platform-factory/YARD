use gpui::{
    App, AppContext as _, FocusHandle, Global, InteractiveElement, IntoElement, Role,
    StatefulInteractiveElement, Styled, TestAppContext, div,
};
use yard_shell::Extension;
use yard_test::{TestApp, press_key};

#[derive(Default)]
struct ProbeState {
    focus: Option<FocusHandle>,
    clicks: usize,
}

impl Global for ProbeState {}

struct ClickTarget {
    focus: FocusHandle,
}

impl gpui::Render for ClickTarget {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .id("press-key-target")
            .role(Role::Button)
            .track_focus(&self.focus)
            .size_full()
            .on_click(|_, _, cx| cx.default_global::<ProbeState>().clicks += 1)
    }
}

fn probe_extension(cx: &mut App, ext: &Extension) {
    cx.default_global::<ProbeState>();
    ext.register(cx, "press_key_probe.target", &[], |_, _, _, cx| {
        cx.new(|cx| {
            let focus = cx.focus_handle().tab_stop(true);
            cx.default_global::<ProbeState>().focus = Some(focus.clone());
            ClickTarget { focus }
        })
        .into()
    });
    ext.place_root(cx, "root", "yard.row");
    ext.place(cx, "target", "press_key_probe.target", "root", "children");
}

#[gpui::test]
fn press_key_sends_key_down_and_key_up_to_activate_focused_controls(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("press_key_probe", probe_extension)
        .boot(cx);
    let mut visual = app.visual(cx);
    let target_focus = cx.read(|cx| {
        cx.global::<ProbeState>()
            .focus
            .clone()
            .expect("target focus handle")
    });

    visual.update(|window, cx| window.focus(&target_focus, cx));
    app.draw(cx);

    // `simulate_keystrokes` sends key-down only, so GPUI's click activation does not fire.
    visual.simulate_keystrokes("space");
    app.draw(cx);
    assert_eq!(
        cx.read(|cx| cx.global::<ProbeState>().clicks),
        0,
        "simulate_keystrokes sends key-down only and cannot activate click listeners"
    );

    // `press_key` sends both key-down and key-up, activating Space and Enter clicks.
    press_key(&mut visual, "space");
    app.draw(cx);
    assert_eq!(
        cx.read(|cx| cx.global::<ProbeState>().clicks),
        1,
        "press_key(\"space\") activates on_click"
    );

    press_key(&mut visual, "enter");
    app.draw(cx);
    assert_eq!(
        cx.read(|cx| cx.global::<ProbeState>().clicks),
        2,
        "press_key(\"enter\") activates on_click"
    );
}
