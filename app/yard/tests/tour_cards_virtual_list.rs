#![cfg(feature = "dev")]

mod tour_cards_support;

use gpui::{
    FocusHandle, Pixels, Point, ScrollDelta, ScrollEvent, TouchPhase, VisualTestContext, point, px,
};
use tour_cards_support::{
    BootedTour, TourSpec, contains_rect, focused_border_quads_in, lock_tests,
    verify_tour_card_template_with_env,
    window_bars_support::{bounds, click},
};
use yard_test::{capture_logs, press_key};

const TOUR: TourSpec = TourSpec::simple(
    "virtual_list_tour",
    "virtual-list-tour",
    "VIRTUAL_LIST_TOUR",
    "large",
    &[("virtual_list_tour", virtual_list_tour::init)],
)
.with_expected_titles(&["Virtual list"]);

// Contract selectors for `examples/virtual_list_tour`:
// - Card template: `virtual-list-tour-card`, `virtual-list-tour-title`,
//   `virtual-list-tour-group-{n}`, `virtual-list-tour-group-{n}-heading`,
//   `virtual-list-tour-group-{n}-status`.
// - `large`:
const LARGE_LIST: &str = "virtual-list-tour-large-list";
const JUMP_FIRST: &str = "virtual-list-tour-jump-first";
const JUMP_MIDDLE: &str = "virtual-list-tour-jump-middle";
const JUMP_LAST: &str = "virtual-list-tour-jump-last";
const INSERT_ABOVE: &str = "virtual-list-tour-insert-above";
const GROW_ROW: &str = "virtual-list-tour-grow-row";
const REMOVE_ACTIVE: &str = "virtual-list-tour-remove-active";
// - `chat`:
const CHAT_LIST: &str = "virtual-list-tour-chat-list";
const CHAT_ADD: &str = "virtual-list-tour-chat-add";
const CHAT_GROW: &str = "virtual-list-tour-chat-grow";
const CHAT_STREAM: &str = "virtual-list-tour-chat-stream";
const CHAT_LOAD_OLDER: &str = "virtual-list-tour-chat-load-older";
const CHAT_JUMP_BOTTOM: &str = "virtual-list-tour-chat-jump-bottom";
// - `scroll-area`:
const SCROLL_BOTH: &str = "virtual-list-tour-scroll-both";
const SCROLL_HORIZONTAL: &str = "virtual-list-tour-scroll-horizontal";
const SCROLL_FIT: &str = "virtual-list-tour-scroll-fit";
// - `empty`:
const EMPTY_LIST: &str = "virtual-list-tour-empty-list";
const ONE_LIST: &str = "virtual-list-tour-one-list";
const EMPTY_REMOVE_ACTIVE: &str = "virtual-list-tour-empty-remove-active";

fn open(case: Option<&str>) -> BootedTour {
    let mut tour = BootedTour::open_with_env(TOUR, case, 16., 1400., 1100.);
    tour.redraw();
    tour
}

fn wheel(visual: &mut VisualTestContext, position: Point<Pixels>, dx: f32, dy: f32) {
    visual.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    });
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
}

#[test]
fn virtual_list_tour_follows_the_shared_card_template_in_every_case() {
    let _lock = lock_tests();
    let cases = [
        ("large", TOUR.min_groups(1), 1usize),
        ("chat", TOUR.min_groups(1), 1usize),
        ("scroll-area", TOUR.min_groups(3).without_buttons(), 3usize),
        ("empty", TOUR.min_groups(2).single_control(), 2usize),
        ("controls", TOUR.min_groups(1), 1usize),
    ];
    for (case, spec, groups) in cases {
        verify_tour_card_template_with_env(spec, case);
        let tour = open(Some(case));
        let mut visual = tour.visual();
        for index in 0..groups {
            let group = bounds(&mut visual, TOUR.group_selector(index));
            let status = bounds(&mut visual, TOUR.status_selector(index));
            assert!(
                contains_rect(group, status),
                "{case}: group {index} must contain its status line"
            );
        }
    }
}

#[test]
fn unknown_virtual_list_tour_case_warns_and_draws_nothing() {
    let _lock = lock_tests();
    let baseline_text = open(None).shaped_lines();
    capture_logs(|trace| {
        let mut unknown = open(Some("unknown-virtual-list-case"));
        assert!(
            unknown
                .visual()
                .debug_bounds(TOUR.card_selector())
                .is_none(),
            "unknown case must draw no tour card"
        );
        tour_cards_support::assert_refused_page(
            &mut unknown,
            &baseline_text,
            "virtual_list_tour",
            true,
        );
        let warnings = trace.warnings();
        assert!(
            warnings.iter().any(|message| {
                message.contains("VIRTUAL_LIST_TOUR")
                    || message.contains("unknown-virtual-list-case")
            }),
            "expected a WARN for an unknown VIRTUAL_LIST_TOUR case: {warnings:?}"
        );
    });
}

#[test]
fn large_tour_exposes_controls_and_updates_active_row_and_built_range_status() {
    let _lock = lock_tests();
    let mut tour = open(Some("large"));
    let mut visual = tour.visual();

    bounds(&mut visual, LARGE_LIST);
    for control in [
        JUMP_FIRST,
        JUMP_MIDDLE,
        JUMP_LAST,
        INSERT_ABOVE,
        GROW_ROW,
        REMOVE_ACTIVE,
    ] {
        bounds(&mut visual, control);
    }

    let initial = tour.shaped_lines();
    assert!(
        initial.iter().any(|line| {
            let lower = line.to_lowercase();
            lower.contains("active") && lower.contains("built")
        }),
        "large case status line must report active row and built range: {initial:?}"
    );

    // Jump to middle (~50,000) updates the status line (active row and built range).
    click(&mut visual, JUMP_MIDDLE);
    tour.redraw();
    let at_middle = tour.shaped_lines();
    assert_ne!(
        at_middle, initial,
        "jumping to the middle row must update the status line"
    );
    assert!(
        at_middle
            .iter()
            .any(|line| line.contains("50000") || line.contains("50,000")),
        "status line must reflect jumping to row 50,000: {at_middle:?}"
    );

    // Jump to last row (~99,999).
    click(&mut visual, JUMP_LAST);
    tour.redraw();
    let at_last = tour.shaped_lines();
    assert!(
        at_last
            .iter()
            .any(|line| line.contains("99999") || line.contains("99,999")),
        "status line must reflect jumping to the last row: {at_last:?}"
    );

    // Jump back to first row (0).
    click(&mut visual, JUMP_FIRST);
    tour.redraw();
    let at_first = tour.shaped_lines();
    assert_ne!(
        at_first, at_last,
        "jumping back to the first row must update the status line"
    );

    // Insert above, grow a row, and remove the active row all update live state without panicking.
    click(&mut visual, INSERT_ABOVE);
    tour.redraw();
    let after_insert = tour.shaped_lines();
    assert_ne!(
        after_insert, at_first,
        "inserting rows above must update the status line"
    );

    click(&mut visual, GROW_ROW);
    tour.redraw();

    click(&mut visual, REMOVE_ACTIVE);
    tour.redraw();
    let after_remove = tour.shaped_lines();
    assert_ne!(
        after_remove, after_insert,
        "removing the active row must update the status line"
    );
}

#[test]
fn chat_tour_toggles_following_and_jump_to_bottom_button() {
    let _lock = lock_tests();
    let mut tour = open(Some("chat"));
    let mut visual = tour.visual();

    let list_bounds = bounds(&mut visual, CHAT_LIST);
    for control in [CHAT_ADD, CHAT_GROW, CHAT_STREAM, CHAT_LOAD_OLDER] {
        bounds(&mut visual, control);
    }
    assert!(
        visual.debug_bounds(CHAT_JUMP_BOTTOM).is_none(),
        "Jump to bottom button must stay hidden while following"
    );
    let initial = tour.shaped_lines();
    assert!(
        initial
            .iter()
            .any(|line| line.to_lowercase().contains("follow")),
        "chat status line must report following state: {initial:?}"
    );

    // Add messages, grow the last one, and load older messages above.
    click(&mut visual, CHAT_ADD);
    click(&mut visual, CHAT_GROW);
    click(&mut visual, CHAT_LOAD_OLDER);
    tour.redraw();
    let after_edits = tour.shaped_lines();
    assert_ne!(
        after_edits, initial,
        "adding and prepending chat messages must update the status line"
    );
    assert!(
        visual.debug_bounds(CHAT_JUMP_BOTTOM).is_none(),
        "Jump to bottom stays hidden while still following"
    );

    // Scroll upward to pause following: status updates and Jump to bottom appears.
    for _ in 0..4 {
        wheel(&mut visual, list_bounds.center(), 0., 120.);
    }
    tour.redraw();
    bounds(&mut visual, CHAT_JUMP_BOTTOM);
    let while_paused = tour.shaped_lines();
    assert_ne!(
        while_paused, after_edits,
        "pausing following must update the chat status line"
    );

    // Clicking Jump to bottom resumes following and hides the button again.
    click(&mut visual, CHAT_JUMP_BOTTOM);
    tour.redraw();
    assert!(
        visual.debug_bounds(CHAT_JUMP_BOTTOM).is_none(),
        "Jump to bottom must hide again after resuming following"
    );
    let after_resume = tour.shaped_lines();
    assert_ne!(
        after_resume, while_paused,
        "resuming following must update the chat status line"
    );
}

#[test]
fn scroll_area_tour_shows_all_three_areas_and_updates_offset_status() {
    let _lock = lock_tests();
    let mut tour = open(Some("scroll-area"));
    let mut visual = tour.visual();

    let both = bounds(&mut visual, SCROLL_BOTH);
    let horizontal = bounds(&mut visual, SCROLL_HORIZONTAL);
    let fit = bounds(&mut visual, SCROLL_FIT);

    let initial = tour.shaped_lines();
    assert!(
        initial
            .iter()
            .any(|line| line.to_lowercase().contains("offset")),
        "scroll-area status lines must report offsets: {initial:?}"
    );

    // Scroll the two-axis area both vertically and horizontally.
    wheel(&mut visual, both.center(), 0., -80.);
    wheel(&mut visual, both.center(), -80., 0.);
    tour.redraw();
    let after_both = tour.shaped_lines();
    assert_ne!(
        after_both, initial,
        "scrolling the two-axis area must update its offset status line"
    );

    // Scroll the horizontal-only area horizontally.
    wheel(&mut visual, horizontal.center(), -80., 0.);
    tour.redraw();
    let after_horizontal = tour.shaped_lines();
    assert_ne!(
        after_horizontal, after_both,
        "scrolling the horizontal area must update its offset status line"
    );

    // Scrolling the fitting area (no overflow) leaves its status line unchanged.
    wheel(&mut visual, fit.center(), -80., -80.);
    tour.redraw();
    let after_fit = tour.shaped_lines();
    assert_eq!(
        after_fit, after_horizontal,
        "a fitting scroll area has no overflow and keeps zero offset"
    );
}

#[test]
fn empty_tour_shows_empty_list_and_removes_active_row_while_focused() {
    let _lock = lock_tests();
    let mut tour = open(Some("empty"));
    let mut visual = tour.visual();

    bounds(&mut visual, EMPTY_LIST);
    let one_bounds = bounds(&mut visual, ONE_LIST);
    bounds(&mut visual, EMPTY_REMOVE_ACTIVE);

    let before = tour.shaped_lines();

    // Click inside the one-row list to focus it, then remove its sole active row while focused.
    let center = one_bounds.center();
    visual.simulate_mouse_move(center, None, Default::default());
    visual.simulate_mouse_down(center, gpui::MouseButton::Left, Default::default());
    visual.simulate_mouse_up(center, gpui::MouseButton::Left, Default::default());
    tour.redraw();
    let focused_before = visual.update(|window, cx| window.focused(cx));
    assert!(
        focused_before.is_some(),
        "clicking the one-row list must focus it"
    );

    click(&mut visual, EMPTY_REMOVE_ACTIVE);
    tour.redraw();
    let after = tour.shaped_lines();
    assert_ne!(
        after, before,
        "removing the active row must update the empty tour status line"
    );
    let focused_after = visual.update(|window, cx| window.focused(cx));
    assert_eq!(
        focused_after, focused_before,
        "focus must stay on the list after removing its sole active row"
    );

    // Keyboard input on the now-empty focused list must not panic.
    press_key(&mut visual, "down");
    press_key(&mut visual, "enter");
    tour.redraw();
}

fn tab_to_selector(tour: &mut BootedTour, selector: &'static str, max_steps: usize) -> FocusHandle {
    let mut visual = tour.visual();
    for _ in 0..max_steps {
        press_key(&mut visual, "tab");
        tour.redraw();
        let rect = bounds(&mut visual, selector);
        if !focused_border_quads_in(&mut visual, rect).is_empty() {
            return visual
                .update(|window, cx| window.focused(cx))
                .unwrap_or_else(|| panic!("expected focus handle after focusing {selector}"));
        }
    }
    panic!("could not reach {selector} within {max_steps} Tab presses");
}

#[test]
fn empty_tour_remove_active_via_keyboard_removes_row_and_returns_focus_to_list() {
    let _lock = lock_tests();
    for key in ["enter", "space"] {
        let mut tour = open(Some("empty"));
        {
            let mut visual = tour.visual();
            visual.update(|window, cx| {
                window.blur(cx);
                window.activate_window();
            });
        }
        tour.redraw();

        let list_focus = tab_to_selector(&mut tour, ONE_LIST, 20);
        let button_focus = tab_to_selector(&mut tour, EMPTY_REMOVE_ACTIVE, 10);
        assert_ne!(
            button_focus, list_focus,
            "empty ({key}): Tab must move focus from the one-row list to Remove active"
        );

        let before = tour.shaped_lines();
        assert!(
            before.iter().any(|line| line.contains("The only row")),
            "empty ({key}): expected sole row before removal: {before:?}"
        );

        {
            let mut visual = tour.visual();
            press_key(&mut visual, key);
        }
        tour.redraw();

        let after = tour.shaped_lines();
        assert!(
            !after.iter().any(|line| line.contains("The only row")),
            "empty ({key}): pressing {key} on Remove active must remove the row: {after:?}"
        );
        let focused_after = tour.visual().update(|window, cx| window.focused(cx));
        assert_eq!(
            focused_after,
            Some(list_focus),
            "empty ({key}): activating Remove active via {key} must return focus to the list"
        );
    }
}

#[test]
fn large_tour_remove_active_via_keyboard_removes_row_and_returns_focus_to_list() {
    let _lock = lock_tests();
    for key in ["enter", "space"] {
        let mut tour = open(Some("large"));
        {
            let mut visual = tour.visual();
            visual.update(|window, cx| {
                window.blur(cx);
                window.activate_window();
            });
        }
        tour.redraw();

        let list_focus = tab_to_selector(&mut tour, LARGE_LIST, 20);
        let button_focus = tab_to_selector(&mut tour, REMOVE_ACTIVE, 20);
        assert_ne!(
            button_focus, list_focus,
            "large ({key}): Tab must move focus from the large list to Remove active"
        );

        let before = tour.shaped_lines();
        assert!(
            before
                .iter()
                .any(|line| line.contains("100000 rows") || line.contains("100,000 rows")),
            "large ({key}): expected 100000 rows before removal: {before:?}"
        );

        {
            let mut visual = tour.visual();
            press_key(&mut visual, key);
        }
        tour.redraw();

        let after = tour.shaped_lines();
        assert!(
            after
                .iter()
                .any(|line| line.contains("99999 rows") || line.contains("99,999 rows")),
            "large ({key}): pressing {key} on Remove active must remove the active row: {after:?}"
        );
        let focused_after = tour.visual().update(|window, cx| window.focused(cx));
        assert_eq!(
            focused_after,
            Some(list_focus),
            "large ({key}): activating Remove active via {key} must return focus to the list"
        );
    }
}

#[test]
fn empty_tour_status_lines_format_row_count_consistently_across_both_groups() {
    let _lock = lock_tests();
    let mut tour = open(Some("empty"));
    let mut visual = tour.visual();

    let row_count_statuses = |lines: &[String]| -> Vec<String> {
        lines
            .iter()
            .filter(|line| {
                let lower = line.to_lowercase();
                lower.contains("row") && line.chars().any(|c| c.is_ascii_digit())
            })
            .cloned()
            .collect()
    };
    let normalize_count_phrase = |phrase: &str| -> String {
        let mut out = String::new();
        let mut in_digits = false;
        for ch in phrase.chars() {
            if ch.is_ascii_digit() {
                if !in_digits {
                    out.push('#');
                    in_digits = true;
                }
            } else {
                in_digits = false;
                out.push(ch);
            }
        }
        out.replace("rows", "row")
    };

    let before = tour.shaped_lines();
    let before_statuses = row_count_statuses(&before);
    assert_eq!(
        before_statuses.len(),
        2,
        "empty tour must render one row-count status line per group: {before:?}"
    );
    let zero_status = &before_statuses[0];
    let one_status = &before_statuses[1];
    assert!(
        zero_status.contains('0') && one_status.contains('1'),
        "expected group 0 to report 0 rows and group 1 to report 1 row: {before_statuses:?}"
    );
    assert_eq!(
        normalize_count_phrase(zero_status),
        normalize_count_phrase(one_status),
        "both groups in empty tour must format row counts the same way: group 0 = {zero_status:?}, group 1 = {one_status:?}"
    );
    assert!(
        !one_status.to_lowercase().contains("1 rows"),
        "singular row count must not use plural '1 rows': {one_status:?}"
    );

    click(&mut visual, EMPTY_REMOVE_ACTIVE);
    tour.redraw();
    let after = tour.shaped_lines();
    for index in 0..2 {
        let group = bounds(&mut visual, TOUR.group_selector(index));
        let status = bounds(&mut visual, TOUR.status_selector(index));
        assert!(
            contains_rect(group, status)
                && status.size.width > px(0.)
                && status.size.height > px(0.),
            "group {index} must still render its status line after removing the sole row: group={group:?}, status={status:?}"
        );
    }
    let after_statuses = row_count_statuses(&after);
    // GPUI caches identical `(text, font_size)` line layouts within a frame, so when
    // both groups render the same zero-row status text, `shaped_lines` records it once.
    assert!(
        (1..=2).contains(&after_statuses.len())
            && after_statuses.iter().all(|status| status == zero_status),
        "after removing the sole row, both groups have 0 rows and must display the same status text ({zero_status:?}): {after_statuses:?}"
    );
}

#[test]
fn large_tour_first_after_insert_above_at_end_returns_to_first_row() {
    let _lock = lock_tests();
    let mut tour = open(Some("large"));
    let mut visual = tour.visual();
    for prepends in [1, 3] {
        click(&mut visual, JUMP_LAST);
        tour.redraw();
        for _ in 0..prepends {
            click(&mut visual, INSERT_ABOVE);
            tour.redraw();
        }
        let before = tour.shaped_lines();
        let total = if prepends == 1 { 100005 } else { 100020 };
        assert!(
            before
                .iter()
                .any(|line| line.contains(&format!("{total} rows"))
                    && line.contains(&format!("Active {}", total - 1))),
            "end after prepend: {before:?}"
        );
        click(&mut visual, JUMP_FIRST);
        tour.redraw();
        let after = tour.shaped_lines();
        assert!(
            after
                .iter()
                .any(|line| line.contains("Active 0") && line.contains("Built 0..")),
            "First after prepend must activate and reveal row 0: {after:?}"
        );
    }
}
