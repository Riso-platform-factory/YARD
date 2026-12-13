#![cfg(feature = "dev")]

mod tour_cards_support;

use gpui::{App, accesskit::Role};
use std::{
    collections::{BTreeSet, HashSet},
    fs,
    path::PathBuf,
};
use tour_cards_support::{BootedTour, TourSpec, lock_tests, window_bars_support::bounds};
use yard_shell::Extension;

fn open(name: &'static str, prefix: &'static str, env: &'static str, case: &str) -> BootedTour {
    let extensions = yard::dev::extensions();
    let init = extensions.iter().find(|(key, _)| *key == name).unwrap().1;
    let mut tour =
        BootedTour::open_custom(&[(name, init)], Some((env, case)), &[], 16., 1600., 3000.);
    tour.redraw();
    bounds(&mut tour.visual(), prefix);
    tour
}

// Inspect the real render's global ids, before native AccessKit can discard
// duplicates. Headless TestPlatform cannot activate the native adapter.
fn assert_distinct(tour: &mut BootedTour, expected: usize) {
    tour.redraw();
    let statuses: Vec<_> = tour.visual().update(|window, _| {
        yard_ui::debug_text_a11y_nodes(window)
            .into_iter()
            .filter(|node| node.role == Role::Status)
            .collect()
    });
    assert_eq!(
        statuses.len(),
        expected,
        "all card status lines: {statuses:?}"
    );
    let mut ids = HashSet::new();
    for node in &statuses {
        assert!(
            ids.insert(node.id.clone()),
            "status {:?} repeats accessibility id {:?}: {statuses:?}",
            node.text,
            node.id,
        );
    }
}

macro_rules! case_test {
    ($test:ident, $name:literal, $prefix:literal, $env:literal, $case:literal, $count:literal) => {
        #[test]
        fn $test() {
            let _lock = lock_tests();
            let mut tour = open($name, $prefix, $env, $case);
            assert_distinct(&mut tour, $count);
        }
    };
}

case_test!(
    background_jobs_quit_status_ids,
    "background_jobs_tour",
    "background-jobs-tour-card",
    "BACKGROUND_JOBS_TOUR",
    "quit",
    2
);
case_test!(
    data_table_selection_status_ids,
    "data_table_tour",
    "data-table-tour-card",
    "DATA_TABLE_TOUR",
    "selection",
    2
);
case_test!(
    data_table_empty_status_ids,
    "data_table_tour",
    "data-table-tour-card",
    "DATA_TABLE_TOUR",
    "empty",
    2
);
case_test!(
    date_pickers_date_status_ids,
    "date_pickers_tour",
    "date-pickers-tour-card",
    "DATE_PICKERS_TOUR",
    "date",
    2
);
case_test!(
    rich_text_links_status_ids,
    "rich_text_tour",
    "rich-text-tour-card",
    "RICH_TEXT_TOUR",
    "links",
    2
);
case_test!(
    rich_text_truncate_status_ids,
    "rich_text_tour",
    "rich-text-tour-card",
    "RICH_TEXT_TOUR",
    "truncate",
    3
);
case_test!(
    tree_view_selection_status_ids,
    "tree_view_tour",
    "tree-view-tour-card",
    "TREE_VIEW_TOUR",
    "selection",
    3
);
case_test!(
    tree_view_empty_status_ids,
    "tree_view_tour",
    "tree-view-tour-card",
    "TREE_VIEW_TOUR",
    "empty",
    2
);
case_test!(
    virtual_list_scroll_area_status_ids,
    "virtual_list_tour",
    "virtual-list-tour-card",
    "VIRTUAL_LIST_TOUR",
    "scroll-area",
    3
);
case_test!(
    virtual_list_empty_status_ids,
    "virtual_list_tour",
    "virtual-list-tour-card",
    "VIRTUAL_LIST_TOUR",
    "empty",
    2
);

macro_rules! file_dialog_test {
    ($test:ident, $case:literal) => {
        #[test]
        fn $test() {
            let _lock = lock_tests();
            let mut tour = open(
                "file_dialog_tour",
                "file-dialog-tour-card",
                "FILE_DIALOG_TOUR",
                $case,
            );
            let card = bounds(&mut tour.visual(), "file-dialog-tour-card");
            tour.activate_nth_button_in(card, 0);
            assert!(tour.cx.did_prompt_for_paths());
            tour.cx.simulate_path_prompt_response(|options| {
                assert!(options.multiple);
                Some(vec![
                    PathBuf::from("/tmp/yard-status-id-first"),
                    PathBuf::from("/tmp/yard-status-id-second"),
                ])
            });
            tour.cx.run_until_parked();
            assert_distinct(&mut tour, 2);
        }
    };
}

file_dialog_test!(file_dialog_open_many_status_ids, "open-many");
file_dialog_test!(file_dialog_folders_status_ids, "folders");
file_dialog_test!(file_dialog_mixed_status_ids, "mixed");

struct ExternalOpenTempGuard {
    before: BTreeSet<PathBuf>,
}

impl ExternalOpenTempGuard {
    fn capture() -> Self {
        Self {
            before: Self::matching_dirs(),
        }
    }

    fn matching_dirs() -> BTreeSet<PathBuf> {
        let prefix = format!("yard-external-open-tour-{}-", std::process::id());
        fs::read_dir(std::env::temp_dir())
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(&prefix))
            })
            .collect()
    }
}

impl Drop for ExternalOpenTempGuard {
    fn drop(&mut self) {
        for dir in Self::matching_dirs().difference(&self.before) {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

fn external_init(cx: &mut App, extension: &Extension) {
    external_open_tour::init(cx, extension, yard::startup::application().url_scheme);
}

fn external() -> BootedTour {
    BootedTour::open(
        TourSpec::simple(
            "external_open_tour",
            "external-open-tour",
            "EXTERNAL_OPEN_TOUR",
            "1",
            &[("external_open_tour", external_init)],
        ),
        true,
        16.,
        1600.,
        3000.,
    )
}

#[test]
fn external_open_initial_status_ids() {
    let _lock = lock_tests();
    let _cleanup = ExternalOpenTempGuard::capture();
    let mut tour = external();
    assert_distinct(&mut tour, 3);
}

#[test]
fn external_open_results_status_ids() {
    let _lock = lock_tests();
    let _cleanup = ExternalOpenTempGuard::capture();
    let mut tour = external();
    let card = bounds(&mut tour.visual(), "external-open-tour-card");
    // Only use URL cases: the headless platform records these without launching apps.
    tour.activate_nth_button_in(card, 0);
    tour.activate_nth_button_in(card, 1);
    assert_distinct(&mut tour, 4);
}
