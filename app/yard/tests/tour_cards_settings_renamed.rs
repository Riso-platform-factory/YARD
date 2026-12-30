#![cfg(feature = "dev")]

mod tour_cards_support;

use gpui::{TestAppContext, TestDispatcher};
use serde_json::json;
use std::{sync::Arc, time::Duration};
use tour_cards_support::{
    BootedTour, EnvGuard, instrument_initializer, lock_tests, no_menus, open_tour_page,
    window_bars_support::{TextRecorder, click, resize},
};
use yard_test::TestApp;

#[test]
fn settings_tour_reads_former_field_name_and_renames_it_on_change() {
    let _lock = lock_tests();
    let _env = EnvGuard::set(Some(("SETTINGS_TOUR", "write")));
    let text = Arc::new(TextRecorder::default());
    let mut cx = TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text.clone());
    let app = TestApp::builder()
        .application(yard::startup::application())
        .menus(no_menus)
        .settings(json!({
            "settings_tour": {
                "text_size": 20,
                "greeting": "hi"
            }
        }))
        .extension(
            "settings_tour",
            instrument_initializer("settings_tour", settings_tour::init),
        )
        .boot(&mut cx);
    let settings_path = app.paths().settings_file();
    let original = std::fs::read(&settings_path).expect("read initial settings.json");
    open_tour_page(&app, &mut cx, "settings_tour");
    resize(app.window().into(), &mut cx, 1400., 1600.);
    let mut tour = BootedTour { cx, app, text };

    tour.cx.executor().advance_clock(Duration::from_secs(1));
    tour.cx.run_until_parked();
    let lines = tour.shaped_lines();
    assert!(
        lines.iter().any(|line| line == "size: 20"),
        "the card must read size from text_size; got {lines:?}"
    );
    assert_eq!(
        std::fs::read(&settings_path).expect("read settings.json after boot settles"),
        original,
        "reading the former field name must leave settings.json unchanged"
    );

    let original_text = std::str::from_utf8(&original).expect("settings.json is UTF-8");
    assert_eq!(original_text.matches("\"text_size\": 20").count(), 1);
    let expected = original_text.replace("\"text_size\": 20", "\"size\": 21");
    click(&mut tour.visual(), "size-plus-one");
    tour.cx.run_until_parked();
    tour.cx.executor().advance_clock(Duration::from_secs(1));
    tour.cx.run_until_parked();
    let lines = tour.shaped_lines();
    assert!(
        lines.iter().any(|line| line == "size: 21"),
        "the card must show the changed size; got {lines:?}"
    );
    let saved = std::fs::read(&settings_path).expect("read settings.json after changing size");
    assert_eq!(
        saved,
        expected.as_bytes(),
        "changing size must replace only the former key and its value"
    );
    let saved: serde_json::Value = serde_json::from_slice(&saved).expect("valid settings.json");
    assert_eq!(
        saved["settings_tour"],
        json!({"greeting": "hi", "size": 21})
    );
}
