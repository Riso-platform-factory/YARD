//! Tests for `yard_log::HANG_THRESHOLDS` (C3 batch 7, YARD #173 item 2).

use std::time::Duration;

#[test]
fn hang_thresholds_match_build_profile() {
    let config = yard_log::HANG_THRESHOLDS;
    assert_eq!(config.interval, Duration::from_secs(1));

    #[cfg(debug_assertions)]
    {
        assert_eq!(config.threshold, Duration::from_secs(5));
        assert_eq!(config.frame_budget, Duration::from_millis(100));
    }

    #[cfg(not(debug_assertions))]
    {
        assert_eq!(config.threshold, Duration::from_millis(100));
        assert_eq!(config.frame_budget, Duration::from_micros(16_667));
    }
}
