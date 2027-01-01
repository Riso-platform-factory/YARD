use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_millis(700);

#[derive(Default)]
pub(crate) struct TypeAhead {
    prefix: String,
    last_typed: Option<Instant>,
}

impl TypeAhead {
    pub(crate) fn push(&mut self, text: &str, now: Instant) {
        if self
            .last_typed
            .is_some_and(|last| now.duration_since(last) >= TIMEOUT)
        {
            self.reset();
        }
        self.last_typed = Some(now);
        let lower = text.to_lowercase();
        if self.prefix != lower || text.chars().count() != 1 {
            self.prefix.push_str(&lower);
        }
    }

    pub(crate) fn find(
        &self,
        len: usize,
        active: Option<usize>,
        matches: impl Fn(usize, &str) -> bool,
    ) -> Option<usize> {
        let start = match active {
            None => 0,
            Some(index) if self.prefix.chars().nth(1).is_some() => index,
            Some(index) => index + 1,
        };
        (start..len)
            .chain(0..start)
            .find(|&index| matches(index, &self.prefix))
    }

    pub(crate) fn reset(&mut self) {
        self.prefix.clear();
        self.last_typed = None;
    }
}
