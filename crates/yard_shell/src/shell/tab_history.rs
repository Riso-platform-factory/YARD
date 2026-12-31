/// One entry per activated tab, most recent last, local to a single strip.
pub(super) struct TabHistory<T>(Vec<T>);

impl<T> Default for TabHistory<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T: Eq + Clone> TabHistory<T> {
    pub(super) fn activate(&mut self, id: &T) {
        if self.0.last() != Some(id) {
            self.forget(id);
            self.0.push(id.clone());
        }
    }

    pub(super) fn forget(&mut self, id: &T) {
        self.0.retain(|entry| entry != id);
    }

    pub(super) fn retain(&mut self, shown: &[T]) {
        self.0.retain(|entry| shown.contains(entry));
    }

    pub(super) fn next(&self, previous: Option<&T>, order: &[T], shown: &[T]) -> Option<T> {
        self.0
            .iter()
            .rev()
            .find(|id| shown.contains(id))
            .or_else(|| {
                let previous = previous?;
                let at = order.iter().position(|id| id == previous)?;
                order[..at]
                    .iter()
                    .rev()
                    .chain(&order[at + 1..])
                    .find(|id| shown.contains(id))
            })
            .or_else(|| shown.first())
            .cloned()
    }
}
