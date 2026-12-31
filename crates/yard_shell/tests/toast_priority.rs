use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext};
use std::{cell::RefCell, collections::BTreeSet, rc::Rc, time::Duration};
use yard_shell::{Extension, Shell};
use yard_ui::{Toast, ToastKind};

const WIDTH: f32 = 800.;
const HEIGHT: f32 = 600.;
const INFO_LIFETIME: Duration = Duration::from_secs(10);
const ERROR_LIFETIME: Duration = Duration::from_secs(30);
const MINIMUM_RESUME: Duration = Duration::from_millis(800);

struct Card {
    node: String,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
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
        let ext = Extension::new(cx, "priority").unwrap();
        ext.register(cx, "priority.card", &[], |node, _, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
            })
            .into()
        });
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "priority.card", "root", "children");
        ext
    });
    let window = open_shell_window(cx);
    cx.simulate_window_resize(window.into(), gpui::size(gpui::px(WIDTH), gpui::px(HEIGHT)));
    activate(window, cx);
    draw(window, cx);
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    let card = visual.debug_bounds("CARD-a").expect("CARD-a bounds");
    visual.simulate_click(card.center(), gpui::Modifiers::default());
    draw(window, cx);
    assert_eq!(
        visual.update(|window, cx| yard_shell::focused_node(window, cx).map(|n| n.to_string())),
        Some("a".to_string())
    );
    (ext, window, visual)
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
}

fn hide_toast(ext: &Extension, window: gpui::WindowHandle<Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.hide_toast(window, cx))
        .unwrap();
}

fn has_toast(visual: &mut gpui::VisualTestContext) -> bool {
    visual.update(|window, cx| yard_shell::has_toast(window, cx))
}

fn waiting_count(visual: &mut gpui::VisualTestContext) -> usize {
    visual.update(|window, cx| yard_shell::toast_waiting_count(window, cx))
}

fn bounds_of(
    visual: &mut gpui::VisualTestContext,
    selector: &'static str,
) -> gpui::Bounds<gpui::Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"))
}

fn advance(cx: &mut TestAppContext, duration: Duration) {
    cx.run_until_parked();
    cx.executor().advance_clock(duration);
    cx.run_until_parked();
}

fn focus_toast(visual: &mut gpui::VisualTestContext) {
    visual.update(|window, cx| {
        let action = window
            .available_actions(cx)
            .into_iter()
            .find(|action| action.name().rsplit("::").next() == Some("FocusToast"))
            .expect("Focus Toast is available");
        window.dispatch_action(action, cx);
    });
}

#[derive(Default, Clone)]
struct DrawnToasts(Rc<RefCell<BTreeSet<String>>>);

impl DrawnToasts {
    fn toast(&self, kind: ToastKind, text: impl Into<String>) -> Toast {
        let text = text.into();
        let drawn = self.clone();
        Toast::localized(kind, move |_| {
            drawn.0.borrow_mut().insert(text.clone());
            text.clone().into()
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
        let drawn = self.0.borrow();
        assert_eq!(
            drawn.iter().map(String::as_str).collect::<Vec<_>>(),
            expected.into_iter().collect::<Vec<_>>()
        );
        assert_eq!(has_toast(visual), expected.is_some());
    }
}

#[gpui::test]
fn one_visible_info_25_more_and_an_error_shows_the_error_next(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let drawn = DrawnToasts::default();

    show_toast(&ext, window, cx, drawn.toast(ToastKind::Info, "visible"));
    drawn.assert_visible(window, cx, &mut visual, Some("visible"));

    for index in 0..25 {
        show_toast(
            &ext,
            window,
            cx,
            drawn.toast(ToastKind::Info, format!("info-{index}")),
        );
    }
    show_toast(&ext, window, cx, drawn.toast(ToastKind::Error, "err"));

    drawn.assert_visible(window, cx, &mut visual, Some("visible"));
    assert_eq!(waiting_count(&mut visual), 20);

    hide_toast(&ext, window, cx);
    drawn.assert_visible(window, cx, &mut visual, Some("err"));

    // infos 0..=4 dropped by the 25 infos; info-5 dropped when the error arrived.
    for index in 6..25 {
        hide_toast(&ext, window, cx);
        drawn.assert_visible(window, cx, &mut visual, Some(&format!("info-{index}")));
    }
    hide_toast(&ext, window, cx);
    drawn.assert_visible(window, cx, &mut visual, None);
}

#[gpui::test]
fn an_early_error_followed_by_25_others_is_still_there_and_is_next(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let drawn = DrawnToasts::default();

    show_toast(&ext, window, cx, drawn.toast(ToastKind::Info, "visible"));
    drawn.assert_visible(window, cx, &mut visual, Some("visible"));

    show_toast(
        &ext,
        window,
        cx,
        drawn.toast(ToastKind::Error, "early-error"),
    );
    for index in 0..25 {
        show_toast(
            &ext,
            window,
            cx,
            drawn.toast(ToastKind::Info, format!("info-{index}")),
        );
    }

    drawn.assert_visible(window, cx, &mut visual, Some("visible"));
    assert_eq!(waiting_count(&mut visual), 20);

    hide_toast(&ext, window, cx);
    drawn.assert_visible(window, cx, &mut visual, Some("early-error"));

    // With 1 error retained, only the newest 19 infos fit (info-6..=info-24).
    for index in 6..25 {
        hide_toast(&ext, window, cx);
        drawn.assert_visible(window, cx, &mut visual, Some(&format!("info-{index}")));
    }
    hide_toast(&ext, window, cx);
    drawn.assert_visible(window, cx, &mut visual, None);
}

#[gpui::test]
fn several_errors_keep_their_own_order_and_others_keep_theirs(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let drawn = DrawnToasts::default();

    show_toast(&ext, window, cx, drawn.toast(ToastKind::Info, "visible"));
    for (kind, text) in [
        (ToastKind::Info, "i1"),
        (ToastKind::Error, "e1"),
        (ToastKind::Warning, "w1"),
        (ToastKind::Error, "e2"),
        (ToastKind::Info, "i2"),
        (ToastKind::Error, "e3"),
        (ToastKind::Warning, "w2"),
    ] {
        show_toast(&ext, window, cx, drawn.toast(kind, text));
    }

    drawn.assert_visible(window, cx, &mut visual, Some("visible"));
    for expected in ["e1", "e2", "e3", "i1", "w1", "i2", "w2"] {
        hide_toast(&ext, window, cx);
        drawn.assert_visible(window, cx, &mut visual, Some(expected));
    }
    hide_toast(&ext, window, cx);
    drawn.assert_visible(window, cx, &mut visual, None);
}

#[gpui::test]
fn a_visible_toast_is_not_interrupted_by_an_error(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let drawn = DrawnToasts::default();

    for (visible_kind, visible_text, err_text) in [
        (ToastKind::Info, "visible-info", "err-after-info"),
        (ToastKind::Warning, "visible-warning", "err-after-warning"),
    ] {
        show_toast(&ext, window, cx, drawn.toast(visible_kind, visible_text));
        drawn.assert_visible(window, cx, &mut visual, Some(visible_text));

        show_toast(&ext, window, cx, drawn.toast(ToastKind::Error, err_text));
        drawn.assert_visible(window, cx, &mut visual, Some(visible_text));
        assert_eq!(waiting_count(&mut visual), 1);

        hide_toast(&ext, window, cx);
        drawn.assert_visible(window, cx, &mut visual, Some(err_text));
        hide_toast(&ext, window, cx);
        drawn.assert_visible(window, cx, &mut visual, None);
    }
}

#[gpui::test]
fn twenty_waiting_errors_refuse_warning_and_info_and_drop_oldest_error(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let drawn = DrawnToasts::default();

    show_toast(&ext, window, cx, drawn.toast(ToastKind::Info, "visible"));
    for index in 0..20 {
        show_toast(
            &ext,
            window,
            cx,
            drawn.toast(ToastKind::Error, format!("e-{index}")),
        );
    }
    assert_eq!(waiting_count(&mut visual), 20);

    show_toast(
        &ext,
        window,
        cx,
        drawn.toast(ToastKind::Warning, "refused-warning"),
    );
    assert_eq!(waiting_count(&mut visual), 20);
    show_toast(
        &ext,
        window,
        cx,
        drawn.toast(ToastKind::Info, "refused-info"),
    );
    assert_eq!(waiting_count(&mut visual), 20);

    show_toast(&ext, window, cx, drawn.toast(ToastKind::Error, "e-20"));
    assert_eq!(waiting_count(&mut visual), 20);

    drawn.assert_visible(window, cx, &mut visual, Some("visible"));
    for index in 1..=20 {
        hide_toast(&ext, window, cx);
        drawn.assert_visible(window, cx, &mut visual, Some(&format!("e-{index}")));
    }
    hide_toast(&ext, window, cx);
    drawn.assert_visible(window, cx, &mut visual, None);
}

#[gpui::test]
fn a_waiting_keyed_info_that_becomes_an_error_goes_first_in_its_error_place(
    cx: &mut TestAppContext,
) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let drawn = DrawnToasts::default();

    show_toast(&ext, window, cx, drawn.toast(ToastKind::Info, "visible"));
    show_toast(&ext, window, cx, drawn.toast(ToastKind::Info, "i0"));
    show_toast(
        &ext,
        window,
        cx,
        drawn.toast(ToastKind::Info, "k0-info").key("k0"),
    );
    show_toast(&ext, window, cx, drawn.toast(ToastKind::Error, "e1"));
    show_toast(
        &ext,
        window,
        cx,
        drawn.toast(ToastKind::Info, "k2-info").key("k2"),
    );
    show_toast(&ext, window, cx, drawn.toast(ToastKind::Error, "e2"));
    show_toast(&ext, window, cx, drawn.toast(ToastKind::Info, "tail-info"));
    assert_eq!(waiting_count(&mut visual), 6);

    show_toast(
        &ext,
        window,
        cx,
        drawn.toast(ToastKind::Error, "k2-error").key("k2"),
    );
    show_toast(
        &ext,
        window,
        cx,
        drawn.toast(ToastKind::Error, "k0-error").key("k0"),
    );
    assert_eq!(waiting_count(&mut visual), 6);

    drawn.assert_visible(window, cx, &mut visual, Some("visible"));
    for expected in ["k0-error", "e1", "k2-error", "e2", "i0", "tail-info"] {
        hide_toast(&ext, window, cx);
        drawn.assert_visible(window, cx, &mut visual, Some(expected));
    }
    hide_toast(&ext, window, cx);
    drawn.assert_visible(window, cx, &mut visual, None);
}

#[gpui::test]
fn error_leaves_at_30_seconds_and_info_at_10(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);

    show_toast(&ext, window, cx, Toast::new(ToastKind::Info, "info"));
    draw(window, cx);
    advance(cx, INFO_LIFETIME - Duration::from_millis(100));
    draw(window, cx);
    assert!(has_toast(&mut visual), "info is still shown at 9.9 s");
    advance(cx, Duration::from_millis(100));
    draw(window, cx);
    assert!(!has_toast(&mut visual), "info leaves at 10 s");

    show_toast(&ext, window, cx, Toast::new(ToastKind::Error, "error"));
    draw(window, cx);
    advance(cx, Duration::from_millis(29_900));
    draw(window, cx);
    assert!(has_toast(&mut visual), "error is still shown at 29.9 s");
    advance(cx, Duration::from_millis(100));
    draw(window, cx);
    assert!(!has_toast(&mut visual), "error leaves at 30 s");
}

#[gpui::test]
fn hover_focus_and_inactive_window_pause_an_error_toast(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let other = open_shell_window(cx);
    activate(window, cx);
    let prior_focus = visual.update(|window, cx| window.focused(cx).unwrap());
    let drawn = DrawnToasts::default();

    show_toast(&ext, window, cx, drawn.toast(ToastKind::Error, "err"));
    drawn.assert_visible(window, cx, &mut visual, Some("err"));

    advance(cx, ERROR_LIFETIME - Duration::from_millis(500));
    drawn.assert_visible(window, cx, &mut visual, Some("err"));

    let center = bounds_of(&mut visual, "TOAST").center();
    visual.simulate_mouse_move(center, None, Default::default());
    advance(cx, ERROR_LIFETIME);
    drawn.assert_visible(window, cx, &mut visual, Some("err"));

    focus_toast(&mut visual);
    activate(other, cx);
    visual.simulate_mouse_move(
        gpui::point(gpui::px(10.), gpui::px(10.)),
        None,
        Default::default(),
    );
    advance(cx, ERROR_LIFETIME);
    drawn.assert_visible(window, cx, &mut visual, Some("err"));

    activate(window, cx);
    advance(cx, ERROR_LIFETIME);
    drawn.assert_visible(window, cx, &mut visual, Some("err"));

    visual.update(|window, cx| prior_focus.focus(window, cx));
    advance(cx, MINIMUM_RESUME - Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, Some("err"));
    advance(cx, Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, None);
}

#[gpui::test]
fn a_late_timer_of_the_previous_toast_does_not_close_the_next_one(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let drawn = DrawnToasts::default();

    show_toast(&ext, window, cx, drawn.toast(ToastKind::Info, "first"));
    show_toast(&ext, window, cx, drawn.toast(ToastKind::Error, "second"));
    drawn.assert_visible(window, cx, &mut visual, Some("first"));

    advance(cx, Duration::from_secs(9));
    hide_toast(&ext, window, cx);
    drawn.assert_visible(window, cx, &mut visual, Some("second"));

    // Past the first toast's 10 s deadline: the error must stay open.
    advance(cx, Duration::from_secs(2));
    drawn.assert_visible(window, cx, &mut visual, Some("second"));
    advance(
        cx,
        ERROR_LIFETIME - Duration::from_secs(2) - Duration::from_millis(1),
    );
    drawn.assert_visible(window, cx, &mut visual, Some("second"));
    advance(cx, Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, None);

    // Replacing a visible keyed info with an error resets the timer to 30 s.
    show_toast(
        &ext,
        window,
        cx,
        drawn.toast(ToastKind::Info, "keyed-info").key("k"),
    );
    drawn.assert_visible(window, cx, &mut visual, Some("keyed-info"));
    advance(cx, Duration::from_secs(9));
    show_toast(
        &ext,
        window,
        cx,
        drawn.toast(ToastKind::Error, "keyed-error").key("k"),
    );
    drawn.assert_visible(window, cx, &mut visual, Some("keyed-error"));
    advance(cx, Duration::from_secs(2));
    drawn.assert_visible(window, cx, &mut visual, Some("keyed-error"));
    advance(
        cx,
        ERROR_LIFETIME - Duration::from_secs(2) - Duration::from_millis(1),
    );
    drawn.assert_visible(window, cx, &mut visual, Some("keyed-error"));
    advance(cx, Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, None);
}

#[gpui::test]
fn first_frame_starts_the_error_lifetime(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let drawn = DrawnToasts::default();

    visual.update(|window, cx| {
        ext.show_toast(drawn.toast(ToastKind::Error, "initial-error"), window, cx);
        cx.background_executor()
            .advance_clock(Duration::from_secs(5));
        assert!(
            drawn.0.borrow().is_empty(),
            "no frame drew the error during the stall"
        );
    });
    drawn.assert_visible(window, cx, &mut visual, Some("initial-error"));
    advance(cx, ERROR_LIFETIME - Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, Some("initial-error"));
    advance(cx, Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, None);

    show_toast(&ext, window, cx, drawn.toast(ToastKind::Info, "first"));
    show_toast(
        &ext,
        window,
        cx,
        drawn.toast(ToastKind::Error, "successor-error"),
    );
    drawn.assert_visible(window, cx, &mut visual, Some("first"));
    visual.update(|window, cx| {
        ext.hide_toast(window, cx);
        cx.background_executor()
            .advance_clock(Duration::from_secs(5));
        assert!(
            !drawn.0.borrow().contains("successor-error"),
            "no frame drew the successor error during the stall"
        );
    });
    drawn.assert_visible(window, cx, &mut visual, Some("successor-error"));
    advance(cx, ERROR_LIFETIME - Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, Some("successor-error"));
    advance(cx, Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, None);
}
