use std::collections::HashSet;
use std::hash::Hash;

use gpui::Modifiers;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gesture {
    Replace,
    Toggle,
    Extend,
}

impl Gesture {
    pub(crate) fn from_modifiers(modifiers: Modifiers) -> Self {
        let toggle = if cfg!(target_os = "macos") {
            modifiers.platform
        } else {
            modifiers.control
        };
        if modifiers.shift {
            Self::Extend
        } else if toggle {
            Self::Toggle
        } else {
            Self::Replace
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    None,
    Single,
    Multiple,
}

/// The rows in the order they are shown. A row without an id (loading, error) is skipped.
pub(crate) trait RowOrder<Id> {
    fn index_of(&self, id: &Id) -> Option<usize>;
    fn id_at(&self, index: usize) -> Option<&Id>;
}

pub(crate) struct RowSelection<Id> {
    mode: Mode,
    selected: HashSet<Id>,
    anchor: Option<Id>,
}

impl<Id: Clone + Eq + Hash> RowSelection<Id> {
    pub(crate) fn new(mode: Mode) -> Self {
        Self {
            mode,
            selected: HashSet::new(),
            anchor: None,
        }
    }

    pub(crate) fn mode(&self) -> Mode {
        self.mode
    }

    pub(crate) fn selected(&self) -> &HashSet<Id> {
        &self.selected
    }

    /// `active` is the active row before this gesture: the anchor's fallback. True when the selected ids changed.
    pub(crate) fn apply(
        &mut self,
        gesture: Gesture,
        target: usize,
        active: Option<usize>,
        order: &impl RowOrder<Id>,
    ) -> bool {
        let gesture = match self.mode {
            Mode::None => return false,
            Mode::Single => Gesture::Replace,
            Mode::Multiple => gesture,
        };
        let Some(id) = order.id_at(target) else {
            return false;
        };
        match gesture {
            Gesture::Replace => self.select_only(id),
            Gesture::Toggle => {
                self.anchor = Some(id.clone());
                if !self.selected.remove(id) {
                    self.selected.insert(id.clone());
                }
                true
            }
            Gesture::Extend => {
                let anchor = self
                    .anchor
                    .as_ref()
                    .and_then(|id| order.index_of(id))
                    .or_else(|| active.filter(|&index| order.id_at(index).is_some()))
                    .unwrap_or(target);
                self.anchor = order.id_at(anchor).cloned();
                let range = anchor.min(target)..=anchor.max(target);
                self.replace(
                    range
                        .filter_map(|index| order.id_at(index))
                        .cloned()
                        .collect(),
                )
            }
        }
    }

    pub(crate) fn select_for_menu(&mut self, id: &Id) -> bool {
        self.mode != Mode::None && !self.selected.contains(id) && self.select_only(id)
    }

    fn select_only(&mut self, id: &Id) -> bool {
        self.anchor = Some(id.clone());
        self.replace(HashSet::from([id.clone()]))
    }

    fn replace(&mut self, selected: HashSet<Id>) -> bool {
        if self.selected == selected {
            return false;
        }
        self.selected = selected;
        true
    }

    pub(crate) fn select_all(&mut self, ids: impl IntoIterator<Item = Id>) -> bool {
        self.mode == Mode::Multiple && self.replace(ids.into_iter().collect())
    }

    /// Drops ids, and the anchor, that are no longer there. True when the selected ids changed.
    pub(crate) fn retain(&mut self, keep: impl Fn(&Id) -> bool) -> bool {
        if self.anchor.as_ref().is_some_and(|id| !keep(id)) {
            self.anchor = None;
        }
        let count = self.selected.len();
        self.selected.retain(keep);
        self.selected.len() != count
    }
}

#[cfg(test)]
mod tests;
