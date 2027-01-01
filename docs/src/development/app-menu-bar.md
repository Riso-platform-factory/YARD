# app-menu-bar: the application's menus in the title bar

<p><img src="../images/tours/app_menu_bar_tour.gif" alt="Application menus change language live" width="960" /></p>
<p><sub><code>APP_MENU_BAR_TOUR=1 cargo run -p yard dev</code>: Switch the menu labels to Vietnamese, then back to English. Native macOS menus appear in the system menu bar outside the window.</sub></p>

On macOS, an application's menus (`set_menus`) appear in the system menu bar. GPUI at the pin stores them on Linux and Windows and draws nothing, so a YARD application there has no menu bar. Its commands can be reached only by key bindings and the command palette.

`app-menu-bar` draws the same menus in the title bar on Linux and Windows, with the keyboard conventions of those systems.

The research behind this contract is kept by the lead. Its sources:
- YARD's menu definition and install path (`yard_app` `install_menus`, `yard_shell::set_menus`), the title bar of `window-bars`, and `yard_ui::Menu` from `context-menu`;
- GPUI at the pin: `set_menus` and `get_menus` per platform, and the bare-`alt` keystroke it synthesizes;
- Zed's `ApplicationMenu`, as design only (GPL);
- the Windows menu bar, GTK `GtkPopoverMenuBar`, Qt `QMenuBar`, Electron's `Menu`, and the WAI-ARIA menubar pattern.

## What YARD draws

- **On Linux and Windows, always.** The bar shows every top-level menu the application passed to `set_menus`, in order, with their names.
- **On macOS, nothing.** The native menu bar stays. In a dev build, the tour can force the drawn bar on macOS for review (`APP_MENU_BAR_TOUR=1`). Production never does.
- **The bar follows `set_menus`.** `yard_shell::set_menus` already installs the menus on every startup, language change, and keymap rebuild. It now also redraws the bars, because GPUI raises no event for it.
- **Items:**
  - actions, with their checked state and the key hint resolved in the focus context;
  - separators;
  - submenus.
  - `SystemMenu` items (macOS Services) are skipped, as the tray skips them.
  - Repeated, leading, and trailing separators are collapsed, and empty submenus are dropped.
- **Disabled items:**
  - an item marked `disabled`;
  - an action that is not available where focus was before the menu opened, or globally. For example, Edit → Copy is disabled when no text input is focused, as macOS does with `validateMenuItem:`.
  - A top-level menu marked `disabled` is drawn disabled and does not open.

## Where it sits

- **At the start of the title bar's left group:** after Linux's left caption buttons, and before the extension items and the left side bar toggle (`window-bars`, "The title bar's three groups").
- **Collapsed when there is no room.** When the menus do not fit, which happens in a narrow window or in `Meet::Joined` with an open left side bar, the whole bar becomes one button, "Application menu", with a menu icon.
  - Its menu lists the top-level menus as submenus.
  - A submenu inside one of them is shown inline under a header, because `yard_ui::Menu` has one level of submenu.
  - Every command stays reachable.
- **Pointer handling.** Clicking a menu never drags or maximizes the window: the buttons occlude on Windows and stop the mouse down. The empty title bar around them still drags.

## Pointer

- A click opens a top-level menu, and a second click closes it.
- While one menu is open, hovering another top-level menu opens it instead.
- A click outside closes the menu, as for any overlay. Switching to another window or application closes it and leaves the bar.
- One overlay per window applies: an open menu closes a bar-item popup, a popover, or a context menu, and the reverse. A modal closes it.

## Keys

**Entering the bar** (only on Linux and Windows):
- `f10`, or a tap of `alt` with no other key, focuses the first top-level menu without opening it. Underlines appear.
- `alt` with a letter opens the menu with that access key.
- An `alt` tap that came with a click or a scroll does nothing.
- While a modal is open, none of these keys reach the bar.

**In the bar:**
- `left` and `right` move between menus and wrap;
- `home` and `end` go to the first or last menu;
- `down`, `enter`, and `space` open the focused menu;
- an access-key letter opens its menu;
- `escape`, or `alt` or `f10` again, leaves the bar and returns focus to where it was.

**In an open menu** (`yard_ui::Menu`'s keys; a menu opened with the pointer starts with no row selected):
- `left` and `right` on a row without a submenu open the previous or next top-level menu;
- an access-key letter runs its item, or moves between items when several share it; without a match, type-ahead applies;
- `escape` closes the menu and leaves focus on its top-level menu in the bar. A second `escape` leaves the bar.

Running an item returns focus to where it was before the bar was entered, and runs the action there.

**Precedence:**
- The bar is entered only after the keymap had its turn: a user or extension binding for `f10` or `alt-<letter>` wins.
- `AltGr` is never `alt` here. On Windows it reports `ctrl` as well and is excluded; on Linux it is not `alt`.

**The bar is not in the `tab` order and `f6` does not visit it.** The keys above enter it, as on Windows and GTK.

## Access keys

- **A label may mark its access key with `&`** (`&File`, `E&xit`); `&&` is a literal `&`.
- **Without a mark,** the first letter of the label that no earlier sibling uses is the access key. Siblings are the top-level menus, or the items of one menu.
- **On macOS,** `yard_shell::set_menus` removes the marks before GPUI sees the menus.
- **Underlines.** The access key is underlined while the bar is entered, or while `alt` is held. A modifier key redraws the window only when this changes: `shift` or `ctrl` alone draws nothing. On Windows it is also underlined always when the system's "Underline access keys" setting is on.
- **Matching** is case-insensitive and uses the typed character, so it works in other keyboard layouts and in translated labels.

## Accessibility

- The bar is `Role::MenuBar`, named "Application menu", and horizontal.
- Each top-level menu is `Role::MenuItem`, with:
  - its name without the mark;
  - its position in the set;
  - a popup flag and its expanded state;
  - `Disabled` when the menu is disabled;
  - the `Click`, `Expand`, and `Collapse` actions.
- The open menu is `yard_ui::Menu`'s, unchanged.
- The pinned AccessKit adapters do not pass access keys, keyboard shortcuts, the popup flag, or the expanded state to AT-SPI or macOS. Windows UIA gets the popup flag and expanded state. This is recorded, as in `context-menu`.

## Changes to `yard_ui::Menu`

- **A checked action:** an action row with both a check mark and its key hint.
- **Access keys:** an underline when shown, and activation by letter.
- **Edge callbacks:** `left` and `right` at a row without a submenu tell the owner (the bar) instead of doing nothing.
- **Availability:** an action row can be disabled by the focus context it runs in.

## Logging

| Group | When |
|---|---|
| `menu-bar-build{menus, collapsed}` | the bar's model is rebuilt from `set_menus` (`debug`) |
| `menu-bar-enter{via}` | the bar is entered: `via` is `f10`, `alt`, `access-key`, or `pointer` |
| `menu-open{id, via}`, `menu-run{id, item}` | as in `context-menu`; `id` is `app-menu-<index>` |

Leaving the bar logs at `debug` with its reason. Hover and key movement log at `trace`. No label appears in any log line.

## Tests

- **The model:** menus from `set_menus` drawn in order; separators collapsed; empty submenus and `SystemMenu` dropped; a redraw after a new `set_menus` (a language change); disabled menus and items; availability in the prior focus (Copy with and without a focused text input).
- **Access keys:** `&` marks, `&&`, automatic letters without duplicates, marks removed on macOS (`get_menus` shows clean names there), matching in another layout.
- **Keys:**
  - `f10` and an `alt` tap focus the bar without opening;
  - an `alt` tap after a click does nothing;
  - `alt-<letter>` opens;
  - movement in the bar, and `left`/`right` across menus while one is open;
  - `escape` in two steps;
  - focus back to where it was;
  - an item runs in that focus;
  - a user binding for `f10` wins;
  - `AltGr` is ignored;
  - nothing while a modal is open.
- **Pointer:** click to open and close, hover switching, a click on a menu that does not drag.
- **Placement:** the start of the left group, after left caption buttons; collapse into "Application menu" when too narrow, including `Meet::Joined`; every command reachable when collapsed.
- **One overlay:** with a bar-item popup, a popover, a context menu, and a modal.
- **Accessibility** of the bar and its items.
- **Logging,** in a file of its own, run 20 times.

### The test extension

`examples/app_menu_bar_tour`. With `APP_MENU_BAR_TOUR=1`:
- it sets menus with an `&` mark, an unmarked menu, a checked item, a disabled item, a disabled top-level menu, and a submenu;
- it adds a text input, so Edit's items change state with focus;
- it adds a button that switches the language, to show the redraw;
- on macOS it forces the drawn bar for review.

## Stages

Done. `yard_shell/menu_bar` was written in `src/dev/` and promoted (`5081c94`); the shell registers it in production on Linux and Windows. The production parts it changed (`yard_ui/menu`, `yard_ui/button`, `yard_ui/text`, `yard_ui/title_bar`, `yard_shell/shell`) were stamped after review.

## Parts

- **A:** the drawn bar: model, placement and collapse, pointer, availability, checked items, redraw on `set_menus`, accessibility, and one overlay.
- **B:** the keyboard: `f10`, `alt`, access keys and underlines, movement, and focus return.

Both parts are built. The Windows "Underline access keys" setting is read when a window opens or becomes active; a key event that GPUI marks as preferring character input goes to a focused text input, not to an access key.

## Not in this slice

- Hiding the bar until `alt` (Electron's `autoHideMenuBar`): `TODO(app-menu-bar)`.
- Moving Quit into File on Linux and Windows. The application decides its menus.
- Submenus deeper than one level, beyond the inline headers of the collapsed bar.
- A drawn menu bar on macOS outside the dev tour.
