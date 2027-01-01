# Context menu tour

This tour exercises `context-menu` (#57): part A (`Menu`, `.context_menu(...)` on an element, `MenuButton`, `Popover`, and one overlay per window) and part B (the text inputs' default menu).

In `cargo run -p yard dev` it is the **Context menu** tab: open it from the Tours list, or with **Tours: Open Context menu** in the command palette. It does nothing until its tab is first selected. `CONTEXT_MENU_TOUR=<case>` opens its tab on that case at startup.

## Running it

```sh
CONTEXT_MENU_TOUR=1 YARD_LIFECYCLE=debug cargo run -p yard dev
```

## The card

The card follows the tour card template (`docs/src/development/ui-design-rules.md`): the title "Context menu", then two groups.

- **File actions:**
  - **"Right-click for file actions":** a target with a right-click menu. Its node is a button named "File actions".
  - **"Actions":** a menu button that opens the same menu.
  - **"Preview":** a popover with a text input ("Preview text") and a "Done" button.
  - **"Columns":** a menu button whose menu stays open: the checks "Name", "Size" and "Date", a separator, and "Reset".
  - **The last event,** in the group's status line, starting at "No menu event".
- **Text menu fixtures:** **"Single-line text",** a framed `TextField`, and **"Multi-line text",** a `TextArea` in the same frame, each with its default menu.

The menu holds, in order:
- "Rename", an action run in the target's focus context;
- "Delete", disabled;
- a separator;
- the header "Sort by";
- the checks "Name" (checked) and "Date";
- the submenu "Share", holding "Mail".

## Cases

| Case | What to do | What to look for |
|---|---|---|
| Right-click | Right-click the target. On macOS, also Control-click it, and release Control before the mouse button. | The menu opens at the pointer, never under it, with no row highlighted; `down` then selects "Rename" and `up` the last row. The trace has `menu-open{id=context-menu, via=pointer}`. |
| Keyboard open | `tab` to the target and press `shift-f10`, and the Menu key on Windows and Linux. | The menu opens at the target's corner with "Rename" selected. The trace has `via=keyboard`. |
| Menu button | Click "Actions", then click it again. Press `enter`, `space`, and `down` on it. | The menu attaches under the button. The button looks like any other button. A second click closes it. Each key opens it, with the first row selected. The trace has `via=button`. |
| Keys | In the open menu, press `down` and `up`, `home` and `end`, and type `d`. | Selection wraps and skips "Delete", the separator, and the header. Typing `d` moves to "Date"; typing `sh` quickly moves to "Share". |
| Columns | Click "Columns" and choose "Size" and "Date", with the pointer and then with `down` and `space`. Choose "Reset". | The menu stays open and the check marks change at once; the last event reads "Columns: Name". "Reset" closes the menu with all three shown. The trace has one `menu-run{id=context-tour-columns, …}` per choice, with no `closed menu` between them. |
| Run | Select "Date" and press `enter`. Open it again and check "Name". | The menu closes, the last event reads "Sorted by date", then "Sorted by name", and the check mark moves. The trace has `menu-run{id=…, item=<index>}`, never a label. |
| Rename | Run "Rename" from the target's menu. | The last event reads "Renamed": the action ran in the target's focus context. |
| Submenu | Move to "Share" and press `right`, then `left`. Hover "Share", then move the pointer to "Mail" across "Date". | `right` opens the submenu with focus on "Mail"; `left` closes it with focus back on "Share". Hovering opens it after a short delay, and the diagonal move keeps it open. "Mail" sets "Shared by mail". |
| Closing and focus | Close the menu with `escape`, with `tab`, with `shift-tab`, with `f6`, and by clicking outside. | `escape`, `tab`, and running an item return focus to where it was. A click outside closes the menu and reaches what was clicked. The trace has `closed menu {reason=…}` at `debug`. |
| Another application | Open the menu and its submenu, switch to another application, and come back. Do the same with "Preview" and some typed text. | The menu is closed (`reason=window-inactive`) and the focus is on the target. The popover is still open with its text and its focus. |
| Popover | Click "Preview", press `tab`, type, then press "Done". Open it again and press `escape`. Open it again and `tab` past "Done". | The popover is at least 200 px wide, so the input shows its placeholder. Focus moves into it and back to "Preview" on "Done" and `escape`. Leaving it with `tab` closes it. While it is open, resizing the window keeps it at its button. The trace has `popover-open{id=context-tour-popover}`. |
| Text menu | Type in "Single-line text", select a word, and right-click it. Then right-click elsewhere in the text. | The menu has Undo, Redo, Cut, Copy, Paste, and Select All. Inside the selection it keeps it; elsewhere the caret moves there first and Cut and Copy turn disabled. |
| Text menu items | In the menu, run Cut, then Undo, then Paste, then Select All. Do the same in "Multi-line text". | Each item does what its key does: the value, the clipboard, and undo change as with `cmd-x`, `cmd-z`, `cmd-v`, `cmd-a` (`ctrl-` off macOS). The trace has `menu-run{id=…, item=<index>}` and no text from the value. |
| Text menu states | Open the menu on an empty field, and with nothing to undo. | Undo, Redo, Cut, Copy, and Select All are disabled; Paste stays enabled without reading the clipboard. |
| Text menu by keyboard | Put the caret far along a line, or down a scrolled "Multi-line text", and press `shift-f10`. | The menu opens next to the caret, not at the field's corner. |
| Field padding | Right-click the padding left and right of the text in "Single-line text", with a word selected. | The caret moves to the start or the end, the selection clears, and Paste inserts there. |
| Menu above a popover | Open "Preview", type and select text, and right-click it. Run Copy, open the menu again, and press `escape`. Then click outside both. | The popover stays open under the menu and keeps its text. `escape` closes only the menu, with focus back in the input. A click outside closes both. |
| One overlay | Open the menu, then click "Preview". Then open the popover and right-click the target. | Opening one closes the other. Only one overlay is ever drawn. |
| Accessibility | Read the tree with Accessibility Inspector or VoiceOver. | The menu is a menu; items are menu items, "Name" and "Date" with their checked state, "Delete" disabled; the selected item is focused. The popover is a dialog named "Preview". |

## Known limits

- **The accessibility action `ShowContextMenu`.** The target's node carries it, but AccessKit at the pin does not pass it to macOS, Windows, or Linux, so VoiceOver's VO-Shift-M (`AXShowMenu`) does nothing. Use `shift-f10` instead.
- **The expanded and popup state** of "Share" and "Actions" is not announced on macOS, for the same reason.

Turning on VoiceOver changes a system setting. Do it on a machine where that is fine.
