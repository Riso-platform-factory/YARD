//! Bounded snapshot history for an extension-owned model.

mod routing;

use crate::TrackedDocument;
use gpui::App;
use std::{
    collections::VecDeque,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

const MAX_ENTRIES: usize = 100;
const MAX_BYTES: usize = 4 * 1024 * 1024;
const GROUP_INTERVAL: Duration = Duration::from_millis(300);

type DocumentSync = dyn Fn(&mut App, u64, bool);

/// Reports the retained bytes of one model snapshot for undo accounting.
pub trait UndoSize {
    fn undo_size(&self) -> usize;
}

/// The result of a successful edit closure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditOutcome {
    /// Applied a new edit. `dropped` counts older entries removed by the limits.
    Recorded { dropped: usize },
    /// Applied the edit as part of the latest group.
    Grouped,
    /// The draft matched the current state.
    Unchanged,
}

/// Reasons for ending a coalescing group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndoBreak {
    GestureEnded,
    FocusLeft,
    Saved,
}

/// A save begun by one stack for its current model and document binding.
#[derive(Clone, Debug)]
pub struct UndoSave {
    stack: Arc<()>,
    binding_generation: u64,
    revision: u64,
}

#[derive(Clone)]
struct Snapshot<M> {
    state: Rc<M>,
    revision: u64,
    bytes: usize,
}

impl<M: UndoSize> Snapshot<M> {
    fn new(state: M, revision: u64) -> Self {
        Self {
            bytes: state.undo_size(),
            state: Rc::new(state),
            revision,
        }
    }
}

struct Entry<M> {
    before: Snapshot<M>,
    after: Snapshot<M>,
    label: &'static str,
}

impl<M> Entry<M> {
    fn size(&self) -> usize {
        self.before.bytes.saturating_add(self.after.bytes)
    }
}

/// Undo and redo history for one model. Cloning the model must isolate edits
/// to the draft from the current state and retained snapshots.
pub struct UndoStack<M> {
    scope: &'static str,
    current: Snapshot<M>,
    latest_revision: u64,
    saved_revision: Option<u64>,
    identity: Arc<()>,
    binding_generation: u64,
    sync_document: Option<Box<DocumentSync>>,
    entries: VecDeque<Entry<M>>,
    // Entries before the cursor are undoable. Entries at and after it are redoable.
    cursor: usize,
    open_group: Option<(u64, Duration)>,
    clock: Box<dyn Fn() -> Duration>,
}

impl<M: Clone + PartialEq + UndoSize> UndoStack<M> {
    /// Creates an empty history. `scope` is a fixed, non-sensitive category for logs.
    pub fn new(scope: &'static str, state: M) -> Self {
        let origin = Instant::now();
        Self::with_clock(scope, state, move || origin.elapsed())
    }

    /// Creates an empty history with a clock that measures time since a fixed origin.
    pub fn with_clock(
        scope: &'static str,
        state: M,
        clock: impl Fn() -> Duration + 'static,
    ) -> Self {
        Self {
            scope,
            current: Snapshot::new(state, 0),
            latest_revision: 0,
            saved_revision: Some(0),
            identity: Arc::new(()),
            binding_generation: 0,
            sync_document: None,
            entries: VecDeque::new(),
            cursor: 0,
            open_group: None,
            clock: Box::new(clock),
        }
    }

    pub fn edit<E>(
        &mut self,
        label: &'static str,
        edit: impl FnOnce(&mut M) -> Result<(), E>,
    ) -> Result<EditOutcome, E> {
        self.apply_edit(label, None, edit)
    }

    /// Edits that share a label and key may coalesce while the group stays open.
    pub fn edit_keyed<E>(
        &mut self,
        label: &'static str,
        key: u64,
        edit: impl FnOnce(&mut M) -> Result<(), E>,
    ) -> Result<EditOutcome, E> {
        self.apply_edit(label, Some(key), edit)
    }

    fn apply_edit<E>(
        &mut self,
        label: &'static str,
        key: Option<u64>,
        edit: impl FnOnce(&mut M) -> Result<(), E>,
    ) -> Result<EditOutcome, E> {
        let _group = tracing::info_span!("undo-stack-edit", scope = self.scope).entered();
        let mut draft = self.state().clone();
        if let Err(error) = edit(&mut draft) {
            tracing::debug!(result = "refused", entries = self.undo_len(), dropped = 0);
            return Err(error);
        }
        if &draft == self.state() {
            tracing::debug!(result = "unchanged", entries = self.undo_len(), dropped = 0);
            return Ok(EditOutcome::Unchanged);
        }

        let group = key.map(|key| (key, (self.clock)()));
        let grouped = group.zip(self.open_group).is_some_and(
            |((key, now), (previous_key, previous_time))| {
                key == previous_key
                    && self.undo_label() == Some(label)
                    && now
                        .checked_sub(previous_time)
                        .is_some_and(|elapsed| elapsed < GROUP_INTERVAL)
            },
        );
        let revision = self.next_revision();
        let after = Snapshot::new(draft, revision);
        let before = if grouped {
            &self.entries[self.cursor - 1].before
        } else {
            &self.current
        };
        let entry = Entry {
            before: before.clone(),
            after: after.clone(),
            label,
        };
        self.current = after;
        self.latest_revision = revision;

        if entry.size() > MAX_BYTES {
            let dropped = self.undo_len();
            self.clear_history();
            tracing::debug!(result = "recorded", entries = self.undo_len(), dropped);
            return Ok(EditOutcome::Recorded { dropped });
        }

        self.entries.truncate(self.cursor - usize::from(grouped));
        self.entries.push_back(entry);
        self.open_group = group;
        let dropped = self.prune();
        self.cursor = self.entries.len();
        if grouped {
            tracing::debug!(result = "grouped", entries = self.undo_len(), dropped);
            Ok(EditOutcome::Grouped)
        } else {
            tracing::debug!(result = "recorded", entries = self.undo_len(), dropped);
            Ok(EditOutcome::Recorded { dropped })
        }
    }

    fn prune(&mut self) -> usize {
        let before = self.entries.len();
        let mut size = self.size();
        while self.entries.len() > MAX_ENTRIES || size > MAX_BYTES {
            size -= self
                .entries
                .pop_front()
                .expect("history exceeds a limit")
                .size();
        }
        before - self.entries.len()
    }

    pub fn undo(&mut self) -> bool {
        let _group = tracing::info_span!("undo-stack-undo", scope = self.scope).entered();
        self.open_group = None;
        if !self.can_undo() {
            tracing::debug!(result = "nothing", entries = self.undo_len());
            return false;
        }
        self.cursor -= 1;
        self.current = self.entries[self.cursor].before.clone();
        tracing::debug!(result = "undone", entries = self.undo_len());
        true
    }

    pub fn redo(&mut self) -> bool {
        let _group = tracing::info_span!("undo-stack-redo", scope = self.scope).entered();
        self.open_group = None;
        let Some(entry) = self.entries.get(self.cursor) else {
            tracing::debug!(result = "nothing", entries = self.undo_len());
            return false;
        };
        self.current = entry.after.clone();
        self.cursor += 1;
        tracing::debug!(result = "redone", entries = self.undo_len());
        true
    }

    pub fn can_undo(&self) -> bool {
        self.cursor > 0
    }

    pub fn can_redo(&self) -> bool {
        self.cursor < self.entries.len()
    }

    pub fn undo_label(&self) -> Option<&'static str> {
        self.cursor
            .checked_sub(1)
            .map(|index| self.entries[index].label)
    }

    pub fn redo_label(&self) -> Option<&'static str> {
        self.entries.get(self.cursor).map(|entry| entry.label)
    }

    pub fn state(&self) -> &M {
        &self.current.state
    }

    pub fn revision(&self) -> u64 {
        self.current.revision
    }

    fn next_revision(&self) -> u64 {
        self.latest_revision
            .checked_add(1)
            .expect("undo revision exhausted")
    }

    /// Returns the saved revision while it is reachable in the current history.
    pub fn saved_revision(&self) -> Option<u64> {
        self.saved_revision
            .filter(|&revision| self.has_revision(revision))
    }

    pub fn is_saved(&self) -> bool {
        self.saved_revision == Some(self.revision())
    }

    fn has_revision(&self, revision: u64) -> bool {
        self.revision() == revision
            || self
                .entries
                .iter()
                .any(|entry| entry.before.revision == revision || entry.after.revision == revision)
    }

    /// Ends the open group and returns a token for the revision about to be saved.
    pub fn begin_save(&mut self) -> UndoSave {
        let _group = tracing::info_span!("undo-stack-save", scope = self.scope).entered();
        self.break_group(UndoBreak::Saved);
        tracing::debug!(result = "begun");
        UndoSave {
            stack: self.identity.clone(),
            binding_generation: self.binding_generation,
            revision: self.revision(),
        }
    }

    /// Records a successful save for this binding and ends the open group.
    pub fn saved(&mut self, save: UndoSave) {
        let _group = tracing::info_span!("undo-stack-save", scope = self.scope).entered();
        if !Arc::ptr_eq(&save.stack, &self.identity)
            || save.binding_generation != self.binding_generation
        {
            tracing::debug!(result = "ignored");
            return;
        }
        self.break_group(UndoBreak::Saved);
        self.saved_revision = self.has_revision(save.revision).then_some(save.revision);
        tracing::debug!(result = "saved");
    }

    /// Replaces the model and history with a freshly loaded, saved state.
    pub fn replace(&mut self, state: M) {
        let revision = self.next_revision();
        self.current = Snapshot::new(state, revision);
        self.latest_revision = revision;
        self.saved_revision = Some(revision);
        self.advance_binding();
        self.reset();
    }

    /// Links this stack to the document updated by subsequent calls to `sync`.
    pub fn track(&mut self, document: TrackedDocument) {
        self.advance_binding();
        self.sync_document = None;
        self.sync_document = document
            .mark_stack_owned()
            .map(|sync| Box::new(sync) as Box<DocumentSync>);
    }

    fn advance_binding(&mut self) {
        self.binding_generation = self
            .binding_generation
            .checked_add(1)
            .expect("undo binding generation exhausted");
    }

    /// Updates the linked document after linking, replacing, editing, undoing,
    /// redoing, or recording a successful save.
    pub fn sync(&self, cx: &mut App) {
        if let Some(sync) = &self.sync_document {
            sync(cx, self.revision(), !self.is_saved());
        }
    }

    /// Clears the history and the open group, preserving the state and its revision.
    pub fn reset(&mut self) {
        let _group = tracing::info_span!("undo-stack-reset", scope = self.scope).entered();
        self.clear_history();
        tracing::debug!(result = "cleared", entries = self.undo_len());
    }

    fn clear_history(&mut self) {
        self.entries.clear();
        self.cursor = 0;
        self.open_group = None;
    }

    pub fn undo_len(&self) -> usize {
        self.cursor
    }

    pub fn redo_len(&self) -> usize {
        self.entries.len() - self.cursor
    }

    /// Returns the accounted size of both directions, counting both ends of each entry.
    pub fn size(&self) -> usize {
        self.entries.iter().map(Entry::size).sum()
    }

    pub fn break_group(&mut self, _reason: UndoBreak) {
        self.open_group = None;
    }
}
