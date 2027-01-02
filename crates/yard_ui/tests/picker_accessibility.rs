#[path = "support/picker.rs"]
mod support;

use gpui::{Role, ScrollDelta, ScrollEvent, TestAppContext, TouchPhase, point, px, size};
use support::{
    a11y, draw_settled, open_default_picker, open_picker, option_labels, row_selector,
    selected_option, single_input, status_announcements, type_settled,
};
use yard_ui::PickerItem;

fn numbered_items(count: usize) -> Vec<PickerItem> {
    (0..count)
        .map(|i| PickerItem::new(format!("Option {i:02}")))
        .collect()
}

#[gpui::test]
fn active_descendant_tracks_selection_filter_zero_results_and_announces_empty_once(
    cx: &mut TestAppContext,
) {
    let mut open = open_default_picker(cx, numbered_items(4));
    let initial = draw_settled(&mut open.visual);
    let (input_id, input) = single_input(&initial);
    assert_eq!(initial.focus, input_id);
    assert!(input.active_descendant().is_some());
    assert_eq!(selected_option(&initial), Some((0, "Option 00".into())));
    assert_eq!(option_labels(&initial).len(), 4);

    open.visual.simulate_keystrokes("down");
    let moved = draw_settled(&mut open.visual);
    assert_eq!(selected_option(&moved), Some((1, "Option 01".into())));

    type_settled(&mut open.visual, "03");
    let filtered = draw_settled(&mut open.visual);
    assert_eq!(option_labels(&filtered), ["Option 03"]);
    assert_eq!(selected_option(&filtered), Some((0, "Option 03".into())));

    type_settled(&mut open.visual, "zzz");
    let empty = draw_settled(&mut open.visual);
    assert!(option_labels(&empty).is_empty());
    assert!(
        single_input(&empty).1.active_descendant().is_none(),
        "empty results must clear active_descendant"
    );
    let before = status_announcements(&filtered);
    let after = status_announcements(&empty);
    let added: Vec<_> = after.iter().filter(|a| !before.contains(a)).collect();
    assert_eq!(added.len(), 1, "announce empty message once: {added:?}");
    let (status_id, label, value) = added[0];
    assert!(
        label.as_deref() == Some("No matches") || value.as_deref() == Some("No matches"),
        "empty status must announce the empty message: {added:?}"
    );
    assert!(
        a11y::descendants(&empty, single_input(&empty).0)
            .iter()
            .any(|(id, _)| id == status_id),
        "status node belongs to the query input"
    );

    // Unchanged redraws do not change status identity or payload.
    for _ in 0..2 {
        open.visual.update(|window, _| window.refresh());
        let redrawn = draw_settled(&mut open.visual);
        assert_eq!(status_announcements(&redrawn), after);
    }

    // Changing the language updates the announced empty message while keeping the query.
    open.picker.update(&mut open.visual, |picker, cx| {
        picker.set_empty_message("Không khớp", cx);
    });
    let translated = draw_settled(&mut open.visual);
    let translated_announcements = status_announcements(&translated);
    assert!(
        translated_announcements.iter().any(|(_, label, value)| {
            label.as_deref() == Some("Không khớp") || value.as_deref() == Some("Không khớp")
        }),
        "updated empty message must be announced: {translated_announcements:?}"
    );
}

#[gpui::test]
fn virtualized_rows_publish_full_count_and_offscreen_active_descendant(cx: &mut TestAppContext) {
    let count = 30usize;
    let mut open = open_picker(cx, numbered_items(count), size(px(520.), px(280.)), |p| {
        p.label("Options").empty_message("None")
    });
    let initial = draw_settled(&mut open.visual);
    let expected: Vec<String> = (0..count).map(|i| format!("Option {i:02}")).collect();
    assert_eq!(option_labels(&initial), expected);
    assert_eq!(selected_option(&initial), Some((0, "Option 00".into())));
    assert!(
        open.visual.debug_bounds(row_selector(count - 1)).is_none(),
        "results must exceed the visible viewport"
    );

    let first_row = open
        .visual
        .debug_bounds(row_selector(0))
        .expect("first row initially drawn");
    open.visual.simulate_event(ScrollEvent {
        position: first_row.center(),
        delta: ScrollDelta::Pixels(point(px(0.), -first_row.size.height * 10.)),
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    });
    let scrolled = draw_settled(&mut open.visual);
    assert!(
        open.visual.debug_bounds(row_selector(0)).is_none(),
        "selected row 0 should be scrolled off screen"
    );
    assert_eq!(option_labels(&scrolled), expected);
    assert_eq!(selected_option(&scrolled), Some((0, "Option 00".into())));

    // Exactly one option is marked selected across the whole listbox.
    let selected_count = scrolled
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::ListBoxOption && n.is_selected() == Some(true))
        .count();
    assert_eq!(selected_count, 1);

    // Filtering resets scroll back to row 0.
    type_settled(&mut open.visual, "29");
    let filtered = draw_settled(&mut open.visual);
    assert_eq!(option_labels(&filtered), ["Option 29"]);
    assert!(open.visual.debug_bounds(row_selector(0)).is_some());
}

#[gpui::test]
fn detail_sets_accessible_name_on_rendered_and_virtualized_options(cx: &mut TestAppContext) {
    let items = vec![
        PickerItem::new("report.note").detail("personal"),
        PickerItem::new("report.note").detail("work"),
        PickerItem::new("unique.note"),
    ];
    let mut open = open_default_picker(cx, items);
    let initial = draw_settled(&mut open.visual);
    assert_eq!(
        option_labels(&initial),
        ["report.note, personal", "report.note, work", "unique.note"]
    );
    assert_eq!(
        selected_option(&initial),
        Some((0, "report.note, personal".into()))
    );

    open.visual.simulate_keystrokes("down");
    let second = draw_settled(&mut open.visual);
    assert_eq!(
        selected_option(&second),
        Some((1, "report.note, work".into()))
    );

    open.visual.simulate_keystrokes("down");
    let third = draw_settled(&mut open.visual);
    assert_eq!(selected_option(&third), Some((2, "unique.note".into())));

    // Virtualized options that are not currently drawn must publish the same
    // "label, detail" accessible name in the listbox referenced by the input.
    let count = 30usize;
    let virtual_items: Vec<PickerItem> = (0..count)
        .map(|i| {
            let item = PickerItem::new(format!("Doc {i:02}"));
            if i == 2 {
                item
            } else {
                item.detail(format!("folder-{i:02}"))
            }
        })
        .collect();
    let expected: Vec<String> = (0..count)
        .map(|i| {
            if i == 2 {
                format!("Doc {i:02}")
            } else {
                format!("Doc {i:02}, folder-{i:02}")
            }
        })
        .collect();

    let mut vopen = open_picker(cx, virtual_items, size(px(520.), px(280.)), |p| {
        p.label("Documents").empty_message("None")
    });
    let vinitial = draw_settled(&mut vopen.visual);
    assert_eq!(option_labels(&vinitial), expected);
    assert_eq!(
        selected_option(&vinitial),
        Some((0, "Doc 00, folder-00".into()))
    );
    assert!(
        vopen.visual.debug_bounds(row_selector(count - 1)).is_none(),
        "results must exceed the visible viewport"
    );

    let first_row = vopen
        .visual
        .debug_bounds(row_selector(0))
        .expect("first row initially drawn");
    vopen.visual.simulate_event(ScrollEvent {
        position: first_row.center(),
        delta: ScrollDelta::Pixels(point(px(0.), -first_row.size.height * 10.)),
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    });
    let scrolled = draw_settled(&mut vopen.visual);
    assert!(
        vopen.visual.debug_bounds(row_selector(0)).is_none(),
        "selected row 0 should be scrolled off screen"
    );
    assert_eq!(option_labels(&scrolled), expected);
    assert_eq!(
        selected_option(&scrolled),
        Some((0, "Doc 00, folder-00".into()))
    );
}
