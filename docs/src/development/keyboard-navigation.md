# keyboard-navigation: every control reachable from the keyboard

<p><img src="../images/tours/keyboard_nav_tour.gif" alt="Keyboard navigation tour: Move keyboard focus through the button, icon button, and switch" width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Keyboard navigation</b>: Move keyboard focus through the button, icon button, and switch.</sub></p>

Today, almost nothing in YARD is reachable with `Tab`:

- only a `Switch` with `on_toggle` and a `Dropdown`'s trigger set a tab index;
- nothing binds `tab` or `shift-tab`;
- buttons are not focusable;
- a modal does not keep the focus.

The window's bars and side bar views (#54) need keyboard navigation, so this slice comes first.

## Design

- **GPUI already has what is needed** at the revision YARD uses, so YARD binds it and applies it to its controls, without forking anything:
  - `TabStopMap`;
  - `FocusHandle::tab_index`/`tab_stop`;
  - `tab_group`, `focus_visible`;
  - `Window::focus_next`/`focus_prev`/`last_input_was_keyboard`;
  - `Enter`/`Space` activation of a focused element.
- **Zed's and VS Code's behavior,** and WAI-ARIA's practices for dialogs, toolbars, tabs, and menus:
  - `Tab` moves between controls and groups;
  - arrows move inside a group;
  - a dialog keeps the focus until it closes.
- **The sources** are in the proposal and the research (`~/riso-codex/out/keyboard-navigation-research.txt`).

The slice is built and committed in two parts.

## Part A: traversal, rings, activation, and modals

### Keys

- **`tab`** is bound to `yard::FocusNext` and **`shift-tab`** to `yard::FocusPrevious`, in the shell's context. They call `Window::focus_next`/`focus_prev`, and the order wraps around.
- **Every enabled interactive control is a tab stop, on every system:** `Button`, `IconButton`, `Switch`, `Dropdown`'s trigger, `TextInput`, and the window's own controls drawn by YARD where it draws them.
  - On macOS, YARD does not follow the "Keyboard navigation" system setting, as VS Code and Zed do not.
  - Window caption buttons (close, minimize, zoom) are not in the order.
- **A disabled control** keeps its handle but is not a tab stop, so `Tab` skips it and disabling a focused control does not move the focus.
- **The order is the order of drawing.** Controls take `tab_index(0)`, and regions (the title bar, the tab bar, the status bar, the modal layer, a node's content) are `tab_group`s. No positive index is written by hand. GPUI sorts by group path before drawing order, so a group nested inside a region (a tab bar inside a title bar contribution) must not move that region's controls after later regions: the visible order on screen, title bar, then body, then status bar, is the order of `Tab`.
- **`Space` and `Enter`** activate the focused `Button`, `IconButton`, `Switch`, and `Dropdown` trigger, as a click does. GPUI already does this for a focused element with a click handler.
- **`TextInput`:**
  - `Tab` moves the focus and never inserts a tab character;
  - pasted text keeps its tabs as spaces, as today;
  - `Enter` keeps its current meaning.
- **An open `Dropdown` menu:**
  - `Space` chooses, as `Enter` does;
  - `Home` and `End` go to the first and last item;
  - `Tab` and `Shift+Tab` close the menu, and the focus stays on its trigger;
  - `Escape` closes it, as today, even in the frames before the menu has taken the focus: an `Escape` pressed while a menu is opening closes the menu, never the modal around it.
- **The command palette:** `Tab` and `Shift+Tab` do nothing, and the focus stays in its query. Up and Down, `Ctrl+P` and `Ctrl+N`, Page Up and Page Down move the selection.

### Focus rings

- **Drawn only after keyboard use:** a focused control draws a ring in the theme's new `Palette::border_focused` (from Zed's `ThemeColors::border_focused`). GPUI's `focus_visible` or `last_input_was_keyboard` decides, so a mouse click shows no ring.
- **The layout never shifts:** the ring is drawn without changing the control's size, by keeping a transparent border of the same width or by an overlay.
- **One element per control** tracks the focus handle, the one that has the accessibility role (#19). The ring is drawn by that element or around it, never by a second element tracking the same handle.
- **Mouse clicks do not move focus:** a click on a toolbar or tab bar button keeps the focus where it is, as Zed's buttons do (`prevent_default` on mouse down), also when the button is disabled or has no click handler.

### Modals

- **`ModalLayer` keeps the focus inside the open modal,** including controls inside groups nested in it, such as a tab bar:
  - `Tab` from its last stop goes to its first, and `Shift+Tab` from its first goes to its last;
  - a modal with no tab stop keeps the focus on itself, with no loop.
- **When the modal closes,** the focus returns to what had it before. If that is gone, it goes to the shell's root.
- **`Escape`** closes the modal, as today, unless an open menu inside it closes first.

### The settings editor

- `Tab` goes through its section list, then each field of the open section in order: inputs, switches, dropdowns, and the "Reset" buttons.
- The field with the focus is scrolled into view.

## Part B: arrows inside groups

Tab bars and lists are one tab stop each: the arrows move inside them ("roving tab index"), and `Tab` leaves them. A toolbar groups its controls, each its own stop, and adds arrow keys between them.

- **`TabBar` (`yard_ui`) and the shell's tabs:** the arrows, `Home`, and `End` move only among the tabs that can be selected (that have a selection callback), skipping the others; a bar with none ignores the arrows, and the focus stays on the selected tab.
  - `Left` and `Right` move between tabs and select them as they move;
  - a click on a tab, or the next and previous tab keys, put the focus in the content of the layout tab instead ([Focus in tabs](../layout.md#tab-bar-behavior));
  - `Home` and `End` go to the first and last;
  - `Tab` enters the bar on the selected tab.
- **`List` (`yard_ui`) with focusable rows and an explicit id:** a list without an id keeps its earlier behavior, with no roving and no id scope, so two lists made at the same place never share state. A list without an id inside one with an id is not roved by it either.
  - `Up` and `Down` move;
  - `Home` and `End` go to the ends;
  - `Enter` and `Space` activate the row.

  The settings editor's section list uses it.
- **Toolbars:** `yard_ui::Toolbar` is public, a group with the accessibility role `Toolbar` and a label. `StatusBar` is built on it, and later bars use it.
  - **Each enabled control inside it is its own tab stop,** in drawing order, where the toolbar is drawn. This includes controls drawn by descendant views and by views GPUI caches and replays. `Tab` and `Shift+Tab` go through them like any other controls.
  - **`Left` and `Right` move between its controls** (`Button`, `IconButton`, `Switch`, `Dropdown` trigger) and stop at the ends. A `TextInput` inside keeps its arrows for its text.
  - **Why not one stop for the whole toolbar,** as WAI-ARIA recommends: GPUI at the pinned revision replays a cached view's tab stops privately, so a toolbar cannot make its members' stops depend on which member was used last without changing GPUI. A first attempt, which redirected the focus with a keystroke hook, broke accessibility focus and `Tab`-prefixed shortcuts. `TODO(keyboard-navigation): make a toolbar one tab stop. Unblocked when GPUI lets an element set the tab stops of cached descendants.`
- **A control the application writes itself** (#165) joins a toolbar and a list row as YARD's own controls do, through `yard_ui::CustomControl`:

  ```rust
  CustomControl::new("pin", focus_handle.clone(), "Pin")
      .disabled(!can_pin)
      .on_click(|window, cx| { /* pin */ })
      .child(Icon::new(IconName::Pin))
  ```

  - It is a container: `ParentElement` and `Styled`, drawn as the application styles it. It draws the focus ring after keyboard input, as every control does, and never after the mouse.
  - Inside a `Toolbar` it is a tab stop of its own, and `Left` and `Right` move to and from it as between `Button`s. Inside a list row it is one of the row's controls ([list-row-controls](./list-row-controls.md)).
  - `enter`, `space`, a click, and the accessibility `Click` call `on_click` once. It is `Role::Button` with the label as its name.
  - Disabled: no tab stop, no click, no key, no accessibility action, and `Disabled` on its node.
  - It adds no log group of its own: the toolbar's and the row's traces are kept, and its click runs in a `custom-control-click{id}` span at `debug`.
- **Arrows never leak:** arrows inside a `TextInput` keep their text meaning, because the input's context is deeper.

## Logging

- **Focus movement happens on every keystroke,** so it logs at `trace!`, with no group per keystroke:
  - `trace!(direction, "focus moved")` in the shell;
  - `trace!(direction, wrapped, "modal focus moved")` in the modal layer;
  - `trace!(index, "roving focus")` in composites.
- **Existing groups stay as they are:**
  - `keys-bind`, which now counts the new bindings;
  - `modal-show` and `modal-hide`, with `debug!("focus restored")`, or `debug!("focus fell back to shell")` when the earlier focus is gone;
  - `focus-change{node}`;
  - `button-click`.

## Tests

Written first, by a worker who does not write the code, with `yard_test`'s `TestApp`:

- **`press_key`:** GPUI's `simulate_keystrokes` sends key-down only, and `Space`/`Enter` activation needs key-up too, so `yard_test` gains a `press_key(&mut visual, "space")` helper that sends both.
- **Part A:**
  - the order across `Button`, `IconButton`, `Switch`, `Dropdown`, and `TextInput`, forward and backward, wrapping, and skipping disabled controls;
  - `Space` and `Enter` activating each control;
  - no tab character in a `TextInput`;
  - the ring drawn after `Tab` and not after a click, with the control's size unchanged;
  - the modal trap both ways, a modal with no stop, and focus restored or falling back on close;
  - the open `Dropdown` menu's keys;
  - the palette's `Tab`;
  - the settings editor's order;
  - logging at `trace!` only, and the `keys-bind` count.
- **Part B:** each composite's arrows, `Home`/`End`, entering and leaving with `Tab`, selection following focus in tabs, and arrows inside a text input untouched.
- **Logging tests** in files of their own, run 20 times.

### The test extension, `examples/keyboard_nav_tour`

In `cargo run -p yard dev` it is the **Keyboard navigation** tab, opened from the Tours list or with **Tours: Open Keyboard navigation**; it does nothing until the tab is first selected, and `KEYBOARD_NAV_TOUR=<case>` opens the tab on that case at startup. With a case, it shows a page of controls:
- `controls`: one of each control, one disabled;
- `modal`: a button opening a modal with fields, and one opening a modal with no field;
- `composites` (part B): a tab bar, a list, and a toolbar.

The lead drives it from the keyboard and checks the rings, the order, and VoiceOver's focus.

## Stages

- **`yard_ui/custom_control`** (#165) is a new production part, stamped after review. `Button`, `Switch`, and `Dropdown` keep their own code; moving them onto it is not in this change.
- **Production parts are changed in place** and stamped again after each part's review, by the standing approval:
  - `yard_ui`: `button`, `switch`, `dropdown`, `text_input`, `list`, `tabs`, `title_bar`, `status_bar`, `modal_layer`, `theming`;
  - `yard_shell/shell`;
  - `settings_editor/editor` and `command_palette/palette`;
  - `yard_test/harness`.
- **The tour** is listed in `app/yard/src/dev/review.rs` while under review.

## Not in this slice

- Following macOS's "Keyboard navigation" setting.
- A Windows and GNOME style `Ctrl+Tab`/`F6` to jump between major regions; no row plans it (`ctrl-tab` selects the next page tab).
- Keyboard navigation of side bar views and bar items (#54). They use part B's patterns.
