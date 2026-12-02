# Context menu tour

This tour exercises part A of `context-menu` (#57): `Menu`, `.context_menu(...)` on an element, `MenuButton`, `Popover`, and one overlay per window. Part B, the text inputs' default menu, comes later.

Without `CONTEXT_MENU_TOUR=1`, it does nothing.

## Running it

```sh
CONTEXT_MENU_TOUR=1 YARD_LIFECYCLE=debug cargo run -p yard dev
```

## The card

- **"Right-click for file actions":** a target with a right-click menu. Its node is a button named "File actions".
- **"Actions":** a menu button that opens the same menu.
- **"Preview":** a popover with a text input ("Preview text") and a "Done" button.
- **The last event,** under them, starting at "No menu event".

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
| Right-click | Right-click the target. On macOS, also Control-click it, and release Control before the mouse button. | The menu opens at the pointer, never under it. The trace has `menu-open{id=context-menu, via=pointer}`. |
| Keyboard open | `tab` to the target and press `shift-f10`, and the Menu key on Windows and Linux. | The menu opens at the target's corner with "Rename" selected. The trace has `via=keyboard`. |
| Menu button | Click "Actions", then click it again. Press `enter`, `space`, and `down` on it. | The menu attaches under the button. A second click closes it. Each key opens it. The trace has `via=button`. |
| Keys | In the open menu, press `down` and `up`, `home` and `end`, and type `d`. | Selection wraps and skips "Delete", the separator, and the header. Typing `d` moves to "Date". |
| Run | Select "Date" and press `enter`. Open it again and check "Name". | The menu closes, the last event reads "Sorted by date", then "Sorted by name", and the check mark moves. The trace has `menu-run{id=…, item=<index>}`, never a label. |
| Rename | Run "Rename" from the target's menu. | The last event reads "Renamed": the action ran in the target's focus context. |
| Submenu | Move to "Share" and press `right`, then `left`. Hover "Share", then move the pointer to "Mail" across "Date". | `right` opens the submenu with focus on "Mail"; `left` closes it with focus back on "Share". Hovering opens it after a short delay, and the diagonal move keeps it open. "Mail" sets "Shared by mail". |
| Closing and focus | Close the menu with `escape`, with `tab`, with `shift-tab`, with `f6`, and by clicking outside. | `escape`, `tab`, and running an item return focus to where it was. A click outside closes the menu and reaches what was clicked. The trace has `closed menu {reason=…}` at `debug`. |
| Popover | Click "Preview", press `tab`, type, then press "Done". Open it again and press `escape`. Open it again and `tab` past "Done". | The popover is at least 200 px wide, so the input shows its placeholder. Focus moves into it and back to "Preview" on "Done" and `escape`. Leaving it with `tab` closes it. The trace has `popover-open{id=context-tour-popover}`. |
| One overlay | Open the menu, then click "Preview". Then open the popover and right-click the target. | Opening one closes the other. Only one overlay is ever drawn. |
| Accessibility | Read the tree with Accessibility Inspector or VoiceOver. | The menu is a menu; items are menu items, "Name" and "Date" with their checked state, "Delete" disabled; the selected item is focused. The popover is a dialog named "Preview". |

## Known limits

- **The accessibility action `ShowContextMenu`.** The target's node carries it, but AccessKit at the pin does not pass it to macOS, Windows, or Linux, so VoiceOver's VO-Shift-M (`AXShowMenu`) does nothing. Use `shift-f10` instead.
- **The expanded and popup state** of "Share" and "Actions" is not announced on macOS, for the same reason.

Turning on VoiceOver changes a system setting. Do it on a machine where that is fine.
