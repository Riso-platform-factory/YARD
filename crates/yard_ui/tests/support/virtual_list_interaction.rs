#![cfg(feature = "dev")]
#![allow(dead_code)]

use gpui::{
    Entity, Focusable, KeyUpEvent, Keystroke, Modifiers, MouseButton, Pixels, Point,
    VisualTestContext,
};
use yard_ui::VirtualList;

pub fn draw_once(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

pub fn draw(visual: &mut VisualTestContext) {
    draw_once(visual);
    visual.run_until_parked();
}

pub fn press_key_once(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    draw_once(visual);
}

pub fn press_key(visual: &mut VisualTestContext, key: &str) {
    press_key_once(visual, key);
    visual.run_until_parked();
}

pub fn click_point(visual: &mut VisualTestContext, position: Point<Pixels>) {
    let modifiers = Modifiers::default();
    visual.simulate_mouse_move(position, None, modifiers);
    visual.simulate_mouse_down(position, MouseButton::Left, modifiers);
    visual.simulate_mouse_up(position, MouseButton::Left, modifiers);
    draw(visual);
}

pub fn click_selector(visual: &mut VisualTestContext, selector: &'static str) {
    let position = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector:?}"))
        .center();
    click_point(visual, position);
}

pub fn focus_list(visual: &mut VisualTestContext, list: &Entity<VirtualList>) {
    visual.update(|window, cx| {
        window.activate_window();
        list.read(cx).focus_handle(cx).focus(window, cx);
    });
    draw(visual);
}

pub fn is_list_focused(visual: &mut VisualTestContext, list: &Entity<VirtualList>) -> bool {
    visual.update(|window, cx| list.read(cx).focus_handle(cx).is_focused(window))
}
