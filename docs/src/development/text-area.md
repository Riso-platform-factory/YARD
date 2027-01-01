# text-area: a multi-line text input in `yard_ui`

<p><img src="../images/tours/text_area_tour.gif" alt="Text area tour: Focus the notes area and type a short multi-line note" width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Text area</b>: Focus the notes area and type a short multi-line note.</sub></p>

Today `yard_ui::TextInput` is single-line, and an application cannot take a note, a chat message, or a query. `TextArea` is the multi-line input. It wraps, scrolls vertically, and has selection, clipboard, undo, and IME, with the same events as `TextInput`.

The research behind this contract is kept by the lead. Its sources:
- YARD's `text_input.rs` and `text_input/editing.rs`;
- GPUI at the pin: `shape_text`, `WrappedLine`, `EntityInputHandler`, and the AccessKit integration;
- Zed's editor, as architecture only;
- Qt `QPlainTextEdit`, WinUI `TextBox`, HTML `textarea`, and Chromium's edit-key table.

## The component

```rust
let notes = cx.new(|cx| {
    yard_ui::TextArea::new(window, cx)
        .label("Notes")
        .placeholder("Write something…")
        .rows(6)
});
cx.subscribe(&notes, |this, _, event: &TextInputEvent, cx| match event {
    TextInputEvent::Changed => { /* notes.read(cx).text() */ }
    TextInputEvent::Confirmed => { /* cmd-enter or ctrl-enter */ }
});
```

**Builder and setters:**
- `TextArea::new(window, cx)` makes an entity that is `Focusable` and an `EventEmitter<TextInputEvent>`. It uses the same event type as `TextInput`.
- `.label(..)` and `set_label(.., cx)`; `.placeholder(..)` and `set_placeholder(.., cx)`.
- `text() -> &str` and `set_text(.., cx)`.
- `.rows(n)`, for the viewport height in lines. The default is 3, and the parent may constrain it further.
- `.read_only(bool)` and `set_read_only(bool, cx)`.
- `yard_ui::bind_text_area_keys(cx)` registers the default keys through `yard_keymap`, with source `Ui`, beside `bind_text_input_keys`.

**Events:**
- `Changed` is emitted when the value really changes: typing, paste, cut, undo, redo, IME preedit and commit, an accessibility write, and `set_text` with a new value.
- `Confirmed` is emitted by the confirm key (`cmd-enter` on macOS, `ctrl-enter` elsewhere). It is not emitted while composing.

**Text normalization:** one rule applies to every text that enters: `set_text`, typing, paste, the input method, accessibility writes, completion, and spelling suggestions. `TextInput` uses the same rule with its own line breaks and tab ([form-controls](./form-controls.md#textfield)).
- `CRLF`, `CR`, `NEL`, `LS`, `PS`, `VT`, and `FF` become `LF`.
- A tab becomes four spaces.
- Every other control character (`U+0000` to `U+001F`, `U+007F` to `U+009F`) and `U+FEFF` is removed, since it would stay in the value unseen. Zed's editor keeps and draws them, which fits code; a field gives its value to an application.
- Everything else stays, also the zero-width space, the joiners, and the direction marks: Khmer and Thai break lines at `U+200B`, and emoji and several scripts need the joiners.
- Typing, a paste, a completion, or a suggestion that has only removed characters is no edit: the value, the selection, and the undo history stay, and no event is sent. `set_text` and an accessibility write replace the whole value with what is left, and a commit always ends its composition.
- The value keeps its `LF`s.

**Always wrapped:** the text wraps at the viewport's width. There is no horizontal scroll in this slice.

## Layout, scrolling, and the pointer

- **Wrapping:** each logical line (split at `LF`) is shaped with `shape_text` at the inner width into a `WrappedLine`, with one line height taken from the theme.
- **The row index:** the component keeps a row index: logical lines with their byte start, and visual rows with their byte extents.
- **Soft breaks:** a soft break takes no byte, so the caret has a row affinity at a shared offset. Code keeps the row that was clicked or moved to.
- **Caching:** shaped rows are cached by text revision, width, and text style (including the font scale). A caret blink and scrolling do not reshape. Only visible rows are painted.
- **Work per frame** scales with the visible rows, not with the size of the text: selection fragments, row lookups, x positions, the accessibility value, and UTF-16 offsets use per-revision indexes, not scans from the start of the text.
- **Grapheme lookups** (a click, a move, a deletion) use an index of grapheme boundaries built once per text revision and rebuilt after every edit, so a move inside a long run of flags or combining characters no longer rescans the run (20,000 lookups over 8,192 flags: 11.6 s before, under 1 ms after).
- **The viewport** is the area the text area is actually given, clipped to its padding and to its parents, at the top as well as the bottom. Scrolling limits, page movement, and reveal use it, so every row can be scrolled into the visible part.
- **After a deletion:** after Backspace, the caret stays on the visual row where the deleted text was. A forward delete keeps the caret on its row.
- **Right-to-left text** is laid out by GPUI but not edited by direction (#40). A row whose glyphs run backwards never panics; it is treated as one span.
- **The viewport** is `rows × line height` plus padding.
- **Scrolling:**
  - Content taller than the viewport scrolls vertically: by the wheel, by a drag selection past the edge, and by revealing the caret.
  - A reveal moves just enough to show the caret's row. Select all does not scroll, as in Zed.
  - At the scroll limit, the wheel goes on to the parent view.
- **The pointer:**
  - Click puts the caret; shift-click extends.
  - Double-click selects a word; it stops at a hard break. A double-click at the edge between a word and a space or punctuation takes the word: words before punctuation, punctuation before spaces, on either side of the pointer.
  - Triple-click selects a line.
  - A drag selects, and scrolls past the edges, also while the pointer is held still outside. A drag that follows a double or triple click goes on by words or lines and keeps the first word or line selected, also when it goes back past where it started.
  - A drag ends when the button is no longer held, also when the release was lost (a system dialog, another window): the next plain move over the field selects nothing.
- **Selection** is painted as one fragment per visual row. A selected hard break shows a small filled space at the row's end. Without focus, or in an inactive window, it has half its opacity, as in Zed. Its own open context menu counts as focus, and forced colours keep the full colour. `TextInput`, `SelectableRichText`, and `Markdown` follow the same rule.
- **The placeholder** shows while the value is empty, also when focused. It is muted, wraps, and is clipped. It is not part of the value.

## Keys

All keys are bound in the `TextArea` context through `yard_keymap`. Shift with any movement key extends the selection.

| Action | macOS | Windows and Linux |
|---|---|---|
| New line | `enter`, `shift-enter` | `enter`, `shift-enter` |
| Confirm (`Confirmed`) | `cmd-enter` | `ctrl-enter` |
| Character left / right | `left` / `right`, `ctrl-b` / `ctrl-f` (a selection collapses first) | `left` / `right` |
| Word left / right | `alt-left` / `alt-right` | `ctrl-left` / `ctrl-right` |
| Row up / down (keeps the preferred x) | `up` / `down`, `ctrl-p` / `ctrl-n` | `up` / `down` |
| Page up / down (by the viewport's rows) | `pageup` / `pagedown` | `pageup` / `pagedown` |
| Start / end of the visual row | `cmd-left` / `cmd-right`, `ctrl-a` / `ctrl-e` | `home` / `end` |
| Start / end of the text | `cmd-up` / `cmd-down` | `ctrl-home` / `ctrl-end` |
| Delete back / forward | `backspace`, `shift-backspace`, `ctrl-h` / `delete`, `ctrl-d` | `backspace`, `shift-backspace` / `delete` |
| Delete word back / forward | `alt-backspace` / `alt-delete` | `ctrl-backspace` / `ctrl-delete` |
| Delete to the line's start / end | `cmd-backspace` / `cmd-delete`, `ctrl-k` | — |
| Select all, copy, cut, paste | `cmd-a`, `cmd-c`, `cmd-x`, `cmd-v` | `ctrl-a`; `ctrl-c`, `ctrl-insert`; `ctrl-x`, `shift-delete`; `ctrl-v`, `shift-insert` |
| Undo / redo | `cmd-z` / `cmd-shift-z` | `ctrl-z` / `ctrl-y`, `ctrl-shift-z` |
| Focus | `tab` / `shift-tab` move the focus, as for every control | the same |

- **At the first or last row:** on macOS, up moves to the start of the text and down to its end, as native text views do. On Windows and Linux the caret stays where it is.
- **The macOS control keys** do the same in `TextInput`, except `ctrl-p` and `ctrl-n`, which a field of one line does not take. While a completion list is open, `ctrl-p` and `ctrl-n` move in it, as `up` and `down` do. `ctrl-k` removes the text without keeping it for `ctrl-y`; undo brings it back.
- **Movement keys:** movement goes by grapheme. Word movement follows `TextInput`'s classes and crosses lines. Up, down, and page keep the preferred x across short rows. A horizontal move, a click, or an edit resets it.
- **On macOS, `home` and `end`** scroll to the start or end of the text without moving the caret, as native text views do.
- **Deleting with a selection** takes the selection only, whichever key it is.
- **Deleting a word** has its own range, the same in `TextInput`, and never takes a word of another line:
  - back, right after a line break: that one line break; otherwise two or more spaces (any white space, the no-break space too) alone, or one space or none together with the word or punctuation before it;
  - forward, right before a line break: that line break and the spaces that start the next line; otherwise the mirror of back.
- **Deleting to the line's start** goes to the start of the logical line, across soft wraps; at that start it takes the line break before it. **Deleting to the line's end** is its mirror: to the end of the logical line, and at that end the line break after it.
- **While composing,** keys go to the IME first.

## Editing, clipboard, and undo

- **The core is reused.** The `TextInput` editing core (`text_input/editing.rs`) is shared or generalized: the UTF-8 value, the ordered selection with its direction, the marked range, and grapheme-safe edits. Wrapping and scrolling state stay outside it.
- **Clipboard:** plain text.
  - Copy takes the selection.
  - Cut copies and deletes.
  - Paste replaces the selection as one undo step, after normalization.
- **Undo:**
  - Typing within a second groups into one step. A typed space starts a new step that the next word joins, so undo removes a word at a time. `TextInput` keeps its own grouping for typing.
  - Backspace or Delete within a second of the last one, in the same direction and next to it, joins its step, so holding Backspace is one step. Backspace then Delete is two. `TextInput` groups deletions the same way.
  - A new line, a paste, a cut, a word deletion, or a selection move starts a new group.
  - A composition commit is one step.
  - Undo and redo are off while composing.
  - The history is bounded: at most 100 groups, and at most 4 MB of stored text in total. The oldest groups are dropped first.
  - `set_text` clears the history and puts the caret at the end. It scrolls to the top, so a loaded text shows its start; the next edit or movement reveals the caret.
  - The bounds hold for undo and redo together.
  - Undo restores the selection and the caret's row affinity from before the edit.
- **Read-only:**
  - focus, movement, selection, copy, and scrolling work;
  - typing, paste, cut, IME, and accessibility writes do not, and `accepts_text_input` is false;
  - `set_text` still works;
  - the accessibility node is marked read-only.

## IME

- **The input handler:** it is installed on the focused text element, as `TextInput` does. Ranges convert between UTF-16 and UTF-8, and the selection direction is kept.
- **Caret blink:** `TextArea` and `TextInput` share one blink. While the field has focus, the caret shows for 500 ms after the last typing, movement, or selection change, then blinks every 500 ms. A field that is disabled, without focus, or in an inactive window draws no caret and keeps no timer. With reduced motion the caret stays shown and nothing is redrawn; when it is turned off, the caret of the focused field blinks again.
- **`bounds_for_range`:** it returns the caret, or the first visual fragment of the range. The rectangle is in window coordinates, with the scroll applied.
- **`selection_bounds_for_range`:** it returns one rectangle per visual row of the range.
- **`character_index_for_point`:** it is row-aware. A point outside the viewport gives `None`.
- **The range of a composition update** counts from the start of the marked text, in UTF-16, while text is marked, as macOS sends it and Zed reads it; without marked text it is a position in the value. So an input method that converts part of a phrase replaces that part.
- **Committing a composition** never inserts an extra new line or confirms.
- **One path for every selection change.** Keys, select all, the pointer, a drag that scrolls, an accessibility selection, the input method, spelling, and the context menu all change the selection through one function, in `TextArea` and in `TextInput`. Only when the selection really changed (its range, direction, or row affinity) does it tell the input method (`notify_text_selection_changed` and new character coordinates, so a candidate window follows the caret), show the caret, sync the completion menu, reset the preferred x, and reveal the caret where that path reveals it. A key that does not move the caret, a click on the caret, or a drag that stays on one offset reports nothing. An edit runs the same follow-up once, after the value changed.

## Accessibility

**Part A:** one stable, focus-tracked node with `Role::MultilineTextInput`.
- **Its value** is the full text, `aria_value`.
- **Its name** is the label, and the placeholder is used as a fallback name.
- **`SetValue`** goes through an ordinary undoable edit. An equal value does nothing, and a read-only area has no `SetValue`.
- **Read-only** is marked on the node.

**Part B:** text runs and selection.
- **Runs:** synthetic `Role::TextRun` children with stable ids, in the text's logical order, so reading them in order gives the value.
  - A run is one visual row's text. Right-to-left rows are put back in byte order.
  - A row of more than 255 characters is split into runs on the same line, because AccessKit indexes characters in a byte.
  - A grapheme is never split between runs.
  - A run holds its characters' lengths and its word starts, and the line's `LF` goes at the end of the run that ends the logical line.
  - A grapheme longer than 255 bytes is published as pieces that end on character boundaries. A selection inside it snaps to its start.
- **Stale requests:** a selection request made against an older text or layout is refused with an `INFO`.
- **Selection:** `TextSelection` on the parent, and `SetTextSelection` handled.
- **Why:** macOS gets native selected-text ranges, Windows gets UIA `TextPattern`, and Linux gets the AT-SPI Text interface. Linux has no text readback without runs.
- **What it does not do:** whole-value replacement through AT-SPI and UIA visible ranges are not promised. The pinned adapters lack them.

## Logging

| Group | When |
|---|---|
| `text-area-edit{kind}` | an edit from the keyboard, clipboard, IME, or accessibility; `kind` is `type`, `newline`, `paste`, `cut`, `delete`, `undo`, `redo`, `ime`, or `a11y`; `debug` lines carry byte lengths, never the text |
| `text-area-set` | `set_text` |
| `text-area-confirm` | the confirm key |

- **What is never logged:** the text itself, the clipboard, and composition contents. They may hold private data.
- **Low levels:** layout, scrolling, painting, and caret blink log only at `trace`.

## Tests

- **Normalization:** each input path.
- **Wrapping and rows:**
  - empty and trailing lines;
  - a long word;
  - emoji and combining marks;
  - a soft boundary reached from both directions.
- **Movement keys:**
  - every row of the key table on the current system;
  - the preferred x;
  - page movement;
  - macOS `home` and `end` scrolling.
- **Selection** across hard and soft rows, with shift-click, double-click at a hard break, and a drag past the edges that scrolls.
- **Scrolling:**
  - reveal;
  - a wheel scroll away from the caret;
  - a width change that reflows and keeps the caret.
- **Clipboard, undo grouping,** and the history bounds.
- **IME:**
  - preedit and commit on a second visual row;
  - the bounds functions;
  - no extra new line or confirm.
- **Read-only:** every refused path, and what still works.
- **Events:** `Changed` only on real changes; `Confirmed` only from the confirm key and not while composing.
- **Accessibility:**
  - part A: the role, value, name, `SetValue`, and read-only;
  - part B: runs and a selection round trip in the mapping;
  - native dumps per system are ignored tests, as in earlier slices.
- **Logging,** in a file of its own, run 20 times. The text never appears in it.
- **Size:** three 100 KB cases (many short lines, one long paragraph, and a narrow width) stay responsive to scrolling, caret movement, and typing in a release build. The lead measures them in the tour.

### The test extension

`examples/text_area_tour`. With `TEXT_AREA_TOUR=1`, it shows a card with:
- a labelled `TextArea` (6 rows) with a placeholder, and the count of `Changed` and `Confirmed` events under it;
- a read-only `TextArea` with sample text;
- buttons that load a 100 KB sample (many lines, one paragraph) and clear the area.

## Stages

- **The new part:** `yard_ui/text_area`, written in `crates/yard_ui/src/dev/` and promoted after review.
- **Shared editing core:** it stays in `text_input/editing.rs` and is shared with the text area; `yard_ui/text_input` (production) was stamped after review.
- **Key registration:** in `yard_app/startup`.

## Parts

- **A:** the component, with layout, scrolling, keys, editing, clipboard, undo, IME, placeholder, read-only, the accessibility value and role, logging, and the tour.
- **B:** accessibility text runs and selection.

## Not in this slice

- A maximum length.
- Opt-in Tab insertion.
- No-wrap with horizontal scroll.
- Auto-growing height: done in [text-area-grow](./text-area-grow.md) (#84), `.auto_height(min_rows, max_rows)`.
- Suggestions while typing: done in [text-completion](./text-completion.md) (#85), `.completions(provider)`.
- Syntax styling.
- Multiple cursors.
- Indent commands.
- Spell checking (#78).
- Rich text (#60).
- A rope or an editor display map.
- Full mixed-direction visual editing (#40).
