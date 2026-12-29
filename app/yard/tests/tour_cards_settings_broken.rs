#![cfg(feature = "dev")]

mod tour_cards_support;

use gpui::px;
use tour_cards_support::{
    BootedTour, RenderTrace, TourSpec, approx, lock_tests, window_bars_support::click,
};

const SETTINGS_TOUR: TourSpec = TourSpec::simple(
    "settings_tour",
    "settings-tour",
    "SETTINGS_TOUR",
    "broken",
    &[("settings_tour", settings_tour::init)],
)
.min_groups(2)
.single_control()
.with_expected_titles(&["Settings"]);

#[test]
fn settings_tour_broken_case_has_fixture_group_and_breaks_settings_json() {
    let _lock = lock_tests();

    let trace = RenderTrace::default();
    let mut tour = BootedTour::open_with_env(SETTINGS_TOUR, Some("broken"), 16., 1400., 1600.);
    let lines = tour.redraw_capturing(&trace);
    let mut visual = tour.visual();
    let group_1 = visual.debug_bounds("settings-tour-group-1").expect(
        "settings_tour: `broken` case must place its fixture button in `settings-tour-group-1`",
    );
    assert!(
        visual
            .debug_bounds("settings-tour-group-1-heading")
            .is_some(),
        "settings_tour: fixture group must expose `settings-tour-group-1-heading`",
    );
    let break_button = visual
        .debug_bounds("settings-tour-break")
        .expect("settings_tour: `broken` case must render `settings-tour-break` button");
    assert!(
        group_1.contains(&break_button.center()),
        "settings_tour: `settings-tour-break` must sit inside the fixture group (`settings-tour-group-1`)"
    );
    drop(visual);

    let break_idx = lines
        .iter()
        .position(|(text, _)| text == "Break settings.json")
        .expect("settings_tour: expected `Break settings.json` button text");
    assert!(
        lines[..break_idx]
            .iter()
            .any(|(text, sz)| approx(*sz, px(12.)) && text != "Values"),
        "settings_tour: `Break settings.json` must sit under its own 12 px fixture heading; got {lines:?}"
    );

    let settings_path = tour.app.paths().settings_file();
    click(&mut tour.visual(), "settings-tour-break");
    tour.redraw();
    let bytes = std::fs::read(&settings_path)
        .expect("pressing Break settings.json must write settings.json");
    assert!(
        serde_json::from_slice::<serde_json::Value>(&bytes).is_err(),
        "pressing Break settings.json must leave settings.json unparseable"
    );
}
