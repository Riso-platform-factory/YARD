#[path = "support/picker.rs"]
mod support;

use gpui::{Role, TestAppContext};
use support::{
    a11y, draw_settled, open_default_picker, option_labels, selected_option, single_input,
    type_settled,
};
use yard_ui::PickerItem;

/// Searches `labels` for `query` and gives the rows in the order shown.
fn ranked(cx: &mut TestAppContext, labels: &[&str], query: &str) -> Vec<String> {
    let items = labels.iter().map(|&label| PickerItem::new(label)).collect();
    let mut open = open_default_picker(cx, items);
    type_settled(&mut open.visual, query);
    let tree = draw_settled(&mut open.visual);
    let labels = option_labels(&tree);
    assert_eq!(
        selected_option(&tree),
        labels.first().map(|label| (0, label.clone())),
        "the best match is selected"
    );
    labels
}

#[gpui::test]
fn a_whole_word_ranks_above_the_start_of_a_word(cx: &mut TestAppContext) {
    for (labels, query, expected) in [
        (
            ["Close Table", "Close Tab"],
            "tab",
            ["Close Tab", "Close Table"],
        ),
        (
            ["Close Table", "Open Tab"],
            "tab",
            ["Open Tab", "Close Table"],
        ),
        (
            ["Close Table", "Open Tab"],
            "TAB ",
            ["Open Tab", "Close Table"],
        ),
        // The end of a word is where its letters and numbers end.
        (
            ["Close Table", "Tab: Open"],
            "tab",
            ["Tab: Open", "Close Table"],
        ),
        (
            ["Close Tab2", "Open (Tab)"],
            "tab",
            ["Open (Tab)", "Close Tab2"],
        ),
        // The whole word counts wherever it is in the label.
        (
            ["Close Tablet", "Table: Open Tab"],
            "tab",
            ["Table: Open Tab", "Close Tablet"],
        ),
    ] {
        assert_eq!(ranked(cx, &labels, query), expected, "{query:?}");
    }
}

#[gpui::test]
fn a_whole_word_ranks_first_with_and_without_accents(cx: &mut TestAppContext) {
    for query in ["dong tab", "đóng tab", "ĐÓNG TAB"] {
        assert_eq!(
            ranked(cx, &["Đóng tablet", "Đóng tab"], query),
            ["Đóng tab", "Đóng tablet"],
            "{query:?}"
        );
        assert_eq!(
            ranked(cx, &["Đóng tablet", "Đóng tiếp tab"], query),
            ["Đóng tiếp tab", "Đóng tablet"],
            "{query:?}"
        );
    }
    // The accented word itself is the whole word.
    for query in ["dong", "đóng"] {
        assert_eq!(
            ranked(cx, &["Bảng dongle", "Cửa sổ: đóng"], query),
            ["Cửa sổ: đóng", "Bảng dongle"],
            "{query:?}"
        );
    }
}

#[gpui::test]
fn more_whole_words_rank_first_then_a_label_that_starts_with_the_first_word(
    cx: &mut TestAppContext,
) {
    // None, one, and two whole words. The count decides before the start of the label.
    assert_eq!(
        ranked(
            cx,
            &["Closed Tablet", "Close Tablet", "Tab: Close Others"],
            "close tab"
        ),
        ["Tab: Close Others", "Close Tablet", "Closed Tablet"]
    );
    for (labels, query, expected) in [
        (
            ["Tab: Close Others", "Close Tab"],
            "close tab",
            ["Close Tab", "Tab: Close Others"],
        ),
        // The first word of the query, not of the label, decides.
        (
            ["Close Tab", "Tab: Close Others"],
            "tab close",
            ["Tab: Close Others", "Close Tab"],
        ),
        // It holds for the start of a word too.
        (
            ["Close Tablet", "Tablet: Close"],
            "tabl",
            ["Tablet: Close", "Close Tablet"],
        ),
        (
            ["Cửa sổ: đóng", "Đóng cửa sổ"],
            "dong",
            ["Đóng cửa sổ", "Cửa sổ: đóng"],
        ),
    ] {
        assert_eq!(ranked(cx, &labels, query), expected, "{query:?}");
    }
}

#[gpui::test]
fn every_start_of_a_word_stays_above_scattered_letters(cx: &mut TestAppContext) {
    assert_eq!(
        ranked(cx, &["Toggle a bar", "Close Table", "Open Tab"], "tab"),
        ["Open Tab", "Close Table", "Toggle a bar"]
    );
    // One scattered word puts the row below, whatever whole words it has.
    assert_eq!(
        ranked(cx, &["Close: toggle a bar", "Closed Table"], "close tab"),
        ["Closed Table", "Close: toggle a bar"]
    );
}

#[gpui::test]
fn equal_matches_stay_in_the_order_the_host_gave(cx: &mut TestAppContext) {
    for (labels, query) in [
        // Whole words.
        (["Zoom Tab", "Move Tab", "Close Tab"], "tab"),
        // Starts of words.
        (["Zoom Tablet", "Move Table", "Close Tabs"], "tab"),
        // The label starts with the query.
        (["Tab zoom", "Tab move", "Tab close"], "tab"),
        // Scattered letters, with one gap each.
        (["Test: request", "Test: bequest", "Test: banquet"], "qe"),
    ] {
        assert_eq!(ranked(cx, &labels, query), labels, "{query:?}");
    }
}

#[gpui::test]
fn the_results_list_has_the_name_of_the_query_field(cx: &mut TestAppContext) {
    let mut open = open_default_picker(cx, vec![PickerItem::new("Alpha")]);
    let mut names = |query: &str| {
        type_settled(&mut open.visual, query);
        let tree = draw_settled(&mut open.visual);
        let name = |label: Option<&str>| label.map(str::to_owned);
        (
            name(single_input(&tree).1.label()),
            name(a11y::find_by_role(&tree, Role::ListBox).1.label()),
        )
    };
    let search_items = Some("Search items".to_owned());
    assert_eq!(names(""), (search_items.clone(), search_items.clone()));
    // An empty list keeps its name.
    assert_eq!(names("zzz"), (search_items.clone(), search_items));

    open.picker.update(&mut open.visual, |picker, cx| {
        picker.set_label("Tìm mục", cx)
    });
    let tree = draw_settled(&mut open.visual);
    assert_eq!(single_input(&tree).1.label(), Some("Tìm mục"));
    assert_eq!(
        a11y::find_by_role(&tree, Role::ListBox).1.label(),
        Some("Tìm mục")
    );
}
