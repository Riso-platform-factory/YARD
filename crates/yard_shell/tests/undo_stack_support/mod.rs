//! Shared seams for the undo-stack part A tests.
//!
//! Assumed API of `yard_shell` (dev part `undo_stack`):
//! - `UndoStack::<M>::new(scope: &'static str, state: M)` with the real clock, and
//!   `UndoStack::with_clock(scope, state, clock: impl Fn() -> Duration + 'static)`,
//!   where the clock reads the time since any fixed origin. `M: Clone + PartialEq + UndoSize`.
//! - `trait UndoSize { fn undo_size(&self) -> usize }`: bytes the model reports for one state.
//!   An entry costs the size of its before state plus the size of its after state; a stack at
//!   exact 100 entries or 4 MiB still fits.
//! - `edit(label: &'static str, f: impl FnOnce(&mut M) -> Result<(), E>) -> Result<EditOutcome, E>`
//!   (no key) and `edit_keyed(label, key: u64, f)`.
//! - `enum EditOutcome { Recorded { dropped: usize }, Grouped, Unchanged }`:
//!   - `dropped` counts only history entries removed by the limits (the oldest entries, or the
//!     prior undo entries cleared before an oversized edit), never a redo branch dropped by a new
//!     edit and not an unkept oversized edit itself.
//!   - An edit whose own cost (`before + after`) exceeds 4 MiB is applied (updating `state()` and
//!     advancing `revision()`), clears the undo history before it and any redo branch, is not kept
//!     (`!can_undo()`, `undo_len() == 0`, `redo_len() == 0`, `size() == 0`), and returns
//!     `EditOutcome::Recorded { dropped }`.
//! - `undo() -> bool`, `redo() -> bool`, `can_undo()`, `can_redo()`,
//!   `undo_label() -> Option<&'static str>`, `redo_label()`, `state() -> &M`,
//!   `revision() -> u64` (starts at 0), `reset()`, `undo_len()`, `redo_len()`, `size() -> usize`.
//! - `break_group(reason: UndoBreak)` with `UndoBreak::{GestureEnded, FocusLeft, Saved}`.
//! - Lifecycle trace groups (`scope` field, `entries` = `undo_len()`):
//!   - `undo-stack-edit`: `debug` `result` in `"recorded"`, `"grouped"`, `"unchanged"`
//!     (`debug`-only no-op, no `info` line), or `"refused"`, each with `entries` and `dropped`.
//!   - `undo-stack-undo` and `undo-stack-redo`: `debug` `result` in `"undone"` / `"redone"`, or
//!     `"nothing"` (`debug`-only no-op, no `info` line).
//!   - `undo-stack-reset`: `debug` `result = "cleared"`.
#![allow(dead_code)]

use std::{cell::Cell, convert::Infallible, rc::Rc, time::Duration};
use yard_shell::{EditOutcome, UndoSize, UndoStack};

pub const MIB: usize = 1024 * 1024;

/// The test model: a list of items and a reported weight.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doc {
    pub items: Vec<String>,
    pub weight: usize,
}

impl UndoSize for Doc {
    fn undo_size(&self) -> usize {
        self.weight
    }
}

pub fn items(stack: &UndoStack<Doc>) -> Vec<&str> {
    stack.state().items.iter().map(String::as_str).collect()
}

/// A clock the test moves by hand.
#[derive(Clone, Default)]
pub struct FakeClock(Rc<Cell<Duration>>);

impl FakeClock {
    pub fn advance_ms(&self, ms: u64) {
        self.0.set(self.0.get() + Duration::from_millis(ms));
    }

    pub fn set_ms(&self, ms: u64) {
        self.0.set(Duration::from_millis(ms));
    }

    pub fn reader(&self) -> impl Fn() -> Duration + 'static {
        let time = self.0.clone();
        move || time.get()
    }
}

pub fn stack() -> (UndoStack<Doc>, FakeClock) {
    let clock = FakeClock::default();
    let stack = UndoStack::with_clock("document", Doc::default(), clock.reader());
    (stack, clock)
}

pub fn add(stack: &mut UndoStack<Doc>, label: &'static str, item: &str) -> EditOutcome {
    stack
        .edit(label, |doc| {
            doc.items.push(item.to_owned());
            Ok::<(), Infallible>(())
        })
        .unwrap()
}

pub fn add_keyed(
    stack: &mut UndoStack<Doc>,
    label: &'static str,
    key: u64,
    item: &str,
) -> EditOutcome {
    stack
        .edit_keyed(label, key, |doc| {
            doc.items.push(item.to_owned());
            Ok::<(), Infallible>(())
        })
        .unwrap()
}

pub fn set_weight(stack: &mut UndoStack<Doc>, weight: usize) -> EditOutcome {
    stack
        .edit("weight", |doc| {
            doc.weight = weight;
            Ok::<(), Infallible>(())
        })
        .unwrap()
}

pub fn set_weight_keyed(
    stack: &mut UndoStack<Doc>,
    label: &'static str,
    key: u64,
    weight: usize,
) -> EditOutcome {
    stack
        .edit_keyed(label, key, |doc| {
            doc.weight = weight;
            Ok::<(), Infallible>(())
        })
        .unwrap()
}

pub fn recorded(outcome: &EditOutcome) -> bool {
    matches!(outcome, EditOutcome::Recorded { .. })
}
