#![cfg(feature = "dev")]

mod tour_cards_support;

use tour_cards_support::{
    BootedTour, contains_rect, lock_tests,
    window_bars_support::{BODY, bounds},
};

#[test]
fn window_tour_status_items_combines_with_layout_tour_zoom() {
    let _lock = lock_tests();
    let extensions = yard::dev::extensions();
    let tour = BootedTour::open_custom(
        &extensions,
        Some(("WINDOW_TOUR", "status-items")),
        &[("LAYOUT_TOUR", "zoom")],
        16.,
        1400.,
        900.,
    );
    let mut visual = tour.visual();
    let body = bounds(&mut visual, BODY);
    assert!(
        visual.debug_bounds("yard-item-title").is_some()
            && visual.debug_bounds("yard-item-ping").is_some(),
        "window_tour: WINDOW_TOUR=status-items must register status bar items (`title` and `ping`) beside layout_tour",
    );
    assert!(
        visual.debug_bounds("window-tour-card").is_none()
            && visual.debug_bounds("CARD-root").is_none(),
        "window_tour: WINDOW_TOUR=status-items must not place a window_tour root card",
    );
    let card_a = visual.debug_bounds("CARD-a").unwrap_or_else(|| {
        panic!(
            "window_tour + layout_tour: LAYOUT_TOUR=zoom WINDOW_TOUR=status-items through app/yard's dev extensions list must place layout card `a`"
        )
    });
    let card_b = visual.debug_bounds("CARD-b").unwrap_or_else(|| {
        panic!(
            "window_tour + layout_tour: LAYOUT_TOUR=zoom WINDOW_TOUR=status-items through app/yard's dev extensions list must place layout card `b`"
        )
    });
    assert!(
        contains_rect(body, card_a) && contains_rect(body, card_b),
        "window_tour + layout_tour: layout cards `a` ({card_a:?}) and `b` ({card_b:?}) must sit inside body ({body:?}) between title bar and status bar",
    );
}
