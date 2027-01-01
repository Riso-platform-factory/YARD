use super::{TextArea, bind_text_area_keys};
use crate::{text_input::blink::BLINK, v_flex};
use gpui::{
    AppContext, Entity, EntityInputHandler, Focusable, InteractiveElement, ParentElement, Styled,
    TestAppContext, VisualTestContext, div, px, size,
};
use std::{cell::RefCell, rc::Rc};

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

    // One interval after the last wake turns the caret off.
    cx.executor().advance_clock(BLINK);
    cx.run_until_parked();
    assert!(
        !area.read_with(&cx, |area, _| area.blink.visible()),
        "caret blinked off after one blink interval"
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
        area.read_with(&cx, |area, _| area.blink.visible()),
        "select all must wake the caret after it blinked off"
    );
    assert!(
        area.read_with(&cx, |area, _| area.blink.running()),
        "select all must reset the caret blink pause"
    );
}

struct BlinkHost {
    other: gpui::FocusHandle,
    area: Option<Entity<TextArea>>,
}

impl gpui::Render for BlinkHost {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let mut root = v_flex()
            .size_full()
            .child(div().id("other").track_focus(&self.other).h(px(20.)));
        if let Some(area) = &self.area {
            root = root.child(div().w(px(320.)).child(area.clone()));
        }
        root
    }
}

fn open_unfocused_area(
    cx: &mut TestAppContext,
) -> (Entity<BlinkHost>, Entity<TextArea>, VisualTestContext) {
    cx.update(|cx| {
        crate::init(cx);
        bind_text_area_keys(cx);
    });
    let window = cx.open_window(size(px(400.), px(400.)), |window, cx| BlinkHost {
        other: cx.focus_handle().tab_stop(true),
        area: Some(cx.new(|cx| TextArea::new(window, cx).rows(4))),
    });
    let host = window.root(cx).expect("the window has a root view");
    let area = host.read_with(cx, |host, _| host.area.clone().unwrap());
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.activate_window();
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
    (host, area, visual)
}

#[gpui::test]
fn blink_timer_runs_only_while_focused(cx: &mut TestAppContext) {
    let (host, area, mut cx) = open_unfocused_area(cx);
    assert!(
        !area.read_with(&cx, |area, _| area.blink.running()),
        "blink timer must not run before the first focus"
    );

    cx.update(|window, cx| {
        area.focus_handle(cx).focus(window, cx);
    });
    cx.run_until_parked();
    assert!(
        area.read_with(&cx, |area, _| area.blink.running()),
        "blink timer must run after focus"
    );
    assert!(
        area.read_with(&cx, |area, _| area.blink.visible()),
        "caret must start visible on focus"
    );

    cx.update(|window, cx| {
        host.read(cx).other.clone().focus(window, cx);
    });
    cx.run_until_parked();
    assert!(
        !area.read_with(&cx, |area, _| area.blink.running()),
        "blink timer must stop after blur"
    );

    cx.update(|window, cx| {
        area.focus_handle(cx).focus(window, cx);
    });
    cx.run_until_parked();
    assert!(area.read_with(&cx, |area, _| area.blink.running()));

    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.executor().advance_clock(BLINK);
    cx.run_until_parked();
    assert!(
        area.read_with(&cx, |area, _| area.blink.running()),
        "blink timer must keep running with reduced motion while focused"
    );
    assert!(
        area.read_with(&cx, |area, _| area.blink.visible()),
        "caret must stay visible with reduced motion"
    );

    cx.update(|window, cx| {
        host.read(cx).other.clone().focus(window, cx);
    });
    cx.run_until_parked();
    assert!(
        !area.read_with(&cx, |area, _| area.blink.running()),
        "blink timer must stop after blur with reduced motion"
    );
}

#[gpui::test]
fn dropping_text_area_while_blink_runs_does_not_panic(cx: &mut TestAppContext) {
    let (host, area, mut cx) = open_unfocused_area(cx);
    cx.update(|window, cx| {
        area.focus_handle(cx).focus(window, cx);
    });
    cx.run_until_parked();
    assert!(area.read_with(&cx, |area, _| area.blink.running()));

    host.update(&mut cx, |host, cx| {
        host.area = None;
        cx.notify();
    });
    drop(area);
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.executor().advance_clock(BLINK * 2);
    cx.run_until_parked();
}

#[gpui::test]
fn blink_timer_stays_stopped_for_replace_in_range_and_deactivated_window(cx: &mut TestAppContext) {
    let (_, area, mut cx) = open_unfocused_area(cx);
    cx.update(|window, cx| {
        area.update(cx, |area, cx| {
            area.replace_text_in_range(None, "abc", window, cx);
        });
    });
    cx.run_until_parked();
    assert!(
        !area.read_with(&cx, |area, _| area.blink.running()),
        "replace_text_in_range without focus must not start blink timer"
    );

    cx.update(|window, cx| {
        area.focus_handle(cx).focus(window, cx);
    });
    cx.run_until_parked();
    assert!(area.read_with(&cx, |area, _| area.blink.running()));

    cx.deactivate_window();
    cx.run_until_parked();
    assert!(
        !area.read_with(&cx, |area, _| area.blink.running()),
        "deactivating window must stop blink timer"
    );

    cx.update(|window, cx| {
        area.update(cx, |area, cx| {
            area.replace_text_in_range(None, "def", window, cx);
        });
    });
    cx.run_until_parked();
    assert!(
        !area.read_with(&cx, |area, _| area.blink.running()),
        "replace_text_in_range in deactivated window must not start blink timer"
    );
}

#[gpui::test]
fn blink_timer_runs_while_focused_with_reduced_motion_already_on(cx: &mut TestAppContext) {
    let (host, area, mut cx) = open_unfocused_area(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));

    area.update(&mut cx, |area, cx| area.set_text("hello", cx));
    cx.run_until_parked();
    assert!(
        !area.read_with(&cx, |area, _| area.blink.running()),
        "set_text without focus with reduced motion must not start blink timer"
    );

    cx.update(|window, cx| {
        area.focus_handle(cx).focus(window, cx);
    });
    cx.run_until_parked();
    assert!(
        area.read_with(&cx, |area, _| area.blink.running()),
        "focus with reduced motion already on must start blink timer"
    );
    assert!(area.read_with(&cx, |area, _| area.blink.visible()));

    cx.executor().advance_clock(BLINK);
    cx.run_until_parked();
    assert!(
        area.read_with(&cx, |area, _| area.blink.running()),
        "blink timer must keep running across ticks with reduced motion"
    );
    assert!(
        area.read_with(&cx, |area, _| area.blink.visible()),
        "caret must stay visible across ticks with reduced motion"
    );

    cx.simulate_input("!");
    cx.run_until_parked();
    assert!(
        area.read_with(&cx, |area, _| area.blink.running()),
        "wake with reduced motion already on must keep blink timer running"
    );
    assert!(area.read_with(&cx, |area, _| area.blink.visible()));

    cx.update(|window, cx| {
        host.read(cx).other.clone().focus(window, cx);
    });
    cx.run_until_parked();
    assert!(
        !area.read_with(&cx, |area, _| area.blink.running()),
        "blur with reduced motion must stop blink timer"
    );
}

type ActivationLog = Rc<RefCell<Vec<(bool, bool, bool)>>>;

fn open_disabled_area(
    cx: &mut TestAppContext,
) -> (Entity<BlinkHost>, Entity<TextArea>, VisualTestContext) {
    cx.update(|cx| {
        crate::init(cx);
        bind_text_area_keys(cx);
    });
    let window = cx.open_window(size(px(400.), px(400.)), |window, cx| BlinkHost {
        other: cx.focus_handle().tab_stop(true),
        area: Some(cx.new(|cx| TextArea::new(window, cx).rows(4).disabled(true))),
    });
    let host = window.root(cx).expect("the window has a root view");
    let area = host.read_with(cx, |host, _| host.area.clone().unwrap());
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.activate_window();
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
    (host, area, visual)
}

fn observe_blink(
    host: &Entity<BlinkHost>,
    area: &Entity<TextArea>,
    cx: &mut VisualTestContext,
) -> (gpui::Subscription, ActivationLog) {
    let observations = Rc::new(RefCell::new(Vec::new()));
    let recorded = observations.clone();
    let area = area.clone();
    let sub = cx.update(|window, cx| {
        host.update(cx, |_, cx| {
            cx.observe_window_activation(window, move |_, window, cx| {
                let state = area.read(cx);
                recorded.borrow_mut().push((
                    window.is_window_active(),
                    state.blink.running(),
                    state.blink.visible(),
                ));
            })
        })
    });
    (sub, observations)
}

#[gpui::test]
fn blink_timer_stops_on_window_deactivation_before_draw(cx: &mut TestAppContext) {
    let (host, area, mut cx) = open_unfocused_area(cx);
    let (_sub, observations) = observe_blink(&host, &area, &mut cx);

    cx.update(|window, cx| {
        area.focus_handle(cx).focus(window, cx);
    });
    cx.run_until_parked();
    assert!(area.read_with(&cx, |area, _| area.blink.running()));

    cx.deactivate_window();
    let recorded = observations.borrow();
    assert_eq!(recorded.len(), 1, "expected one deactivation observation");
    assert!(
        !recorded[0].0,
        "observer must see window as inactive on deactivation"
    );
    assert!(
        !recorded[0].1,
        "blink timer must already be stopped when window deactivates"
    );
}

#[gpui::test]
fn blink_timer_restarts_and_shows_caret_on_window_activation_before_draw(cx: &mut TestAppContext) {
    let (host, area, mut cx) = open_unfocused_area(cx);
    let (_sub, observations) = observe_blink(&host, &area, &mut cx);

    cx.update(|window, cx| {
        area.focus_handle(cx).focus(window, cx);
    });
    cx.run_until_parked();
    cx.executor().advance_clock(BLINK);
    cx.run_until_parked();
    assert!(
        !area.read_with(&cx, |area, _| area.blink.visible()),
        "caret must be hidden before deactivation"
    );

    cx.deactivate_window();
    observations.borrow_mut().clear();

    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    let recorded = observations.borrow();
    assert_eq!(recorded.len(), 1, "expected one activation observation");
    assert!(
        recorded[0].0,
        "observer must see window as active on reactivation"
    );
    assert!(
        recorded[0].1,
        "blink timer must already be running when window reactivates"
    );
    assert!(
        recorded[0].2,
        "caret must already be visible when window reactivates"
    );
}

#[gpui::test]
fn blink_timer_stays_stopped_on_window_activation_when_unfocused(cx: &mut TestAppContext) {
    let (host, area, mut cx) = open_unfocused_area(cx);
    let (_sub, observations) = observe_blink(&host, &area, &mut cx);
    assert!(!cx.update(|window, cx| area.focus_handle(cx).is_focused(window)));

    cx.deactivate_window();
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();

    let recorded = observations.borrow();
    assert_eq!(recorded.len(), 2);
    assert!(
        !recorded[0].0 && !recorded[0].1,
        "deactivated unfocused: {recorded:?}"
    );
    assert!(
        recorded[1].0 && !recorded[1].1,
        "reactivated unfocused: {recorded:?}"
    );
}

#[gpui::test]
fn blink_timer_stays_stopped_on_window_activation_when_disabled_and_focused(
    cx: &mut TestAppContext,
) {
    let (host, area, mut cx) = open_disabled_area(cx);
    let (_sub, observations) = observe_blink(&host, &area, &mut cx);

    cx.update(|window, cx| {
        area.focus_handle(cx).focus(window, cx);
    });
    cx.run_until_parked();
    assert!(
        cx.update(|window, cx| area.focus_handle(cx).is_focused(window)),
        "disabled area must retain focus"
    );
    assert!(!area.read_with(&cx, |area, _| area.blink.running()));

    cx.deactivate_window();
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();

    let recorded = observations.borrow();
    assert_eq!(recorded.len(), 2);
    assert!(
        !recorded[0].0 && !recorded[0].1,
        "deactivated disabled: {recorded:?}"
    );
    assert!(
        recorded[1].0 && !recorded[1].1,
        "reactivated disabled: {recorded:?}"
    );
}
