# Data table tour

This tour exercises `data-table` (#59): `yard_ui::DataTable` with typed columns, virtual rows, resizing, two-axis scrolling, selection, keys, sorting, accessibility (parts A and B), and copy and the context menu (part C).

In `cargo run -p yard dev` it is the **Data table** tab: open it from the Tours list, or with **Tours: Open Data table** in the command palette. It does nothing until its tab is first selected. `DATA_TABLE_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Data table". An unknown case logs a `WARN` and draws nothing.

## Running it

```sh
DATA_TABLE_TOUR=<case> YARD_LIFECYCLE=debug cargo run -p yard dev
```

Use a fresh home (`YARD_HOME=/tmp/yard-table`) so your real files are never touched.

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `wide` | Scroll down with the wheel, drag the vertical scrollbar to the end, scroll sideways, and press `ctrl-end` (`cmd-down` on macOS). | 100,000 rows scroll smoothly; only the visible rows are built (`trace` lines for the built range stay short after a far jump). The header moves sideways with the body and stays at the top; the last column is reachable. A wheel gesture moves one axis at a time. |
| `wide`, resizing | Drag a column divider in the header left and right, then double-click it; scroll sideways and drag again. | The column follows the pointer and stops at its minimum width; double-click restores it. Dragging a divider never sorts. `table-resize{column, via=drag}` and `via=reset` at `debug`. |
| `wide`, new rows | Scroll to the middle and sideways, click a row, scroll away from it; press "Insert row at top" a few times. Then `shift-tab` back into the table and press `down`. | Each press adds a row above (the status line counts the rows) without moving what you see, down or sideways; the active row stays the one you clicked. `down` then shows the active row again with the least scroll. |
| `selection` | In each table, click a row, `shift`-click another, and `cmd`-click (`ctrl`-click elsewhere) a third. | The single table keeps one row selected. The multiple table selects the range in display order and toggles the third row. Two rows with the same name stay distinct: selecting one does not select the other. The group's status line names the selection count and the active row. |
| `selection`, keys | `tab` into a table, then use arrows, `pageup`/`pagedown`, `home`/`end`, `shift` with arrows, `space`, and `cmd-a`/`ctrl-a`; `tab` out and back. | Arrows move the active cell, which stays in view; `up` from the first row reaches the header. `shift` with `up`/`down` extends the selection and shrinks it when reversed; with `left`/`right` it only moves. `tab` leaves the table and coming back restores the active cell. |
| `selection`, opening | Click a row, press `enter`; double-click another row; double-click the "Count" header. | The table's status line says "Opened Record 1 with Enter", then "Opened … with a double click". The header double click opens nothing. `table-activate{column, via}` at `debug`, with no row id or name. |
| `selection`, sorting | Click the "Count" header three times; with the header active, press `enter`. | Ascending (arrow up), descending (arrow down), then the original order. Rows with equal counts keep their original order. Selection and the active row follow their rows. `table-sort{column, direction, rows}` at `debug`. |
| `copy` | Select rows (including one scrolled out of view) and press `cmd-c` (`ctrl-c`); paste into a text editor or a spreadsheet. Then right-click a selected row and choose Copy. | Tab-separated values, one line per selected row in display order, no header. Fields with tabs, line breaks, or quotes are quoted with inner quotes doubled; Unicode is kept. The menu's Copy gives the same text. `table-copy{rows, columns, via=key}` and `via=menu`; no copied text in any log line. |
| `copy`, menu | Right-click an unselected row; press `escape`. Move to another row with the arrows and press `shift-f10` (or the Menu key). Select several rows and choose "Count selected" from the menu. In a freshly opened tour, press `up` to reach the header, and press `shift-f10`. | The row is selected before the menu opens, by pointer and by key; a selection that holds the row stays. `escape` returns focus to the table at the same cell. `shift-f10` opens the menu at the active cell. "Count selected" writes the number of selected rows into the status line. On the header the menu holds Copy alone, disabled while nothing is selected, and the clipboard is unchanged. |
| `empty` | Look at the empty table; `tab` into it. Then the one-row table: click its headers; press "Replace row". | The empty table keeps its header and shows "Nothing to show"; the header is reachable by keyboard. In the one-row table, the fixed "Name" column has no divider and does not sort. "Replace row" replaces the active row: the table keeps working and the nearest row becomes active. |
| Accessibility | Read the tree with VoiceOver (macOS), Accessibility Insights (Windows), or Accerciser (Linux). | A grid named after the table, a header row of column headers (the sorted one has its direction), rows of cells with the formatter's text, selected rows marked. The active cell's description says its position and selection; a header's says its sort state. The pinned adapters do not pass every property (see the contract); these gaps are known. |
