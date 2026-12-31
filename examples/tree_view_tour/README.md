# Tree view tour

This tour exercises `tree-view` (#62): `yard_ui::TreeView` with rows, disclosure, and indent guides (part A), lazy children, selection, keys, and type-to-find (part B), and accessibility (part C).

In `cargo run -p yard dev` it is the **Tree view** tab: open it from the Tours list, or with **Tours: Open Tree view** in the command palette. It does nothing until its tab is first selected. `TREE_VIEW_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Tree view". An unknown case logs a `WARN` and draws nothing. Every tree is made up in memory; nothing reads the disk.

## Running it

```sh
TREE_VIEW_TOUR=<case> YARD_LIFECYCLE=debug cargo run -p yard dev
```

Use a fresh home (`YARD_HOME=/tmp/yard-tree`) so your real files are never touched.

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `large` | Press "Expand all", scroll with the wheel and the scrollbar, press "Jump to deep node" and narrow the window; then press "Collapse all"; turn "Indent guides" off and on. | 100,000 nodes over several levels scroll smoothly; the status line's built range stays short. Chevrons show on branches only and labels line up; indent guides run under open branches and highlight the active row's branch. In a narrow window, deep rows still show their chevron and the start of their label. `tree-expand{depth, lazy}` and `tree-collapse{depth, hidden_rows}` at `debug`. |
| `large`, reveal | Before clicking anything, scroll down with the wheel and click a row. Make a deep node active, scroll back to the top, and open and close a branch near the top. Press `down` past the last visible row. | The click selects the row under the pointer and nothing jumps. Opening and closing a branch above leaves the view where it was. `down` moves the view by one row only. "Jump to deep node" still jumps. |
| `lazy` | Open "Projects", "Empty folder", "Slow folder", and "Failing folder"; close "Slow folder" while it loads; click the error row; click "Projects" and press its "Reload Projects" button. | A muted "Loading…" row while a folder loads, then its children; the empty folder shows none and stays a folder. Closing the slow folder cancels its load (opening it again starts a new one). The failing folder shows an error row; retrying succeeds. `tree-load-children{depth}` with loaded, cancelled, or failed; no folder name or error text in the log. |
| `selection` | In each tree (Single, Multiple, None), click, `shift`-click, and `cmd`-click (`ctrl`-click elsewhere); `tab` in and use arrows, `left`/`right`, `home`/`end`, `pageup`/`pagedown`, `space`, `enter`, `*`, and `shift` with arrows; type the start of a label, wait, and type again; press `escape`. | Arrows move the active row only; `space` and clicks select; `shift` extends in Multiple; None never selects. `right` opens a branch or moves to its first child, `left` closes it or moves to the parent. `*` opens every sibling branch. Typing jumps to the next visible label that starts with the letters, wrapping, and a pause starts over. Closing a branch with selected children removes them from the selection. The status line names the selected nodes (a short list), the active node, and the last event. Keys do not reach the window. |
| `empty` | Look at the empty tree; `tab` into the one-node tree; press "Remove active". | The empty tree shows its muted text. Removing the only node leaves an empty tree, and focus stays on it. |
| `edit` | Wait for "Projects" to load. Press "Add", "Rename", "Move up", and "Remove", with and without a project chosen; press "Five edits"; then press "Refresh". | Each button changes one row and the rest stay where they are; the status line says what happened and counts the visible rows. "Rename" and "Move up" keep the project selected. "Five edits" adds five projects and logs one `tree-edit{edits=5}`. "Refresh" replaces the roots: "Projects" stays open with its edited children, and no "Loading…" row appears. |
| `edit`, menu | Right-click a project that is not selected. Then select two projects (`shift`-click) and right-click one of them; choose "Rename", "Move up", and "Remove" in turn. Select a project, scroll or move away, and press `shift-f10`. Right-click "Projects" and the space below the rows. | The project under the pointer becomes the selection; a selection that holds it stays, and each item acts on every selected project. `shift-f10` opens the menu under the active row. "Projects" and the empty space have no menu. After `escape`, the arrows move in the tree again. |
| Accessibility (with `large` and `selection`) | Read the tree with VoiceOver (macOS), Accessibility Insights (Windows), or Accerciser (Linux). | A tree named after the tour; built rows as tree items with their labels, levels, positions, open or closed, and selected; the active row's description says what the adapters drop. Rows that are not built are not in the tree. The pinned adapters do not pass every property (see the contract). |
