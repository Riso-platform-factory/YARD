#![cfg(feature = "dev")]

mod tour_cards_support;

use tour_cards_support::{
    BootedTour, contains_rect, lock_tests,
    window_bars_support::{BODY, bounds},
};

#[test]
fn closing_window_tour_page_returns_to_layout_root_and_releases_its_bars() {
    let _lock = lock_tests();
    let extensions = yard::dev::extensions();
    let mut tour = BootedTour::open_custom(
        &extensions,
        Some(("WINDOW_TOUR", "status-items")),
        &[("LAYOUT_TOUR", "zoom")],
        16.,
        1400.,
        900.,
    );
    assert_eq!(
        tour.visual()
            .update(|window, cx| yard_shell::open_pages(window, cx)),
        ["tour:window_tour"]
    );
    tour_cards_support::driver::close_page(tour.app.window().into(), &mut tour.cx, "window_tour");
    tour.redraw();
    let mut visual = tour.visual();
    let body = bounds(&mut visual, BODY);
    assert!(
        visual.debug_bounds("yard-item-title").is_none()
            && visual.debug_bounds("yard-item-ping").is_none(),
        "closing a tour releases its bar items"
    );
    assert!(
        visual.debug_bounds("window-tour-card").is_none(),
        "the page cannot replace the layout root"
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
