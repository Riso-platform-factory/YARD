#![cfg(feature = "dev")]

mod tour_cards_support;

use gpui::{ClipboardItem, Keystroke, VisualTestContext};
use tour_cards_support::{
    BootedTour, TourSpec, contains_rect, lock_tests, verify_tour_card_template_with_env,
    window_bars_support::{bounds, click},
};
use yard_test::{capture_logs, capture_trace, press_key};

const TOUR: TourSpec = TourSpec::simple(
    "data_table_tour",
    "data-table-tour",
    "DATA_TABLE_TOUR",
    "wide",
    &[("data_table_tour", data_table_tour::init)],
)
.with_expected_titles(&["Data table"])
.without_buttons();

const COPY: &str = if cfg!(target_os = "macos") {
    "cmd-c"
} else {
    "ctrl-c"
};
const SELECT_ALL: &str = if cfg!(target_os = "macos") {
    "cmd-a"
} else {
    "ctrl-a"
};

fn open(case: Option<&str>) -> BootedTour {
    let mut tour = BootedTour::open_with_env(TOUR, case, 16., 1400., 1100.);
    tour.redraw();
    tour
}

fn clipboard(visual: &VisualTestContext) -> String {
    visual
        .read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .expect("expected text in the test clipboard")
}

fn seed_clipboard(visual: &mut VisualTestContext) {
    visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("untouched".into())));
}

#[test]
fn data_table_tour_follows_the_shared_card_template_in_every_case() {
    let _lock = lock_tests();
    for (case, groups) in [("wide", 1), ("selection", 2), ("copy", 1), ("empty", 2)] {
        verify_tour_card_template_with_env(TOUR.min_groups(groups), case);
        let tour = open(Some(case));
        let mut visual = tour.visual();
        for index in 0..groups {
            let group = bounds(&mut visual, TOUR.group_selector(index));
            let status = bounds(&mut visual, TOUR.status_selector(index));
            assert!(
                contains_rect(group, status),
                "{case}: group {index} must contain its status"
            );
        }
    }
}

#[test]
fn wide_tour_reaches_the_last_of_100000_rows_and_virtualizes_its_body() {
    let _lock = lock_tests();
    capture_trace(|trace| {
        let mut tour = open(Some("wide"));
        let mut visual = tour.visual();
        let body = bounds(&mut visual, "data-table-wide/body");
        let header = bounds(&mut visual, "data-table-wide/header");
        assert!(
            header.size.width > body.size.width,
            "the schema should overflow horizontally"
        );
        let first = bounds(&mut visual, "data-table-wide/header/name");
        click(&mut visual, "data-table-wide/cell/0/name");
        press_key(&mut visual, "ctrl-end");
        tour.redraw();
        let last = bounds(&mut visual, "data-table-wide/row/99999");
        assert!(visual.debug_bounds("data-table-wide/row/100000").is_none());
        assert!(visual.debug_bounds("data-table-wide/row/0").is_none());
        assert_eq!(
            bounds(&mut visual, "data-table-wide/header").top(),
            header.top()
        );
        assert!(bounds(&mut visual, "data-table-wide/header/name").left() < first.left());

        let built_counts: Vec<_> = trace
            .lines()
            .iter()
            .filter(|line| line.message == "building table rows")
            .map(|line| line.fields["count"].parse::<usize>().unwrap())
            .collect();
        assert!(!built_counts.is_empty(), "expected row build diagnostics");
        let visible = (f32::from(body.size.height) / f32::from(last.size.height)).ceil() as usize;
        assert!(
            built_counts.iter().all(|&count| count <= 3 * visible + 1),
            "{built_counts:?}"
        );
    });
}

#[test]
fn selection_tour_distinguishes_equal_records_and_exercises_both_modes() {
    let _lock = lock_tests();
    let mut tour = open(Some("selection"));
    let mut visual = tour.visual();
    click(&mut visual, "data-table-single/cell/0/name");
    press_key(&mut visual, "shift-down");
    press_key(&mut visual, COPY);
    let single = clipboard(&visual);
    assert!(
        !single.contains('\n'),
        "Single selected more than one row: {single:?}"
    );

    click(&mut visual, "data-table-multiple/cell/0/name");
    press_key(&mut visual, "shift-down");
    press_key(&mut visual, COPY);
    let multiple = clipboard(&visual);
    let (first, second) = multiple.split_once('\n').expect("Multiple copied two rows");
    assert_eq!(
        first, second,
        "the first two rows must have equal values under different IDs"
    );

    let fields: Vec<_> = first.split('\t').collect();
    assert!(
        fields.len() >= 3,
        "expected name, count and status: {fields:?}"
    );
    assert!(fields[1].parse::<i64>().is_ok(), "Count should be numeric");
    assert!(
        !fields[2].is_empty(),
        "Status should have a formatted value"
    );
    bounds(&mut visual, "data-table-multiple/header/count");
    bounds(&mut visual, "data-table-multiple/header/status");

    // Move the active cell without selecting the new row. Its name differs
    // from the equal-valued first two rows, while the selection count stays two.
    press_key(&mut visual, "down");
    let lines = tour.shaped_lines();
    for (count, active_name) in [(1, "record 1"), (2, "record 2")] {
        assert!(
            lines.iter().any(|line| {
                let line = line.to_lowercase();
                line.contains(&format!("{count} selected"))
                    && line
                        .split_once("active row")
                        .is_some_and(|(_, active)| active.contains(active_name))
            }),
            "expected {count} selected and {active_name} as the active row in a group status: {lines:?}"
        );
    }
}

#[test]
fn selection_tour_opens_the_active_row_with_enter_and_reports_it_in_status() {
    let _lock = lock_tests();
    let mut tour = open(Some("selection"));
    let mut visual = tour.visual();
    click(&mut visual, "data-table-single/cell/0/name");
    press_key(&mut visual, "enter");
    let lines = tour.shaped_lines();
    assert!(
        lines
            .iter()
            .any(|line| line.contains("Opened") && line.contains("Record 1")),
        "expected group status to contain Opened and the opened row name: {lines:?}"
    );
}

fn focus_copy_table(tour: &mut BootedTour) {
    let mut visual = tour.visual();
    let table_focused = |visual: &mut VisualTestContext| {
        visual.update(|window, _| {
            window.context_stack().iter().any(|context| {
                context
                    .primary()
                    .is_some_and(|entry| entry.key == "YardDataTable")
            })
        })
    };
    let mut seen = Vec::new();
    const MAX_TABS: usize = 20;
    for step in 0..MAX_TABS {
        if table_focused(&mut visual) {
            return;
        }
        if let Some(handle) = visual.update(|window, cx| window.focused(cx)) {
            assert!(
                !seen.contains(&handle),
                "Tab wrapped after {step} presses without reaching the copy table (`YardDataTable`)"
            );
            seen.push(handle);
        }
        press_key(&mut visual, "tab");
        tour.redraw();
    }
    assert!(
        table_focused(&mut visual),
        "Tab did not reach the copy table (`YardDataTable`) within {MAX_TABS} presses"
    );
}

#[test]
fn copy_tour_has_special_values_and_copies_the_same_tsv_through_both_routes() {
    let _lock = lock_tests();
    let mut tour = open(Some("copy"));
    focus_copy_table(&mut tour);
    let mut visual = tour.visual();
    seed_clipboard(&mut visual);
    // On the header, opening Copy leaves the initial selection empty.
    press_key(&mut visual, "up");
    press_key(&mut visual, "shift-f10");
    tour.redraw();
    let (_, _, items) = visual
        .update(|window, cx| yard_ui::Menu::a11y_nodes(window, cx))
        .expect("Shift-F10 on the focused copy table should open its context menu");
    assert!(
        items[0].1.is_disabled(),
        "the tour should start without a selection"
    );
    press_key(&mut visual, "escape");
    press_key(&mut visual, COPY);
    assert_eq!(clipboard(&visual), "untouched");

    tour.redraw();
    click(&mut visual, "data-table-copy/cell/0/name");
    press_key(&mut visual, SELECT_ALL);
    press_key(&mut visual, COPY);
    let text = clipboard(&visual);
    // Separators outside quoted fields cannot stand in for tabs or line breaks in fixture values.
    let fields = decoded_tsv_fields(&text);
    assert!(fields.iter().any(|field| field.contains('\t')), "{text:?}");
    assert!(
        fields.iter().any(|field| field.contains(['\r', '\n'])),
        "{text:?}"
    );
    assert!(fields.iter().any(|field| field.contains('"')), "{text:?}");
    assert!(fields.iter().any(|field| !field.is_ascii()), "{text:?}");

    seed_clipboard(&mut visual);
    press_key(&mut visual, "shift-f10");
    let os = visual.read(|cx| cx.platform_info().os);
    let hint = Keystroke::parse_with_os(COPY, os)
        .unwrap()
        .display(os)
        .to_string();
    let lines = tour.shaped_lines();
    assert!(
        lines.contains(&hint),
        "expected visible Copy key hint {hint:?}: {lines:?}"
    );
    click(&mut visual, "menu-row-0");
    assert_eq!(clipboard(&visual), text);

    press_key(&mut visual, "shift-f10");
    tour.redraw();
    let (_, _, items) = visual
        .update(|window, cx| yard_ui::Menu::a11y_nodes(window, cx))
        .expect("the copy table has a row menu");
    assert_eq!(items[1].1.label(), Some("Count selected"));
    click(&mut visual, "menu-row-1");
    assert!(
        tour.shaped_lines()
            .iter()
            .any(|line| line.contains("Last count 24"))
    );
    assert_eq!(clipboard(&visual), text);
}

#[test]
fn copy_tour_copies_a_selected_row_scrolled_out_of_view() {
    let _lock = lock_tests();
    let mut tour = open(Some("copy"));
    let mut visual = tour.visual();
    click(&mut visual, "data-table-copy/cell/0/name");
    press_key(&mut visual, COPY);
    let expected = clipboard(&visual);

    // Scroll without moving the active cell, which is the target of Shift-F10.
    let body = bounds(&mut visual, "data-table-copy/body");
    visual.simulate_event(gpui::ScrollEvent {
        position: body.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), -body.size.height * 4.)),
        ..Default::default()
    });
    tour.redraw();
    assert!(
        visual
            .debug_bounds("data-table-copy/row/0")
            .is_none_or(|row| row.bottom() <= body.top()),
        "the first record should be off-screen at the bottom of the table"
    );
    seed_clipboard(&mut visual);
    press_key(&mut visual, COPY);
    assert_eq!(clipboard(&visual), expected);

    seed_clipboard(&mut visual);
    press_key(&mut visual, "shift-f10");
    tour.redraw();
    click(&mut visual, "menu-row-0");
    assert_eq!(clipboard(&visual), expected);
}

fn decoded_tsv_fields(text: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if quoted && chars.next_if_eq(&'"').is_some() => field.push('"'),
            '"' => quoted = !quoted,
            '\t' | '\n' if !quoted => fields.push(std::mem::take(&mut field)),
            _ => field.push(ch),
        }
    }
    assert!(!quoted, "unterminated quoted field: {text:?}");
    fields.push(field);
    fields
}

#[test]
fn empty_tour_has_an_empty_table_and_can_replace_the_single_active_row() {
    let _lock = lock_tests();
    let mut tour = open(Some("empty"));
    let mut visual = tour.visual();
    bounds(&mut visual, "data-table-empty/empty");
    assert!(visual.debug_bounds("data-table-empty/row/0").is_none());
    bounds(&mut visual, "data-table-one/row/0");
    assert!(visual.debug_bounds("data-table-one/row/1").is_none());
    assert!(visual.debug_bounds("data-table-one/divider/name").is_none());

    let cell = "data-table-one/cell/0/name";
    click(&mut visual, cell);
    press_key(&mut visual, COPY);
    let before = clipboard(&visual);
    capture_trace(|trace| {
        click(&mut visual, "data-table-one/header/name");
        assert!(
            trace.group("table-sort").is_none(),
            "name must not be sortable"
        );
        tour.redraw();
        click(&mut visual, cell);
        click(&mut visual, "data-table-replace-row");
        tour.redraw();
        assert!(
            trace.groups().iter().any(|group| {
                group.name == "table-set-rows"
                    && group.fields.get("rows").is_some_and(|rows| rows == "1")
            }),
            "replacement should apply a one-row snapshot"
        );
    });

    assert!(visual.debug_bounds("data-table-one/row/1").is_none());
    click(&mut visual, cell);
    press_key(&mut visual, COPY);
    assert_ne!(
        clipboard(&visual),
        before,
        "replace should change the active row's values"
    );
}

#[test]
fn unknown_data_table_tour_case_warns_and_draws_nothing() {
    let _lock = lock_tests();
    let baseline_text = open(None).shaped_lines();
    capture_logs(|trace| {
        let mut unknown = open(Some("unknown-data-table-case"));
        assert!(
            unknown
                .visual()
                .debug_bounds(TOUR.card_selector())
                .is_none()
        );
        tour_cards_support::assert_refused_page(
            &mut unknown,
            &baseline_text,
            "data_table_tour",
            true,
        );
        let warnings = trace.warnings();
        assert!(
            warnings
                .iter()
                .any(|message| message.contains("DATA_TABLE_TOUR")
                    || message.contains("unknown-data-table-case")),
            "expected an unknown case warning: {warnings:?}"
        );
    });
}

#[test]
fn wide_tour_has_insert_row_at_top_button_and_status_line() {
    let _lock = lock_tests();
    let tour = open(Some("wide"));
    let mut visual = tour.visual();
    bounds(&mut visual, "data-table-tour-insert-top");
    bounds(&mut visual, TOUR.status_selector(0));
}
