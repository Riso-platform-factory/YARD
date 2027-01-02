#[path = "support/picker.rs"]
mod support;

use gpui::{TestAppContext, px, size};
use support::{
    draw_settled, open_default_picker, open_picker, option_labels, row_selector, selected_option,
    single_input, type_settled,
};
use yard_ui::PickerItem;

fn numbered_items(count: usize) -> Vec<PickerItem> {
    (0..count)
        .map(|i| PickerItem::new(format!("Item {i:02}")))
        .collect()
}

#[gpui::test]
fn up_down_ctrl_p_and_ctrl_n_wrap_around_on_every_system(cx: &mut TestAppContext) {
    let mut open = open_default_picker(cx, numbered_items(4));
    assert_eq!(
        selected_option(&draw_settled(&mut open.visual)),
        Some((0, "Item 00".into()))
    );

    open.visual.simulate_keystrokes("down");
    assert_eq!(
        selected_option(&draw_settled(&mut open.visual)),
        Some((1, "Item 01".into()))
    );

    open.visual.simulate_keystrokes("up");
    assert_eq!(
        selected_option(&draw_settled(&mut open.visual)),
        Some((0, "Item 00".into()))
    );

    // Up from first wraps to last.
    open.visual.simulate_keystrokes("up");
    assert_eq!(
        selected_option(&draw_settled(&mut open.visual)),
        Some((3, "Item 03".into()))
    );

    // Down from last wraps to first.
    open.visual.simulate_keystrokes("down");
    assert_eq!(
        selected_option(&draw_settled(&mut open.visual)),
        Some((0, "Item 00".into()))
    );

    // ctrl-p wraps from first to last; ctrl-n wraps from last to first.
    open.visual.simulate_keystrokes("ctrl-p");
    assert_eq!(
        selected_option(&draw_settled(&mut open.visual)),
        Some((3, "Item 03".into()))
    );

    open.visual.simulate_keystrokes("ctrl-n");
    assert_eq!(
        selected_option(&draw_settled(&mut open.visual)),
        Some((0, "Item 00".into()))
    );

    open.visual.simulate_keystrokes("ctrl-n");
    assert_eq!(
        selected_option(&draw_settled(&mut open.visual)),
        Some((1, "Item 01".into()))
    );

    open.visual.simulate_keystrokes("ctrl-p");
    assert_eq!(
        selected_option(&draw_settled(&mut open.visual)),
        Some((0, "Item 00".into()))
    );
}

#[gpui::test]
fn page_down_and_page_up_move_by_seen_rows_stop_at_ends_and_keep_selection_in_view(
    cx: &mut TestAppContext,
) {
    let count = 40usize;
    let mut open = open_picker(cx, numbered_items(count), size(px(520.), px(280.)), |p| {
        p.label("Items")
    });
    let initial = draw_settled(&mut open.visual);
    assert_eq!(selected_option(&initial).map(|(pos, _)| pos), Some(0));
    assert!(
        open.visual.debug_bounds(row_selector(count - 1)).is_none(),
        "list must be longer than its visible height"
    );

    let drawn_indices = |visual: &mut gpui::VisualTestContext| -> Vec<usize> {
        (0..count)
            .filter(|&i| visual.debug_bounds(row_selector(i)).is_some())
            .collect()
    };

    let visible_before = drawn_indices(&mut open.visual);
    assert!(
        visible_before.len() >= 2,
        "multiple rows should be seen before pagedown: {visible_before:?}"
    );
    let last_visible = *visible_before.last().unwrap();

    open.visual.simulate_keystrokes("pagedown");
    let after_pd = selected_option(&draw_settled(&mut open.visual))
        .expect("selected row")
        .0;
    assert!(after_pd > 0, "pagedown must advance past row 0");
    assert!(
        after_pd == last_visible
            || after_pd == (visible_before.len()).min(count - 1)
            || after_pd == (visible_before.len() - 1).max(1),
        "pagedown must move by the rows that are seen (visible={visible_before:?}, moved 0 -> {after_pd})"
    );
    assert!(
        open.visual.debug_bounds(row_selector(after_pd)).is_some(),
        "selected row {after_pd} must stay in view after pagedown"
    );

    // Repeat pagedown until the end and verify it stops at count - 1 without wrapping.
    for _ in 0..count {
        open.visual.simulate_keystrokes("pagedown");
    }
    let at_end = selected_option(&draw_settled(&mut open.visual))
        .expect("selected row")
        .0;
    assert_eq!(at_end, count - 1, "pagedown must stop at the last row");
    assert!(
        open.visual.debug_bounds(row_selector(count - 1)).is_some(),
        "last row must be in view"
    );

    let visible_at_end = drawn_indices(&mut open.visual);
    let first_visible = *visible_at_end.first().unwrap();
    open.visual.simulate_keystrokes("pageup");
    let after_pu = selected_option(&draw_settled(&mut open.visual))
        .expect("selected row")
        .0;
    assert!(after_pu < count - 1, "pageup must move above the last row");
    assert!(
        after_pu == first_visible
            || after_pu == (count - 1).saturating_sub(visible_at_end.len())
            || after_pu
                == (count - 1).saturating_sub(visible_at_end.len().saturating_sub(1).max(1)),
        "pageup must move by the rows that are seen (visible={visible_at_end:?}, moved {} -> {after_pu})",
        count - 1
    );
    assert!(
        open.visual.debug_bounds(row_selector(after_pu)).is_some(),
        "selected row {after_pu} must stay in view after pageup"
    );

    // Repeat pageup until the start and verify it stops at 0 without wrapping.
    for _ in 0..count {
        open.visual.simulate_keystrokes("pageup");
    }
    let at_start = selected_option(&draw_settled(&mut open.visual))
        .expect("selected row")
        .0;
    assert_eq!(at_start, 0, "pageup must stop at the first row");
    assert!(
        open.visual.debug_bounds(row_selector(0)).is_some(),
        "first row must be in view"
    );
}

#[gpui::test]
fn navigation_and_enter_do_nothing_when_there_are_no_rows(cx: &mut TestAppContext) {
    let mut open = open_default_picker(cx, Vec::new());
    for key in [
        "up", "down", "ctrl-p", "ctrl-n", "pageup", "pagedown", "enter",
    ] {
        open.visual.simulate_keystrokes(key);
        let tree = draw_settled(&mut open.visual);
        assert!(option_labels(&tree).is_empty(), "key {key}");
        assert!(selected_option(&tree).is_none(), "key {key}");
        assert!(open.confirmed.borrow().is_empty(), "key {key}");
    }
}

#[gpui::test]
fn home_end_left_right_and_clipboard_keys_still_edit_the_query(cx: &mut TestAppContext) {
    let mut open = open_default_picker(cx, numbered_items(3));
    type_settled(&mut open.visual, "abc");
    assert_eq!(
        single_input(&draw_settled(&mut open.visual)).1.value(),
        Some("abc")
    );

    open.visual.simulate_keystrokes("home");
    type_settled(&mut open.visual, "X");
    assert_eq!(
        single_input(&draw_settled(&mut open.visual)).1.value(),
        Some("Xabc")
    );

    open.visual.simulate_keystrokes("end");
    type_settled(&mut open.visual, "Y");
    assert_eq!(
        single_input(&draw_settled(&mut open.visual)).1.value(),
        Some("XabcY")
    );

    open.visual.simulate_keystrokes("left");
    type_settled(&mut open.visual, "Z");
    assert_eq!(
        single_input(&draw_settled(&mut open.visual)).1.value(),
        Some("XabcZY")
    );

    open.visual.simulate_keystrokes("left right");
    type_settled(&mut open.visual, "W");
    assert_eq!(
        single_input(&draw_settled(&mut open.visual)).1.value(),
        Some("XabcZWY")
    );

    let (select_all, copy, cut, paste) = if cfg!(target_os = "macos") {
        ("cmd-a", "cmd-c", "cmd-x", "cmd-v")
    } else {
        ("ctrl-a", "ctrl-c", "ctrl-x", "ctrl-v")
    };

    open.visual.simulate_keystrokes(select_all);
    open.visual.simulate_keystrokes(copy);
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some("XabcZWY".to_owned())
    );

    open.visual.simulate_keystrokes(cut);
    assert_eq!(
        single_input(&draw_settled(&mut open.visual)).1.value(),
        Some("")
    );
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some("XabcZWY".to_owned())
    );

    open.visual.simulate_keystrokes(paste);
    assert_eq!(
        single_input(&draw_settled(&mut open.visual)).1.value(),
        Some("XabcZWY")
    );
}
