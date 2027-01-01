//! Measures a `(baseline, candidate)` duration pair repeatedly, keeping the
//! fastest observed duration for each side so a single scheduling stall cannot
//! fail a scaling or ratio check while a real regression fails every round.

use std::time::{Duration, Instant};

pub struct RatioMeasurement {
    pub min_baseline: Duration,
    pub min_candidate: Duration,
    pub rounds: usize,
}

pub fn measure_ratio_with_retries(
    label: &str,
    min_rounds: usize,
    max_rounds: usize,
    budget: Duration,
    mut measure_round: impl FnMut(usize) -> (Duration, Duration),
    within_limit: impl Fn(Duration, Duration) -> bool,
) -> RatioMeasurement {
    let deadline = Instant::now() + budget;
    let mut min_baseline = Duration::MAX;
    let mut min_candidate = Duration::MAX;
    let mut rounds = 0;

    while rounds < max_rounds.max(1) {
        let (baseline, candidate) = measure_round(rounds);
        rounds += 1;
        min_baseline = min_baseline.min(baseline);
        min_candidate = min_candidate.min(candidate);

        if rounds >= min_rounds && within_limit(min_baseline, min_candidate) {
            break;
        }
        if rounds >= min_rounds && rounds < max_rounds {
            if Instant::now() >= deadline {
                break;
            }
            eprintln!(
                "retrying {label} after round {rounds}/{max_rounds}: \
                 {min_candidate:?} vs baseline {min_baseline:?}"
            );
        }
    }

    RatioMeasurement {
        min_baseline,
        min_candidate,
        rounds,
    }
}
