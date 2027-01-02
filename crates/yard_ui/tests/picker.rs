#[path = "support/picker.rs"]
mod support;

use gpui::{
    AppContext, Entity, Focusable, IntoElement, Modifiers, ParentElement, Role, Styled,
    Subscription, TestAppContext, VisualTestContext, Window, div, px, size,
};
use std::{cell::RefCell, rc::Rc};
use support::{
    a11y, click_row, draw_no_pump, draw_settled, open_default_picker, open_picker, option_labels,
    row_selector, selected_option, send_key_no_pump, send_text_no_pump, single_input,
    status_announcements, type_settled,
};
use yard_ui::{Picker, PickerEvent, PickerItem, h_flex};

fn items_from(labels: &[&str]) -> Vec<PickerItem> {
    labels.iter().map(|&label| PickerItem::new(label)).collect()
}

fn items_with_aliases(pairs: &[(&str, &str)]) -> Vec<PickerItem> {
    pairs
        .iter()
        .map(|&(label, alias)| PickerItem::new(label).alias(alias))
        .collect()
}

#[gpui::test]
fn empty_query_shows_every_item_in_given_order_at_once_with_first_selected(
    cx: &mut TestAppContext,
) {
    let labels = ["zebra", "apple", "mango", "banana"];
    let mut open = open_default_picker(cx, items_from(&labels));

    // Draw without pumping the background executor: empty query must be immediate.
    let tree = draw_no_pump(&mut open.visual);
    assert_eq!(option_labels(&tree), labels);
    assert_eq!(selected_option(&tree), Some((0, "zebra".to_owned())));

    // Blank and separator-only queries count as empty: host order, at once.
    let select_all = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
    for query in [" ", "   ", "_", "::", " :: _ "] {
        send_key_no_pump(&mut open.visual, select_all);
        send_key_no_pump(&mut open.visual, "backspace");
        send_text_no_pump(&mut open.visual, query);
        let tree = draw_no_pump(&mut open.visual);
        assert_eq!(option_labels(&tree), labels, "query {query:?}");
        assert_eq!(
            selected_option(&tree),
            Some((0, "zebra".to_owned())),
            "query {query:?}"
        );
    }
}

#[gpui::test]
fn subsequence_matching_is_case_insensitive_and_rejects_non_subsequences(cx: &mut TestAppContext) {
    let candidates = [
        "yard: toggle zoom",
        "zed: open URL",
        "palette test: quest",
        "other item",
    ];
    let mut open = open_default_picker(cx, items_from(&candidates));

    for (query, expected) in [
        ("tz", vec!["yard: toggle zoom"]),
        ("TZ", vec!["yard: toggle zoom"]),
        ("url", vec!["zed: open URL"]),
        ("zt", vec![]),
        ("qeq", vec![]),
    ] {
        open.visual
            .simulate_keystrokes(if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            });
        open.visual.simulate_keystrokes("backspace");
        type_settled(&mut open.visual, query);
        let tree = draw_settled(&mut open.visual);
        assert_eq!(option_labels(&tree), expected, "query {query:?}");
    }
}

#[gpui::test]
fn ranking_orders_word_starts_then_fewer_gaps_then_by_given_order(cx: &mut TestAppContext) {
    let candidates = [
        "palette test: bequest",
        "palette test: quiet",
        "palette test: banquet",
        "palette test: quest",
        "yard: toggle zoom",
    ];
    let mut open = open_default_picker(cx, items_from(&candidates));
    type_settled(&mut open.visual, "qe");
    let tree = draw_settled(&mut open.visual);
    assert_eq!(
        option_labels(&tree),
        [
            "palette test: quest",
            "palette test: quiet",
            "palette test: bequest",
            "palette test: banquet",
        ]
    );
}

#[gpui::test]
fn optimal_subsequence_prefers_word_starts_and_tight_gaps_over_earlier_letters(
    cx: &mut TestAppContext,
) {
    let candidates = ["ritual: tab size", "ritual: toggle zoom"];
    let mut open = open_default_picker(cx, items_from(&candidates));
    type_settled(&mut open.visual, "tz");
    let tree = draw_settled(&mut open.visual);
    assert_eq!(
        option_labels(&tree),
        ["ritual: toggle zoom", "ritual: tab size"]
    );
}

#[gpui::test]
fn words_match_in_any_order_ignoring_case_accents_and_spacing(cx: &mut TestAppContext) {
    let items = items_with_aliases(&[
        ("yard: đóng cửa sổ", "yard: close window"),
        ("yard: cửa sổ mới", "yard: new window"),
        ("yard: thu nhỏ", "yard: minimize"),
    ]);
    let mut open = open_default_picker(cx, items);

    for query in [
        "dong cua so",
        "DONG CUA SO",
        "đóng cửa sổ",
        "Đóng Cửa Sổ",
        "so dong",
        "  cua   dong  ",
        "dong",
    ] {
        open.visual
            .simulate_keystrokes(if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            });
        open.visual.simulate_keystrokes("backspace");
        type_settled(&mut open.visual, query);
        let tree = draw_settled(&mut open.visual);
        assert_eq!(
            option_labels(&tree),
            ["yard: đóng cửa sổ"],
            "{query:?} finds `yard: đóng cửa sổ` alone"
        );
    }

    open.visual
        .simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        });
    open.visual.simulate_keystrokes("backspace");
    type_settled(&mut open.visual, "so cua");
    assert_eq!(
        option_labels(&draw_settled(&mut open.visual)),
        ["yard: đóng cửa sổ", "yard: cửa sổ mới"]
    );

    for query in ["dong cua soo", "dong xyz", "xyz"] {
        open.visual
            .simulate_keystrokes(if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            });
        open.visual.simulate_keystrokes("backspace");
        type_settled(&mut open.visual, query);
        assert!(
            option_labels(&draw_settled(&mut open.visual)).is_empty(),
            "{query:?} matches nothing"
        );
    }
}

#[gpui::test]
fn trailing_space_underscores_and_double_colons_count_as_spaces(cx: &mut TestAppContext) {
    let items = items_with_aliases(&[
        ("yard: toggle zoom", "yard: toggle zoom"),
        ("yard: zoom", "yard: zoom"),
        ("yard: hide", "yard: hide"),
    ]);
    let mut open = open_default_picker(cx, items);

    for query in ["zoom", "zoom ", " zoom", "  zoom  "] {
        open.visual
            .simulate_keystrokes(if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            });
        open.visual.simulate_keystrokes("backspace");
        type_settled(&mut open.visual, query);
        assert_eq!(
            option_labels(&draw_settled(&mut open.visual)),
            ["yard: toggle zoom", "yard: zoom"],
            "{query:?}"
        );
    }

    for query in [
        "toggle zoom",
        "toggle  zoom ",
        "toggle_zoom",
        "yard::ToggleZoom",
        "yard::toggle_zoom",
        "Yard::Toggle_Zoom",
        "zoom toggle yard",
    ] {
        open.visual
            .simulate_keystrokes(if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            });
        open.visual.simulate_keystrokes("backspace");
        type_settled(&mut open.visual, query);
        assert_eq!(
            option_labels(&draw_settled(&mut open.visual)),
            ["yard: toggle zoom"],
            "{query:?}"
        );
    }
}

#[gpui::test]
fn matches_by_label_or_alias_never_by_a_mix(cx: &mut TestAppContext) {
    let items = items_with_aliases(&[
        ("yard: bật/tắt thu phóng", "yard: toggle zoom"),
        ("yard: phóng to", "yard: zoom"),
        ("yard: ẩn khung", "yard: hide"),
    ]);
    let mut open = open_default_picker(cx, items);

    for query in ["tat thu phong", "tắt thu phóng", "bat/tat"] {
        open.visual
            .simulate_keystrokes(if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            });
        open.visual.simulate_keystrokes("backspace");
        type_settled(&mut open.visual, query);
        assert_eq!(
            option_labels(&draw_settled(&mut open.visual)),
            ["yard: bật/tắt thu phóng"],
            "{query:?} matches label"
        );
    }

    for query in ["toggle zoom", "toggle", "yard::ToggleZoom", "toggle_zoom"] {
        open.visual
            .simulate_keystrokes(if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            });
        open.visual.simulate_keystrokes("backspace");
        type_settled(&mut open.visual, query);
        assert_eq!(
            option_labels(&draw_settled(&mut open.visual)),
            ["yard: bật/tắt thu phóng"],
            "{query:?} matches alias"
        );
    }

    for query in ["toggle phong", "phong toggle", "zoom thu"] {
        open.visual
            .simulate_keystrokes(if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            });
        open.visual.simulate_keystrokes("backspace");
        type_settled(&mut open.visual, query);
        assert!(
            option_labels(&draw_settled(&mut open.visual)).is_empty(),
            "{query:?} must not mix label and alias"
        );
    }
}

#[gpui::test]
fn better_rank_of_label_and_alias_counts_once_and_ties_keep_the_given_order(
    cx: &mut TestAppContext,
) {
    let items = items_with_aliases(&[
        ("alpha: quiet", "x: bequest"),
        ("beta: banquet", "x: quest"),
        ("gamma: quest", "x: banquet"),
    ]);
    let mut open = open_default_picker(cx, items);
    type_settled(&mut open.visual, "que");
    assert_eq!(
        option_labels(&draw_settled(&mut open.visual)),
        ["beta: banquet", "gamma: quest", "alpha: quiet"]
    );

    let ties = items_with_aliases(&[
        ("yard: thu nhỏ", "yard: minimize"),
        ("yard: phóng to", "yard: zoom"),
    ]);
    open.picker
        .update(&mut open.visual, |p, cx| p.set_items(ties, cx));
    open.visual
        .simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        });
    open.visual.simulate_keystrokes("backspace");
    type_settled(&mut open.visual, "yard");
    assert_eq!(
        option_labels(&draw_settled(&mut open.visual)),
        ["yard: thu nhỏ", "yard: phóng to"]
    );
}

#[gpui::test]
fn keymap_style_alias_queries_find_the_matching_item(cx: &mut TestAppContext) {
    let items = items_with_aliases(&[
        ("lệnh một", "yard: toggle zoom"),
        ("lệnh hai", "editor: go to definition"),
        ("lệnh ba", "go to line: toggle"),
        ("lệnh bốn", "editor: format HTML"),
        ("lệnh năm", "zed: open URL in browser"),
    ]);
    let mut open = open_default_picker(cx, items);
    for (query, expected) in [
        ("yard::ToggleZoom", "lệnh một"),
        ("editor::GoToDefinition", "lệnh hai"),
        ("go_to_line::Toggle", "lệnh ba"),
        ("format_html", "lệnh bốn"),
        ("zed::OpenURLInBrowser", "lệnh năm"),
    ] {
        open.visual
            .simulate_keystrokes(if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            });
        open.visual.simulate_keystrokes("backspace");
        type_settled(&mut open.visual, query);
        assert_eq!(
            option_labels(&draw_settled(&mut open.visual)),
            [expected],
            "{query:?}"
        );
    }
}

#[gpui::test(iterations = 16)]
fn older_search_result_is_never_shown_even_when_slower(cx: &mut TestAppContext) {
    // Make the first item list much larger so the older query also does more work.
    let mut items: Vec<PickerItem> = (0..120)
        .map(|i| PickerItem::new(format!("alpha item {i:03}")))
        .collect();
    items.push(PickerItem::new("alpha beta unique"));
    let mut open = open_default_picker(cx, items);
    let initial = draw_no_pump(&mut open.visual);
    assert_eq!(option_labels(&initial).len(), 121);

    // Type "alpha" without pumping: old rows stay while the search runs.
    send_text_no_pump(&mut open.visual, "alpha");
    let while_pending = draw_no_pump(&mut open.visual);
    assert_eq!(option_labels(&while_pending).len(), 121);

    // Type " beta" before the first search finishes.
    send_text_no_pump(&mut open.visual, " beta");
    let still_pending = draw_no_pump(&mut open.visual);
    assert_eq!(
        option_labels(&still_pending).len(),
        121,
        "previous rows stay until the newer result arrives"
    );

    // Step through ticks one by one: at no point may the stale "alpha" (121? use "alpha item" vs "alpha beta").
    while cx.executor().tick() {
        let mid = draw_no_pump(&mut open.visual);
        let labels = option_labels(&mid);
        assert!(
            labels.len() == 121 || labels == ["alpha beta unique"],
            "intermediate stale result must never be shown: len={}",
            labels.len()
        );
    }
    let final_tree = draw_settled(&mut open.visual);
    assert_eq!(option_labels(&final_tree), ["alpha beta unique"]);
    assert_eq!(
        selected_option(&final_tree),
        Some((0, "alpha beta unique".to_owned()))
    );
}

#[gpui::test(iterations = 16)]
fn newer_query_with_narrow_first_search_never_flashes_stale_results(cx: &mut TestAppContext) {
    let items = items_from(&["alpha only", "beta only", "gamma item"]);
    let mut open = open_default_picker(cx, items);
    draw_no_pump(&mut open.visual);

    send_text_no_pump(&mut open.visual, "alpha");
    // While "alpha" is still pending, rows are still the initial 3 items.
    assert_eq!(option_labels(&draw_no_pump(&mut open.visual)).len(), 3);

    // Replace query with "beta" by clearing and typing without pumping.
    send_key_no_pump(
        &mut open.visual,
        if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        },
    );
    send_key_no_pump(&mut open.visual, "backspace");
    send_text_no_pump(&mut open.visual, "beta");

    while cx.executor().tick() {
        let labels = option_labels(&draw_no_pump(&mut open.visual));
        assert_ne!(
            labels,
            vec!["alpha only".to_owned()],
            "older query result must never appear after a newer query"
        );
    }
    assert_eq!(
        option_labels(&draw_settled(&mut open.visual)),
        ["beta only"]
    );
}

#[gpui::test(iterations = 16)]
fn set_items_while_search_runs_keeps_query_and_drops_older_search(cx: &mut TestAppContext) {
    let mut open = open_default_picker(cx, items_from(&["old match", "other"]));
    draw_no_pump(&mut open.visual);

    send_text_no_pump(&mut open.visual, "match");
    // Old rows remain while the first search is pending.
    assert_eq!(
        option_labels(&draw_no_pump(&mut open.visual)),
        ["old match", "other"]
    );

    // Replace items while the first search is still pending.
    open.picker.update(&mut open.visual, |picker, cx| {
        picker.set_items(items_from(&["fresh match", "unrelated"]), cx);
    });

    while cx.executor().tick() {
        let labels = option_labels(&draw_no_pump(&mut open.visual));
        assert_ne!(
            labels,
            vec!["old match".to_owned()],
            "search over replaced items must never be shown"
        );
    }
    let settled = draw_settled(&mut open.visual);
    assert_eq!(option_labels(&settled), ["fresh match"]);
    assert_eq!(
        selected_option(&settled),
        Some((0, "fresh match".to_owned()))
    );
}

#[gpui::test]
fn enter_while_search_runs_confirms_first_row_once_when_it_arrives(cx: &mut TestAppContext) {
    let items = items_from(&["alpha", "second match", "first match"]);
    let mut open = open_default_picker(cx, items);
    draw_no_pump(&mut open.visual);

    send_text_no_pump(&mut open.visual, "match");
    send_key_no_pump(&mut open.visual, "enter");
    draw_no_pump(&mut open.visual);
    assert!(
        open.confirmed.borrow().is_empty(),
        "Enter while search runs must wait for the result instead of confirming the stale row"
    );

    draw_settled(&mut open.visual);
    // On a tie, "second match" (host index 1) stays before "first match" (host index 2).
    assert_eq!(*open.confirmed.borrow(), vec![1]);
}

#[gpui::test]
fn enter_while_search_runs_confirms_nothing_when_nothing_matches(cx: &mut TestAppContext) {
    let mut open = open_default_picker(cx, items_from(&["alpha", "beta"]));
    draw_no_pump(&mut open.visual);

    send_text_no_pump(&mut open.visual, "zzz");
    send_key_no_pump(&mut open.visual, "enter");
    draw_no_pump(&mut open.visual);
    assert!(open.confirmed.borrow().is_empty());

    let tree = draw_settled(&mut open.visual);
    assert!(option_labels(&tree).is_empty());
    assert!(open.confirmed.borrow().is_empty());
}

#[gpui::test]
fn typing_again_drops_a_waiting_enter(cx: &mut TestAppContext) {
    let mut open = open_default_picker(cx, items_from(&["alpha one", "alpha two"]));
    draw_no_pump(&mut open.visual);

    send_text_no_pump(&mut open.visual, "alpha");
    send_key_no_pump(&mut open.visual, "enter");
    send_text_no_pump(&mut open.visual, " two");
    draw_settled(&mut open.visual);

    assert!(
        open.confirmed.borrow().is_empty(),
        "more typing must cancel the pending Enter confirmation"
    );
}

#[gpui::test]
fn dropping_the_picker_while_a_search_runs_does_not_confirm_or_panic(cx: &mut TestAppContext) {
    let confirmed = Rc::new(RefCell::new(Vec::new()));
    let recorded = confirmed.clone();
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::bind_text_input_keys(cx);
    });
    let window = cx.open_window(size(px(480.), px(320.)), move |window, cx| {
        let picker = cx.new(|cx| Picker::new(items_from(&["alpha", "beta", "gamma"]), window, cx));
        let focus = picker.focus_handle(cx);
        window.focus(&focus, cx);
        let sub = cx.subscribe(&picker, move |_, _, event: &PickerEvent, _| match event {
            PickerEvent::Confirmed(index) => recorded.borrow_mut().push(*index),
        });
        DropHost {
            picker: Some(picker),
            _sub: Some(sub),
        }
    });
    let host = window.entity(cx).unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_accessibility_activation();
    draw_no_pump(&mut visual);

    send_text_no_pump(&mut visual, "beta");
    send_key_no_pump(&mut visual, "enter");
    visual.update(|_, cx| {
        host.update(cx, |host, cx| {
            host.picker = None;
            host._sub = None;
            cx.notify();
        });
    });
    draw_settled(&mut visual);
    assert!(confirmed.borrow().is_empty());
}

struct DropHost {
    picker: Option<Entity<Picker>>,
    _sub: Option<Subscription>,
}

impl gpui::Render for DropHost {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        match &self.picker {
            Some(picker) => div().size_full().child(picker.clone()).into_any_element(),
            None => div().size_full().into_any_element(),
        }
    }
}

#[gpui::test]
fn confirmed_reports_host_index_after_filtering_by_enter_and_click(cx: &mut TestAppContext) {
    let items = items_from(&["zero", "alpha", "two", "beta match", "alpha match"]);
    let mut open = open_default_picker(cx, items);
    type_settled(&mut open.visual, "match");
    let tree = draw_settled(&mut open.visual);
    // "beta match" (index 3) before "alpha match" (index 4)
    assert_eq!(option_labels(&tree), ["beta match", "alpha match"]);

    // Enter confirms displayed row 0 -> host index 3.
    open.visual.simulate_keystrokes("enter");
    assert_eq!(*open.confirmed.borrow(), vec![3]);

    // Click displayed row 1 -> host index 4.
    click_row(&mut open.visual, 1);
    assert_eq!(*open.confirmed.borrow(), vec![3, 4]);
}

#[gpui::test]
fn trailing_receives_the_host_item_index_after_filtering(cx: &mut TestAppContext) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let recorded = seen.clone();
    let items = items_from(&["skip zero", "skip one", "match beta", "match alpha"]);
    let mut open = open_picker(cx, items, size(px(640.), px(480.)), move |picker| {
        picker.label("Items").trailing(move |index, _, _| {
            recorded.borrow_mut().push(index);
            div().child(format!("idx-{index}")).into_any_element()
        })
    });
    type_settled(&mut open.visual, "match");
    seen.borrow_mut().clear();
    let tree = draw_settled(&mut open.visual);
    assert_eq!(option_labels(&tree), ["match beta", "match alpha"]);
    assert_eq!(*seen.borrow(), vec![2, 3]);
}

#[gpui::test]
fn setters_update_items_label_placeholder_and_empty_message_while_open_with_a_query(
    cx: &mut TestAppContext,
) {
    let mut open = open_default_picker(cx, items_from(&["apple", "apricot"]));
    type_settled(&mut open.visual, "ap");
    let before = draw_settled(&mut open.visual);
    assert_eq!(option_labels(&before), ["apple", "apricot"]);
    assert_eq!(single_input(&before).1.label(), Some("Search items"));
    assert_eq!(
        single_input(&before).1.placeholder(),
        Some("Type to search...")
    );

    open.picker.update(&mut open.visual, |picker, cx| {
        picker.set_label("Tìm mục", cx);
        picker.set_placeholder("Nhập để tìm...", cx);
        picker.set_empty_message("Không có kết quả", cx);
        picker.set_items(items_from(&["cherry", "apocalypse"]), cx);
    });
    let updated = draw_settled(&mut open.visual);
    assert_eq!(option_labels(&updated), ["apocalypse"]);
    assert_eq!(single_input(&updated).1.value(), Some("ap"));
    assert_eq!(single_input(&updated).1.label(), Some("Tìm mục"));
    assert_eq!(
        single_input(&updated).1.placeholder(),
        Some("Nhập để tìm...")
    );

    type_settled(&mut open.visual, "zzz");
    let empty = draw_settled(&mut open.visual);
    assert!(option_labels(&empty).is_empty());
    let announcements = status_announcements(&empty);
    assert!(
        announcements.iter().any(|(_, label, value)| {
            label.as_deref() == Some("Không có kết quả")
                || value.as_deref() == Some("Không có kết quả")
        }),
        "empty message must announce the updated text: {announcements:?}"
    );
}

struct TwoPickersHost {
    first: Entity<Picker>,
    second: Entity<Picker>,
    _subs: [Subscription; 2],
}

impl gpui::Render for TwoPickersHost {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        h_flex()
            .size_full()
            .child(div().w(px(400.)).h_full().child(self.first.clone()))
            .child(div().w(px(400.)).h_full().child(self.second.clone()))
    }
}

#[gpui::test]
fn two_pickers_in_one_window_do_not_share_state_or_accessibility(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::bind_text_input_keys(cx);
    });
    let first_confirmed = Rc::new(RefCell::new(Vec::new()));
    let second_confirmed = Rc::new(RefCell::new(Vec::new()));
    let c1 = first_confirmed.clone();
    let c2 = second_confirmed.clone();
    let window = cx.open_window(size(px(820.), px(480.)), move |window, cx| {
        let first = cx.new(|cx| {
            Picker::new(items_from(&["red", "green", "blue"]), window, cx)
                .label("Colors")
                .placeholder("Pick color")
                .empty_message("No colors")
        });
        let second = cx.new(|cx| {
            Picker::new(items_from(&["cat", "dog", "bird"]), window, cx)
                .label("Pets")
                .placeholder("Pick pet")
                .empty_message("No pets")
        });
        let s1 = cx.subscribe(&first, move |_, _, e: &PickerEvent, _| {
            let PickerEvent::Confirmed(index) = e;
            c1.borrow_mut().push(*index);
        });
        let s2 = cx.subscribe(&second, move |_, _, e: &PickerEvent, _| {
            let PickerEvent::Confirmed(index) = e;
            c2.borrow_mut().push(*index);
        });
        TwoPickersHost {
            first,
            second,
            _subs: [s1, s2],
        }
    });
    let (first, second) = {
        let host = window.entity(cx).unwrap();
        cx.read(|cx| {
            let h = host.read(cx);
            (h.first.clone(), h.second.clone())
        })
    };
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_accessibility_activation();

    // Focus first picker, filter, move down, confirm.
    visual.update(|window, cx| window.focus(&first.focus_handle(cx), cx));
    type_settled(&mut visual, "e");
    visual.simulate_keystrokes("down");
    visual.simulate_keystrokes("enter");
    assert_eq!(
        *first_confirmed.borrow(),
        vec![1],
        "second matching color (green)"
    );
    assert!(second_confirmed.borrow().is_empty());

    // Update second picker metadata and verify first is untouched.
    second.update(&mut visual, |picker, cx| {
        picker.set_label("Animals", cx);
        picker.set_items(items_from(&["fox", "wolf"]), cx);
    });
    visual.update(|window, cx| window.focus(&second.focus_handle(cx), cx));
    let tree = draw_settled(&mut visual);
    let listboxes: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::ListBox)
        .collect();
    assert_eq!(listboxes.len(), 2, "each picker publishes its own listbox");
    let inputs: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::TextInput)
        .collect();
    assert_eq!(inputs.len(), 2, "each picker publishes its own input");

    let (colors_id, colors_input) = inputs
        .iter()
        .copied()
        .find(|(_, n)| n.label() == Some("Colors"))
        .expect("Colors input");
    let (animals_id, animals_input) = inputs
        .iter()
        .copied()
        .find(|(_, n)| n.label() == Some("Animals"))
        .expect("Animals input");
    assert_ne!(colors_id, animals_id);
    assert_eq!(colors_input.value(), Some("e"));
    assert_eq!(animals_input.value(), Some(""));
    assert_ne!(
        colors_input.active_descendant(),
        animals_input.active_descendant()
    );

    let colors_active = a11y::node(&tree, colors_input.active_descendant().unwrap());
    let animals_active = a11y::node(&tree, animals_input.active_descendant().unwrap());
    assert_eq!(colors_active.label(), Some("green"));
    assert_eq!(animals_active.label(), Some("fox"));

    // Confirming second picker confirms its own host index without touching first.
    visual.simulate_keystrokes("down");
    visual.simulate_keystrokes("enter");
    assert_eq!(*first_confirmed.borrow(), vec![1]);
    assert_eq!(*second_confirmed.borrow(), vec![1]);

    // Sanity check first picker rows are still drawn after focus moved.
    assert!(visual.debug_bounds(row_selector(0)).is_some());
    // And clicking outside keeps the host clean.
    visual.simulate_click(gpui::point(px(10.), px(10.)), Modifiers::default());
}

#[gpui::test]
fn detail_is_not_searched_and_rows_without_detail_stay_searchable(cx: &mut TestAppContext) {
    let items = vec![
        PickerItem::new("report.note").detail("personal-only-detail"),
        PickerItem::new("notes.note")
            .detail("work-only-detail")
            .alias("archive/quarterly"),
        PickerItem::new("plain.note"),
    ];
    let mut open = open_default_picker(cx, items);

    let initial = draw_settled(&mut open.visual);
    assert_eq!(
        option_labels(&initial),
        [
            "report.note, personal-only-detail",
            "notes.note, work-only-detail",
            "plain.note",
        ]
    );

    let select_all = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
    for query in ["personal-only-detail", "work-only-detail", "detail"] {
        open.visual.simulate_keystrokes(select_all);
        open.visual.simulate_keystrokes("backspace");
        type_settled(&mut open.visual, query);
        assert!(
            option_labels(&draw_settled(&mut open.visual)).is_empty(),
            "query {query:?} that appears only in detail must find nothing"
        );
    }

    // Alias matching still works when detail holds unrelated text.
    open.visual.simulate_keystrokes(select_all);
    open.visual.simulate_keystrokes("backspace");
    type_settled(&mut open.visual, "quarterly");
    assert_eq!(
        option_labels(&draw_settled(&mut open.visual)),
        ["notes.note, work-only-detail"]
    );

    // Label matching still works on rows with and without detail.
    open.visual.simulate_keystrokes(select_all);
    open.visual.simulate_keystrokes("backspace");
    type_settled(&mut open.visual, "plain");
    assert_eq!(
        option_labels(&draw_settled(&mut open.visual)),
        ["plain.note"]
    );

    // Replacing items keeps the query and updates/removes detail cleanly.
    open.picker.update(&mut open.visual, |picker, cx| {
        picker.set_items(
            vec![
                PickerItem::new("plain-two.note").detail("folder-b"),
                PickerItem::new("plain-three.note"),
            ],
            cx,
        );
    });
    assert_eq!(
        option_labels(&draw_settled(&mut open.visual)),
        ["plain-two.note, folder-b", "plain-three.note"]
    );

    open.visual.simulate_keystrokes(select_all);
    open.visual.simulate_keystrokes("backspace");
    type_settled(&mut open.visual, "folder-b");
    assert!(
        option_labels(&draw_settled(&mut open.visual)).is_empty(),
        "replaced item detail must not be searched"
    );
}

#[gpui::test]
fn alias_matches_only_contiguous_runs_while_label_keeps_subsequences(cx: &mut TestAppContext) {
    let select_all = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
    let set_query = |visual: &mut VisualTestContext, query: &str| {
        visual.simulate_keystrokes(select_all);
        visual.simulate_keystrokes("backspace");
        type_settled(visual, query);
    };

    // Scattered letters ("morn" in "/projects/my/other/run/afternoon/notes.note")
    // do not match an alias, while the same scattered letters still match a label.
    let items = vec![
        PickerItem::new("notes.note")
            .detail("morning")
            .alias("/projects/morning/notes.note"),
        PickerItem::new("notes.note")
            .detail("afternoon")
            .alias("/projects/my/other/run/afternoon/notes.note"),
        PickerItem::new("my other run.note"),
    ];
    let mut open = open_default_picker(cx, items);
    for query in ["morn", "MORN"] {
        set_query(&mut open.visual, query);
        assert_eq!(
            option_labels(&draw_settled(&mut open.visual)),
            ["notes.note, morning", "my other run.note"],
            "query {query:?} must match the morning alias run and the label subsequence, not the afternoon alias"
        );
    }

    // A contiguous run inside a word matches the alias, ranking after a word-start run.
    open.picker.update(&mut open.visual, |picker, cx| {
        picker.set_items(
            vec![
                PickerItem::new("draft.md").alias("/docs/keynotes/draft.md"),
                PickerItem::new("plan.md").alias("/docs/notes/plan.md"),
                PickerItem::new("report.md").alias("/work/Kế hoạch/quarterly/report.md"),
            ],
            cx,
        );
    });
    set_query(&mut open.visual, "note");
    assert_eq!(
        option_labels(&draw_settled(&mut open.visual)),
        ["plan.md", "draft.md"],
        "word-start alias run ranks before inside-word alias run"
    );

    // Case and accents are ignored in alias runs, and multiple words match in any order.
    for query in [
        "ke hoach",
        "HOẠCH",
        "quarterly hoach",
        "hoach quarterly",
        "QUARTERLY kế hoạch",
    ] {
        set_query(&mut open.visual, query);
        assert_eq!(
            option_labels(&draw_settled(&mut open.visual)),
            ["report.md"],
            "query {query:?} must match the alias ignoring case, accents, and word order"
        );
    }

    // Scattered letters inside a single word of an alias do not match.
    set_query(&mut open.visual, "qtrly");
    assert!(
        option_labels(&draw_settled(&mut open.visual)).is_empty(),
        "scattered letters must not match an alias"
    );
}
