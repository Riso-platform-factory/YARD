# context-menu: menus and popovers for any element

<p><img src="../images/tours/context_menu_tour.gif" alt="Context menu tour: Right click the file target, select Date with the keyboard, and close the menu" width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Context menu</b>: Right click the file target, select Date with the keyboard, and close the menu.</sub></p>

YARD has a dropdown and bar-item popups, but no right-click menu, no menu that a button opens, and no general popover. A text field has no cut/copy/paste menu. Every desktop platform has these, and screen readers and keyboard users expect them.

The research behind this contract is kept by the lead. Its sources:
- YARD's `dropdown.rs`, the window-bars popups (`yard_shell` `items.rs`), `ModalLayer`, `RovingGroup`, and the text inputs;
- Zed at the pin: `ui::ContextMenu`, `PopoverMenu`, `RightClickMenu`, and the editor's context menu, as design only (GPL);
- GPUI's `deferred`, `anchored`, and the `ManagedView` pattern;
- AppKit `NSMenu`, WinUI `MenuFlyout`, GTK `GtkPopoverMenu`, Electron `Menu.popup`, and the WAI-ARIA menu and menu button patterns.

## What YARD writes

- **GPUI-drawn menus, not native ones.** GPUI at the pin has no native popup-menu API on any system. A GPUI-drawn menu works the same on macOS, Windows, and Linux, follows the theme, and runs in headless tests, as Zed's does.
- **A menu engine of `yard_ui`'s own,** not a wrapper of Zed's `ui::ContextMenu`. Wrapping it would keep its gaps:
  - icons outside the product icon theme;
  - no scrolling to the selected row;
  - disabled rows not marked disabled for screen readers;
  - no popup flag on submenu rows;
  - no type-ahead.

  `Dropdown` keeps its own menu.

## The menu

```rust
Menu::new("file-actions")
    .action("Rename", Box::new(Rename), Some(focus.clone()))
    .action_disabled("Delete", Box::new(Delete), None, !can_delete)
    .separator()
    .header("Sort by")
    .check("Name", sort == Sort::Name, |window, cx| { /* … */ })
    .check("Date", sort == Sort::Date, |window, cx| { /* … */ })
    .separator()
    .submenu("Open with", |menu| menu.entry("Editor", |window, cx| { /* … */ }))
```

**Items:**
- an action, dispatched to a focus context when given;
- an entry with a closure;
- a check item;
- a header;
- a separator;
- one level of submenu. A submenu inside a submenu is left out when the menu is built, with one `ERROR` that names the menu.

**Each item may have:**
- a label;
- an optional icon (`IconId`, through the product icon theme);
- a disabled state;
- a key hint. For an action it is resolved in its focus context, as the menu bar does.

**Keys** (in the `Menu` context, through `yard_keymap`):
- `up`/`down` move and wrap, skipping headers, separators, and disabled items.
- `home`/`end` go to the first or last item.
- `enter` and `space` run the item and close the menu, or open a submenu.
- `right` opens a submenu, and `left` closes it.
- Letters move to the next item whose label starts with them, without regard to case. Letters typed within 700 ms of each other are one prefix, as in the tree: a row that still matches the longer prefix stays selected, else the next match below it is chosen; the same letter again goes to the next match; any other move drops the prefix. `space` always runs the item.
- In a menu opened with the pointer no row is selected: `down`, `home`, and the letters start at the first item, `up` and `end` at the last, and `enter`, `space`, and `right` do nothing until a row is selected.
- `escape` closes the submenu or the menu without reaching an enclosing modal.
- `tab` closes the menu.

The selected row scrolls into view in a long menu.

**A menu that stays open.** `Menu::persistent(id, window, cx, |menu, window, cx| …)` takes the function that builds its rows:
- a check row runs and leaves the menu open, in a submenu too; the function is then called again, so the rows show the new state;
- an entry or an action runs and closes the menu, as in any menu;
- a row with the same label is the same row: the selection, a screen reader's focus, and a click on the rows as they were drawn go on to it. When the selected row is gone, the nearest one that can be selected takes its place;
- the menu keeps its scroll position;
- when the choice closes the menu or opens another one, the function is not called.

**Pointer:**
- hover selects;
- a click runs the item;
- a submenu opens on hover, with a short delay and a tolerance toward it;
- a click outside closes the menu and reaches what was clicked.

**Accessibility:**
- the menu is `Role::Menu`;
- items are `Role::MenuItem` or `Role::MenuItemCheckBox`, with their name, key shortcut, and toggled state;
- the selected item is the active descendant;
- disabled items are marked `Disabled`;
- submenu rows have a popup flag and their expanded state. `accesskit_macos` 0.26.3 does not pass these two on, so VoiceOver does not announce them.

## Opening a menu or a popover

**Right-click menus:**
- `.context_menu(|menu, window, cx| …)` on an element opens a menu on right-click (and Control-click on macOS). The element needs an id and a role: GPUI emits no accessibility node for an element without a role, so the menu could not be reached from a screen reader's tree.
- `shift-f10`, or the Menu key on Windows and Linux, opens it on the focused element.
- The accessibility action `ShowContextMenu` opens it too. The target's node carries the action, but AccessKit at the pin (`accesskit_macos` 0.26.3, `accesskit_windows` 0.34.0, `accesskit_atspi_common` 0.19.1) does not pass it on to any system: VoiceOver's `AXShowMenu` does nothing. A screen reader user opens the menu with `shift-f10` or the Menu key (`TODO(context-menu)`: check again after an AccessKit update).

**Menu buttons and popovers:**
- `MenuButton::new(id, label)` is drawn as a `Button` in its default style, and opens a menu on click, `enter`, `space`, or `down`. Its node has a popup flag and its expanded state.
- `Popover::new(id, trigger, |window, cx| view)` anchors any `ManagedView` to its trigger. Focus moves into it, and returns to the trigger when it closes. It closes on `escape`, a click outside, or its `DismissEvent`, and with the reason `trigger-removed` when its trigger is no longer drawn.

**Placement:**
- A right-click menu opens at the pointer.
- A keyboard-opened menu opens at the caret in a text input, or at the focused element's corner.
- A button's menu or popover attaches to its trigger. A popover follows it when it moves, scrolls, or the window is resized; a context menu stays where it was opened.
- Near a window edge, it flips to the other side of the pointer or the trigger, keeping an 8-pixel margin. It never slides under the pointer.
- It is limited to the window, and scrolls when taller.

**One overlay per window:**
- A menu, a popover, or a bar-item popup.
- Opening one closes the others.
- Opening a modal closes any of them.
- A menu opened inside a modal stays above it, and `escape` closes the menu first.
- A context menu opened from inside a popover (for example, a text field's menu) stays above the popover instead of closing it. `escape` closes the menu first and returns focus into the popover. A click outside both closes both. A menu button inside a popover still replaces the popover with its menu, and `escape` then returns to the popover's trigger.

**Focus:**
- Focus moves into the menu on open.
- It returns to the element that had it when the menu closes by `escape`, by running an item, or by `tab`.
- A click outside leaves focus where the click put it.
- Closing never takes the focus from another control that is shown: focus goes back only from the overlay itself, from nowhere, or from something no longer drawn.

**When a menu or a popover closes without being asked:**
- The focus went to something else in the window (reason `focus-out`). A popover stays while its trigger was focused by the pointer, or while a menu is open above it.
- The window has no room for it (`no-room`). The focus goes back as with `escape`.
- The window stopped being the active one (`window-inactive`): a context menu, a menu button's menu, a dropdown, and the application menu close, with their submenus. The focus goes back inside the window, so it is there when the user returns. A popover and a bar-item popup stay open with their content, since they may hold typed text. A menu opened in a window that is not active stays until the window was active and is left.

The first two are checked once after each drawn frame, for the overlay on top; drawing an overlay never closes it.

**Extension-level:** `ext.show_context_menu(window, cx, position, menu)` opens a menu in the window's overlay, for a view that draws its own targets. Contributed menu items, where one extension adds items to another's menu, merge in a stable order; an extension removes only its own items, and an extension turned off at startup contributes nothing.

## The text inputs' default menu

`TextInput`, `TextArea`, `TextField`, and `NumberField` get a default context menu:

| Item | Enabled when |
|---|---|
| Undo | something to undo, not read-only, not composing |
| Redo | something to redo, not read-only, not composing |
| Cut | a selection, editable, not masked |
| Copy | a selection, not masked |
| Paste | editable (the clipboard is not read to decide) |
| Select All | the value is not empty |

- **Disabled inputs** open no menu.
- **The items** run the input's own actions in its focus context, so they behave and log as the keys do.
- **Right-click:** inside the selection keeps it; elsewhere moves the caret there first.
- **`TextField`:** its padding opens the same menu as its input.
- **`NumberField`:** its menu does not commit the draft. It commits when focus leaves the field and its menu.
- **Callers can change it:** `.context_menu(false)` turns it off, and `.extend_context_menu(|menu, window, cx| …)` adds items after the defaults.
- **Strings:** the item labels come from `yard_ui` locales.

## Logging

| Group | When |
|---|---|
| `menu-open{id, via}` | a menu opens; `via` is `pointer`, `keyboard`, `button`, `accessibility`, or `extension` |
| `menu-run{id, item}` | an item runs; `item` is its index, never its label when the label comes from user data |
| `popover-open{id}` | a popover opens |

- **Closing:** one `debug` line with the reason.
- **Per frame:** hover and moving through items log only at `trace`.

## Tests

- **Menu keys:**
  - wrapping and skipping;
  - home and end;
  - type-ahead;
  - submenus with `right` and `left`;
  - `escape` inside a modal;
  - `tab`.
- **Pointer:** hover, click, a submenu, and an outside click that reaches its target.
- **Opening:**
  - right-click and Control-click;
  - `shift-f10` and the Menu key;
  - `ShowContextMenu`;
  - a menu button and a popover.
- **Placement:** flipping at each edge, the margin, and scrolling when taller than the window.
- **One overlay:** opening a second closes the first; a bar-item popup and a modal interact as above.
- **Focus** in and back, per closing reason.
- **Accessibility** of the menu, its items, a menu button, and a popover trigger.
- **Text inputs:**
  - the item states in each mode (normal, read-only, masked, disabled, composing);
  - right-click inside and outside the selection;
  - `TextField` padding;
  - `NumberField` keeps its draft;
  - opt-out and extension.
- **Logging,** in a file of its own, run 20 times. No label from user data appears in it.

### The test extension

`examples/context_menu_tour`. With `CONTEXT_MENU_TOUR=1`, it shows a card with:
- a target with a right-click menu (actions, a check group, a submenu, a disabled item);
- a menu button;
- a popover holding a text field and a button;
- a text field and a text area with their default menus;
- the last menu event.

## Stages

- **New parts,** written in `src/dev/` and promoted after review (`4f88e02`): `yard_ui/menu`, `yard_ui/popover`, `yard_ui/text_menu` (the inputs' default menu), and `yard_shell/context_menu` (`ext.show_context_menu`).
- **Production parts changed,** stamped after review:
  - `yard_ui/text_input`, `yard_ui/text_area`, `yard_ui/text_field`, and `yard_ui/number_field` (the default menus);
  - `yard_ui/theming` (the `Menu` keys);
  - `yard_shell/shell` (one overlay per window, `ext.show_context_menu`);
  - `yard_ui/modal_layer` (the window overlay, and `render_menu_overlay(root, …)`, whose root every host passes);
  - `yard_ui/button`, `yard_ui/dropdown`, and `yard_app/startup`.

## Parts

- **A:** `Menu`, `MenuButton`, `Popover`, `.context_menu`, the keys, placement, one overlay per window, accessibility, and `ext.show_context_menu`.
- **B:** the text inputs' default menu.

## Not in this slice

- Native OS menus.
- Contributed menu items between extensions.
- Moving `Dropdown` onto `Menu`.
- Submenus deeper than one level.
- Radio menu items.
- Spell-check suggestions (#78).
