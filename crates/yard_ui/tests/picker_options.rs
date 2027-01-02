#[path = "support/picker.rs"]
mod support;

use gpui::{TestAppContext, px, size};
use support::{
    draw_no_pump, draw_settled, open_default_picker, open_picker, option_labels, row_selector,
    selected_option, type_settled,
};
use yard_ui::PickerItem;

fn numbered_items(count: usize) -> Vec<PickerItem> {
    (0..count)
        .map(|i| PickerItem::new(format!("Item {i:02}")))
        .collect()
}

fn select_all(visual: &mut gpui::VisualTestContext) {
    visual.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    });
    visual.simulate_keystrokes("backspace");
}

#[gpui::test]
fn selected_index_is_selected_and_scrolled_into_view_on_empty_query(cx: &mut TestAppContext) {
    let count = 30usize;
    let target = 22usize;
    let mut open = open_picker(
        cx,
        numbered_items(count),
        size(px(520.), px(280.)),
        move |p| p.label("Items").selected(target),
    );

    let tree = draw_settled(&mut open.visual);
    assert_eq!(
        selected_option(&tree),
        Some((target, format!("Item {target:02}"))),
        "initial selected item must match selected(index) while query is empty"
    );
    assert!(
        open.visual.debug_bounds(row_selector(target)).is_some(),
        "initially selected item must be scrolled into view"
    );
    assert!(
        open.visual.debug_bounds(row_selector(0)).is_none(),
        "list should scroll past row 0 to reveal row {target}"
    );
}

#[gpui::test]
fn typing_selects_best_match_and_clearing_query_selects_initial_item_again(
    cx: &mut TestAppContext,
) {
    let items = vec![
        PickerItem::new("Alpha"),
        PickerItem::new("Beta"),
        PickerItem::new("Gamma"),
        PickerItem::new("Delta"),
    ];
    let mut open = open_picker(cx, items, size(px(520.), px(360.)), |p| {
        p.label("Greek").selected(2)
    });

    let initial = draw_no_pump(&mut open.visual);
    assert_eq!(selected_option(&initial), Some((2, "Gamma".to_owned())));

    type_settled(&mut open.visual, "be");
    let filtered = draw_settled(&mut open.visual);
    assert_eq!(option_labels(&filtered), ["Beta"]);
    assert_eq!(selected_option(&filtered), Some((0, "Beta".to_owned())));

    select_all(&mut open.visual);
    let cleared = draw_no_pump(&mut open.visual);
    assert_eq!(option_labels(&cleared), ["Alpha", "Beta", "Gamma", "Delta"]);
    assert_eq!(
        selected_option(&cleared),
        Some((2, "Gamma".to_owned())),
        "clearing the query selects the configured index again"
    );
}

#[gpui::test]
fn out_of_range_selected_index_is_ignored(cx: &mut TestAppContext) {
    let items = vec![PickerItem::new("One"), PickerItem::new("Two")];
    let mut open = open_picker(cx, items, size(px(520.), px(360.)), |p| {
        p.label("Numbers").selected(99)
    });

    let tree = draw_no_pump(&mut open.visual);
    assert_eq!(selected_option(&tree), Some((0, "One".to_owned())));

    let mut empty = open_picker(cx, Vec::new(), size(px(520.), px(360.)), |p| {
        p.label("Empty").empty_message("Nothing").selected(3)
    });
    let empty_tree = draw_no_pump(&mut empty.visual);
    assert_eq!(selected_option(&empty_tree), None);
}

#[gpui::test]
fn without_selected_first_item_is_selected(cx: &mut TestAppContext) {
    let mut open = open_default_picker(cx, numbered_items(5));
    let tree = draw_no_pump(&mut open.visual);
    assert_eq!(selected_option(&tree), Some((0, "Item 00".to_owned())));
}

#[gpui::test]
fn max_height_caps_list_height_and_does_not_expand_short_list(cx: &mut TestAppContext) {
    let count = 30usize;
    let cap = px(120.);
    let mut capped = open_picker(
        cx,
        numbered_items(count),
        size(px(520.), px(600.)),
        move |p| p.label("Capped").max_height(cap),
    );
    let capped_tree = draw_settled(&mut capped.visual);
    let visible_rows: Vec<_> = (0..count)
        .filter_map(|i| capped.visual.debug_bounds(row_selector(i)))
        .collect();
    assert!(!visible_rows.is_empty(), "capped list draws visible rows");
    let row_height = visible_rows[0].size.height;
    let visible_span = visible_rows.last().unwrap().bottom() - visible_rows[0].top();
    assert!(
        visible_span <= cap + row_height,
        "list viewport should respect max_height({cap:?}), got visible_span={visible_span:?}, row_height={row_height:?}"
    );
    assert!(
        capped
            .visual
            .debug_bounds(row_selector(count - 1))
            .is_none(),
        "capped list must virtualize rows beyond max_height"
    );
    assert_eq!(option_labels(&capped_tree).len(), count);

    // A short list keeps its natural height rather than stretching to max_height.
    let mut short = open_picker(cx, numbered_items(2), size(px(520.), px(600.)), |p| {
        p.label("Short").max_height(px(360.))
    });
    let short_tree = draw_settled(&mut short.visual);
    assert_eq!(option_labels(&short_tree), ["Item 00", "Item 01"]);
    let r0 = short.visual.debug_bounds(row_selector(0)).unwrap();
    let r1 = short.visual.debug_bounds(row_selector(1)).unwrap();
    let total_height = r1.bottom() - r0.top();
    assert!(
        total_height < px(100.),
        "two-row list should stay compact, got {total_height:?}"
    );
}
