# Undo stack tour

This tour exercises `undo-stack` (#73): the history (part A), the saved state (part B), and the Edit menu and keys (part C).

In `cargo run -p yard dev` it is the **Undo stack** tab: open it from the Tours list, or with **Tours: Open Undo stack** in the command palette. It does nothing until its tab is first selected. `UNDO_STACK_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Undo stack". An unknown case logs a `WARN` and draws nothing.

It saves only in memory and touches no file.

## Running it

```sh
UNDO_STACK_TOUR=<case> YARD_LIFECYCLE=debug YARD_HOME=$(mktemp -d) cargo run -p yard dev
```

To see the names in the menu, use the drawn menu bar (Windows and Linux always; on macOS the native Edit menu says plain Undo and Redo until GPUI can rename them). Undo is `cmd-z` on macOS and `ctrl-z` elsewhere; Redo is `cmd-shift-z`, or `ctrl-y` and `ctrl-shift-z`.

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `list` | Click in the list, press "Add Item" three times, "Rename First", "Move Down", "Delete Last". Open Edit: Undo, Undo, … to the start, then Redo to the end. Then click in the text field beside the list, type, and press Undo there. | Edit shows "Undo Delete Item", "Redo Move Item" and so on, disabled at each end. The keys do the same. In the text field Undo undoes the typing only, and the list's history is untouched; with an empty text field Undo is disabled and does not reach the list. `undo-stack-edit`, `undo-stack-undo`, `undo-stack-redo` with `result`; no item name in any line. |
| `groups` | Press "Add Two Items" once, then Undo. Press "Move Down" several times quickly, then Undo. Add an item, Undo, then add another item. | "Add Two Items" undoes in one step. Quick moves undo together (`result=grouped`), moves slower than 300 ms one by one. After the new item Redo is disabled: the old branch is gone. |
| `saved` | Add an item, press "Save", then Undo and Redo. Press "Open a Second Window" and edit there. Close a window with unsaved changes. | The card says Saved after Save, Unsaved after Undo, Saved again after Redo; the window's edited marker follows. The second window has its own history and its own Undo. Closing with unsaved changes asks to save (`undo-stack-save` with `begun` and `saved`). |
