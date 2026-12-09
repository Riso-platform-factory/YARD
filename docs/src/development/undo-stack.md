# undo-stack: undo and redo for an extension's model, in the Edit menu

An editor of lists, cards, or drawings lets the user undo what they did, names it ("Undo Move Item"), and knows when the document is back to what was saved. YARD's text inputs have their own undo, but an extension's model has none, and the Edit menu's Undo and Redo reach only text. `undo-stack` adds a history for an extension's model, and one Undo and Redo in the Edit menu and keys that go to whatever has focus.

The research behind this contract is kept by the lead. Its sources:
- Zed's buffer history (transactions, grouping within an interval, the saved version), its Undo and Redo actions and keys, and its Edit menu, as design only (GPL);
- GPUI at the pin: action availability on the focus path, the menu model, and macOS menu validation, which enables an item when the action is available but cannot change its title (Apache-2.0);
- YARD's `TextInput` and `TextArea` undo, the app menus and drawn menu bar, extension actions and their scopes, and `documents` (revisions and the unsaved state);
- Qt `QUndoStack` and `QUndoGroup` (clean index, compression), AppKit `NSUndoManager` (groups, action names), WinUI.

## What the pinned GPUI cannot do

On macOS the native Edit menu enables Undo and Redo from whether the focused element handles them, which YARD controls; it cannot rename them per entry. So the macOS native menu says plain **Undo** and **Redo**, enabled correctly; the drawn menu bar (Windows, Linux, and macOS when chosen) shows the names. YARD does not patch GPUI (`TODO(undo-menu-titles)`: named items in the native macOS menu, unblocked by a GPUI menu presentation hook).

## The history

- `UndoStack<M>` lives in the extension's model (a document's, or a window's when there is no document). Entries keep the state before and after, a revision, and a label key.
- `stack.edit(label, |draft| …)` changes a draft: on success with a change, it is one entry; on an error, nothing changes; with no change, the history and redo stay as they were. Everything inside one call is one entry.
- `undo()`, `redo()`, `can_undo()`, `can_redo()`, `undo_label()`, `redo_label()`, `state()`, `revision()`, and `reset()` (when the model is replaced or reloaded). A new edit after an undo drops the redo branch.
- **Grouping:** an edit may give a key; edits with the same label and key, within 300 ms of each other, in one gesture, with nothing between them, become one entry. Saving, undo, redo (also with nothing to redo), focus leaving, and the end of a gesture break a group; a refused or unchanged edit does not, since nothing happened. A clock reading earlier than the last one breaks it too. Each edit still gets its own revision, and a revision is never issued twice, also after an undo, a reset, or a cleared history.
- **Limits:** 100 entries and 4 MiB per stack (undo and redo together), with sizes the model reports (`UndoSize`); an entry costs the size of its state before plus after, and a stack exactly at a limit still fits. For a grouped edit what counts is the grouped entry (the group's first state before, plus the latest after); the states in between are not kept and do not count. The oldest entries go first. An edit too big to fit alone is applied, clears the history before it, and is not kept either: afterwards there is nothing to undo. The count of dropped entries covers only what the limits removed, not a redo branch dropped by a new edit.

## Saved state

- The history stays after a save. A save records the revision it saved, only once the save succeeded; the document is unsaved when its current revision is not the saved one. Undoing away from the saved state makes it unsaved; redoing back makes it saved again.
- When the saved state's entry is dropped (a new branch or the limit), the document stays unsaved until it is saved again.
- With `documents`, the stack's revision is the document's revision, so the close check and the edited marker follow undo and redo.

## The Edit menu and keys

- One pair of commands, `yard::Undo` and `yard::Redo`, for the Edit menu and the keys: `cmd-z` and `cmd-shift-z` on macOS; `ctrl-z`, `ctrl-y`, and `ctrl-shift-z` on Windows and Linux. Users' keymaps still win.
- **Who gets them:** a focused text input or text area first, with its own undo, even when its history is empty; otherwise the nearest stack bound to the focused part of the window with `ext.bind_undo_target(…)` (a binding ends with its view or window); otherwise nothing, and both are disabled.
- **Names:** "Undo Add Item", "Redo Move Item" from the entry's label key, localized as whole phrases; plain "Undo" and "Redo" for text and when there is nothing. Labels never contain a document title or the user's content.
- The drawn menu reads the target that had focus before the menu opened and checks it again when chosen.

## Logging

| Group | When |
|---|---|
| `undo-stack-edit{scope}` | an edit is recorded, grouped, unchanged, or refused; every result carries the count of entries and of dropped ones (0 when none) |
| `undo-stack-undo{scope}` and `undo-stack-redo{scope}` | an undo or redo runs |
| `undo-stack-reset{scope}` | the history is cleared |

Nothing with nothing to undo, and an edit with no change, is an `info`-free no-op at `debug` (`result=nothing` and `result=unchanged`); menu checks log at `trace`. No label, title, file name, the user's text, or a model's contents appears in any line.

## Tests

- **History:** edit, undo, and redo in order; labels; no-change and failed edits; a new branch dropping redo; grouping with a fake clock and each thing that breaks it; the limits and the oversized edit; reset; two models apart.
- **Saved state:** the saved point both ways, a failed save, an edit during a save, a branch or the limit dropping the saved entry, and with `documents`, the close check and the marker.
- **Menu and keys:** the real menu model and keys through `TestApp`: who gets the commands (text input, text area, a bound stack, nothing), names in English and Vietnamese, enabled states, a target gone before the item is chosen, two windows apart, keymap overrides; the macOS enabled state through action availability.
- **Logging,** in a file of its own, run 20 times.

### The test extension

`examples/undo_stack_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. Without `UNDO_STACK_TOUR` it does nothing; it saves only in memory.

| Case | What it shows |
|---|---|
| `list` | A small list editor (add, rename, delete, move) and a text field beside it: the Edit menu's names and enabled states, keys, undo and redo to both ends; the text field keeps its own undo. |
| `groups` | "Add Two Items" as one entry, quick moves grouped, a new branch dropping redo. |
| `saved` | Save in memory, then Unsaved after an undo and Saved again after a redo; a second window with its own history. |

## Stages

- **New part,** written in `src/dev/` and promoted after review: `yard_shell/undo_stack` (the history, the binding, and the Edit commands).
- **Production parts changed,** stamped after review: `yard_shell/shell` (the commands, default keys, and their routing), `yard_ui/text_input` and `yard_ui/text_area` if their actions must answer the shared commands, `app/yard` menus, and the `yard_shell` locales.

## Parts

- **A:** the history.
- **B:** the saved state and `documents`.
- **C:** the Edit menu and keys.
- **D:** the tour.

## Not in this slice

- Named Undo and Redo in the native macOS menu (until GPUI can rename them).
- Undo across sessions or documents, collaborative undo, a history browser, and edits with side effects outside the model.
- Changing the text inputs' own history.
