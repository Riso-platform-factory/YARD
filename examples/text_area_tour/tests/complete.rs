//! Acceptance tests for the `TEXT_AREA_TOUR=complete` tour case.

#![cfg(feature = "dev")]

use gpui::{
    AnyWindowHandle, Bounds, KeyUpEvent, Keystroke, Modifiers, MouseButton, Pixels, Size,
    TestAppContext, VisualTestContext, WindowOptions,
    accesskit::{Node, Role},
    point, px, size,
};
use std::time::Duration;

const CARD: &str = "text-area-tour-card";
const TITLE: &str = "text-area-tour-title";
const GROUP_0: &str = "text-area-tour-group-0";
const GROUP_0_HEADING: &str = "text-area-tour-group-0-heading";
const GROUP_0_STATUS: &str = "text-area-tour-group-0-status";
const GROUP_1: &str = "text-area-tour-group-1";
const GROUP_1_HEADING: &str = "text-area-tour-group-1-heading";
const GROUP_2: &str = "text-area-tour-group-2";
const GROUP_2_HEADING: &str = "text-area-tour-group-2-heading";

const MESSAGE_FRAME: &str = "text-area-tour-complete-message-frame";
const SEARCH_FRAME: &str = "text-area-tour-complete-search-frame";
const OPEN_DIALOG: &str = "text-area-tour-complete-open-dialog";
const DIALOG: &str = "text-area-tour-complete-dialog";
const DIALOG_INPUT_FRAME: &str = "text-area-tour-complete-dialog-input-frame";

const COMPLETION_LIST: &str = "yard-completion-list";
const COMPLETION_ITEM_0: &str = "yard-completion-item-0";

const EXPECTED_PEOPLE: [&str; 7] = [
    "Ada", "Alan", "Grace", "Linus", "Margaret", "Barbara", "Ken",
];
const EXPECTED_THREADS: [&str; 4] = ["release-notes", "login-bug", "design-review", "onboarding"];

fn run_in_child(test_name: &str) -> bool {
    const GUARD: &str = "TEXT_AREA_TOUR_COMPLETE_TEST_CHILD";
    if std::env::var(GUARD).as_deref() == Ok(test_name) {
        return false;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test_name, "--nocapture"])
        .env("TEXT_AREA_TOUR", "complete")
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

fn open_complete_tour(cx: &mut TestAppContext, window_size: Size<Pixels>) -> VisualTestContext {
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::bind_text_input_keys(cx);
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
    visual.update(|window, cx| {
        window.activate_window();
        yard_ui::debug_enable_production_a11y(window, cx);
    });
    settle_scheduled(&mut visual);
    visual
}

/// Pumps only frames GPUI scheduled itself (executor tasks and `on_next_frame`
/// callbacks). Never calls `window.refresh()` or `window.draw(cx)`.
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

fn status_text(visual: &mut VisualTestContext) -> String {
    let statuses: Vec<String> = visual.update(|window, _| {
        yard_ui::debug_text_a11y_nodes(window)
            .into_iter()
            .filter(|node| node.role == Role::Status)
            .map(|node| node.text.to_string())
            .collect()
    });
    statuses
        .iter()
        .find(|text| text.contains("closed") || text.contains("item") || text.contains("Accepted:"))
        .cloned()
        .unwrap_or_else(|| {
            panic!("expected completion status line (closed/items/Accepted), got {statuses:?}")
        })
}

fn field_node_in(visual: &mut VisualTestContext, frame_selector: &'static str, role: Role) -> Node {
    let frame = bounds(visual, frame_selector).dilate(px(2.));
    let (update, scale) = visual.update(|window, cx| {
        (
            yard_ui::debug_production_a11y_snapshot(window, cx),
            window.scale_factor() as f64,
        )
    });
    update
        .nodes
        .into_iter()
        .map(|(_, node)| node)
        .find(|node| {
            if node.role() != role {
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
        .unwrap_or_else(|| panic!("missing {role:?} node inside {frame_selector:?} ({frame:?})"))
}

fn open_option_labels(visual: &mut VisualTestContext) -> Vec<String> {
    let update = visual.update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
    let Some((_, listbox)) = update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::ListBox)
    else {
        return Vec::new();
    };
    listbox
        .children()
        .iter()
        .filter_map(|child_id| {
            update
                .nodes
                .iter()
                .find(|(id, _)| id == child_id)
                .and_then(|(_, node)| node.label().map(str::to_owned))
        })
        .collect()
}

#[gpui::test]
fn complete_case_message_people_completions_status_line_and_auto_height(cx: &mut TestAppContext) {
    if run_in_child("complete_case_message_people_completions_status_line_and_auto_height") {
        return;
    }

    let mut visual = open_complete_tour(cx, size(px(1400.), px(1100.)));

    for selector in [
        CARD,
        TITLE,
        GROUP_0,
        GROUP_0_HEADING,
        GROUP_0_STATUS,
        GROUP_1,
        GROUP_1_HEADING,
        GROUP_2,
        GROUP_2_HEADING,
        MESSAGE_FRAME,
        SEARCH_FRAME,
        OPEN_DIALOG,
    ] {
        bounds(&mut visual, selector);
    }

    assert!(visual.debug_bounds(COMPLETION_LIST).is_none());
    let initial_status = status_text(&mut visual);
    assert!(
        initial_status.contains("closed"),
        "initial status must show closed: {initial_status:?}"
    );
    let one_row_height = bounds(&mut visual, MESSAGE_FRAME).size.height;

    // Focus Message and type '@': 7 people appear and status reports "7 items".
    click(&mut visual, MESSAGE_FRAME);
    type_text(&mut visual, "@");
    assert!(
        visual.debug_bounds(COMPLETION_LIST).is_some(),
        "typing '@' in Message must open completion list"
    );
    let people = open_option_labels(&mut visual);
    assert_eq!(people.len(), EXPECTED_PEOPLE.len(), "people: {people:?}");
    for expected in EXPECTED_PEOPLE {
        assert!(
            people.iter().any(|label| label == expected),
            "expected person {expected:?} in {people:?}"
        );
    }
    let seven_status = status_text(&mut visual);
    assert!(
        seven_status.contains("7 items"),
        "status must show 7 items while all people are listed: {seven_status:?}"
    );

    // Narrow to 'r' -> Grace, Margaret, Barbara -> "3 items".
    type_text(&mut visual, "r");
    let three_status = status_text(&mut visual);
    assert!(
        three_status.contains("3 items"),
        "status must show 3 items for '@r': {three_status:?}"
    );

    // Backspace 'r', type 'gr' -> Grace; accept with Enter.
    press_key(&mut visual, "backspace");
    type_text(&mut visual, "gr");
    press_key(&mut visual, "enter");
    assert!(visual.debug_bounds(COMPLETION_LIST).is_none());

    let accepted_status = status_text(&mut visual);
    assert!(
        accepted_status.contains("Accepted: @grace") && accepted_status.contains("closed"),
        "status must show \"Accepted: @grace\" and \"closed\": {accepted_status:?}"
    );
    let msg_value = field_node_in(&mut visual, MESSAGE_FRAME, Role::MultilineTextInput)
        .value()
        .unwrap_or_default()
        .to_owned();
    assert!(
        msg_value.to_ascii_lowercase().contains("@grace "),
        "Message must contain inserted @grace mention: {msg_value:?}"
    );

    // Message has auto_height(1, Some(6)): pressing Enter while closed grows its height.
    press_key(&mut visual, "enter");
    type_text(&mut visual, "second line");
    press_key(&mut visual, "enter");
    type_text(&mut visual, "third line");
    let grown_height = bounds(&mut visual, MESSAGE_FRAME).size.height;
    assert!(
        grown_height > one_row_height,
        "Message TextArea must auto-grow: one={one_row_height:?}, grown={grown_height:?}"
    );
}

#[gpui::test]
fn complete_case_message_hash_threads_answer_after_300ms(cx: &mut TestAppContext) {
    if run_in_child("complete_case_message_hash_threads_answer_after_300ms") {
        return;
    }

    let mut visual = open_complete_tour(cx, size(px(1400.), px(1100.)));

    click(&mut visual, MESSAGE_FRAME);
    type_text(&mut visual, "#");
    assert!(
        visual.debug_bounds(COMPLETION_LIST).is_none(),
        "# threads source answers after 300 ms and must not be open at 0 ms"
    );

    visual.executor().advance_clock(Duration::from_millis(150));
    settle_scheduled(&mut visual);
    assert!(
        visual.debug_bounds(COMPLETION_LIST).is_none(),
        "# threads source must still be pending at 150 ms"
    );

    visual.executor().advance_clock(Duration::from_millis(200));
    settle_scheduled(&mut visual);
    assert!(
        visual.debug_bounds(COMPLETION_LIST).is_some(),
        "# threads source must open after 300 ms"
    );
    let threads = open_option_labels(&mut visual);
    assert_eq!(
        threads.len(),
        EXPECTED_THREADS.len(),
        "expected 4 threads, got {threads:?}"
    );
    for expected in EXPECTED_THREADS {
        assert!(
            threads
                .iter()
                .any(|label| label.trim_start_matches('#') == expected),
            "expected thread {expected:?} in {threads:?}"
        );
    }
    let status = status_text(&mut visual);
    assert!(
        status.contains("4 items"),
        "status must report 4 items once threads arrive: {status:?}"
    );

    // Narrow to "log", wait 350 ms, accept #login-bug.
    type_text(&mut visual, "log");
    visual.executor().advance_clock(Duration::from_millis(350));
    settle_scheduled(&mut visual);
    press_key(&mut visual, "enter");
    assert!(visual.debug_bounds(COMPLETION_LIST).is_none());

    let accepted_status = status_text(&mut visual);
    assert!(
        accepted_status.contains("Accepted: #login-bug") && accepted_status.contains("closed"),
        "status must report Accepted: #login-bug and closed: {accepted_status:?}"
    );
    let msg_value = field_node_in(&mut visual, MESSAGE_FRAME, Role::MultilineTextInput)
        .value()
        .unwrap_or_default()
        .to_owned();
    assert!(
        msg_value.contains("#login-bug "),
        "Message must contain inserted #login-bug thread: {msg_value:?}"
    );
}

#[gpui::test]
fn complete_case_search_input_only_completes_hash_threads(cx: &mut TestAppContext) {
    if run_in_child("complete_case_search_input_only_completes_hash_threads") {
        return;
    }

    let mut visual = open_complete_tour(cx, size(px(1400.), px(1100.)));

    // Search is a TextInput with only '#' completions: '@' opens nothing.
    click(&mut visual, SEARCH_FRAME);
    type_text(&mut visual, "@");
    assert!(
        visual.debug_bounds(COMPLETION_LIST).is_none(),
        "Search TextInput must not open completions for '@'"
    );

    press_key(&mut visual, "backspace");
    type_text(&mut visual, "#");
    assert!(visual.debug_bounds(COMPLETION_LIST).is_none());

    visual.executor().advance_clock(Duration::from_millis(350));
    settle_scheduled(&mut visual);
    assert!(
        visual.debug_bounds(COMPLETION_LIST).is_some(),
        "Search TextInput must open '#' thread completions after 300 ms"
    );
    let threads = open_option_labels(&mut visual);
    assert_eq!(threads.len(), EXPECTED_THREADS.len());

    // Filter to onboarding, wait, and insert with Tab.
    type_text(&mut visual, "onb");
    visual.executor().advance_clock(Duration::from_millis(350));
    settle_scheduled(&mut visual);
    press_key(&mut visual, "tab");
    assert!(visual.debug_bounds(COMPLETION_LIST).is_none());

    let search_value = field_node_in(&mut visual, SEARCH_FRAME, Role::TextInput)
        .value()
        .unwrap_or_default()
        .to_owned();
    assert!(
        search_value.contains("#onboarding "),
        "Search TextInput must hold inserted #onboarding: {search_value:?}"
    );
    let status = status_text(&mut visual);
    assert!(
        status.contains("Accepted: #onboarding") && status.contains("closed"),
        "status must update after Search acceptance: {status:?}"
    );
}

#[gpui::test]
fn complete_case_dialog_has_at_completions_above_dialog_and_escape_closes_list_first(
    cx: &mut TestAppContext,
) {
    if run_in_child(
        "complete_case_dialog_has_at_completions_above_dialog_and_escape_closes_list_first",
    ) {
        return;
    }

    let mut visual = open_complete_tour(cx, size(px(1400.), px(1100.)));
    assert!(visual.debug_bounds(DIALOG).is_none());

    click(&mut visual, OPEN_DIALOG);
    assert!(
        visual.debug_bounds(DIALOG).is_some(),
        "dialog button must open the dialog"
    );
    assert!(
        visual.debug_bounds(DIALOG_INPUT_FRAME).is_some(),
        "dialog must contain its TextInput frame"
    );

    // Focus dialog TextInput and type '@' -> completion list opens above the dialog.
    click(&mut visual, DIALOG_INPUT_FRAME);
    type_text(&mut visual, "@");
    assert!(
        visual.debug_bounds(COMPLETION_LIST).is_some(),
        "typing '@' in dialog TextInput must open completion list above dialog"
    );

    // First Escape closes the completion list while keeping the dialog open.
    press_key(&mut visual, "escape");
    assert!(
        visual.debug_bounds(COMPLETION_LIST).is_none(),
        "first escape must close the completion list"
    );
    assert!(
        visual.debug_bounds(DIALOG).is_some(),
        "first escape must NOT close the dialog"
    );
    assert!(
        status_text(&mut visual).contains("closed"),
        "status must show closed after escaping dialog list"
    );

    // Reopen and click an item: inserts into dialog TextInput without closing the dialog.
    type_text(&mut visual, " @gr");
    assert!(visual.debug_bounds(COMPLETION_LIST).is_some());
    click(&mut visual, COMPLETION_ITEM_0);
    assert!(visual.debug_bounds(COMPLETION_LIST).is_none());
    assert!(
        visual.debug_bounds(DIALOG).is_some(),
        "clicking completion item must keep dialog open"
    );
    let dialog_value = field_node_in(&mut visual, DIALOG_INPUT_FRAME, Role::TextInput)
        .value()
        .unwrap_or_default()
        .to_owned();
    assert!(
        dialog_value.to_ascii_lowercase().contains("@grace "),
        "dialog TextInput must contain inserted @grace: {dialog_value:?}"
    );
    let status = status_text(&mut visual);
    assert!(
        status.contains("Accepted: @grace") && status.contains("closed"),
        "status must reflect dialog acceptance: {status:?}"
    );

    // Second Escape with list closed closes the dialog.
    press_key(&mut visual, "escape");
    assert!(
        visual.debug_bounds(DIALOG).is_none(),
        "escape with completion list closed must dismiss the dialog"
    );
}

#[gpui::test]
fn complete_case_singular_status_for_one_item(cx: &mut TestAppContext) {
    if run_in_child("complete_case_singular_status_for_one_item") {
        return;
    }

    let mut visual = open_complete_tour(cx, size(px(1400.), px(1100.)));

    click(&mut visual, MESSAGE_FRAME);
    type_text(&mut visual, "@gr");
    assert_eq!(open_option_labels(&mut visual), vec!["Grace"]);

    let singular = status_text(&mut visual);
    assert!(
        singular.contains("1 item") && !singular.contains("1 items"),
        "status line with one item must say \"1 item\", got {singular:?}"
    );

    // Widening back to all 7 people uses plural "7 items".
    press_key(&mut visual, "backspace");
    press_key(&mut visual, "backspace");
    let plural = status_text(&mut visual);
    assert!(
        plural.contains("7 items"),
        "status line with seven items must say \"7 items\", got {plural:?}"
    );
}
