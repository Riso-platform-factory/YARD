//! Retries a timed check across fresh attempts so a single scheduling stall
//! does not fail it while a real regression fails every attempt.
#![allow(dead_code)]

use std::time::{Duration, Instant};

pub const DEFAULT_ATTEMPTS: usize = 5;
pub const DEFAULT_RETRY_BUDGET: Duration = Duration::from_secs(30);

pub struct RetryBudget {
    attempt: usize,
    max_attempts: usize,
    deadline: Instant,
}

impl RetryBudget {
    pub fn standard() -> Self {
        Self::new(DEFAULT_ATTEMPTS, DEFAULT_RETRY_BUDGET)
    }

    pub fn new(max_attempts: usize, budget: Duration) -> Self {
        Self {
            attempt: 0,
            max_attempts: max_attempts.max(1),
            deadline: Instant::now() + budget,
        }
    }

    /// Records a failed timing measurement. Panics once attempts or the total
    /// budget are exhausted; otherwise prints and returns so the caller retries.
    pub fn fail_or_retry(&mut self, detail: impl std::fmt::Display) {
        self.attempt += 1;
        if self.attempt >= self.max_attempts || Instant::now() >= self.deadline {
            panic!("timed check failed on attempt {}: {detail}", self.attempt);
        }
        eprintln!(
            "retrying timed check after attempt {}/{}: {detail}",
            self.attempt, self.max_attempts
        );
    }
}
