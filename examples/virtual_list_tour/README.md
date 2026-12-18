# Virtual list tour

This tour exercises `virtual-list` (#61): the two-axis `ScrollArea` (part A), `yard_ui::VirtualList` with rows of any height and keeping to the bottom (part B), and its keyboard, activation, and accessibility (part C).

In `cargo run -p yard dev` it is the **Virtual list** tab: open it from the Tours list, or with **Tours: Open Virtual list** in the command palette. It does nothing until its tab is first selected. `VIRTUAL_LIST_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Virtual list". An unknown case logs a `WARN` and draws nothing.

## Running it

```sh
VIRTUAL_LIST_TOUR=<case> YARD_LIFECYCLE=debug cargo run -p yard dev
```

Use a fresh home (`YARD_HOME=/tmp/yard-list`) so your real files are never touched.

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `large` | Scroll with the wheel and by dragging the scrollbar; press "First", "Middle", and "Last". | 100,000 rows of one, several, and many lines scroll smoothly; the status line's built range stays short after every jump (`trace` lines for the rows built stay short too). A jump shows its row in one frame. Dragging the scrollbar never leaps over a whole region at once. |
| `large`, changes | Scroll to the middle; press "Insert above", then "Grow row"; `tab` into the list, move to a row, and press "Remove active". | Inserting rows above and a row above growing do not move the rows you are reading. Removing the active row makes the nearest row active, and focus stays in the list. `virtual-list-splice{removed, added, total}` at `debug`. |
| `large`, keys | `tab` into the list; use `up`/`down`, `pageup`/`pagedown`, `home`/`end` (and `cmd-up`/`cmd-down` on macOS, `ctrl-home`/`ctrl-end` elsewhere); press `enter` and `space`; click a row; `tab` out and back. | The active row has a focus ring and is always shown, also a row taller than the view (its top). Page keys move by the rows that were visible. `enter`, `space`, and a click activate the row: `virtual-list-activate{index, via}` at `debug`. Coming back with `tab` restores the active row. Keys do not reach the window around the list. |
| `chat` | Press "Add message" several times, then "Grow last"; turn on "Stream"; scroll up while it streams; press "Jump to bottom"; press "Load older". | While following, new and growing messages keep the end in view. Scrolling up stops following: the view stays put while messages arrive, and "Jump to bottom" appears; pressing it (or scrolling back to the very end, or `end`) resumes. Loading older messages does not move what you are reading. `virtual-list-follow{following}` only when following starts or stops. The scrollbar shows only while scrolling. |
| `scroll-area` | Scroll each area with the wheel and a trackpad, diagonally too; drag each scrollbar; scroll at an area's edge. | The two-axis area scrolls both ways, one axis per wheel event, with both scrollbars and no overlap at the corner. The horizontal area scrolls only sideways; the fitting area shows no scrollbar. At an area's edge the card itself scrolls. The status line shows each area's offset. |
| `empty` | Look at the empty list; `tab` into the one-row list; press "Remove active". | The empty list shows its muted text. Removing the only row leaves an empty list with no active row, and focus stays on it. |
| Accessibility (with `large` and `empty`) | Read the tree with VoiceOver (macOS), Accessibility Insights (Windows), or Accerciser (Linux). | A list named after the tour with its row count; built rows as list items with their labels and positions; the active row described as "Item N of M". Rows that are not built are not in the tree. The pinned adapters do not pass every property (see the contract). |
