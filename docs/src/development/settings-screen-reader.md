# settings-screen-reader: Settings and text inputs for screen readers

Stability row S34 (design review finding U1) with [YARD#25](https://github.com/Riso-platform-factory/YARD/issues/25). Someone using a screen reader can open Settings, hear what each field means, fix a refused value, and leave Settings, on every system. On Linux, an AT-SPI client (Orca) can read the text in a text input, with its caret and selection.

## Problem

- An editable Settings field exposes its title only. Its help line and its error are drawn as plain labels, outside the accessibility tree, so a screen reader hears "Font size" but never "Must be between 8 and 72".
- A refused value is not reported: the field does not become invalid, and nothing is announced.
- On Linux, a `TextInput` has only the `Accessible` and `Component` interfaces over AT-SPI: no `Text` or `EditableText`. AccessKit gives `Text` only to a node with `TextRun` children (#25). The pinned AccessKit has no `EditableText` at all ([YARD#83](https://github.com/Riso-platform-factory/YARD/issues/83)). `TextArea` already builds those children.
- When the command palette's highlighted command changes, a screen reader does not hear the new command.

## Contract

1. **Text runs for a single-line input.** `TextInput` exposes its text as one `TextRun` child built through `a11y_synthetic_children`, using the same model as `TextArea` (`A11yRuns`):
   - the child carries the value, character lengths, positions, and widths from the shaped line;
   - the parent carries `text_selection` (anchor and focus as run positions), updated on every caret or selection change.

   It supports `SetTextSelection` (the caret moves and the input's own selection follows) and `ReplaceSelectedText` (the same path as typing, so validation, `on_change`, and undo apply). `SetValue` keeps working as today.
   - **Offsets:** character offsets are graphemes. UTF-16 and UTF-8 positions are converted at the boundary. Combined marks (Vietnamese), emoji sequences, and an empty input all map both ways without panicking.
   - **Masked input:** a password input exposes one bullet per grapheme as its run text and its value, as it does today. The real text never appears in a run, a label, a description, or a log line. `ReplaceSelectedText` still works.
   - **IME:** while an IME composition is open, the run shows the committed text only, and the selection is the caret at the composition's start.
   - The `TODO(text-input-atspi-text-runs)` lines and their link to #25 are removed.
2. **Settings fields say what they mean.** Each editable field's control has:
   - its title as its name;
   - its help line as its description;
   - the current error, if any, as part of the description, after the help.

   This holds for every control a field can use, the Dropdown and ComboBox included, and for the nested properties of an object, which take their own schema title and help. A refused value sets the control's invalid state until the value is accepted or reset. Locked fields keep the managed-row treatment they have now (name, value, and the lock reason).
3. **Announce what changed, once.** Through the live region YARD already uses for toasts (`feedback`), Settings announces each of these once, politely:
   - a refused write (the error text);
   - a reset ("<title> reset to default");
   - a section repaired by S33 ("<section> reset").

   The announcement queue never contains the field's value.
4. **The palette's highlighted command.** The palette input exposes the highlighted option as its active descendant. The listbox and its options keep the roles they have now. Options publish zero-based AccessKit positions; the listbox carries the full result count, including zero when empty. Native adapters convert positions to one-based values, so when the highlight moves, its name and position ("Open Settings, 3 of 12") are what a screen reader reads. The existing "No matches" announcement stays.
5. **Focus round trip.** Opening Settings focuses the search field (S33). Escape returns focus to the control that had it before. After a reset or a repair, focus stays on the field or section that was reset; when the field is no longer drawn, it goes to the nearest one that is, never to a control that is gone.
6. **One producer for the Settings nodes.** `yard_ui` builds the accessibility nodes of the controls Settings uses through one producer (`yard_ui/a11y_producer`): `Button`, `Switch`, `Dropdown`, `TextInput`, `TextArea`, focusable list items, labels, the Settings page heading and field groups, and the toast live region. The same output goes to GPUI and to the test recording. Tabs, the tree view, the data table, and the virtual list keep their own paths and their own `debug_a11y_snapshot` seams. A toast is announced in one frame (Polite or Assertive), then set to Off, so a redraw never announces it again.
   - **Tests.** `yard_ui::debug_enable_production_a11y` and `yard_ui::debug_take_production_a11y_updates` (doc-hidden) record what the producer handed to GPUI, one `TreeUpdate` per frame, with the NodeIds production uses. They act only in tests: in an app they change nothing, and nothing is recorded or copied while recording is off.
   - **What they cannot see.** GPUI's headless test window drops accessibility updates, so the window root, the tree focus, and the parent links GPUI assembles are not captured (`TODO(a11y-headless-capture)`, [YARD#82](https://github.com/Riso-platform-factory/YARD/issues/82)). Tests check focus through the native focus handle instead.

## Tests

- **TextInput tree, headless:**
  - the `TextRun` child exists with the expected value, lengths, positions, and widths for ASCII, Vietnamese with combining marks, an emoji sequence, and empty text;
  - selection updates after keyboard moves;
  - `SetTextSelection` and `ReplaceSelectedText` act like the keyboard, and undo reverts them;
  - a masked input never exposes its real text in any node;
  - an IME composition is not exposed.
- **Linux AT-SPI** (runner, Xvfb with an AT-SPI bus):
  - the "Name" input in the accessibility tour exposes the `Text` interface;
  - `GetText`, `GetCaretOffset`, and `SetSelection` round-trip;
- **Settings tree, headless:** for a field with help and a refused value: the name, the description (help, then error), and the invalid flag; then cleared after a valid value. A reset and a repair each produce one announcement that contains no value.
- **Palette:** the active descendant follows Up and Down and the filter; the active option's name and position are exposed.
- **Focus:** Escape from Settings returns focus to the previous control; reset keeps focus on its field.
- **Logging:** the producer logs only counts, at TRACE (`prepared accessibility nodes`, `recording accessibility nodes`). A test checks that no settings value, map key, input text, or announcement text reaches a log line, run 20 times.

## Parts

- `yard_ui/a11y_producer` (new), `yard_ui/text_input` and `yard_ui/text_area` (runs, selection, actions), `yard_ui/button`, `yard_ui/dropdown`, `yard_ui/switch`, `yard_ui/list`, `yard_ui/text`, and `yard_ui/toast_layer`.
- `settings_editor/editor` (descriptions, invalid state, announcements, focus).
- The palette's active descendant comes from `yard_ui/text_input` (the palette input carries it); `command_palette` itself is unchanged.

Docs: `accessibility.md` (the text-input row), `settings.md`, and the wiki's Accessibility page.

## Not in this row

- Disabled state (`TODO(accesskit-disabled-buttons-atspi)`, waiting on GPUI).
- `EditableText` on Linux (`TODO(atspi-editable-text)`, [YARD#83](https://github.com/Riso-platform-factory/YARD/issues/83)): the pinned AccessKit adapter does not implement it. A screen reader inserts text through `SetValue` or typing.
- Capturing the tree GPUI really publishes in a headless window ([YARD#82](https://github.com/Riso-platform-factory/YARD/issues/82)), waiting on GPUI.
- Speech recorded from VoiceOver, Narrator, or Orca on installed products. Those are checked by a person; the runner checks the tree and the interfaces.
