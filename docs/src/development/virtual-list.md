# virtual-list: a list of many rows of any height, and a two-axis scroll area

<p><img src="../images/tours/virtual_list_tour.gif" alt="Virtual list: Jump to the middle and end of the virtual list." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Virtual list</b>: Jump to the middle and end of the virtual list.</sub></p>

A chat, a log, a search result, or a feed has rows of different heights, often thousands of them, and some grow at the bottom while the user reads. YARD's `ScrollList` builds only the visible rows, but every row has one height, and `ScrollArea` scrolls only vertically. `virtual-list` adds `yard_ui::VirtualList`, a list of rows of any height that builds only what is visible and can keep its view at the bottom, and lets `ScrollArea` scroll along both axes.

The research behind this contract is kept by the lead. Its sources:
- GPUI's `list` and `ListState` at the pin (variable heights, `splice`, `reset`, `remeasure`, `FollowMode::Tail`, `scroll_to_end`), `uniform_list`, and `ScrollHandle` (Apache-2.0);
- Zed's agent panel (how it keeps the view at the bottom and stops following when the user scrolls up) and `ui::Scrollbars`, as design only (GPL);
- YARD's `ScrollList`, `ScrollArea`, `CardScroll`, and `DataTable` (virtual rows, the one-axis wheel, the active cell, accessibility);
- Flutter `ListView.builder`, Compose `LazyColumn`, WinUI `ItemsRepeater`, and Qt `QListView`.

## The scroll area on two axes

- `ScrollArea::new(id, &handle)` keeps scrolling vertically; `.axes(ScrollAxes::Horizontal)` or `.axes(ScrollAxes::Both)` scrolls along one or both axes. `yard_ui::ScrollAxes` is YARD's own type; Zed's stays behind `yard_ui`.
- A scrollbar shows only on an axis whose content overflows; on both, the two bars do not overlap at the corner.
- **Wheel.** Each wheel or trackpad event moves the area along one axis, the one it mostly points along, as in `DataTable`. The area keeps no gesture state between events.
- **Nesting.** A wheel event the area uses does not also scroll the card or page around it; at its edge, the event goes on to the parent.
- `ScrollHandle::scroll_to_item` keeps working for an area's children.

## What a list is

- **Rows** are built on demand: the application gives a count, a stable id for each index, and a builder that returns a row for an index. No row data is copied into the list.
- **Ids are unique.** Two rows with the same id would share their element state. When rows built in one frame share an id, the list keeps drawing and logs a `WARN` without the id: once in the diagnostic log, and in the lifecycle trace at most once per frame.
- **State lives in the application.** A row's element state (a hover, an animation) lasts while the row is built; a row scrolled out of the built range is rebuilt fresh. What must last belongs in the application's model.
- **Heights** are whatever the row's content takes, and at least one step of the spacing scale, so a row can never be empty and the rows built in a frame stay bounded. A row is measured when it is first built and when the application says it changed (`remeasure_item(s)`). A change of UI font size or density remeasures every row. A row being remeasured keeps its last height until it is built again, as in GPUI, so the scrollbar does not jump.
- **Changes:** `splice(range, added)`, `push(added)`, `prepend_keeping_position(added)`, and `reset(count)`. A range outside the list is refused with a `WARN`, and the list keeps its previous state.
- **No selection** in this slice: one row is the keyboard's active row, and `enter`, `space`, or a click activates a row. Selection stays with `DataTable` and #62 `tree-view`.
- **Rows hold no controls** in this slice, as a table's cells do not: a row is one item of the list's single tab stop, and a focusable control inside it would be a second one.
- **Empty:** a muted line saying there is nothing to show (the application can set the text).

## What it looks like

It follows `ui-design-rules.md`: rows are transparent at rest, hover is `ghost_element_hover`, the keyboard's active row has the `border_focused` ring, and spacing comes from the scale. The vertical scrollbar is YARD's; a list that keeps to the bottom shows it only while scrolling, so arriving rows do not flash it.

## Size and scroll

- **Virtualized.** Only the visible rows, and a margin from the spacing scale, are built; 100,000 rows of mixed heights scroll smoothly.
- **Estimated height.** An application can give an estimated row height from the scale (`set_estimated_item_height`), so the scrollbar is proportional before every row is measured; without it, the scrollbar grows as rows are measured. The estimate is applied to every row only when it is set and on `reset`; `splice` and `push` give it to the inserted rows alone, so adding a row never costs work over the whole list.
- **Unmeasured rows count.** Scrolling, by wheel or by dragging the scrollbar, never skips rows that were not measured: each counts as the estimate, or as the smallest row height when there is none. A scroll that lands in a row not yet measured shows that row from its top.
- **The wheel and the end.** A wheel event goes to the list's end only when every row from the top of the view on is measured. Otherwise it scrolls its own distance, and the list is at its end when the last row's bottom is shown, so one strong event never jumps over rows the user has not seen. Dragging the scrollbar to its end, `end`, and `scroll_to_end` always go there.
- **Width.** A change of the list's width remeasures the rows, which costs one pass over them, as GPUI's list does at YARD's pin; adding, removing, measuring, and scrolling never do.
- **Scroll to a row.** `scroll_to_item(index)` shows that row, even when it was never measured.
- **Wheel.** As in the scroll area: each event is taken along the axis it mostly points along before anything moves, so an event that points mostly sideways never moves the list. A wheel event the list uses does not scroll the card around it; at the top or bottom edge it goes on to the parent.

## Keeping to the bottom

- `set_keep_at_bottom(true)` makes the list follow its end: while it follows, new rows at the end and a last row that grows keep the end in view. A short list still starts at the top.
- **Following stops** when the user scrolls up (wheel or scrollbar), moves the active row up from the keyboard, or the application calls `scroll_to_item` for a row other than the last, or `pause_following()`.
- **Following resumes** when the user scrolls back to the very end, by wheel, scrollbar, or reading a tall last row down to its bottom, presses `end`, or the application calls `scroll_to_end()`. A pause stays until then: rows that arrive while it is paused, even at the very end, do not move the view.
- **A tall last row.** When the keyboard reveals a last row taller than the view, the list shows its top and still follows: a row appended after it, or the row growing, returns the view to the end.
- `is_following_bottom()` and a `FollowChanged` event let the application show a "Jump to bottom" button.
- **Anchoring.** Rows inserted or removed above the view, or rows above it that change height, do not move what the user is reading. `prepend_keeping_position` keeps the first visible row in place even when the list was at its very top, as when older messages load.

## Keyboard and focus

- The list is one tab stop. `tab` enters it on its active row (the first, or the last when it keeps to the bottom and the user has not moved) and leaves it; coming back restores the active row.
- **A row taller than the view is read first.** While such a row is active and in view, `down` and `up` scroll it by 3 line heights and `pagedown` and `pageup` by 0.9 of the view, as Zed's agent panel scrolls its thread, and never past the row's edge; the row stays active. At its edge, the key moves on as below.
- `up` and `down` move the active row; `pageup` and `pagedown` move by the rows that were visible (at least one); `home` and `end` (with each system's corner keys, as in `DataTable`) go to the first and last row.
- After `end` on a list that keeps to the bottom, the active row follows the last row as rows arrive, until the user moves it; coming back to the list with `tab` does not stop following.
- **Reveal.** Keys, a click, and keyboard focus show the active row with the least scroll: a visible row does not move, a row above is aligned at the top, a row below at the bottom, and a row taller than the view shows its top. A row that already fills the view does not move: neither for a click, nor when `tab` comes back to it, except the last row of a list that follows, where `tab` shows its top. Less than one pixel from an edge counts as at the edge. This holds when its height, or the height of the rows above it, is unknown.
- `set_active(index, reveal, cx)` says whether it scrolls: `Reveal::Nearest` shows the row as a key does, `Reveal::Keep` changes the active row without moving the view. `scroll_to_item` puts its row at the top.
- When the active row is removed, the nearest remaining row becomes active; an empty list has none. Focus stays on the list, and the view does not move (nor after `reset`).
- Keys bound for the list do not reach the window around it.

## Accessibility

- The list is a `List` named by the application, with its row count; each built row is a `ListItem` with its position and the label the application gives it (`VirtualListRow::aria_label`); a row without one is named by its position ("Item 5 of 100,000"), since the list cannot read text out of the row's elements, and the active row is the list's active descendant.
- The active row's description says its position ("Item 5 of 100,000"), localized, because the macOS adapter at the pin drops position and count.
- Rows that are not built are not in the tree; the count still tells the total.
- The pinned adapters do not pass everything; the gaps are recorded and do not block the feature.

## Logging

| Group | When |
|---|---|
| `virtual-list-splice{removed, added, total}` | rows are inserted or removed (`splice`, `push`, `prepend_keeping_position`); a refused range is a `WARN` |
| `virtual-list-reset{total}` | the list is replaced |
| `virtual-list-scroll-to-end{total}` | `scroll_to_end` |
| `virtual-list-follow{following}` | following starts or stops |
| `virtual-list-activate{index, via}` | a row is activated (`via` is `key` or `click`) |

Rows built, the active row moving, and a reveal that scrolls log at `trace`; a scroll area's wheel step logs at `trace`. No row text, label, or application id appears in any log line.

## Tests

- **Scroll area:** vertical, horizontal, and both axes; scrollbars only on overflowing axes; one axis per wheel event; nesting inside `CardScroll`; existing `ScrollArea` callers and `DataTable` unchanged.
- **List:** 0, 1, and 100,000 rows of mixed heights, with the built rows bounded after far jumps; `splice`, `push`, `prepend_keeping_position`, `reset`, refused ranges; remeasure after a height change and a font size change; estimated height.
- **Keeping to the bottom:** appends and a growing last row while following; stop by wheel, scrollbar, keys, and `scroll_to_item`; resume by scrolling to the end, `end`, and `scroll_to_end`; anchoring on insert above and on height change above.
- **Keyboard:** arrows, `pageup`/`pagedown` with mixed heights, `home`/`end`, a far jump to an unmeasured row, a row taller than the view, removing the active row, an empty list, no key leak.
- **Accessibility:** role, name, count, positions, labels, active descendant and its description, after far scrolls.
- **Logging,** in a file of its own, run 20 times.

### The test extension

`examples/virtual_list_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Virtual list** tab, opened from the Tours list or with **Tours: Open Virtual list**; it does nothing until the tab is first selected, and `VIRTUAL_LIST_TOUR=<case>` opens the tab on that case at startup.

| Case | What it shows |
|---|---|
| `large` | 100,000 rows of one, several, and many lines; jump to the first, middle, and last row; insert rows above the view; grow a row; remove the active row; the active row and the built range in a status line. |
| `chat` | A growing list that keeps to the bottom: add a message, grow the last one, add messages over time, load older ones above; "Jump to bottom" while not following. |
| `scroll-area` | A two-axis area over a wide and tall content, a horizontal one, and one that fits (no scrollbar), with their offsets in a status line. |
| `empty` | An empty list with its text, a one-row list, and removing the active row while focused. |

## Stages

Done. `yard_ui/virtual_list` was written in `src/dev/` and promoted (`6f729c0`). The production parts it changed were stamped after review: `yard_ui/scroll` (the axes, the shared wheel and scrollbar code), `yard_ui/data_table` (using the shared code), `yard_ui/theming` (the list's keys), and `yard_ui/card` (a `TODO(card-scroll-a11y)` for YARD#32, a platform defect the review found: a focus reveal in `CardScroll` prepaints its content twice in one frame, and GPUI does not roll back accessibility nodes).

## Parts

- **A:** the two-axis `ScrollArea` and the scroll code shared with `DataTable`.
- **B:** `VirtualList`: rows, heights, changes, keeping to the bottom, anchoring, the scrollbar, the empty state, and logging.
- **C:** keyboard, accessibility, and the tour.

## Not in this slice

- Row selection and copy (`DataTable`, #62 `tree-view`).
- Text inputs inside rows. Buttons, checkboxes, switches, and radio groups in rows are in [list-row-controls](./list-row-controls.md) (#83).
- Virtualizing along the horizontal axis, grids, and sticky section headers.
- Reordering rows by drag (#66 `clipboard-dnd`).
- Animated scrolling.
- Waiting for rows whose height arrives later, such as images (#63 `images`).
