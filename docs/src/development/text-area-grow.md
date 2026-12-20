# text-area-grow: a text area that grows with its text

Row #84 of the [platform roadmap](./platform-roadmap.md), in wave 2c, which gives end-app #1 (crew) what it needs from YARD. It extends [text-area](./text-area.md) (#55).

## The problem

`TextArea` has a fixed height: `.rows(n)` lines. A message box in a chat starts as one line and grows as the user writes, up to a limit, and then scrolls inside. With a fixed height, an application must either waste room for an empty box or show a long message through a slit.

Zed's editor has this as `EditorMode::AutoHeight { min_lines, max_lines }`: the element asks GPUI for a measured layout (`request_measured_layout`) and computes its height from the wrapped rows at the width it is given (`compute_auto_height_layout`). Slack's and most chat apps' message boxes behave the same way.

## The contract

### 1. The builder

```rust
let message = cx.new(|cx| {
    yard_ui::TextArea::new(window, cx)
        .label("Message")
        .placeholder("Write a message…")
        .auto_height(1, Some(8))
});
```

- `.auto_height(min_rows, max_rows: Option<usize>)` and `set_auto_height(min_rows, max_rows, cx)` make the height follow the text. `max_rows = None` lets it grow without a limit; its parent then decides what is shown.
- `.rows(n)` and `set_rows(n, cx)` make the height fixed again, as today. The last call wins.
- `visual_row_count()` gives the number of visual rows of the text at the last laid-out width, without building a list of rows; a status line reads it every frame.
- `min_rows` is at least 1. A `max_rows` below `min_rows` is taken as `min_rows` and logged as a `WARN` (see Logging); nothing panics.
- Everything else (keys, editing, events, IME, accessibility, read-only) is the text area's, unchanged.

### 2. The height

- The height is `clamp(visual rows, min_rows, max_rows) × line height` plus the text area's padding, where the visual rows are the rows of the wrapped text at the width the text area is given: a soft-wrapped line counts each of its rows, and a final `LF` adds an empty row, as the caret can stand there.
- An empty text area is `min_rows` tall. The placeholder does not make it taller; it is clipped as today.
- The height is computed in layout from the width actually given (as Zed's measured layout does), so a width change reflows and resizes in the same frame, with no frame at the old height.
- Measuring and painting wrap at the same width, after GPUI snaps the bounds to device pixels: a fractional width (a flex or percentage column, a 1.25×, 1.5× or 2× display, a fractional origin) never makes the height count one row count and the paint another, and an unchanged frame builds no new layout. The wrap width is at most one device pixel narrower than the painted content width. This holds in any parent: a flex row that sizes the area from its content, a `min_w`/`max_w` bound, a grid cell.
- Like a fixed text area, a growing one takes its width from its parent and adds no width of its own to a parent sized by its content (it does not grow sideways). A width at or below its padding wraps at the smallest wrap width and measures the rows of that wrapping, never a stale earlier width.
- It changes in the same frame as the edit that changes the row count: typing, paste, cut, undo, redo, IME commit, an accessibility write, and `set_text`. Clearing the text (`set_text("")` after sending) brings it back to `min_rows` at once.
- A parent that gives less height than this clips the text area as today: the viewport is the area actually given, and a text area with a `max_rows` scrolls like a fixed text area (caret revealed, wheel scrolls inside, then goes on to the parent at the limit). Whether it scrolls inside depends on that viewport, not on `max_rows` alone: with nothing to scroll inside, the wheel goes to the parent.
- A text area with `max_rows = None` never scrolls inside: it is as tall as its text, and its parent (a scrolling card, a list) shows it and takes the wheel, even where the parent clips it.
  - While it has focus, it asks the scrolling parent to bring the caret into view as Zed's auto-height editor does (`Window::request_autoscroll` in prepaint, honoured by `CardScroll` and `VirtualList`): after an edit, a caret move, and a reflow. An area without focus asks nothing. The IME candidate window then sits at the visible caret.
  - `CardScroll` takes only the requests made inside its own content, and only while the focus is inside it. A caret reveal wins over the card's own keyboard reveal of the focused group: once settled, the caret is in view, even when the text area is taller than the card and wrapped in `CardScroll::focus_target`.
  - `page up` and `page down` move by the visible part, not by the whole height of the text area.
  - Dragging a selection past the visible edge (the parent's clip, top or bottom) selects the rows under the pointer and asks the parent to scroll on, as a fixed text area scrolls itself.

### 3. Scrolling above the limit

- Up to `max_rows`, all the text shows and nothing scrolls.
- Above it, the height stays at `max_rows` and the text scrolls inside, with the text area's scrolling rules: the caret is revealed, the wheel scrolls, and at the limit the wheel goes on to the parent.
- When the text shrinks back under the limit, the scroll goes back to the top; between, the scroll offset never leaves an empty gap under the last row.
- Growing never hides the caret: after an edit, the caret's row is in view.

### 4. Accessibility

Nothing new: the node, its value, runs, and selection are the text area's. The bounds of the node follow the new height.

## Logging

- A change of the shown row count logs the event `text-area-height{rows}` at `trace` (it follows typing). No text, as for the rest of the text area.
- A `max_rows` below `min_rows` logs one `WARN` in the diagnostic log per text area, and in the lifecycle trace every time it is set.

## The test extension

`text_area_tour` gets one case, `TEXT_AREA_TOUR=grow`, a message box as in a chat:
- **Message:** a `TextArea` with `.auto_height(1, Some(6))` and the placeholder "Write a message…", above a **Send** button. `cmd-enter` / `ctrl-enter` or Send clears it. A status line shows the rows shown and whether it scrolls ("Rows: 3", "Rows: 6, scrolling").
- **Fill 10 lines** puts ten lines in Message (above the limit); **Narrow** and **Wide** change the card's width, to see the rows reflow and the height follow.
- **Notes (no limit):** a `TextArea` with `.auto_height(2, None)` inside the card, which scrolls in its region as the notes grow.

## Tests

- **Height:** empty is `min_rows`; one row per typed line up to `max_rows`; above it the height stays and the text scrolls; soft-wrapped rows count; a final `LF` counts; `None` grows without a limit.
- **Edits:** each path (typing, `enter`, paste, cut, undo, redo, IME commit, accessibility write, `set_text`) changes the height in the same frame; clearing goes back to `min_rows`.
- **Width:** narrowing reflows and grows in the same draw; widening shrinks; no frame at a stale height; fractional widths and a non-integer scale factor give the same row count to the height and the paint, and unchanged redraws build no layout.
- **Scroll:** caret revealed after growing and at the limit; no gap under the last row after deleting; back to the top under the limit; the wheel at the limit reaches the parent; in a parent that clips a text area with a `max_rows`, the wheel scrolls inside in both directions before it reaches the parent; with `max_rows = None` every wheel reaches the parent, typing and moving the caret past the parent's visible edge scroll the parent to the caret, and a drag past the visible edge selects and scrolls the parent.
- **Modes:** `.rows(n)` after `.auto_height` is fixed again and the other way round; a fixed text area is unchanged (existing tests).
- **Bad limits:** `max_rows < min_rows` uses `min_rows`, one diagnostic `WARN`, no panic.
- **Logging,** in a file of its own, run 20 times: `text-area-height{rows}` at `trace`, never the text.
- **Size:** typing at the end of a 100 KB text with `auto_height(1, Some(8))` reshapes no more than a fixed text area does, with the fixed text area's code paths and settings unchanged.

## Stages

Done. `yard_ui/text_area` (production) changed in place and was stamped again after review. `yard_ui/card` (production) changed too and was stamped with it:
- `CardScroll` honours `Window::request_autoscroll` from the focused element inside it (before, it dropped every request), and leaves a request made outside it to its own parent.
- Its focus reveal now schedules the frame that applies it. Before, it called `Window::refresh` during prepaint, which GPUI ignores, so a keyboard reveal waited for an unrelated event such as the caret's blink.

## Not in this slice

- A height in pixels or a maximum taken from the window.
- Animating the height.
- Growing sideways (no-wrap text areas do not exist yet).
- `TextInput` growing into several lines: an application that needs it uses a `TextArea`.
