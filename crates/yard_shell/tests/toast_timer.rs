use gpui::{AppContext, IntoElement, Styled, TestAppContext};
use std::{cell::RefCell, collections::BTreeSet, rc::Rc, time::Duration};
use yard_shell::{Extension, Shell};
use yard_ui::{Toast, ToastKind};

const WIDTH: f32 = 800.;
const HEIGHT: f32 = 600.;
const INFO_LIFETIME: Duration = Duration::from_secs(10);
const ERROR_LIFETIME: Duration = Duration::from_secs(30);
const MINIMUM_RESUME: Duration = Duration::from_millis(800);

struct Card;

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

fn open_shell_window(cx: &mut TestAppContext) -> gpui::WindowHandle<Shell> {
    let open =
        cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open.await);
        })
        .detach();
    });
    cx.run_until_parked();
    slot.borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap()
}

fn draw(window: gpui::WindowHandle<Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn activate(window: gpui::WindowHandle<Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
}

fn open_over_focused_card(
    cx: &mut TestAppContext,
) -> (
    Extension,
    gpui::WindowHandle<Shell>,
    gpui::VisualTestContext,
) {
    cx.update(yard_ui::init);
    let ext = cx.update(|cx| {
        yard_shell::bind_default_keys(cx);
        let ext = Extension::new(cx, "timer").unwrap();
        ext.register(cx, "timer.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "timer.card", "root", "children");
        ext
    });
    let window = open_shell_window(cx);
    cx.simulate_window_resize(window.into(), gpui::size(gpui::px(WIDTH), gpui::px(HEIGHT)));
    cx.update(|cx| cx.set_reduce_motion(true));
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.activate_window();
        window.focus_next(cx);
        window.refresh();
        let _ = window.draw(cx);
    });
    cx.run_until_parked();
    (ext, window, visual)
}

#[derive(Clone, Default)]
struct DrawnToasts(Rc<RefCell<BTreeSet<String>>>);

impl DrawnToasts {
    fn toast(&self, kind: ToastKind, text: &'static str) -> Toast {
        let drawn = self.0.clone();
        Toast::localized(kind, move |_| {
            drawn.borrow_mut().insert(text.to_owned());
            text.into()
        })
    }

    fn assert_visible(
        &self,
        window: gpui::WindowHandle<Shell>,
        cx: &mut TestAppContext,
        visual: &mut gpui::VisualTestContext,
        expected: Option<&str>,
    ) {
        self.0.borrow_mut().clear();
        draw(window, cx);
        let active = gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| yard_shell::has_toast(window, cx))
            .unwrap();
        assert_eq!(active, expected.is_some(), "expected {expected:?}");
        if let Some(expected) = expected {
            assert!(
                self.0.borrow().contains(expected),
                "expected {expected:?}, drew {:?}",
                self.0.borrow()
            );
            assert!(visual.debug_bounds("TOAST").is_some());
        } else {
            assert!(visual.debug_bounds("TOAST").is_none());
        }
    }
}

fn show_toast(
    ext: &Extension,
    window: gpui::WindowHandle<Shell>,
    cx: &mut TestAppContext,
    toast: Toast,
) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.show_toast(toast, window, cx))
        .unwrap();
    cx.run_until_parked();
}

fn waiting_count(window: gpui::WindowHandle<Shell>, cx: &mut TestAppContext) -> usize {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            yard_shell::toast_waiting_count(window, cx)
        })
        .unwrap()
}

fn advance(cx: &mut TestAppContext, duration: Duration) {
    cx.executor().advance_clock(duration);
    cx.run_until_parked();
}

fn focus_toast(visual: &mut gpui::VisualTestContext) {
    visual.update(|window, cx| {
        window.dispatch_action(Box::new(yard_shell::FocusToast), cx);
        window.refresh();
        let _ = window.draw(cx);
    });
}

#[derive(Clone, Copy, Debug)]
enum PauseReason {
    Hover,
    Focus,
    Inactive,
}

#[gpui::test]
fn overlapping_pause_reasons_hold_until_every_order_clears(cx: &mut TestAppContext) {
    let orders = [
        [
            PauseReason::Hover,
            PauseReason::Focus,
            PauseReason::Inactive,
        ],
        [
            PauseReason::Hover,
            PauseReason::Inactive,
            PauseReason::Focus,
        ],
        [
            PauseReason::Focus,
            PauseReason::Hover,
            PauseReason::Inactive,
        ],
        [
            PauseReason::Focus,
            PauseReason::Inactive,
            PauseReason::Hover,
        ],
        [
            PauseReason::Inactive,
            PauseReason::Hover,
            PauseReason::Focus,
        ],
        [
            PauseReason::Inactive,
            PauseReason::Focus,
            PauseReason::Hover,
        ],
    ];

    for order in orders {
        let mut app = cx.new_app();
        let (ext, window, mut visual) = open_over_focused_card(&mut app);
        let other = open_shell_window(&mut app);
        activate(window, &mut app);
        let prior_focus = visual.update(|window, cx| window.focused(cx).unwrap());
        let drawn = DrawnToasts::default();

        show_toast(
            &ext,
            window,
            &mut app,
            drawn.toast(ToastKind::Info, "paused"),
        );
        drawn.assert_visible(window, &mut app, &mut visual, Some("paused"));

        // Pause with 500 ms remaining so resume extends to the 800 ms minimum.
        advance(&mut app, INFO_LIFETIME - Duration::from_millis(500));
        drawn.assert_visible(window, &mut app, &mut visual, Some("paused"));

        let center = visual.debug_bounds("TOAST").unwrap().center();
        visual.simulate_mouse_move(center, None, Default::default());
        focus_toast(&mut visual);
        activate(other, &mut app);
        advance(&mut app, INFO_LIFETIME);
        drawn.assert_visible(window, &mut app, &mut visual, Some("paused"));

        for (step, reason) in order.into_iter().enumerate() {
            match reason {
                PauseReason::Hover => {
                    visual.simulate_mouse_move(
                        gpui::point(gpui::px(10.), gpui::px(10.)),
                        None,
                        Default::default(),
                    );
                }
                PauseReason::Focus => {
                    visual.update(|window, cx| prior_focus.focus(window, cx));
                }
                PauseReason::Inactive => {
                    activate(window, &mut app);
                }
            }
            if step < 2 {
                advance(&mut app, INFO_LIFETIME);
                drawn.assert_visible(window, &mut app, &mut visual, Some("paused"));
            }
        }

        advance(&mut app, MINIMUM_RESUME - Duration::from_millis(1));
        drawn.assert_visible(window, &mut app, &mut visual, Some("paused"));
        advance(&mut app, Duration::from_millis(1));
        drawn.assert_visible(window, &mut app, &mut visual, None);
    }
}

#[gpui::test]
fn replacing_a_toast_at_its_deadline_keeps_full_lifetime_and_leaves_once(cx: &mut TestAppContext) {
    // Deterministic boundary: replace 1 ns before the deadline, then cross the exact 10 s mark.
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let drawn = DrawnToasts::default();

    show_toast(
        &ext,
        window,
        cx,
        drawn.toast(ToastKind::Info, "old").key("k"),
    );
    show_toast(&ext, window, cx, drawn.toast(ToastKind::Info, "waiting"));
    drawn.assert_visible(window, cx, &mut visual, Some("old"));
    assert_eq!(waiting_count(window, cx), 1);

    advance(cx, INFO_LIFETIME - Duration::from_nanos(1));
    drawn.assert_visible(window, cx, &mut visual, Some("old"));
    show_toast(
        &ext,
        window,
        cx,
        drawn.toast(ToastKind::Error, "replaced").key("k"),
    );
    assert_eq!(
        waiting_count(window, cx),
        1,
        "waiting toast must not be consumed"
    );
    drawn.assert_visible(window, cx, &mut visual, Some("replaced"));

    // Crossing the old toast's exact 10 s deadline must not close the replacement.
    advance(cx, Duration::from_nanos(1));
    drawn.assert_visible(window, cx, &mut visual, Some("replaced"));
    assert_eq!(waiting_count(window, cx), 1);

    advance(cx, ERROR_LIFETIME - Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, Some("replaced"));
    assert_eq!(waiting_count(window, cx), 1);

    advance(cx, Duration::from_millis(1));
    assert_eq!(waiting_count(window, cx), 0);
    drawn.assert_visible(window, cx, &mut visual, Some("waiting"));

    // The waiting toast gets its full 10 s after being shown.
    advance(cx, INFO_LIFETIME - Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, Some("waiting"));
    advance(cx, Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, None);

    // Same-instant tie: a replacement timer and the old toast's deadline both expire at t = 10 s.
    let mut app = cx.new_app();
    let (ext, window, mut visual) = open_over_focused_card(&mut app);
    let drawn = DrawnToasts::default();
    let replaced_before_expiry = Rc::new(std::cell::Cell::new(false));
    let before = replaced_before_expiry.clone();
    show_toast(
        &ext,
        window,
        &mut app,
        drawn.toast(ToastKind::Info, "old").key("k"),
    );
    show_toast(
        &ext,
        window,
        &mut app,
        drawn.toast(ToastKind::Info, "waiting"),
    );
    let replace_ext = ext.clone();
    let replace_drawn = drawn.clone();
    let deadline = app.executor().timer(INFO_LIFETIME);
    let handle = gpui::AnyWindowHandle::from(window);
    app.update(|cx| {
        cx.spawn(async move |cx| {
            deadline.await;
            cx.update(|cx| {
                handle
                    .update(cx, |_, window, cx| {
                        before.set(yard_shell::toast_waiting_count(window, cx) == 1);
                        replace_ext.show_toast(
                            replace_drawn.toast(ToastKind::Error, "replaced").key("k"),
                            window,
                            cx,
                        );
                    })
                    .unwrap();
            });
        })
        .detach();
    });
    drawn.assert_visible(window, &mut app, &mut visual, Some("old"));
    advance(&mut app, INFO_LIFETIME);

    if replaced_before_expiry.get() {
        assert_eq!(waiting_count(window, &mut app), 1);
        drawn.assert_visible(window, &mut app, &mut visual, Some("replaced"));
        advance(&mut app, ERROR_LIFETIME - Duration::from_millis(1));
        drawn.assert_visible(window, &mut app, &mut visual, Some("replaced"));
        advance(&mut app, Duration::from_millis(1));
        assert_eq!(waiting_count(window, &mut app), 0);
        drawn.assert_visible(window, &mut app, &mut visual, Some("waiting"));
        advance(&mut app, INFO_LIFETIME - Duration::from_millis(1));
        drawn.assert_visible(window, &mut app, &mut visual, Some("waiting"));
        advance(&mut app, Duration::from_millis(1));
        drawn.assert_visible(window, &mut app, &mut visual, None);
    } else {
        // Old timer won the tie: "waiting" is visible for its full 10 s, then "replaced" for 30 s.
        assert_eq!(waiting_count(window, &mut app), 1);
        drawn.assert_visible(window, &mut app, &mut visual, Some("waiting"));
        advance(&mut app, INFO_LIFETIME - Duration::from_millis(1));
        drawn.assert_visible(window, &mut app, &mut visual, Some("waiting"));
        advance(&mut app, Duration::from_millis(1));
        assert_eq!(waiting_count(window, &mut app), 0);
        drawn.assert_visible(window, &mut app, &mut visual, Some("replaced"));
        advance(&mut app, ERROR_LIFETIME - Duration::from_millis(1));
        drawn.assert_visible(window, &mut app, &mut visual, Some("replaced"));
        advance(&mut app, Duration::from_millis(1));
        drawn.assert_visible(window, &mut app, &mut visual, None);
    }
}

#[gpui::test]
fn hiding_at_deadline_promotes_once_and_each_successor_gets_its_full_time(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let drawn = DrawnToasts::default();

    show_toast(&ext, window, cx, drawn.toast(ToastKind::Info, "first"));
    show_toast(&ext, window, cx, drawn.toast(ToastKind::Info, "second"));
    show_toast(&ext, window, cx, drawn.toast(ToastKind::Error, "third"));
    drawn.assert_visible(window, cx, &mut visual, Some("first"));
    assert_eq!(waiting_count(window, cx), 2);

    // Hide 1 ns before the first deadline, then cross the exact 10 s mark.
    advance(cx, INFO_LIFETIME - Duration::from_nanos(1));
    drawn.assert_visible(window, cx, &mut visual, Some("first"));
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.hide_toast(window, cx))
        .unwrap();
    cx.run_until_parked();

    // Error waits ahead of info, so "third" is promoted first and keeps its 30 s.
    assert_eq!(waiting_count(window, cx), 1);
    drawn.assert_visible(window, cx, &mut visual, Some("third"));
    advance(cx, Duration::from_nanos(1));
    assert_eq!(waiting_count(window, cx), 1);
    drawn.assert_visible(window, cx, &mut visual, Some("third"));
    advance(cx, ERROR_LIFETIME - Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, Some("third"));
    advance(cx, Duration::from_millis(1));

    // "second" gets its full 10 s and leaves once.
    assert_eq!(waiting_count(window, cx), 0);
    drawn.assert_visible(window, cx, &mut visual, Some("second"));
    advance(cx, INFO_LIFETIME - Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, Some("second"));
    advance(cx, Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, None);
}
