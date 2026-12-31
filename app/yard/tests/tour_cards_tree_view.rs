#![cfg(feature = "dev")]

mod tour_cards_support;

use std::{fs, path::Path, time::Duration};
use tour_cards_support::{
    BootedTour, RenderTrace, TourSpec, contains_rect, focused_border_quads_in, lock_tests,
    verify_tour_card_template_with_env,
    window_bars_support::{bounds, click},
};
use yard_test::{capture_logs, press_key};

const TOUR: TourSpec = TourSpec::simple(
    "tree_view_tour",
    "tree-view-tour",
    "TREE_VIEW_TOUR",
    "large",
    &[("tree_view_tour", tree_view_tour::init)],
)
.with_expected_titles(&["Tree view"]);

const EXPAND_ALL: &str = "tree-view-tour-expand-all";
const COLLAPSE_ALL: &str = "tree-view-tour-collapse-all";
const JUMP: &str = "tree-view-tour-jump-deep";
const GUIDES: &str = "tree-view-tour-indent-guides";
const RELOAD: &str = "tree-view-tour-reload";
const REMOVE: &str = "tree-view-tour-remove-active";
const EMPTY: &str = "tree-view-tour-empty";
const ONE: &str = "tree-view-tour-one";
const EDIT_CONTROLS: &[&str] = &[
    "tree-view-tour-add",
    "tree-view-tour-rename",
    "tree-view-tour-move-up",
    "tree-view-tour-remove",
    "tree-view-tour-five",
    "tree-view-tour-refresh",
];

fn open(case: Option<&str>) -> BootedTour {
    let mut tour = BootedTour::open_with_env(TOUR, case, 16., 1400., 1400.);
    tour.redraw();
    tour
}

fn advance(tour: &mut BootedTour, time: Duration) {
    tour.cx.executor().advance_clock(time);
    tour.visual().run_until_parked();
    tour.redraw();
}

fn has_text(tour: &mut BootedTour, expected: &str) -> bool {
    tour.shaped_lines().iter().any(|line| line == expected)
}

fn click_control(tour: &mut BootedTour, selector: &'static str) {
    click(&mut tour.visual(), selector);
    tour.redraw();
}

#[test]
fn tree_view_tour_uses_one_template_card_per_case_and_is_inert_when_unset() {
    let _lock = lock_tests();
    assert_eq!(
        yard::dev::extensions()
            .iter()
            .filter(|(name, _)| *name == "tree_view_tour")
            .count(),
        1,
        "the dev review registry must load the tour exactly once"
    );
    for (case, spec) in [
        (
            "large",
            TOUR.with_control_selectors(&[EXPAND_ALL, COLLAPSE_ALL, JUMP, GUIDES]),
        ),
        ("lazy", TOUR.single_control()),
        ("selection", TOUR.min_groups(3).without_buttons()),
        ("empty", TOUR.min_groups(2).single_control()),
        ("edit", TOUR.with_control_selectors(EDIT_CONTROLS)),
    ] {
        // The shared verifier also compares the disabled extension with a shell without the tour.
        verify_tour_card_template_with_env(spec, case);
        let trace = RenderTrace::default();
        let mut tour = open(Some(case));
        tour.redraw_capturing(&trace);
        assert_eq!(trace.snapshot().cards, 1, "{case}: one card");
    }
}

#[test]
fn unknown_tree_view_tour_case_warns_and_draws_nothing() {
    let _lock = lock_tests();
    let baseline = open(None).shaped_lines();
    // Repeat because warning capture and environment changes share the process.
    for _ in 0..20 {
        capture_logs(|trace| {
            let mut tour = open(Some("unknown-tree-view-case"));
            assert!(tour.visual().debug_bounds(TOUR.card_selector()).is_none());
            tour_cards_support::assert_refused_page(&mut tour, &baseline, "tree_view_tour", true);
            assert!(
                trace.warnings().iter().any(|line| {
                    line.contains("TREE_VIEW_TOUR") || line.contains("unknown-tree-view-case")
                }),
                "expected an unknown-case WARN: {:?}",
                trace.warnings()
            );
        });
    }
}

fn large_status(tour: &mut BootedTour) -> (usize, usize, usize, usize) {
    let lines = tour.shaped_lines();
    let status = lines
        .iter()
        .map(|line| line.to_lowercase())
        .find(|line| {
            ["visible", "depth", "built"]
                .iter()
                .all(|field| line.contains(field))
        })
        .unwrap_or_else(|| panic!("missing visible/depth/built status: {lines:?}"));
    let status = status.replace(',', "");
    let numbers: Vec<usize> = status
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|word| word.parse().ok())
        .collect();
    let [visible, depth, start, end] = numbers.as_slice() else {
        panic!("expected visible count, active depth and built range in {status:?}");
    };
    assert!(
        *start < *end && end - start < 100 && *end <= *visible,
        "{status:?}"
    );
    (*visible, *depth, *start, *end)
}

#[test]
fn large_tour_controls_report_the_live_visible_count_depth_and_built_range() {
    let _lock = lock_tests();
    let mut tour = open(Some("large"));
    for label in [
        "Expand all",
        "Collapse all",
        "Jump to deep node",
        "Indent guides",
    ] {
        assert!(has_text(&mut tour, label), "missing {label}");
    }
    let collapsed = large_status(&mut tour);
    assert!(collapsed.0 < 100_000);
    click_control(&mut tour, EXPAND_ALL);
    let expanded = large_status(&mut tour);
    assert_eq!(expanded.0, 100_000);
    click_control(&mut tour, JUMP);
    let jumped = large_status(&mut tour);
    assert_eq!(jumped.0, expanded.0);
    assert!(jumped.1 >= 3 && jumped.2 > expanded.3, "{jumped:?}");
    let wide_card = bounds(&mut tour.visual(), "tree-view-tour-card");
    tour.resize_and_draw(180., 1400.);
    press_key(&mut tour.visual(), "escape");
    tour.redraw();
    let narrow = large_status(&mut tour);
    assert!(narrow.1 >= 3);
    let mut visual = tour.visual();
    let card = bounds(&mut visual, "tree-view-tour-card");
    assert!(card.size.width < wide_card.size.width);
    let [(active_row, _)] = focused_border_quads_in(&mut visual, card)
        .try_into()
        .expect("the jumped-to row should display the keyboard focus ring");
    let active_index = (narrow.2..narrow.3)
        .find(|index| {
            // GPUI takes a static selector. Only the short built range is searched.
            let selector = format!("tree-view-tour-large/row/{index}").leak();
            visual
                .debug_bounds(selector)
                .is_some_and(|row| row.center().y == active_row.center().y)
        })
        .expect("active row is in the built range");
    let disclosure = bounds(
        &mut visual,
        format!("tree-view-tour-large/disclosure/{active_index}").leak(),
    );
    let label = bounds(
        &mut visual,
        format!("tree-view-tour-large/label/{active_index}").leak(),
    );
    assert!(
        contains_rect(card, disclosure),
        "{disclosure:?} outside {card:?}"
    );
    assert!(
        card.contains(&gpui::point(label.left(), label.center().y)),
        "{label:?} outside {card:?}"
    );
    assert!(
        label.size.width > gpui::Pixels::ZERO,
        "active label has no visible width"
    );
    tour.resize_and_draw(1400., 1400.);
    let wide_again = large_status(&mut tour);
    for _ in 0..2 {
        click_control(&mut tour, GUIDES);
        assert_eq!(large_status(&mut tour), wide_again);
    }
    click_control(&mut tour, COLLAPSE_ALL);
    let after = large_status(&mut tour);
    assert_eq!(after.0, collapsed.0);
    assert_eq!(after.1, 0);
}

#[test]
fn lazy_tour_handles_loading_empty_cancel_failure_retry_and_reload_in_memory() {
    let _lock = lock_tests();
    capture_logs(|trace| {
        let mut tour = open(Some("lazy"));
        for label in [
            "Projects",
            "Empty folder",
            "Slow folder",
            "Failing folder",
            "Reload",
        ] {
            assert!(has_text(&mut tour, label), "missing {label}");
        }
        // Close each folder before opening the next so the root row indices stay fixed.
        const PROJECTS: &str = "tree-view-tour-lazy/disclosure/0";
        const EMPTY_FOLDER: &str = "tree-view-tour-lazy/disclosure/1";
        const SLOW: &str = "tree-view-tour-lazy/disclosure/2";
        const FAILING: &str = "tree-view-tour-lazy/disclosure/3";
        const RETRY: &str = "tree-view-tour-lazy/error/4";
        let settle = Duration::from_secs(60);
        click_control(&mut tour, PROJECTS);
        assert!(has_text(&mut tour, "Loading…"));
        advance(&mut tour, settle);
        assert!(
            tour.visual()
                .debug_bounds("tree-view-tour-lazy/row/4")
                .is_some()
        );
        if !has_text(&mut tour, "Reload Projects") {
            let previous_clicks = trace
                .groups()
                .iter()
                .filter(|group| group.name == "button-click")
                .count();
            click_control(&mut tour, RELOAD);
            let clicks = trace
                .groups()
                .iter()
                .filter(|group| group.name == "button-click")
                .count();
            assert_eq!(
                clicks, previous_clicks,
                "Reload must be disabled until a folder is chosen"
            );
            assert!(!has_text(&mut tour, "Loading…"));
            click_control(&mut tour, "tree-view-tour-lazy/label/0");
        }
        assert!(has_text(&mut tour, "Reload Projects"));
        click_control(&mut tour, RELOAD);
        assert!(has_text(&mut tour, "Loading…"));
        advance(&mut tour, settle);
        click_control(&mut tour, PROJECTS);

        click_control(&mut tour, EMPTY_FOLDER);
        advance(&mut tour, settle);
        assert!(!has_text(&mut tour, "Loading…"));
        bounds(&mut tour.visual(), EMPTY_FOLDER);
        assert!(
            tour.visual()
                .debug_bounds("tree-view-tour-lazy/row/4")
                .is_none()
        );
        click_control(&mut tour, EMPTY_FOLDER);

        let loads_with = |message: &str| {
            trace
                .groups()
                .iter()
                .filter(|group| {
                    group.name == "tree-load-children"
                        && trace
                            .lines_in(group)
                            .iter()
                            .any(|line| line.message == message)
                })
                .count()
        };
        let loaded = loads_with("children loaded");
        let cancelled = loads_with("children load cancelled");
        click_control(&mut tour, SLOW);
        assert!(has_text(&mut tour, "Loading…"));
        click_control(&mut tour, SLOW);
        assert!(!has_text(&mut tour, "Loading…"));
        advance(&mut tour, settle);
        assert_eq!(loads_with("children load cancelled"), cancelled + 1);
        assert_eq!(loads_with("children loaded"), loaded);
        assert!(
            tour.visual()
                .debug_bounds("tree-view-tour-lazy/row/4")
                .is_none()
        );
        click_control(&mut tour, SLOW);
        assert!(has_text(&mut tour, "Loading…"));
        click_control(&mut tour, SLOW);

        let failed = loads_with("children load failed");
        click_control(&mut tour, FAILING);
        advance(&mut tour, settle);
        assert_eq!(loads_with("children load failed"), failed + 1);
        assert!(has_text(&mut tour, "Retry"));
        click_control(&mut tour, RETRY);
        advance(&mut tour, settle);
        assert!(!has_text(&mut tour, "Retry"));
        assert_eq!(loads_with("children loaded"), loaded + 1);
        bounds(&mut tour.visual(), "tree-view-tour-lazy/row/4");
        assert!(tour.visual().debug_bounds(RETRY).is_none());

        for group in trace
            .groups()
            .iter()
            .filter(|group| group.name == "tree-load-children")
        {
            let logs = format!("{:?} {:?}", group.fields, trace.lines_in(group));
            for label in ["Projects", "Empty folder", "Slow folder", "Failing folder"] {
                assert!(!logs.contains(label), "load logs exposed a label: {logs}");
            }
        }
    });
}

fn selection_status(tour: &mut BootedTour, mode: &str) -> String {
    let lines = tour.shaped_lines();
    lines
        .iter()
        .find(|line| {
            let lower = line.to_lowercase();
            line.starts_with(mode)
                && ["selected", "active", "event"]
                    .iter()
                    .all(|word| lower.contains(word))
        })
        .unwrap_or_else(|| panic!("missing {mode} selection status: {lines:?}"))
        .clone()
}

fn active_field(status: &str) -> &str {
    status
        .split("active: ")
        .nth(1)
        .and_then(|suffix| suffix.split_once("event: "))
        .map(|(active, _)| active.trim())
        .expect("selection status has active and event fields")
}

fn selected_field(status: &str) -> &str {
    status
        .split_once("selected: ")
        .and_then(|(_, tail)| tail.split_once("active: "))
        .map(|(selection, _)| selection.trim().trim_end_matches('·').trim())
        .expect("status has selected and active fields")
}

#[test]
fn selection_tour_updates_selected_active_and_last_event_for_each_mode() {
    let _lock = lock_tests();
    let mut tour = open(Some("selection"));
    for (mode, row, can_select) in [
        ("Single", "tree-view-tour-single/label/0", true),
        ("Multiple", "tree-view-tour-multiple/label/0", true),
        ("None", "tree-view-tour-none/label/0", false),
    ] {
        assert!(has_text(&mut tour, mode));
        click_control(&mut tour, row);
        let before = selection_status(&mut tour, mode);
        let before_selection = selected_field(&before);
        assert_eq!(
            before_selection.contains("Projects"),
            can_select,
            "{before}"
        );
        press_key(&mut tour.visual(), "down");
        let moved = selection_status(&mut tour, mode);
        assert_ne!(active_field(&moved), active_field(&before));
        assert_eq!(selected_field(&moved), before_selection);
        press_key(&mut tour.visual(), "space");
        let selected = selection_status(&mut tour, mode);
        let names = selected_field(&selected);
        assert_eq!(names.contains("Archive"), can_select, "{selected}");
        assert_eq!(names.contains("Projects"), mode == "Multiple", "{selected}");
        if mode == "Single" {
            assert_ne!(
                names, before_selection,
                "same-size replacement must update the selected names"
            );
        }
        press_key(&mut tour.visual(), "enter");
        let activated = selection_status(&mut tour, mode);
        assert!(activated.to_lowercase().contains("activat"), "{activated}");
        assert_ne!(activated, selected);
        assert_eq!(active_field(&activated), active_field(&selected));
    }
}

#[test]
fn multiple_selection_status_is_stable_and_bounded() {
    let _lock = lock_tests();
    let mut tour = open(Some("selection"));
    click_control(&mut tour, "tree-view-tour-multiple/label/0");
    press_key(&mut tour.visual(), "down");
    press_key(&mut tour.visual(), "space");
    let first = selection_status(&mut tour, "Multiple");
    click_control(&mut tour, "tree-view-tour-multiple/label/1");
    press_key(&mut tour.visual(), "up");
    press_key(&mut tour.visual(), "space");
    let reversed = selection_status(&mut tour, "Multiple");
    let selection = selected_field(&first);
    assert!(
        selection.contains("Projects") && selection.contains("Archive"),
        "{first}"
    );
    assert_eq!(selected_field(&reversed), selection);

    press_key(&mut tour.visual(), "shift-8->*");
    press_key(
        &mut tour.visual(),
        if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        },
    );
    let all = selection_status(&mut tour, "Multiple");
    let fixture_names = [
        "Projects",
        "Archive",
        "Library",
        "Notes",
        "Alpha",
        "Alpine",
        "Design",
        "Artwork",
        "Budget",
        "Draft",
        "Reference",
        "Templates",
    ];
    let named = fixture_names
        .iter()
        .filter(|name| selected_field(&all).contains(**name))
        .count();
    assert!(
        (1..fixture_names.len()).contains(&named),
        "expected a bounded list of names: {all}"
    );
}

#[test]
fn edit_menu_acts_on_the_selected_projects() {
    let _lock = lock_tests();
    let mut tour = open(Some("edit"));
    advance(&mut tour, Duration::from_secs(1));
    click_control(&mut tour, "tree-view-tour-edit/label/2");
    press_key(&mut tour.visual(), "shift-down");
    press_key(&mut tour.visual(), "shift-f10");
    tour.redraw();
    let (_, _, items) = tour
        .visual()
        .update(|window, cx| yard_ui::Menu::a11y_nodes(window, cx))
        .expect("project row menu");
    assert_eq!(
        items
            .iter()
            .filter_map(|(_, node)| node.label())
            .collect::<Vec<_>>(),
        ["Rename", "Move up", "Remove"]
    );
    click_control(&mut tour, "menu-row-0");
    for label in ["Renamed project 14", "Renamed project 15"] {
        assert!(has_text(&mut tour, label));
    }
    press_key(&mut tour.visual(), "shift-f10");
    tour.redraw();
    click_control(&mut tour, "menu-row-1");
    assert!(has_text(&mut tour, "Move up · Applied · 5 visible rows"));
    press_key(&mut tour.visual(), "shift-f10");
    tour.redraw();
    click_control(&mut tour, "menu-row-2");
    assert!(has_text(&mut tour, "Remove · Applied · 3 visible rows"));
    assert!(has_text(&mut tour, "Design"));
    assert!(has_text(&mut tour, "Shared"));
}

#[test]
fn empty_tour_removes_the_only_row_and_returns_focus_to_the_tree() {
    let _lock = lock_tests();
    let mut tour = open(Some("empty"));
    let mut visual = tour.visual();
    bounds(&mut visual, EMPTY);
    bounds(&mut visual, ONE);
    bounds(&mut visual, REMOVE);
    assert!(has_text(&mut tour, "Remove active"));
    assert!(has_text(&mut tour, "No items"));
    click_control(&mut tour, "tree-view-tour-one/label/0");
    let focused = visual
        .update(|window, cx| window.focused(cx))
        .expect("tree focus");
    click_control(&mut tour, REMOVE);
    assert!(visual.debug_bounds("tree-view-tour-one/row/0").is_none());
    assert!(has_text(&mut tour, "No items"));
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(focused)
    );
}

// The headless shell is free to do its own I/O. Audit the extension source for direct
// filesystem and process access so a passing UI test cannot hide a direct read.
#[test]
fn tree_view_tour_has_no_direct_disk_or_process_access() {
    fn audit(dir: &Path) -> usize {
        let mut sources = 0;
        for entry in fs::read_dir(dir).expect("tour source directory") {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources += audit(&path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                sources += 1;
                let source = fs::read_to_string(&path).unwrap();
                let compact: String = source.chars().filter(|c| !c.is_whitespace()).collect();
                for api in [
                    "std::fs",
                    "std::{fs",
                    "fs::",
                    "File::",
                    "OpenOptions::",
                    "read_dir(",
                    ".exists(",
                    ".is_file(",
                    ".is_dir(",
                    ".metadata(",
                    ".canonicalize(",
                    "Command::",
                    "include_bytes!",
                    "include_str!",
                    "yard_fs::",
                ] {
                    assert!(!compact.contains(api), "{} uses {api}", path.display());
                }
            }
        }
        sources
    }
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/tree_view_tour/src");
    assert!(audit(&source) > 0);
}
