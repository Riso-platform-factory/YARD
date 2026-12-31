# data-table: a virtualized table of typed rows

<p><img src="../images/tours/data_table_tour.gif" alt="Data table: Select a table cell and move the selection down and right." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Data table</b>: Select a table cell and move the selection down and right.</sub></p>

An application that shows records (files, jobs, accounts, log lines) needs a table: columns, sorting, selection, keyboard movement, and copy. YARD has lists, but no table. `data-table` adds `yard_ui::DataTable`.

The research behind this contract is kept by the lead. Its sources:
- Zed's `ui::Table` (`data_table.rs`, `redistributable_columns.rs`) and the screens that use it (Keyboard Shortcuts, Git Graph, Tabular Data Preview), as design only (GPL);
- GPUI's `uniform_list`, `ScrollHandle`, and two-axis overflow at the pin;
- AccessKit 0.24 and its macOS, Windows UIA, and AT-SPI adapters at the pin;
- Qt `QTableView`/`QHeaderView`, the Windows Community Toolkit `DataGrid`, Flutter `DataTable`, egui_extras `TableBuilder`, and the WAI-ARIA data grid pattern.

YARD builds its own header and cell containers in `yard_ui`, on GPUI's list and YARD's scrollbar, menu, theme, and focus pieces. Zed's `Table` hides its containers, so it cannot carry YARD's ids, roles, and scale.

## What a table is

- **Rows** are a snapshot of the application's values, each with a stable row id that does not depend on display order.
- **Columns** are typed: a column reads a value `V` from a row, and has:
  - a stable id and a title;
  - an optional comparator over `V`, which makes it sortable;
  - a plain-text formatter, used for copy and for accessibility;
  - an optional cell renderer, for display only (no controls in cells in this slice);
  - an initial and minimum width from the spacing scale, and fixed or resizable.
- **Selection** is by row: `Single` or `Multiple`.
- A table with no column, duplicate row or column ids, or an invalid width is refused, with a `WARN`, and keeps its previous state.

## What it looks like

It follows `ui-design-rules.md`:
- a sticky header in muted text, with a quiet `border_variant` line under it;
- rows of one height from the scale, one line each, with an ellipsis for long text;
- resting rows are transparent; hover is `ghost_element_hover`, selection `ghost_element_selected`, and the keyboard's active cell has the `border_focused` ring;
- optional stripes follow display order and sit under hover and selection;
- the sort indicator is Zed's `ArrowUp` or `ArrowDown` icon through `yard_ui::Icon`.

## Size and scroll

- **Virtualized rows.** Only the visible rows are built; 100,000 rows scroll smoothly.
- **Two axes.** A table wider than its region scrolls horizontally, with the header moving with the body; the vertical scrollbar stays at the viewport's edge.
- **Resizing.** A resizable column has a divider in the header: dragging it changes that column's width, clamped to its minimum; double-clicking resets it. Dragging a divider never sorts. Replacing the rows keeps every width; replacing the columns keeps the width a user set for each column whose id remains. The application reads a column's current width by its id.
- **Wheel.** Each wheel or trackpad event moves the table along one axis, the one it mostly points along, so the header and body never drift apart. The table keeps no gesture state between events.
- **Empty.** With no rows, the header stays, with a muted line saying there is nothing to show (the application can set the text).

## Keys and pointer

- **One tab stop.** `tab` enters the table at its active cell, and leaves it. Coming back restores the active cell.
- **Movement:** arrows move between cells and stop at the edges; `up` from the first row reaches the header; `pageup`/`pagedown` move by the visible rows; `home`/`end` go to the row's ends; `ctrl-home`/`ctrl-end` (`cmd-up`/`cmd-down` on macOS) go to the first cell of the first row and the last cell of the last row. Keys, a click, keyboard focus, the keyboard context menu, and a sort by the user show the active cell with the least scroll on both axes (a visible cell does not move).
- **Selection:**
  - a click selects the row; in `Multiple`, `shift`-click selects the range from the anchor, and `cmd`-click (`ctrl` elsewhere) toggles a row;
  - `space` selects the active row (toggles it in `Multiple`); `shift` with arrows extends the range, and going back shrinks it; `cmd-a`/`ctrl-a` selects all in `Multiple`;
  - movement alone does not change the selection.
- **Opening a row:** `enter` on a body cell, or a double click on one (with or without modifiers; a third click opens nothing more), opens its row: the application gets the row's id, the cell's column id, and how (`Key` or `DoubleClick`). The table always takes `enter` on a body row, so it does not reach the window. A double click on a header or a column divider never opens a row, and an empty table opens nothing.
- **Sorting:** a click on a sortable header (released inside it), or `enter`/`space` on it, cycles ascending, descending, and the original order. Sorting is stable, so equal values keep their original order. The application reads the sort column and direction at any time.
- **Ranges stay in the body:** `shift` with `left` or `right` only moves the active cell, and `shift-up` stops at the first row instead of entering the header.
- **New rows:** replacing the snapshot keeps the selection of the ids that remain; if the active row is gone, the nearest row becomes active. The view does not follow the active row: the first visible row stays where it was (or, when it is gone, the offset stays), and the horizontal offset does not change.
- **Context menu:** a right-click on a selected row keeps the selection; on another row it selects that row first. `shift-f10` and the Menu key open it at the active cell. It holds Copy, and focus returns to the table after it closes.
- **The application's own items:** `DataTable::with_row_menu(build)` receives that menu and a `RowMenu { row, rows }`: the row the menu was opened on, and the rows its items act on (the selection when it holds the row, else that row alone). The builder adds to Copy, or returns another menu; a menu without items opens nothing. It runs once each time the menu opens, after focus and selection are set, and may read and update the table.
  - With a builder, opening by key or by a screen reader follows the pointer's rule: an active row outside the selection becomes the selection first, so Copy and the application's items always speak of the same rows. Without one, a menu opened that way selects nothing.
  - With the header active there is no row: the menu holds Copy alone, and the builder does not run.

## Copy

`cmd-c`/`ctrl-c` and the menu's Copy copy the selected rows in display order, including those scrolled out of view, as tab-separated values:
- every column, in column order, without a header line;
- fields joined by tabs and rows by line feeds;
- a field holding a tab, a line break, or a double quote is quoted, with inner quotes doubled;
- the text comes from each column's formatter, never from what is drawn.

With nothing selected, Copy is disabled and the clipboard is not touched.

## Events

The application observes a selection change (the selected row ids and the active id), an opened row (`TableRowActivated`: the row id, the column id, and `TableRowActivation::Key` or `DoubleClick`), a sort change (the column id and direction), and a column width change (the column id). It reads the current state at any time.

## Accessibility

- The table is a `Grid` with its accessible name, its row and column counts (the header row counts as row 0), and the multiple-selection flag.
- The header is a `Row` of `ColumnHeader`s; the sorted one has its sort direction.
- Each built row is a `Row` with its index and selected state, holding `GridCell`s with their column index and the formatter's text; a selected row marks its cells selected too.
- The active cell is the grid's active descendant, named only while the table holds keyboard focus: an unfocused table names none, so several tables in one window never claim two active descendants in one frame (GPUI keeps one per window and panics on a second).

The pinned adapters do not pass everything to the systems: macOS and AT-SPI get no row or column indices, counts, or sort direction, and none of the three lists the selected rows. The active cell's description says its position and selection; a header's description says its sort state (the direction on the sorted column, "not sorted" on another sortable column, nothing on a column that cannot sort), so a screen reader still hears them. This is recorded, as in `context-menu`; it does not block the feature.

## Logging

| Group | When |
|---|---|
| `table-set-rows{rows, columns}` | a snapshot or schema is validated and applied (`debug`; a refusal is a `WARN`) |
| `table-sort{column, direction, rows}` | a sort is applied |
| `table-activate{column, via}` | a row is opened (`via` is `key` or `click`) |
| `table-resize{column, via}` | a width is committed or reset (`via` is `drag`, `reset`, or `key`) |
| `table-copy{rows, columns, via}` | rows are formatted and written (`via` is `key` or `menu`) |

Movement, a requested reveal, hover, drag previews, and the visible range log at `trace`. No row id, value, title, or clipboard text appears in any log line; `column` is the column's index.

## Tests

- **Model:** validation and refusal; replacing rows (kept selection, nearest active row); sorting (stable ties, the three-state cycle, a column without a comparator); selection in both modes (click, shift range that shrinks, toggle, select all).
- **Layout:** header and body aligned at narrow and wide widths, every density, and a larger UI font; ellipsis; resize clamp and reset, also after horizontal scroll; dragging a divider does not sort; 0, 1, and 100,000 rows with a bounded number of built rows after far jumps.
- **Keys:** tab in and out, arrows, pages, edges, the header, space, shift and cmd ranges, and that no key leaks to the window while the table has focus.
- **Copy:** the exact TSV for display order, gaps, off-screen rows, tabs, line breaks, quotes, Unicode, and empty fields; disabled with no selection; key and menu give the same text.
- **Context menu:** right-click on selected and unselected rows, `shift-f10`, and focus back to the table.
- **Accessibility:** roles, names, counts, indices, selected states, sort direction, and the active descendant, across a sort.
- **Logging,** in a file of its own, run 20 times.

### The test extension

`examples/data_table_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Data table** tab, opened from the Tours list or with **Tours: Open Data table**; it does nothing until the tab is first selected, and `DATA_TABLE_TOUR=<case>` opens the tab on that case at startup.

| Case | What it shows |
|---|---|
| `wide` | 100,000 generated rows and more columns than fit: scroll both ways, resize and reset, the sticky header. |
| `selection` | A single and a multiple table with equal values under different ids, numbers, and a status column: clicks with modifiers, keyboard ranges, sorting. |
| `copy` | Values with tabs, line breaks, quotes, and Unicode; copy by key and by menu; nothing selected. |
| `empty` | No rows, one row, a column without sorting, a fixed column, and replacing the active row. |

## Stages

Done. `yard_ui/data_table` was written in `src/dev/` and promoted (`9a20c13`). The production parts it changed (`yard_ui/icon` for the sort arrows, `yard_ui/theming` for the table's keys) were stamped after review.

## Parts

- **A:** the model and the layout: columns, rows, validation, the virtual body, the header, resizing, scrolling both ways, the empty state.
- **B:** interaction and accessibility: selection, keys, sorting, focus, and the accessibility tree.
- **C:** copy, the context menu, and the tour.

## Not in this slice

- Editing cells, or controls inside cells.
- Selecting a rectangle of cells, dragging rows or columns, pinned or hidden columns.
- Sizing columns to their content, variable row heights, and virtualizing columns.
- Sorting by several columns, filtering, and paging from a server.
- Saving widths or sort order between runs.
- Rich clipboard formats.
- Work on the AccessKit adapters.
