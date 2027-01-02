//! Acceptance tests for the `VIRTUAL_LIST_TOUR=controls` tour case.

#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;
use gpui::{
    AnyWindowHandle, Bounds, FocusHandle, KeyUpEvent, Keystroke, Modifiers, MouseButton, Pixels,
    TestAppContext, VisualTestContext, WindowOptions, accesskit::Role, px, size,
};
use std::{collections::BTreeSet, time::Duration};

const CARD: &str = "virtual-list-tour-card";
const TITLE: &str = "virtual-list-tour-title";
const GROUP_0: &str = "virtual-list-tour-group-0";
const GROUP_0_HEADING: &str = "virtual-list-tour-group-0-heading";
const GROUP_0_STATUS: &str = "virtual-list-tour-group-0-status";
const LIST: &str = "virtual-list-tour-controls-list";
const REMOVE_DELAYED: &str = "virtual-list-tour-controls-remove-delayed";
const REBUILD_DELAYED: &str = "virtual-list-tour-controls-rebuild-delayed";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RowControls {
    id: u64,
    question: bool,
    review: bool,
    evidence_pin: bool,
}

impl RowControls {
    fn is_plain(self) -> bool {
        !self.question && !self.review && !self.evidence_pin
    }
}

fn run_in_child(test_name: &str) -> bool {
    const GUARD: &str = "VIRTUAL_LIST_TOUR_CONTROLS_TEST_CHILD";
    if std::env::var(GUARD).as_deref() == Ok(test_name) {
        return false;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test_name, "--nocapture"])
        .env("VIRTUAL_LIST_TOUR", "controls")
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

fn static_sel(selector: String) -> &'static str {
    Box::leak(selector.into_boxed_str())
}

fn row_sel(id: u64) -> &'static str {
    static_sel(format!("virtual-list-tour-controls-row-{id}"))
}

fn row_ctrl_sel(id: u64, suffix: &str) -> &'static str {
    static_sel(format!("virtual-list-tour-controls-row-{id}-{suffix}"))
}

fn open_controls_tour(cx: &mut TestAppContext) -> VisualTestContext {
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        let ext = yard_shell::Extension::new(cx, "virtual_list_tour").unwrap();
        virtual_list_tour::init(cx, &ext);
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
    cx.simulate_window_resize(handle, size(px(1400.), px(1100.)));
    handle
        .update(cx, |_, window, cx| {
            ext.open_page(window, cx, "tour:virtual_list_tour");
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle, cx);
    visual.simulate_accessibility_activation();
    visual.update(|window, _| window.activate_window());
    draw(&mut visual);
    visual
}

fn draw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    draw(visual);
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
    draw(visual);
}

fn status_text(visual: &mut VisualTestContext) -> String {
    let statuses: Vec<String> = visual.update(|window, _| {
        a11y::text_nodes(window)
            .into_iter()
            .filter(|node| node.1.role() == Role::Status)
            .map(|node| node.1.label().unwrap().to_owned())
            .collect()
    });
    assert_eq!(
        statuses.len(),
        1,
        "expected exactly one StatusLine in the controls tour group: {statuses:?}"
    );
    statuses.into_iter().next().unwrap()
}

fn focused_handle(visual: &mut VisualTestContext) -> Option<FocusHandle> {
    visual.update(|window, cx| window.focused(cx))
}

fn has_any_focus_ring_in(visual: &mut VisualTestContext, rect: Bounds<Pixels>) -> bool {
    let outer = rect.dilate(px(8.));
    visual.update(|window, cx| {
        let color = yard_ui::palette(cx).border_focused;
        let scale = window.scale_factor();
        window.painted_quads().iter().any(|quad| {
            if quad.border_color != color || quad.border_widths.top.as_f32() <= 0. {
                return false;
            }
            let q = quad.bounds.map(|edge| px(edge.as_f32() / scale));
            outer.contains(&q.origin) && outer.contains(&q.bottom_right())
        })
    })
}

fn has_focus_ring_on(visual: &mut VisualTestContext, selector: &'static str) -> bool {
    let rect = bounds(visual, selector);
    let outer = rect.dilate(px(8.));
    visual.update(|window, cx| {
        let color = yard_ui::palette(cx).border_focused;
        let scale = window.scale_factor();
        window.painted_quads().iter().any(|quad| {
            if quad.border_color != color || quad.border_widths.top.as_f32() <= 0. {
                return false;
            }
            let q = quad.bounds.map(|edge| px(edge.as_f32() / scale));
            outer.contains(&q.origin)
                && outer.contains(&q.bottom_right())
                && rect.contains(&q.center())
        })
    })
}

fn tab_to_list(visual: &mut VisualTestContext) -> FocusHandle {
    let list_rect = bounds(visual, LIST);
    for _ in 0..24 {
        press_key(visual, "tab");
        if has_any_focus_ring_in(visual, list_rect) {
            return focused_handle(visual).expect("focused list handle");
        }
    }
    panic!("could not reach {LIST} via Tab");
}

fn focus_list_from_top(visual: &mut VisualTestContext) -> FocusHandle {
    visual.update(|window, cx| {
        window.blur(cx);
        window.activate_window();
    });
    draw(visual);
    tab_to_list(visual)
}

fn inspect_row(visual: &mut VisualTestContext, id: u64) -> RowControls {
    let question = visual.debug_bounds(row_ctrl_sel(id, "question")).is_some()
        && visual.debug_bounds(row_ctrl_sel(id, "option-0")).is_some()
        && visual.debug_bounds(row_ctrl_sel(id, "option-1")).is_some()
        && visual.debug_bounds(row_ctrl_sel(id, "option-2")).is_some()
        && visual.debug_bounds(row_ctrl_sel(id, "send")).is_some();
    let review = visual.debug_bounds(row_ctrl_sel(id, "approve")).is_some()
        && visual.debug_bounds(row_ctrl_sel(id, "hold")).is_some()
        && visual.debug_bounds(row_ctrl_sel(id, "reject")).is_some();
    let evidence_pin = visual.debug_bounds(row_ctrl_sel(id, "evidence")).is_some()
        && visual.debug_bounds(row_ctrl_sel(id, "pin")).is_some();
    RowControls {
        id,
        question,
        review,
        evidence_pin,
    }
}

fn move_to_row(visual: &mut VisualTestContext, list_focus: &FocusHandle, index: usize) {
    visual.update(|window, cx| {
        window.activate_window();
        list_focus.focus(window, cx);
    });
    draw(visual);
    press_key(visual, "home");
    for _ in 0..index {
        press_key(visual, "down");
    }
}

#[gpui::test]
fn controls_case_renders_200_mixed_height_rows_with_control_kinds_and_updates_status(
    cx: &mut TestAppContext,
) {
    if run_in_child(
        "controls_case_renders_200_mixed_height_rows_with_control_kinds_and_updates_status",
    ) {
        return;
    }

    let mut visual = open_controls_tour(cx);

    // Card template and top action controls above the list.
    for selector in [CARD, TITLE, GROUP_0, GROUP_0_HEADING, GROUP_0_STATUS] {
        bounds(&mut visual, selector);
    }
    let list_rect = bounds(&mut visual, LIST);
    let remove_rect = bounds(&mut visual, REMOVE_DELAYED);
    let rebuild_rect = bounds(&mut visual, REBUILD_DELAYED);
    assert!(
        remove_rect.bottom() <= list_rect.top() + px(1.),
        "Remove active row in 2 s must sit above the list: remove={remove_rect:?}, list={list_rect:?}"
    );
    assert!(
        rebuild_rect.bottom() <= list_rect.top() + px(1.),
        "Rebuild active row in 2 s must sit above the list: rebuild={rebuild_rect:?}, list={list_rect:?}"
    );

    let list_focus = focus_list_from_top(&mut visual);

    // Confirm 200 rows total: End reaches row 199 and row 200 does not exist.
    press_key(&mut visual, "end");
    bounds(&mut visual, row_sel(199));
    assert!(
        visual.debug_bounds(row_sel(200)).is_none(),
        "controls tour must have exactly 200 rows (0..200)"
    );
    press_key(&mut visual, "home");

    // Walk rows 0..20 and verify mixed heights and all four row categories.
    let mut distinct_heights = BTreeSet::new();
    let mut rows = Vec::new();
    for id in 0..20u64 {
        if id > 0 {
            press_key(&mut visual, "down");
        }
        let rect = bounds(&mut visual, row_sel(id));
        distinct_heights.insert(f32::from(rect.size.height).round() as i32);
        rows.push(inspect_row(&mut visual, id));
    }
    assert!(
        distinct_heights.len() >= 2,
        "controls tour rows must have mixed heights; saw heights {distinct_heights:?}"
    );

    let question_only: Vec<u64> = rows
        .iter()
        .filter(|row| row.question && !row.review && !row.evidence_pin)
        .map(|row| row.id)
        .collect();
    let review_only: Vec<u64> = rows
        .iter()
        .filter(|row| row.review && !row.question && !row.evidence_pin)
        .map(|row| row.id)
        .collect();
    let evidence_only: Vec<u64> = rows
        .iter()
        .filter(|row| row.evidence_pin && !row.question && !row.review)
        .map(|row| row.id)
        .collect();
    let plain_rows: Vec<u64> = rows
        .iter()
        .filter(|row| row.is_plain())
        .map(|row| row.id)
        .collect();

    assert!(
        question_only.len() >= 4,
        "expected question rows every 3rd row in 0..20: {rows:#?}"
    );
    assert!(
        review_only.len() >= 2,
        "expected review rows every 5th row in 0..20 (odd and even): {rows:#?}"
    );
    assert!(
        evidence_only.len() >= 2,
        "expected Open evidence + Pin rows every 7th row in 0..20: {rows:#?}"
    );
    assert!(
        plain_rows.len() >= 6,
        "expected plain rows without controls for the rest in 0..20: {rows:#?}"
    );

    // 1. Plain row: Tab leaves the list directly.
    let plain_id = plain_rows[0];
    move_to_row(&mut visual, &list_focus, plain_id as usize);
    let plain_status = status_text(&mut visual);
    assert!(
        plain_status.contains(&plain_id.to_string())
            || plain_status.contains(&(plain_id + 1).to_string()),
        "status line must reflect active row {plain_id}: {plain_status:?}"
    );
    press_key(&mut visual, "tab");
    assert!(
        !has_any_focus_ring_in(&mut visual, list_rect),
        "Tab on plain row {plain_id} must leave the list"
    );

    // 2. Question row: Send is disabled until an option is chosen; choosing enables Send and updates status.
    let q_id = question_only[0];
    move_to_row(&mut visual, &list_focus, q_id as usize);
    let before_send = status_text(&mut visual);
    click(&mut visual, row_ctrl_sel(q_id, "send"));
    assert_eq!(
        status_text(&mut visual),
        before_send,
        "Send must be disabled before an option is chosen on question row {q_id}"
    );
    move_to_row(&mut visual, &list_focus, q_id as usize);
    press_key(&mut visual, "tab");
    assert!(
        has_focus_ring_on(&mut visual, row_ctrl_sel(q_id, "option-0")),
        "Tab into question row {q_id} must enter RadioGroup on option 0"
    );
    press_key(&mut visual, "tab");
    assert!(
        !has_focus_ring_on(&mut visual, row_ctrl_sel(q_id, "send")),
        "disabled Send on question row {q_id} must be skipped by Tab"
    );

    click(&mut visual, row_ctrl_sel(q_id, "option-1"));
    click(&mut visual, row_ctrl_sel(q_id, "send"));
    let after_send = status_text(&mut visual);
    assert!(
        after_send.to_lowercase().contains("send"),
        "Send on question row {q_id} must update the status line: {after_send:?}"
    );

    // 3. Review rows: one has Reject enabled (odd) and one has Reject disabled (even).
    let mut enabled_reject_row = None;
    let mut disabled_reject_row = None;
    for &r_id in &review_only {
        move_to_row(&mut visual, &list_focus, r_id as usize);
        press_key(&mut visual, "tab");
        assert!(has_focus_ring_on(
            &mut visual,
            row_ctrl_sel(r_id, "approve")
        ));
        press_key(&mut visual, "tab");
        assert!(has_focus_ring_on(&mut visual, row_ctrl_sel(r_id, "hold")));
        press_key(&mut visual, "tab");
        if has_focus_ring_on(&mut visual, row_ctrl_sel(r_id, "reject")) {
            enabled_reject_row = Some(r_id);
        } else {
            assert!(
                !has_any_focus_ring_in(&mut visual, list_rect),
                "skipping disabled Reject on row {r_id} must leave the list"
            );
            disabled_reject_row = Some(r_id);
        }
    }
    let odd_review =
        enabled_reject_row.expect("expected an odd review row with Reject enabled in 0..20");
    let even_review =
        disabled_reject_row.expect("expected an even review row with Reject disabled in 0..20");
    assert_ne!(
        odd_review % 2,
        even_review % 2,
        "enabled Reject review row ({odd_review}) and disabled Reject review row ({even_review}) must have opposite parity"
    );

    // Click Approve, Hold, and Reject on the enabled review row and verify status updates.
    move_to_row(&mut visual, &list_focus, odd_review as usize);
    click(&mut visual, row_ctrl_sel(odd_review, "approve"));
    let approve_status = status_text(&mut visual);
    assert!(
        approve_status.to_lowercase().contains("approve"),
        "Approve must update status line: {approve_status:?}"
    );
    click(&mut visual, row_ctrl_sel(odd_review, "hold"));
    let hold_status = status_text(&mut visual);
    assert!(
        hold_status.to_lowercase().contains("hold"),
        "Hold must update status line: {hold_status:?}"
    );
    click(&mut visual, row_ctrl_sel(odd_review, "reject"));
    let reject_status = status_text(&mut visual);
    assert!(
        reject_status.to_lowercase().contains("reject"),
        "enabled Reject must update status line: {reject_status:?}"
    );

    // On the even review row, clicking disabled Reject must not report Reject.
    move_to_row(&mut visual, &list_focus, even_review as usize);
    click(&mut visual, row_ctrl_sel(even_review, "approve"));
    let before_disabled_reject = status_text(&mut visual);
    click(&mut visual, row_ctrl_sel(even_review, "reject"));
    assert_eq!(
        status_text(&mut visual),
        before_disabled_reject,
        "clicking disabled Reject on even review row {even_review} must not act"
    );

    // 4. Evidence + Pin row: Open evidence IconButton and Pin Switch both act and update status.
    let ev_id = evidence_only[0];
    move_to_row(&mut visual, &list_focus, ev_id as usize);
    click(&mut visual, row_ctrl_sel(ev_id, "evidence"));
    let evidence_status = status_text(&mut visual);
    assert!(
        evidence_status.to_lowercase().contains("evidence"),
        "Open evidence must update status line: {evidence_status:?}"
    );
    click(&mut visual, row_ctrl_sel(ev_id, "pin"));
    let pin_status = status_text(&mut visual);
    assert!(
        pin_status.to_lowercase().contains("pin"),
        "Pin switch must update status line: {pin_status:?}"
    );
}

#[gpui::test]
fn controls_case_rebuild_active_row_in_2s_grows_row_and_keeps_control_focus(
    cx: &mut TestAppContext,
) {
    if run_in_child("controls_case_rebuild_active_row_in_2s_grows_row_and_keeps_control_focus") {
        return;
    }

    let mut visual = open_controls_tour(cx);
    let list_focus = focus_list_from_top(&mut visual);

    // Find the first review-only row so Approve is unambiguously its first control.
    let target_id = (0..15u64)
        .find(|&id| {
            if id > 0 {
                press_key(&mut visual, "down");
            }
            let info = inspect_row(&mut visual, id);
            info.review && !info.question && !info.evidence_pin
        })
        .expect("expected a review-only row in 0..15");

    let height_before = bounds(&mut visual, row_sel(target_id)).size.height;

    // Trigger "Rebuild active row in 2 s", then focus Approve on the active row before 2 s elapse.
    click(&mut visual, REBUILD_DELAYED);
    assert_eq!(focused_handle(&mut visual), Some(list_focus.clone()));
    press_key(&mut visual, "tab");
    assert!(
        has_focus_ring_on(&mut visual, row_ctrl_sel(target_id, "approve")),
        "Tab must put focus on Approve before the 2 s timer fires"
    );
    let control_focus = focused_handle(&mut visual).expect("focused Approve control");
    assert_ne!(control_focus, list_focus);

    // After 1 s (before 2 s), the row has not rebuilt yet.
    visual.executor().advance_clock(Duration::from_secs(1));
    visual.run_until_parked();
    draw(&mut visual);
    assert_eq!(
        bounds(&mut visual, row_sel(target_id)).size.height,
        height_before,
        "Rebuild active row in 2 s must wait the full two seconds before rebuilding"
    );

    // After 2 s total, the row's text grows, its controls stay, and Approve keeps the focus.
    visual.executor().advance_clock(Duration::from_secs(1));
    visual.run_until_parked();
    draw(&mut visual);
    let height_after = bounds(&mut visual, row_sel(target_id)).size.height;
    assert!(
        height_after > height_before,
        "Rebuild active row in 2 s must grow row {target_id}'s height ({height_before:?} -> {height_after:?})"
    );
    assert!(inspect_row(&mut visual, target_id).review);
    assert_eq!(
        focused_handle(&mut visual),
        Some(control_focus),
        "rebuilding the active row while its control is focused must keep focus on that control"
    );
    press_key(&mut visual, "space");
    assert!(
        status_text(&mut visual).to_lowercase().contains("approve"),
        "pressing Space after rebuild must still act on the focused Approve button"
    );
}

#[gpui::test]
fn controls_case_remove_active_row_in_2s_removes_row_and_returns_focus_to_list(
    cx: &mut TestAppContext,
) {
    if run_in_child("controls_case_remove_active_row_in_2s_removes_row_and_returns_focus_to_list") {
        return;
    }

    let mut visual = open_controls_tour(cx);
    let list_focus = focus_list_from_top(&mut visual);

    // Find the first review-only row so Approve is unambiguously its first control.
    let target_id = (0..15u64)
        .find(|&id| {
            if id > 0 {
                press_key(&mut visual, "down");
            }
            let info = inspect_row(&mut visual, id);
            info.review && !info.question && !info.evidence_pin
        })
        .expect("expected a review-only row in 0..15");

    // Trigger "Remove active row in 2 s", then put keyboard focus on Approve before 2 s elapse.
    click(&mut visual, REMOVE_DELAYED);
    assert_eq!(focused_handle(&mut visual), Some(list_focus.clone()));
    press_key(&mut visual, "tab");
    assert!(
        has_focus_ring_on(&mut visual, row_ctrl_sel(target_id, "approve")),
        "Tab must put focus on Approve before the 2 s timer fires"
    );
    let control_focus = focused_handle(&mut visual).expect("focused Approve control");
    assert_ne!(control_focus, list_focus);

    // After 1 s (before 2 s), the row is still present and Approve still has focus.
    visual.executor().advance_clock(Duration::from_secs(1));
    visual.run_until_parked();
    draw(&mut visual);
    assert!(
        visual.debug_bounds(row_sel(target_id)).is_some(),
        "Remove active row in 2 s must wait the full two seconds before removing"
    );
    assert_eq!(focused_handle(&mut visual), Some(control_focus));

    // After 2 s total, the row is removed and focus returns to the VirtualList.
    visual.executor().advance_clock(Duration::from_secs(1));
    visual.run_until_parked();
    draw(&mut visual);
    assert!(
        visual.debug_bounds(row_sel(target_id)).is_none(),
        "Remove active row in 2 s must remove row {target_id}"
    );
    assert_eq!(
        focused_handle(&mut visual),
        Some(list_focus),
        "removing the active row while its control has focus must return focus to the list"
    );
}

#[gpui::test]
fn controls_case_multi_group_rows_have_exact_membership_and_order(cx: &mut TestAppContext) {
    if run_in_child("controls_case_multi_group_rows_have_exact_membership_and_order") {
        return;
    }

    let mut visual = open_controls_tour(cx);
    let list_rect = bounds(&mut visual, LIST);
    let list_focus = focus_list_from_top(&mut visual);
    let mut current_index = 0usize;

    let targets: [(u64, bool, bool, bool); 5] = [
        (0, true, true, true),
        (15, true, true, false),
        (21, true, false, true),
        (35, false, true, true),
        (105, true, true, true),
    ];

    for (id, expect_question, expect_review, expect_evidence) in targets {
        assert_eq!(expect_question, id.is_multiple_of(3));
        assert_eq!(expect_review, id.is_multiple_of(5));
        assert_eq!(expect_evidence, id.is_multiple_of(7));

        let target_index = id as usize;
        assert_eq!(focused_handle(&mut visual), Some(list_focus.clone()));
        for _ in current_index..target_index {
            press_key(&mut visual, "down");
        }
        current_index = target_index;
        bounds(&mut visual, row_sel(id));

        // 1. Exact group membership: every expected control is present, and no control from
        //    an absent group exists on this row.
        assert_eq!(
            inspect_row(&mut visual, id),
            RowControls {
                id,
                question: expect_question,
                review: expect_review,
                evidence_pin: expect_evidence,
            },
            "row {id} must contain exactly the groups its id divides into"
        );
        for (expected, suffixes) in [
            (
                expect_question,
                &["question", "option-0", "option-1", "option-2", "send"][..],
            ),
            (expect_review, &["approve", "hold", "reject"][..]),
            (expect_evidence, &["evidence", "pin"][..]),
        ] {
            for suffix in suffixes {
                assert_eq!(
                    visual.debug_bounds(row_ctrl_sel(id, suffix)).is_some(),
                    expected,
                    "row {id} control {suffix:?} presence must be {expected}"
                );
            }
        }

        // 2. Geometry order as drawn (top to bottom: question, review, evidence).
        let mut group_spans: Vec<(&'static str, Bounds<Pixels>, Bounds<Pixels>)> = Vec::new();
        if expect_question {
            let question_rect = bounds(&mut visual, row_ctrl_sel(id, "question"));
            let send_rect = bounds(&mut visual, row_ctrl_sel(id, "send"));
            assert!(
                question_rect.bottom() <= send_rect.top() + px(1.),
                "row {id}: RadioGroup must sit above Send: question={question_rect:?}, send={send_rect:?}"
            );
            group_spans.push(("question", question_rect, send_rect));
        }
        if expect_review {
            let approve_rect = bounds(&mut visual, row_ctrl_sel(id, "approve"));
            let hold_rect = bounds(&mut visual, row_ctrl_sel(id, "hold"));
            let reject_rect = bounds(&mut visual, row_ctrl_sel(id, "reject"));
            assert!(
                approve_rect.left() < hold_rect.left() && hold_rect.left() < reject_rect.left(),
                "row {id}: review buttons must read Approve -> Hold -> Reject left to right"
            );
            group_spans.push(("review", approve_rect, reject_rect));
        }
        if expect_evidence {
            let evidence_rect = bounds(&mut visual, row_ctrl_sel(id, "evidence"));
            let pin_rect = bounds(&mut visual, row_ctrl_sel(id, "pin"));
            assert!(
                evidence_rect.left() < pin_rect.left(),
                "row {id}: Open evidence must sit left of Pin"
            );
            group_spans.push(("evidence", evidence_rect, pin_rect));
        }
        for pair in group_spans.windows(2) {
            let (prev_name, _, prev_end) = pair[0];
            let (next_name, next_start, _) = pair[1];
            assert!(
                prev_end.bottom() <= next_start.top() + px(1.),
                "row {id}: {prev_name} ({prev_end:?}) must precede {next_name} ({next_start:?})"
            );
        }

        // 3. Tab order follows question -> review -> evidence, then leaves the list.
        if expect_question {
            press_key(&mut visual, "tab");
            assert!(
                has_focus_ring_on(&mut visual, row_ctrl_sel(id, "option-0")),
                "row {id}: Tab must enter question RadioGroup first"
            );
            press_key(&mut visual, "space");
            press_key(&mut visual, "tab");
            assert!(
                has_focus_ring_on(&mut visual, row_ctrl_sel(id, "send")),
                "row {id}: Tab must visit Send after choosing a question option"
            );
        }
        if expect_review {
            press_key(&mut visual, "tab");
            assert!(
                has_focus_ring_on(&mut visual, row_ctrl_sel(id, "approve")),
                "row {id}: Tab must visit Approve in review group"
            );
            press_key(&mut visual, "tab");
            assert!(
                has_focus_ring_on(&mut visual, row_ctrl_sel(id, "hold")),
                "row {id}: Tab must visit Hold after Approve"
            );
            if !id.is_multiple_of(2) {
                press_key(&mut visual, "tab");
                assert!(
                    has_focus_ring_on(&mut visual, row_ctrl_sel(id, "reject")),
                    "row {id}: Tab must visit enabled Reject on odd review row"
                );
            }
        }
        if expect_evidence {
            press_key(&mut visual, "tab");
            assert!(
                has_focus_ring_on(&mut visual, row_ctrl_sel(id, "evidence")),
                "row {id}: Tab must visit Open evidence in evidence group"
            );
            press_key(&mut visual, "tab");
            assert!(
                has_focus_ring_on(&mut visual, row_ctrl_sel(id, "pin")),
                "row {id}: Tab must visit Pin after Open evidence"
            );
        }
        press_key(&mut visual, "tab");
        assert!(
            !has_any_focus_ring_in(&mut visual, list_rect),
            "row {id}: Tab after the last group's control must leave the list"
        );
        press_key(&mut visual, "shift-tab");
        assert_eq!(
            focused_handle(&mut visual),
            Some(list_focus.clone()),
            "row {id}: Shift-Tab from outside must return focus to the list on row {id}"
        );
    }
}
