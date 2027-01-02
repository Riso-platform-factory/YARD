//! Acceptance tests for the `TEXT_AREA_TOUR=grow` tour case.

#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;
use gpui::{
    AnyWindowHandle, Bounds, KeyUpEvent, Keystroke, Modifiers, MouseButton, Pixels, ScrollDelta,
    ScrollEvent, Size, TestAppContext, TouchPhase, VisualTestContext, WindowOptions,
    accesskit::{Node, Role},
    point, px, size,
};

const CARD: &str = "text-area-tour-card";
const TITLE: &str = "text-area-tour-title";
const GROUP_0: &str = "text-area-tour-group-0";
const GROUP_0_HEADING: &str = "text-area-tour-group-0-heading";
const GROUP_0_STATUS: &str = "text-area-tour-group-0-status";
const GROUP_1: &str = "text-area-tour-group-1";
const GROUP_1_HEADING: &str = "text-area-tour-group-1-heading";

const MESSAGE_FRAME: &str = "text-area-tour-grow-message-frame";
const SEND: &str = "text-area-tour-grow-send";
const FILL_10: &str = "text-area-tour-grow-fill-10";
const NARROW: &str = "text-area-tour-grow-narrow";
const WIDE: &str = "text-area-tour-grow-wide";
const NOTES_FRAME: &str = "text-area-tour-grow-notes-frame";

#[cfg(target_os = "macos")]
const CONFIRM_KEY: &str = "cmd-enter";
#[cfg(not(target_os = "macos"))]
const CONFIRM_KEY: &str = "ctrl-enter";

fn run_in_child(test_name: &str) -> bool {
    const GUARD: &str = "TEXT_AREA_TOUR_GROW_TEST_CHILD";
    if std::env::var(GUARD).as_deref() == Ok(test_name) {
        return false;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test_name, "--nocapture"])
        .env("TEXT_AREA_TOUR", "grow")
        .env(GUARD, test_name)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "child test {test_name} failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    true
}

fn open_grow_tour(cx: &mut TestAppContext, window_size: Size<Pixels>) -> VisualTestContext {
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::bind_text_area_keys(cx);
        yard_shell::bind_default_keys(cx);
        let ext = yard_shell::Extension::new(cx, "text_area_tour").unwrap();
        text_area_tour::init(cx, &ext);
        ext
    });
    let window = {
        let __yard_open = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    titlebar: Some(yard_ui::titlebar_options("yard")),
                    ..Default::default()
                },
                yard_shell::new_shell,
            )
        });
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    let handle = AnyWindowHandle::from(window);
    cx.simulate_window_resize(handle, window_size);
    handle
        .update(cx, |_, window, cx| {
            ext.open_page(window, cx, "tour:text_area_tour");
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle, cx);
    visual.simulate_accessibility_activation();
    visual.update(|window, _| window.activate_window());
    settle_scheduled(&mut visual);
    visual
}

/// Pumps only frames GPUI scheduled itself (executor tasks and `on_next_frame`
/// callbacks). Never calls `window.refresh()` or `window.draw(cx)`, so GPUI's
/// `flush_effects` draws the window only when GPUI itself marked it dirty.
fn settle_scheduled(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..16 {
        let ran = visual.update(|window, cx| window.simulate_next_frame(cx));
        visual.run_until_parked();
        if ran == 0 {
            break;
        }
    }
}

fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector:?}"))
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let pos = bounds(visual, selector).center();
    let modifiers = Modifiers::default();
    visual.simulate_mouse_move(pos, None, modifiers);
    visual.simulate_mouse_down(pos, MouseButton::Left, modifiers);
    visual.simulate_mouse_up(pos, MouseButton::Left, modifiers);
    settle_scheduled(visual);
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    settle_scheduled(visual);
}

fn type_text(visual: &mut VisualTestContext, text: &str) {
    visual.simulate_input(text);
    settle_scheduled(visual);
}

fn approx(actual: Pixels, expected: Pixels) -> bool {
    (f32::from(actual) - f32::from(expected)).abs() <= 1.
}

fn rows_status_text(visual: &mut VisualTestContext) -> String {
    let statuses: Vec<String> = visual.update(|window, _| {
        a11y::text_nodes(window)
            .into_iter()
            .filter(|node| node.1.role() == Role::Status)
            .map(|node| node.1.label().unwrap().to_owned())
            .collect()
    });
    statuses
        .iter()
        .find(|text| text.starts_with("Rows:"))
        .cloned()
        .unwrap_or_else(|| {
            panic!("expected a StatusLine starting with \"Rows:\", got {statuses:?}")
        })
}

fn multiline_node_in(visual: &mut VisualTestContext, frame_selector: &'static str) -> Node {
    let frame = bounds(visual, frame_selector).dilate(px(2.));
    visual.simulate_accessibility_activation();
    settle_scheduled(visual);
    let (update, scale) =
        visual.update(|window, _| (a11y::last_tree(window), window.scale_factor() as f64));
    update
        .nodes
        .into_iter()
        .map(|(_, node)| node)
        .find(|node| {
            if node.role() != Role::MultilineTextInput {
                return false;
            }
            let Some(rect) = node.bounds() else {
                return false;
            };
            let center = point(
                px(((rect.x0 + rect.x1) / 2. / scale) as f32),
                px(((rect.y0 + rect.y1) / 2. / scale) as f32),
            );
            frame.contains(&center)
        })
        .unwrap_or_else(|| {
            panic!("missing MultilineTextInput node inside {frame_selector:?} ({frame:?})")
        })
}

fn parse_rows_count(status: &str) -> usize {
    let rest = status
        .strip_prefix("Rows:")
        .unwrap_or_else(|| panic!("expected \"Rows: ...\", got {status:?}"))
        .trim();
    let number = rest.split(',').next().unwrap().trim();
    number
        .parse::<usize>()
        .unwrap_or_else(|_| panic!("could not parse row count from {status:?}"))
}

#[gpui::test]
fn grow_case_message_grows_and_send_and_confirm_clear_back_to_one_row(cx: &mut TestAppContext) {
    if run_in_child("grow_case_message_grows_and_send_and_confirm_clear_back_to_one_row") {
        return;
    }

    let mut visual = open_grow_tour(cx, size(px(1400.), px(1100.)));

    for selector in [
        CARD,
        TITLE,
        GROUP_0,
        GROUP_0_HEADING,
        GROUP_0_STATUS,
        GROUP_1,
        GROUP_1_HEADING,
        MESSAGE_FRAME,
        SEND,
        FILL_10,
        NARROW,
        WIDE,
        NOTES_FRAME,
    ] {
        bounds(&mut visual, selector);
    }

    let message_rect = bounds(&mut visual, MESSAGE_FRAME);
    let send_rect = bounds(&mut visual, SEND);
    assert!(
        message_rect.bottom() <= send_rect.top() + px(1.),
        "Message must sit above Send: message={message_rect:?}, send={send_rect:?}"
    );

    assert_eq!(rows_status_text(&mut visual), "Rows: 1");
    let one_row_height = message_rect.size.height;
    let initial_node = multiline_node_in(&mut visual, MESSAGE_FRAME);
    assert_eq!(
        initial_node.placeholder(),
        Some("Write a message…"),
        "Message placeholder must match the contract"
    );
    assert_eq!(initial_node.value(), Some(""));

    // Focus Message and enter 3 lines: height grows and status updates through
    // GPUI's scheduled frame without forcing a refresh.
    click(&mut visual, MESSAGE_FRAME);
    type_text(&mut visual, "first");
    assert_eq!(rows_status_text(&mut visual), "Rows: 1");
    press_key(&mut visual, "enter");
    assert_eq!(rows_status_text(&mut visual), "Rows: 2");
    type_text(&mut visual, "second");
    press_key(&mut visual, "enter");
    assert_eq!(rows_status_text(&mut visual), "Rows: 3");
    type_text(&mut visual, "third");

    let three_row_height = bounds(&mut visual, MESSAGE_FRAME).size.height;
    assert!(
        three_row_height > one_row_height,
        "Message must grow for 3 lines: one={one_row_height:?}, three={three_row_height:?}"
    );
    assert_eq!(rows_status_text(&mut visual), "Rows: 3");
    assert_eq!(
        multiline_node_in(&mut visual, MESSAGE_FRAME).value(),
        Some("first\nsecond\nthird")
    );

    // Send clears Message back to one row and "Rows: 1" (checked before a11y capture).
    click(&mut visual, SEND);
    assert_eq!(rows_status_text(&mut visual), "Rows: 1");
    let after_send_height = bounds(&mut visual, MESSAGE_FRAME).size.height;
    assert!(
        approx(after_send_height, one_row_height),
        "Send must return Message to one row: expected {one_row_height:?}, got {after_send_height:?}"
    );
    assert_eq!(
        multiline_node_in(&mut visual, MESSAGE_FRAME).value(),
        Some("")
    );

    // Confirm shortcut (cmd-enter / ctrl-enter) also clears Message back to one row.
    click(&mut visual, MESSAGE_FRAME);
    type_text(&mut visual, "alpha");
    press_key(&mut visual, "enter");
    assert_eq!(rows_status_text(&mut visual), "Rows: 2");
    type_text(&mut visual, "beta");
    assert_eq!(rows_status_text(&mut visual), "Rows: 2");
    assert!(bounds(&mut visual, MESSAGE_FRAME).size.height > one_row_height);

    press_key(&mut visual, CONFIRM_KEY);
    assert_eq!(rows_status_text(&mut visual), "Rows: 1");
    let after_confirm_height = bounds(&mut visual, MESSAGE_FRAME).size.height;
    assert!(
        approx(after_confirm_height, one_row_height),
        "confirm key ({CONFIRM_KEY}) must clear Message back to one row: expected {one_row_height:?}, got {after_confirm_height:?}"
    );
    assert_eq!(
        multiline_node_in(&mut visual, MESSAGE_FRAME).value(),
        Some("")
    );
}

#[gpui::test]
fn grow_case_fill_10_lines_clamps_at_six_rows_and_reports_scrolling(cx: &mut TestAppContext) {
    if run_in_child("grow_case_fill_10_lines_clamps_at_six_rows_and_reports_scrolling") {
        return;
    }

    let mut visual = open_grow_tour(cx, size(px(1400.), px(1100.)));
    let one_row_height = bounds(&mut visual, MESSAGE_FRAME).size.height;
    assert_eq!(rows_status_text(&mut visual), "Rows: 1");

    // With Message unfocused, Fill 10 lines puts ten lines in Message, clamps at 6 rows,
    // and updates the status line through GPUI's scheduled frame.
    click(&mut visual, FILL_10);
    let filled_height = bounds(&mut visual, MESSAGE_FRAME).size.height;
    assert!(filled_height > one_row_height);
    assert_eq!(rows_status_text(&mut visual), "Rows: 6, scrolling");

    let node = multiline_node_in(&mut visual, MESSAGE_FRAME);
    let value = node.value().unwrap_or("");
    let line_count = value.split('\n').count();
    assert_eq!(
        line_count, 10,
        "Fill 10 lines must populate 10 lines, got {line_count} in {value:?}"
    );

    // With Message still unfocused, Send clears the 10-line message back to one row
    // and drops "scrolling".
    click(&mut visual, SEND);
    assert_eq!(rows_status_text(&mut visual), "Rows: 1");
    let cleared_height = bounds(&mut visual, MESSAGE_FRAME).size.height;
    assert!(
        approx(cleared_height, one_row_height),
        "Send after Fill 10 lines must return Message to one row: expected {one_row_height:?}, got {cleared_height:?}"
    );

    // Build 6 lines directly to verify exact 6-row height before scrolling begins.
    click(&mut visual, MESSAGE_FRAME);
    for _ in 0..5 {
        press_key(&mut visual, "enter");
    }
    let six_row_height = bounds(&mut visual, MESSAGE_FRAME).size.height;
    assert!(six_row_height > one_row_height);
    assert!(
        approx(filled_height, six_row_height),
        "Fill 10 lines must clamp Message at 6 rows: expected {six_row_height:?}, got {filled_height:?}"
    );
    assert_eq!(
        rows_status_text(&mut visual),
        "Rows: 6",
        "6 lines must not report scrolling yet"
    );

    click(&mut visual, SEND);
    assert_eq!(rows_status_text(&mut visual), "Rows: 1");
}

#[gpui::test]
fn grow_case_narrow_and_wide_reflow_rows_and_height(cx: &mut TestAppContext) {
    if run_in_child("grow_case_narrow_and_wide_reflow_rows_and_height") {
        return;
    }

    let mut visual = open_grow_tour(cx, size(px(1400.), px(1100.)));

    click(&mut visual, WIDE);
    let wide_card_w = bounds(&mut visual, CARD).size.width;
    let wide_msg_w = bounds(&mut visual, MESSAGE_FRAME).size.width;

    click(&mut visual, NARROW);
    let narrow_card_w = bounds(&mut visual, CARD).size.width;
    let narrow_msg_w = bounds(&mut visual, MESSAGE_FRAME).size.width;

    assert!(
        narrow_card_w < wide_card_w,
        "Narrow must make the card narrower than Wide: narrow={narrow_card_w:?}, wide={wide_card_w:?}"
    );
    assert!(
        narrow_msg_w < wide_msg_w,
        "Narrow must make Message narrower than Wide: narrow={narrow_msg_w:?}, wide={wide_msg_w:?}"
    );

    // Switch back to Wide and type a single unbroken line whose width sits midway between
    // narrow and wide inner widths (NoopTextSystem uses 0.6 * 14px = 8.4px per ASCII char),
    // guaranteeing fewer visual rows in Wide than in Narrow.
    click(&mut visual, WIDE);
    let inner_wide = (f32::from(wide_msg_w) - 20.).max(40.);
    let inner_narrow = (f32::from(narrow_msg_w) - 20.).max(20.);
    let target_px = (inner_narrow + inner_wide) / 2.;
    let char_count = ((target_px / 8.4).round() as usize).max(16);
    let single_line = "m".repeat(char_count);

    click(&mut visual, MESSAGE_FRAME);
    type_text(&mut visual, &single_line);

    let wide_height = bounds(&mut visual, MESSAGE_FRAME).size.height;
    let wide_rows = parse_rows_count(&rows_status_text(&mut visual));

    click(&mut visual, NARROW);
    let narrow_height = bounds(&mut visual, MESSAGE_FRAME).size.height;
    let narrow_rows = parse_rows_count(&rows_status_text(&mut visual));
    assert!(
        narrow_rows > wide_rows,
        "Narrow must reflow into more rows than Wide: wide={wide_rows}, narrow={narrow_rows}"
    );
    assert!(
        narrow_height > wide_height,
        "Narrow must grow Message height: wide={wide_height:?}, narrow={narrow_height:?}"
    );

    click(&mut visual, WIDE);
    let restored_card_w = bounds(&mut visual, CARD).size.width;
    let restored_height = bounds(&mut visual, MESSAGE_FRAME).size.height;
    let restored_rows = parse_rows_count(&rows_status_text(&mut visual));
    assert!(
        approx(restored_card_w, wide_card_w),
        "Wide must restore card width: expected {wide_card_w:?}, got {restored_card_w:?}"
    );
    assert_eq!(restored_rows, wide_rows);
    assert!(
        approx(restored_height, wide_height),
        "Wide must shrink Message back to wide height: expected {wide_height:?}, got {restored_height:?}"
    );
}

#[gpui::test]
fn grow_case_notes_grows_without_limit_and_scrolls_in_card_region(cx: &mut TestAppContext) {
    if run_in_child("grow_case_notes_grows_without_limit_and_scrolls_in_card_region") {
        return;
    }

    let mut visual = open_grow_tour(cx, size(px(1400.), px(1200.)));

    let one_row_msg_h = bounds(&mut visual, MESSAGE_FRAME).size.height;
    let initial_notes_h = bounds(&mut visual, NOTES_FRAME).size.height;
    let initial_card_h = bounds(&mut visual, CARD).size.height;

    // Notes uses .auto_height(2, None) while Message uses .auto_height(1, Some(6)).
    assert!(
        initial_notes_h > one_row_msg_h,
        "empty Notes (min_rows=2) must start taller than empty Message (min_rows=1): notes={initial_notes_h:?}, message={one_row_msg_h:?}"
    );
    let line_height = initial_notes_h - one_row_msg_h;

    // Focus Notes and type 14 lines: must grow past 6 rows without capping.
    click(&mut visual, NOTES_FRAME);
    for line in 1..=14 {
        type_text(&mut visual, &format!("note {line}"));
        if line < 14 {
            press_key(&mut visual, "enter");
        }
    }

    let grown_notes_h = bounds(&mut visual, NOTES_FRAME).size.height;
    let expected_14_rows = initial_notes_h + line_height * 12.;
    assert!(
        approx(grown_notes_h, expected_14_rows),
        "Notes (no limit) must grow to all 14 rows: expected {expected_14_rows:?}, got {grown_notes_h:?} (line_height={line_height:?})"
    );
    let grown_card_h = bounds(&mut visual, CARD).size.height;
    assert!(
        grown_card_h > initial_card_h + line_height * 11.,
        "card height must grow with Notes: before={initial_card_h:?}, after={grown_card_h:?}"
    );

    let notes_node = multiline_node_in(&mut visual, NOTES_FRAME);
    assert_eq!(
        notes_node.value().unwrap_or("").split('\n').count(),
        14,
        "Notes must hold all 14 lines"
    );

    // In a shorter window, the card overflows its scroll region and scrolls with the wheel
    // (including when scrolling over the unlimited Notes area).
    visual.simulate_resize(size(px(1000.), px(360.)));
    settle_scheduled(&mut visual);
    let card_before = bounds(&mut visual, CARD);
    assert!(
        card_before.bottom() > px(360.),
        "card with 14-line Notes must overflow a 360px window: {card_before:?}"
    );

    let scroll_point = point(card_before.center().x, px(260.));
    visual.simulate_event(ScrollEvent {
        position: scroll_point,
        delta: ScrollDelta::Pixels(point(px(0.), px(-180.))),
        touch_phase: TouchPhase::Moved,
        ..ScrollEvent::default()
    });
    settle_scheduled(&mut visual);

    let card_after = bounds(&mut visual, CARD);
    assert!(
        card_after.top() < card_before.top(),
        "wheel must scroll the grown Notes card in its CardScroll region: before={card_before:?}, after={card_after:?}"
    );
}
