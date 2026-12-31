use gpui::{FocusHandle, WeakFocusHandle};

struct Entry<T> {
    id: T,
    focus: Option<WeakFocusHandle>,
}

/// One entry per activated tab, most recent last, local to a single strip.
pub(super) struct TabHistory<T>(Vec<Entry<T>>);

impl<T> Default for TabHistory<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T: Eq + Clone> TabHistory<T> {
    pub(super) fn activate(&mut self, id: &T) {
        match self.0.iter().rposition(|entry| &entry.id == id) {
            Some(at) => self.0[at..].rotate_left(1),
            None => self.0.push(Entry {
                id: id.clone(),
                focus: None,
            }),
        }
    }

    pub(super) fn remembered(&self, id: &T) -> Option<FocusHandle> {
        self.0
            .iter()
            .rev()
            .find(|entry| &entry.id == id)?
            .focus
            .as_ref()?
            .upgrade()
    }

    pub(super) fn remember(&mut self, id: &T, focus: WeakFocusHandle) {
        if let Some(entry) = self.0.iter_mut().rev().find(|entry| &entry.id == id) {
            entry.focus = Some(focus);
        }
    }

    pub(super) fn retain(&mut self, shown: &[T]) {
        self.0.retain(|entry| shown.contains(&entry.id));
    }

    pub(super) fn next(&self, previous: Option<&T>, order: &[T], shown: &[T]) -> Option<T> {
        self.0
            .iter()
            .rev()
            .map(|entry| &entry.id)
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
