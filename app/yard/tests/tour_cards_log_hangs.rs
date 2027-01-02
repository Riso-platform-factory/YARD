#![cfg(feature = "dev")]

//! Card test for `LOG_TOUR=hangs` (C3 batch 7, YARD #173 item 2).
//!
//! Opens the `hangs` case and verifies both buttons and a status line exist.
//! Never presses "Block the UI for 6 seconds".

mod tour_cards_support;
use tour_cards_support::a11y;

use gpui::Role;
use tour_cards_support::{BootedTour, lock_tests, window_bars_support::bounds};

const BLOCK_SELECTOR: &str = "log-tour-hangs-block";
const COPY_SELECTOR: &str = "log-tour-hangs-copy";
const BLOCK_LABEL: &str = "Block the UI for 6 seconds";
const COPY_LABEL: &str = "Copy Frame Timing";

#[test]
fn log_tour_hangs_shows_both_buttons_and_status_line() {
    let _guard = lock_tests();
    let log_tour = *yard::dev::extensions()
        .iter()
        .find(|(name, _)| *name == "log_tour")
        .expect("log_tour must be registered in yard::dev::extensions()");

    let mut tour = BootedTour::open_custom(
        &[log_tour],
        Some(("LOG_TOUR", "hangs")),
        &[],
        16.,
        1400.,
        1600.,
    );
    tour.redraw();

    let mut visual = tour.visual();
    let block_bounds = bounds(&mut visual, BLOCK_SELECTOR);
    let copy_bounds = bounds(&mut visual, COPY_SELECTOR);
    assert!(
        block_bounds.size.width > gpui::px(0.) && block_bounds.size.height > gpui::px(0.),
        "{BLOCK_SELECTOR} must have non-zero bounds, got {block_bounds:?}"
    );
    assert!(
        copy_bounds.size.width > gpui::px(0.) && copy_bounds.size.height > gpui::px(0.),
        "{COPY_SELECTOR} must have non-zero bounds, got {copy_bounds:?}"
    );

    let lines = tour.shaped_lines();
    assert!(
        lines.iter().any(|line| line.contains(BLOCK_LABEL)),
        "expected button label {BLOCK_LABEL:?} in drawn text: {lines:#?}"
    );
    assert!(
        lines.iter().any(|line| line.contains(COPY_LABEL)),
        "expected button label {COPY_LABEL:?} in drawn text: {lines:#?}"
    );

    tour.visual().simulate_accessibility_activation();
    let nodes = tour.visual().update(|window, _| a11y::text_nodes(window));
    assert!(
        nodes.iter().any(|node| node.1.role() == Role::Status),
        "expected a status line (Role::Status) in LOG_TOUR=hangs, got: {nodes:#?}"
    );
}
