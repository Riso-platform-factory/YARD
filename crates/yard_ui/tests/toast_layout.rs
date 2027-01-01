#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;

use gpui::{
    AppContext, Bounds, ClipboardItem, Context, InteractiveElement, IntoElement, ParentElement,
    Pixels, Render, Role, ScrollDelta, ScrollEvent, Styled, TestAppContext, TouchPhase,
    VisualTestContext, Window, accesskit::Live, div, point, px, size,
};
use std::{cell::Cell, rc::Rc, time::Duration};
use yard_ui::{Toast, ToastHideReason, ToastKind, ToastLayer};

const ENTRY_SETTLED: Duration = Duration::from_millis(250);
const SIDE_MARGIN: f32 = 16.;

fn spaced_message(target_len: usize) -> String {
    let chunk = "Request failed because the upstream service timed out. ";
    chunk.repeat(target_len / chunk.len() + 1)[..target_len].to_string()
}

fn unbroken_message(len: usize) -> String {
    "x".repeat(len)
}

fn bounds_of(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"))
}

fn contains_bounds(outer: Bounds<Pixels>, inner: Bounds<Pixels>, tol: f32) -> bool {
    let t = px(tol);
    inner.left() >= outer.left() - t
        && inner.right() <= outer.right() + t
        && inner.top() >= outer.top() - t
        && inner.bottom() <= outer.bottom() + t
}

fn overlaps(a: Bounds<Pixels>, b: Bounds<Pixels>, tol: f32) -> bool {
    let t = px(tol);
    !(a.right() <= b.left() + t
        || b.right() <= a.left() + t
        || a.bottom() <= b.top() + t
        || b.bottom() <= a.top() + t)
}

fn near(actual: Pixels, expected: f32, tol: f32, label: &str) {
    assert!(
        (f32::from(actual) - expected).abs() <= tol,
        "{label}: got {actual:?}, expected {expected}px (tol {tol}px)"
    );
}

fn draw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
}

fn draw_settled(cx: &mut TestAppContext, visual: &mut VisualTestContext) {
    draw(visual);
    cx.executor().advance_clock(ENTRY_SETTLED);
    visual.run_until_parked();
    draw(visual);
}

struct ToastHost(gpui::Entity<ToastLayer>);

impl Render for ToastHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        a11y::record_frame(window, cx);
        self.0.clone()
    }
}

fn open_layer(
    cx: &mut TestAppContext,
    win_width: f32,
    win_height: f32,
    font_size: f32,
) -> (gpui::Entity<ToastLayer>, VisualTestContext) {
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        yard_ui::init(cx);
    });
    let window = cx.open_window(size(px(win_width), px(win_height)), |window, cx| {
        ToastHost(cx.new(|cx| ToastLayer::for_window(window, cx)))
    });
    let layer = window
        .read_with(cx, |host, _| host.0.clone())
        .expect("toast layer");
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_accessibility_activation();
    visual.update(|window, _| {
        window.activate_window();
        window.set_rem_size(px(font_size));
    });
    draw(&mut visual);
    (layer, visual)
}

fn assert_toast_geometry(
    visual: &mut VisualTestContext,
    win_width: f32,
    win_height: f32,
    font_size: f32,
    context: &str,
) {
    let window_bounds = Bounds::new(point(px(0.), px(0.)), size(px(win_width), px(win_height)));
    let toast = bounds_of(visual, "TOAST");
    let message = bounds_of(visual, "TOAST-MESSAGE");
    let action = bounds_of(visual, "TOAST-ACTION");
    let copy = bounds_of(visual, "TOAST-COPY");
    let dismiss = bounds_of(visual, "TOAST-DISMISS");

    assert!(
        toast.left() >= px(SIDE_MARGIN - 0.5),
        "{context}: toast left margin < 16px: {toast:?}"
    );
    assert!(
        toast.right() <= px(win_width - SIDE_MARGIN + 0.5),
        "{context}: toast right margin < 16px: {toast:?}"
    );
    assert!(
        toast.size.width <= px(30. * font_size + 0.5),
        "{context}: toast exceeds 30 rem ({}px): {toast:?}",
        30. * font_size
    );
    assert!(
        message.size.height <= px(win_height * 0.4 + 0.5),
        "{context}: TOAST-MESSAGE exceeds 40% of window height ({}px): {message:?}",
        win_height * 0.4
    );

    for (name, btn) in [
        ("TOAST-ACTION", action),
        ("TOAST-COPY", copy),
        ("TOAST-DISMISS", dismiss),
    ] {
        assert!(
            contains_bounds(window_bounds, btn, 0.5),
            "{context}: {name} {btn:?} outside window {window_bounds:?}"
        );
        assert!(
            contains_bounds(toast, btn, 0.5),
            "{context}: {name} {btn:?} outside TOAST {toast:?}"
        );
    }

    let parts = [
        ("TOAST-MESSAGE", message),
        ("TOAST-ACTION", action),
        ("TOAST-COPY", copy),
        ("TOAST-DISMISS", dismiss),
    ];
    for i in 0..parts.len() {
        for j in (i + 1)..parts.len() {
            assert!(
                !overlaps(parts[i].1, parts[j].1, 0.5),
                "{context}: {} {:?} overlaps {} {:?}",
                parts[i].0,
                parts[i].1,
                parts[j].0,
                parts[j].1
            );
        }
    }
}

#[gpui::test]
fn long_messages_wrap_fit_with_margins_and_buttons_do_not_overlap(cx: &mut TestAppContext) {
    let cases = [
        ("spaced", spaced_message(500)),
        ("unbroken", unbroken_message(500)),
    ];
    for font in [16., 22.] {
        for (width, height) in [(800., 600.), (320., 400.)] {
            let mut app = cx.new_app();
            let (layer, mut visual) = open_layer(&mut app, width, height, font);

            // Reference height for a single-line message at this font size.
            visual.update(|_, cx| {
                layer.update(cx, |layer, cx| {
                    layer.show_toast(Toast::new(ToastKind::Info, "Short"), cx);
                });
            });
            draw_settled(&mut app, &mut visual);
            let single_line_height = bounds_of(&mut visual, "TOAST-MESSAGE").size.height;

            for (kind_name, message_text) in &cases {
                let context = format!("{kind_name} font={font} win={width}x{height}");
                visual.update(|_, cx| {
                    layer.update(cx, |layer, cx| {
                        layer.hide_toast(ToastHideReason::HideToast, cx);
                        layer.show_toast(
                            Toast::new(ToastKind::Error, message_text.clone())
                                .action("Retry", |_, _| {}),
                            cx,
                        );
                    });
                });
                draw_settled(&mut app, &mut visual);
                assert_toast_geometry(&mut visual, width, height, font, &context);

                let msg_height = bounds_of(&mut visual, "TOAST-MESSAGE").size.height;
                assert!(
                    msg_height > single_line_height * 1.5,
                    "{context}: expected wrapped multi-line message, got {msg_height:?} vs single-line {single_line_height:?}"
                );
            }
        }
    }
}

struct ScrollBackdrop {
    layer: gpui::Entity<ToastLayer>,
    under_scrolls: Rc<Cell<usize>>,
}

impl Render for ScrollBackdrop {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let scrolls = self.under_scrolls.clone();
        div()
            .id("toast-scroll-backdrop")
            .relative()
            .size_full()
            .on_scroll(move |_, _, _| {
                scrolls.set(scrolls.get() + 1);
            })
            .child(self.layer.clone())
    }
}

#[gpui::test]
fn wheel_over_long_message_does_not_reach_below(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        yard_ui::init(cx);
    });
    let under_scrolls = Rc::new(Cell::new(0));
    let mut layer_out = None;
    let window = cx.open_window(size(px(320.), px(400.)), |window, cx| {
        let layer = cx.new(|cx| ToastLayer::for_window(window, cx));
        layer_out = Some(layer.clone());
        ScrollBackdrop {
            layer,
            under_scrolls: under_scrolls.clone(),
        }
    });
    let layer = layer_out.expect("layer created");
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    visual.update(|window, cx| {
        window.activate_window();
        window.set_rem_size(px(22.));
        layer.update(cx, |layer, cx| {
            layer.show_toast(
                Toast::new(ToastKind::Error, spaced_message(500)).action("Retry", |_, _| {}),
                cx,
            );
        });
    });
    draw_settled(cx, &mut visual);

    // Positive control: wheel outside the toast reaches the backdrop.
    visual.simulate_event(ScrollEvent {
        position: point(px(10.), px(10.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(-120.))),
        touch_phase: TouchPhase::Moved,
        ..ScrollEvent::default()
    });
    draw(&mut visual);
    assert_eq!(under_scrolls.get(), 1, "wheel outside toast reaches below");

    // Wheel over the scrolled message viewport must not reach the backdrop.
    let message = bounds_of(&mut visual, "TOAST-MESSAGE");
    visual.simulate_event(ScrollEvent {
        position: message.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-120.))),
        touch_phase: TouchPhase::Moved,
        ..ScrollEvent::default()
    });
    draw(&mut visual);
    assert_eq!(
        under_scrolls.get(),
        1,
        "wheel over TOAST-MESSAGE must not reach what is under the toast"
    );
}

#[gpui::test]
fn short_toast_keeps_pre_change_bounds(cx: &mut TestAppContext) {
    // Baseline measured on the untouched codebase before c5-toasts:
    // 800x600 window, rem_size=16px, locale="en", NoopTextSystem.
    let (layer, mut visual) = open_layer(cx, 800., 600., 16.);

    visual.update(|_, cx| {
        layer.update(cx, |layer, cx| {
            layer.show_toast(Toast::new(ToastKind::Info, "Short message"), cx);
        });
    });
    draw_settled(cx, &mut visual);
    let toast = bounds_of(&mut visual, "TOAST");
    let dismiss = bounds_of(&mut visual, "TOAST-DISMISS");
    near(toast.origin.x, 312., 0.5, "short toast x");
    near(toast.origin.y, 523.5, 0.5, "short toast y");
    near(toast.size.width, 175.5, 0.5, "short toast width");
    near(toast.size.height, 36.5, 0.5, "short toast height");
    near(dismiss.origin.x, 462.5, 0.5, "short dismiss x");
    near(dismiss.origin.y, 532.5, 0.5, "short dismiss y");
    near(dismiss.size.width, 18., 0.5, "short dismiss width");
    near(dismiss.size.height, 18., 0.5, "short dismiss height");

    visual.update(|_, cx| {
        layer.update(cx, |layer, cx| {
            layer.hide_toast(ToastHideReason::HideToast, cx);
            layer.show_toast(
                Toast::new(ToastKind::Info, "Short message").action("Retry", |_, _| {}),
                cx,
            );
        });
    });
    draw_settled(cx, &mut visual);
    let toast = bounds_of(&mut visual, "TOAST");
    let action = bounds_of(&mut visual, "TOAST-ACTION");
    let dismiss = bounds_of(&mut visual, "TOAST-DISMISS");
    near(toast.origin.x, 283., 0.5, "short action toast x");
    near(toast.origin.y, 523.5, 0.5, "short action toast y");
    near(toast.size.width, 233.5, 0.5, "short action toast width");
    near(toast.size.height, 36.5, 0.5, "short action toast height");
    near(action.origin.x, 433.5, 0.5, "short action x");
    near(action.origin.y, 530.5, 0.5, "short action y");
    near(action.size.width, 50., 0.5, "short action width");
    near(action.size.height, 22., 0.5, "short action height");
    near(dismiss.origin.x, 491.5, 0.5, "short action dismiss x");
    near(dismiss.origin.y, 532.5, 0.5, "short action dismiss y");
    near(dismiss.size.width, 18., 0.5, "short action dismiss width");
    near(dismiss.size.height, 18., 0.5, "short action dismiss height");
}

#[gpui::test]
fn shrinking_window_while_toast_is_visible_keeps_every_button_visible(cx: &mut TestAppContext) {
    let (layer, mut visual) = open_layer(cx, 800., 600., 16.);
    let window_handle = visual.update(|window, _| window.window_handle());
    visual.update(|_, cx| {
        layer.update(cx, |layer, cx| {
            layer.show_toast(
                Toast::new(ToastKind::Error, spaced_message(500)).action("Retry", |_, _| {}),
                cx,
            );
        });
    });
    draw_settled(cx, &mut visual);
    assert_toast_geometry(&mut visual, 800., 600., 16., "initial 800x600");

    cx.simulate_window_resize(window_handle, size(px(320.), px(400.)));
    draw(&mut visual);
    assert_toast_geometry(&mut visual, 320., 400., 16., "resized 320x400");
}

#[gpui::test]
fn copy_button_only_appears_on_errors_and_copies_by_pointer_and_keyboard(cx: &mut TestAppContext) {
    let (layer, mut visual) = open_layer(cx, 800., 600., 16.);

    for kind in [ToastKind::Info, ToastKind::Warning] {
        visual.update(|_, cx| {
            layer.update(cx, |layer, cx| {
                layer.hide_toast(ToastHideReason::HideToast, cx);
                layer.show_toast(
                    Toast::new(kind, "not an error").action("Retry", |_, _| {}),
                    cx,
                );
            });
        });
        draw(&mut visual);
        assert_eq!(
            visual.debug_bounds("TOAST-COPY"),
            None,
            "only Error toasts have a Copy button ({kind:?})"
        );
    }

    let message = spaced_message(500);
    let action_runs = Rc::new(Cell::new(0));
    let runs = action_runs.clone();
    visual.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
        layer.update(cx, |layer, cx| {
            layer.hide_toast(ToastHideReason::HideToast, cx);
            layer.show_toast(
                Toast::new(ToastKind::Error, message.clone()).action("Retry", move |_, _| {
                    runs.set(runs.get() + 1);
                }),
                cx,
            );
        });
    });
    draw_settled(cx, &mut visual);

    let copy = bounds_of(&mut visual, "TOAST-COPY");
    let action = bounds_of(&mut visual, "TOAST-ACTION");
    let dismiss = bounds_of(&mut visual, "TOAST-DISMISS");
    assert!(
        action.center().x < copy.center().x && copy.center().x < dismiss.center().x,
        "Copy sits between action and close: action={action:?} copy={copy:?} dismiss={dismiss:?}"
    );

    // By pointer.
    visual.simulate_click(copy.center(), Default::default());
    draw(&mut visual);
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(message.clone())
    );
    assert!(layer.read_with(cx, |layer, _| layer.has_active_toast()));
    assert_eq!(action_runs.get(), 0);

    // By keyboard: enter.
    visual.update(|window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
        layer.update(cx, |layer, cx| layer.focus_toast(window, cx));
    });
    draw(&mut visual);
    visual.update(|window, cx| window.focus_next(cx));
    draw(&mut visual);
    visual.simulate_keystrokes("enter");
    draw(&mut visual);
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(message.clone())
    );
    assert!(layer.read_with(cx, |layer, _| layer.has_active_toast()));
    assert_eq!(action_runs.get(), 0);

    // By keyboard: space.
    visual.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
    });
    visual.simulate_keystrokes("space");
    draw(&mut visual);
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(message)
    );
    assert!(layer.read_with(cx, |layer, _| layer.has_active_toast()));
    assert_eq!(action_runs.get(), 0);
}

#[gpui::test]
fn tab_order_cycles_action_copy_close_and_focus_toast_starts_at_action_or_close(
    cx: &mut TestAppContext,
) {
    let (layer, mut visual) = open_layer(cx, 800., 600., 16.);

    // Error with action: Focus Toast starts at action; tab goes action -> Copy -> close -> action.
    visual.update(|window, cx| {
        layer.update(cx, |layer, cx| {
            layer.show_toast(
                Toast::new(ToastKind::Error, "tab check").action("Retry", |_, _| {}),
                cx,
            );
            layer.focus_toast(window, cx);
        });
    });
    draw(&mut visual);
    let action_focus = visual.update(|window, cx| window.focused(cx).expect("action focused"));

    visual.update(|window, cx| window.focus_next(cx));
    draw(&mut visual);
    let copy_focus = visual.update(|window, cx| window.focused(cx).expect("copy focused"));
    assert_ne!(copy_focus, action_focus);

    // Confirm the middle stop is Copy.
    visual.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
    });
    visual.simulate_keystrokes("enter");
    draw(&mut visual);
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some("tab check".to_string())
    );
    assert!(layer.read_with(cx, |layer, _| layer.has_active_toast()));

    visual.update(|window, cx| window.focus_next(cx));
    draw(&mut visual);
    let close_focus = visual.update(|window, cx| window.focused(cx).expect("close focused"));
    assert_ne!(close_focus, action_focus);
    assert_ne!(close_focus, copy_focus);

    visual.update(|window, cx| window.focus_next(cx));
    draw(&mut visual);
    assert!(
        visual.update(|window, _| action_focus.is_focused(window)),
        "tab after close returns to action"
    );

    // Reverse check with shift-tab.
    visual.update(|window, cx| window.focus_prev(cx));
    draw(&mut visual);
    assert!(visual.update(|window, _| close_focus.is_focused(window)));

    visual.simulate_keystrokes("enter");
    draw(&mut visual);
    assert!(
        !layer.read_with(cx, |layer, _| layer.has_active_toast()),
        "enter on close dismisses toast"
    );

    // Error without action: Focus Toast starts at the close button.
    visual.update(|window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("unchanged".into()));
        layer.update(cx, |layer, cx| {
            layer.show_toast(Toast::new(ToastKind::Error, "no action"), cx);
            layer.focus_toast(window, cx);
        });
    });
    draw(&mut visual);
    visual.simulate_keystrokes("enter");
    draw(&mut visual);
    assert!(
        !layer.read_with(cx, |layer, _| layer.has_active_toast()),
        "enter after focus_toast without action closes the toast"
    );
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some("unchanged".to_string())
    );
}

#[gpui::test]
fn copy_after_language_switch_copies_the_text_shown_now(cx: &mut TestAppContext) {
    let (layer, mut visual) = open_layer(cx, 800., 600., 16.);
    let expected_en = visual.update(|_, cx| yard_i18n::t(cx, "yard_ui.dismiss"));

    visual.update(|_, cx| {
        layer.update(cx, |layer, cx| {
            layer.show_toast(
                Toast::localized(ToastKind::Error, |cx| yard_i18n::t(cx, "yard_ui.dismiss")),
                cx,
            );
        });
    });
    draw_settled(cx, &mut visual);

    visual.update(|_, cx| {
        yard_i18n::set_system_locale_for_tests(cx, Some("vi"));
    });
    draw(&mut visual);
    let expected_vi = visual.update(|_, cx| yard_i18n::t(cx, "yard_ui.dismiss"));
    assert_ne!(expected_vi, expected_en);

    let copy = bounds_of(&mut visual, "TOAST-COPY");
    visual.simulate_click(copy.center(), Default::default());
    draw(&mut visual);
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(expected_vi.to_string())
    );
}

#[gpui::test]
fn error_toast_announces_once_labels_whole_text_and_names_copy_button(cx: &mut TestAppContext) {
    let (layer, mut visual) = open_layer(cx, 800., 600., 16.);
    let message = spaced_message(500);

    visual.update(|_, cx| {
        layer.update(cx, |layer, cx| {
            layer.show_toast(
                Toast::new(ToastKind::Error, message.clone()).action("Retry", |_, _| {}),
                cx,
            );
        });
    });
    draw_settled(cx, &mut visual);
    let updates = a11y::take_frames(&mut visual);
    let assertive_announcements: Vec<_> = updates
        .iter()
        .flat_map(|update| update.nodes.iter())
        .filter(|(_, node)| node.live() == Some(Live::Assertive))
        .collect();
    assert_eq!(
        assertive_announcements.len(),
        1,
        "error toast is announced once"
    );
    assert_eq!(
        assertive_announcements[0].1.label(),
        Some(message.as_str()),
        "toast accessible label is the whole message"
    );

    let snapshot = a11y::draw_active_tree(&mut visual);
    let copy_node = snapshot
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Copy message"))
        .map(|(_, node)| node)
        .expect("Copy button named \"Copy message\" in a11y tree");
    assert_eq!(copy_node.role(), Role::Button);

    // Pressing Copy must not announce the toast again.
    a11y::take_frames(&mut visual);
    let copy = bounds_of(&mut visual, "TOAST-COPY");
    visual.simulate_click(copy.center(), Default::default());
    draw(&mut visual);
    let after_copy = a11y::take_frames(&mut visual);
    let reannounced = after_copy
        .iter()
        .flat_map(|update| update.nodes.iter())
        .filter(|(_, node)| matches!(node.live(), Some(Live::Assertive | Live::Polite)))
        .count();
    assert_eq!(reannounced, 0, "Copy must not trigger another announcement");
}

#[gpui::test]
fn long_action_label_stays_inside_toast_and_window_and_keeps_a11y_name(cx: &mut TestAppContext) {
    let spaced_action = "Retry downloading the missing configuration archive from now";
    let unbroken_action = "R".repeat(60);
    assert_eq!(spaced_action.chars().count(), 60);
    assert_eq!(unbroken_action.chars().count(), 60);

    let cases = [
        ("spaced_action", spaced_action),
        ("unbroken_action", unbroken_action.as_str()),
    ];
    for font in [16., 22.] {
        for (width, height) in [(320., 400.), (800., 600.)] {
            for (kind_name, action_label) in cases {
                let context = format!("{kind_name} font={font} win={width}x{height}");
                let mut app = cx.new_app();
                let (layer, mut visual) = open_layer(&mut app, width, height, font);
                visual.update(|_, cx| {
                    layer.update(cx, |layer, cx| {
                        layer.show_toast(
                            Toast::new(ToastKind::Error, "Import failed")
                                .action(action_label, |_, _| {}),
                            cx,
                        );
                    });
                });
                draw_settled(&mut app, &mut visual);
                assert_toast_geometry(&mut visual, width, height, font, &context);

                let snapshot = a11y::draw_active_tree(&mut visual);
                assert!(
                    snapshot
                        .nodes
                        .iter()
                        .any(|(_, node)| node.role() == Role::Button
                            && node.label() == Some(action_label)),
                    "{context}: action button must keep its whole accessible name"
                );
            }
        }
    }
}

#[gpui::test]
fn info_toast_announces_politely_once_then_turns_live_region_off(cx: &mut TestAppContext) {
    let (layer, mut visual) = open_layer(cx, 800., 600., 16.);
    let message = "Configuration saved";
    visual.update(|_, cx| {
        layer.update(cx, |layer, cx| {
            layer.show_toast(Toast::new(ToastKind::Info, message), cx);
        });
    });
    draw_settled(cx, &mut visual);
    let frames = a11y::take_frames(&mut visual);
    let announcements: Vec<_> = frames
        .iter()
        .enumerate()
        .flat_map(|(index, frame)| frame.nodes.iter().map(move |(_, node)| (index, node)))
        .filter(|(_, node)| node.live() == Some(Live::Polite))
        .collect();
    assert_eq!(
        announcements.len(),
        1,
        "Info toast announces politely once across the drawn frames"
    );
    let (announced_at, announcement) = announcements[0];
    assert_eq!(announcement.label(), Some(message));
    assert_eq!(announcement.value(), Some(message));
    let later: Vec<_> = frames[announced_at + 1..]
        .iter()
        .flat_map(|frame| &frame.nodes)
        .filter(|(_, node)| node.label() == Some(message))
        .collect();
    assert!(
        !later.is_empty(),
        "the announcement is followed by a quiet frame"
    );
    for (_, node) in later {
        assert_eq!(node.live(), Some(Live::Off));
    }
    draw(&mut visual);
    let redrawn = a11y::take_frames(&mut visual);
    assert!(!redrawn.is_empty(), "redraw publishes a frame");
    assert!(
        redrawn
            .iter()
            .flat_map(|frame| &frame.nodes)
            .all(|(_, node)| !matches!(node.live(), Some(Live::Polite | Live::Assertive)))
    );
}
