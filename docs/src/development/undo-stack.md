# undo-stack: undo and redo for an extension's model, in the Edit menu

<p><img src="../images/tours/undo_stack_tour.gif" alt="Undo stack: Add two items, rename the first, then undo and redo the rename." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Undo stack</b>: Add two items, rename the first, then undo and redo the rename.</sub></p>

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
- When the saved state's entry is dropped (a new branch, the limit, or an edit too big to keep), the document stays unsaved until it is saved again. A save result for a revision the history can no longer reach is recorded and simply leaves it unsaved.
- **Steps:** `begin_save()` returns an opaque save token (the stack it came from, the binding at that moment, and the revision being saved) and breaks an open group; `saved(token)` records it after the save succeeded; a failed save calls nothing. A token from another stack, or from before a `replace` or a new `track`, is ignored: nothing changes, an open group stays open, and the trace says `result=ignored`. A new stack is saved at its first revision. `reset()` keeps the saved point only when the state is the saved one. `replace(state)` (a reload) clears the history, gives the new state a revision never issued before, and counts it as saved.
- **One owner of a linked document's revision:** with `documents`, `stack.track(document)` links them; from then on only the stack sets that document's revision and unsaved state (through `stack.sync(cx)`), so the close check and the edited marker follow undo and redo. The document's own `set_dirty` and `set_clean` are ignored for it (with an `info` refusal), and tokens it gave out before the link no longer clean it. `documents` gains what this needs: reading a tracked document's revision (public), and, inside `yard_shell` only, claiming a document for a stack and setting its revision and unsaved state together; only the live claim may write. The claim lives in the window's document registry, not in the handle, so `TrackedDocument` keeps its `Send` and `Sync`.
- **The claim ends with its binding:** when the stack is linked to another document, replaced by a new `track`, or dropped, its claim on the document is released, the document keeps its last unsaved state, and it is standalone again with a fresh epoch, so no token from before or during the claim cleans it. Tracking a document that another stack has claimed takes the claim over, which ends the other stack's binding. A former owner never releases or writes a successor's claim.
- **When to sync:** after an extension's successful edit, after any undo or redo (the Edit menu and keys in part C do it themselves), after a successful save is recorded, after `replace`, and when linking. `begin_save` and `reset` change nothing the document shows. A missed sync leaves the marker and the close check behind the stack until the next sync; the tour and the guide say so.
- **Save All on close** calls a linked document's save callback, which saves through the stack (`begin_save`, write, `saved`, `sync`); the close check does not clean a stack-owned document itself, and closes only when every document reads saved afterwards.

## The Edit menu and keys

- One pair of commands, `yard::Undo` and `yard::Redo`, for the Edit menu and the keys: `cmd-z` and `cmd-shift-z` on macOS; `ctrl-z`, `ctrl-y`, and `ctrl-shift-z` on Windows and Linux. Users' keymaps still win.
- **Who gets them:** a focused text input or text area first, with its own undo, even when its history is empty (then the item is disabled, as in a native text field, and the command does not fall through); otherwise the nearest stack bound to the focused part of the window with `ext.bind_undo_target(…)` (a binding ends with its view or window); otherwise nothing, and both are disabled.
- **Names:** "Undo Add Item", "Redo Move Item" from the entry's label key, localized as whole phrases: the menu reads `<label>.undo` and `<label>.redo` from the binding extension's catalog, with the catalog's usual language fallback; a phrase missing in every language gives plain "Undo" or "Redo", silently. Plain "Undo" and "Redo" for text and when there is nothing. Labels never contain a document title or the user's content. The lookup logs nothing (a missing phrase is expected), so `yard_i18n` gains a quiet lookup that returns nothing instead of warning.
- The drawn menu reads the target that had focus before the menu opened and checks it again when chosen.
- **One pair everywhere:** the Edit menu, the keys, and the text controls' context menu all use `yard::Undo` and `yard::Redo`. The text controls' old names (`text_input::Undo`, `text_area::Undo`, and their Redo) stay accepted in a user's keymap, as aliases of the shared commands where the pinned GPUI allows it, so an old binding still works and every Undo and Redo row shows the live shortcut for the focused control. The Command Palette lists them as "Undo" and "Redo", localized, and lists no internal marker.
- **Availability is current:** whether Undo and Redo are available always follows the focus tree as last drawn; when a focused element moves between bound parts without a focus change, YARD draws again so the keys and the native menu agree with what a command would do.
- **A redo with nothing to redo still breaks the group:** pressing the Redo key with an empty redo branch ends an open group of the target it would reach, with nothing logged as done; the native item stays disabled.

## Logging

| Group | When |
|---|---|
| `undo-stack-edit{scope}` | an edit is recorded, grouped, unchanged, or refused; every result carries the count of entries and of dropped ones (0 when none) |
| `undo-stack-undo{scope}` and `undo-stack-redo{scope}` | an undo or redo runs |
| `undo-stack-reset{scope}` | the history is cleared |
| `undo-stack-save{scope}` | a save begins (`result=begun`), is recorded (`result=saved`), or its token is foreign or stale (`result=ignored`) |

Nothing with nothing to undo, and an edit with no change, is an `info`-free no-op at `debug` (`result=nothing` and `result=unchanged`); menu checks log at `trace`. No label, title, file name, the user's text, or a model's contents appears in any line.

## Tests

- **History:** edit, undo, and redo in order; labels; no-change and failed edits; a new branch dropping redo; grouping with a fake clock and each thing that breaks it; the limits and the oversized edit; reset; two models apart.
- **Saved state:** the saved point both ways, a failed save, an edit during a save, a branch or the limit dropping the saved entry, and with `documents`, the close check and the marker.
- **Menu and keys:** the real menu model and keys through `TestApp`: who gets the commands (text input, text area, a bound stack, nothing), names in English and Vietnamese, enabled states, a target gone before the item is chosen, two windows apart, keymap overrides; the macOS enabled state through action availability.
- **Logging,** in a file of its own, run 20 times.

### The test extension

`examples/undo_stack_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Undo stack** tab, opened from the Tours list or with **Tours: Open Undo stack**; it does nothing until the tab is first selected, and `UNDO_STACK_TOUR=<case>` opens the tab on that case at startup.

| Case | What it shows |
|---|---|
| `list` | A small list editor (add, rename, delete, move) and a text field beside it: the Edit menu's names and enabled states, keys, undo and redo to both ends; the text field keeps its own undo. |
| `groups` | "Add Two Items" as one entry, quick moves grouped, a new branch dropping redo. |
| `saved` | Save in memory, then Unsaved after an undo and Saved again after a redo; a second window with its own history. |

## Stages

Done. `yard_shell/undo_stack` (the history, the saved state, the binding, and the routing) was written in `src/dev/` and promoted (`6330d20`). The production parts it changed were stamped after review: `yard_shell/documents` (a document owned by a stack, exact `set_clean`), `yard_shell/shell` (`yard::Undo` and `yard::Redo`, default keys, and a routing hook), `yard_shell/menu_bar` (a seam through which the drawn menu asks for a row's title and enabled state from the focus before it opened), `yard_ui/menu` (an action row with a guarded callback that keeps its shortcut), `yard_ui/text_input` and `yard_ui/text_area` (answering the shared commands; the old names are aliases), `yard/menus`, `yard_i18n/catalog` (the quiet `try_t`), and `command_palette/palette` (the localized names of the shared commands).

## Parts

- **A:** the history.
- **B:** the saved state and `documents`.
- **C:** the Edit menu and keys.
- **D:** the tour.

## Not in this slice

- Named Undo and Redo in the native macOS menu (until GPUI can rename them).
- Undo across sessions or documents, collaborative undo, a history browser, and edits with side effects outside the model.
- Changing the text inputs' own history.
