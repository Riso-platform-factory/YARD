# tree-view: a tree of nodes with lazy children

<p><img src="../images/tours/tree_view_tour.gif" alt="Expanding a folder in the large tree" width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Tree view</b>: Open the first folder and move selection down to a child row.</sub></p>

A file browser, an outline, a settings index, or a set of folders is a tree: branches that open and close, children that load when first opened, a selection, and keys to move through it. YARD has lists and a table, but no tree. `tree-view` adds `yard_ui::TreeView`.

The research behind this contract is kept by the lead. Its sources:
- Zed's project panel and outline panel (flattened visible entries, expand and collapse, keyboard), `ui::IndentGuides`, `ui::Disclosure`, and `ui::TreeViewItem`, as design only (GPL); `IndentGuides` may be wrapped inside `yard_ui`;
- GPUI's `uniform_list` at the pin, and YARD's `DataTable` (rows of one height, selection by id, the active row, accessibility) and `scroll` helpers;
- the WAI-ARIA tree view pattern; macOS `NSOutlineView`, WinUI `TreeView` (`HasUnrealizedChildren`, `Expanding`), GTK, Qt `QTreeView`;
- AccessKit at the pin and its macOS, Windows UIA, and AT-SPI adapters.

Zed's `TreeViewItem` has two levels and fixed sizes, so YARD draws its own rows in `yard_ui`.

## What a tree is

- **Nodes** have an id (stable, unique in the tree), a plain-text label (for accessibility and type-to-find), the application's data, and children: none (a leaf), known children (possibly none), or lazy (loaded on first expand).
- **Lazy children** come from a loader the application gives: expanding a lazy node starts it and shows a "Loading…" row (muted text until #65 `feedback` adds a spinner); collapsing the node or reloading it cancels the work in flight; a failure shows an error row that retries on click, `enter`, or `space`. Loaded children are kept until reloaded.
- **Many loads at once** (as `*` can start): a few run at a time and the rest wait in a queue; closing a branch cancels its waiting and running loads; loads that finish together update the visible rows once per frame.
- **Validation:** duplicate ids (in the roots, set children, or a load's result) are refused with a `WARN`, and the tree keeps its previous state.
- **Kept children:** when `set_roots`, `set_children`, or a finished load brings a loaded lazy branch again as lazy, it keeps its children, and what was open under it stays open. A load that was waiting, running, or failed on it or under it starts again, at once if the branch is open, otherwise when it next opens. If a new node uses an id from under that branch, the new nodes win: the whole branch is unloaded, and loads again if it is open.
- **Rows** are drawn by the application (a default draws the label) and hold no focusable controls.
- **Empty:** a muted line saying there is nothing to show (the application can set the text).

## Small edits

`TreeView::edit(edits, cx)` changes a tree without replacing a sibling list. It takes a list of `TreeEdit`, applies it in order, and rebuilds the visible rows at most once:

```rust
tree.edit([TreeEdit::Rename { id, label: "Notes".into() }], cx)?;
```

| Edit | What it does |
|---|---|
| `Insert { parent, index, node }` | adds a node with its children; under a leaf, the leaf becomes a branch |
| `Remove { id }` | removes the node and everything under it, and cancels its loads; a parent that loses its last child stays an empty branch |
| `Rename { id, label }` | changes the label, for type-to-find too; no row is rebuilt |
| `Move { id, parent, index }` | moves the node with its subtree, its open branches, its loaded children, and its running loads |

- `parent: None` is the root level. An `index` past the end adds at the end; a `Move` counts the siblings without the moved node.
- The selection and the active row follow a moved node while it is visible. When the active row is removed, the row now in its place becomes active, or the last row. Both go by id and are compared once, after the call, so a node removed and inserted again in one call stays selected.
- **Refusals.** Each edit is checked before it changes anything. The first refused edit ends the call with its error, and the edits before it stay:

| Error | When |
|---|---|
| `DuplicateNodeId` | an inserted id is already in the tree, or twice in the new node |
| `UnknownNode`, `UnknownParent` | the node or the parent is not in the tree |
| `NotLoaded` | the parent is a lazy branch that was never loaded: its loader brings the node |
| `MoveIntoItself` | the new parent is the node itself, or is under it |

## What it looks like

It follows `ui-design-rules.md`:
- rows of one height from the scale; the indent per level, the disclosure slot, and gaps from the scale;
- a branch has Zed's `ChevronRight` or `ChevronDown` through `yard_ui::Icon`, in a slot that a leaf keeps empty so labels align; clicking the chevron opens or closes the branch without selecting;
- indent guides under each open branch, the active row's branch highlighted, as Zed's panels draw them; they are visual only;
- rows are transparent at rest; hover is `ghost_element_hover`, selection `ghost_element_selected`, and the keyboard's active row has the `border_focused` ring;
- long labels end with an ellipsis; the tree does not scroll sideways;
- indentation stops growing where the chevron and a minimum label width from the scale would no longer fit in the tree's width, so a deep row in a narrow sidebar still shows its chevron and the start of its label; indent guides stop with it, and the level stays correct for accessibility.

## Size and scroll

- **Virtualized.** The open nodes are flattened into visible rows, and only the visible rows are built; 100,000 nodes are fine.
- **Cost of a change.** Opening, closing, or replacing children under a branch that is itself hidden changes no visible row and costs no work over them. A change that shows or hides rows rebuilds the visible rows once, as Zed's project panel does; never per frame.
- **Wheel and scrollbar** as YARD's table and list: one axis per wheel event, the edges hand the wheel to the parent, YARD's scrollbar.
- **Reveal.** Keys, type-to-find, a click, and keyboard focus show the active row with the least scroll; so does closing the branch that held it, which makes its parent active. `set_active(&id, reveal, cx)` says whether it scrolls (`Reveal::Nearest` or `Reveal::Keep`).
- **Changes keep the view.** Opening, closing, replacing, or loading a branch keeps the first visible row where it was, even when the active row moves.

## Selection

- `TreeSelectionMode::None`, `Single`, or `Multiple`, by node id, as `DataTable`'s rows:
  - a click selects one; `shift`-click extends over the visible rows; `cmd`-click (macOS) or `ctrl`-click toggles;
  - from the keyboard, arrows move the active row only; `space` selects (or toggles in `Multiple`); `shift` with arrows, page keys, and `home`/`end` extends, passing over loading and error rows; `cmd-a`/`ctrl-a` selects all visible nodes.
- Collapsing a branch removes its hidden descendants from the selection, and moves the active row to the branch if it was inside.
- Events: `ActiveChanged`, `SelectionChanged`, `ExpandedChanged`, `Activated`, `ChildrenLoaded`, `LoadFailed`.

## Keyboard and focus

- The tree is one tab stop with an active row; coming back restores it. Focus from the keyboard makes the first row active when there is none and shows it; focus from the mouse leaves the choice to the click, so the tree never moves between the press and the release. When a focused tree that was empty gets rows, its first row becomes active.
- `up`/`down` move; `right` opens a closed branch, or moves to the first child of an open one; `left` closes an open branch, or moves to the parent; `home`/`end` (and each system's corner keys, as `DataTable` binds them) go to the first and last visible row; `pageup`/`pagedown` move by a page.
- `enter` activates the node (`Activated`); double-click opens or closes a branch, and activates a leaf.
- `*` opens every sibling branch of the active node, lazy ones starting to load.
- **Type-to-find:** typing letters moves to the next visible node whose label starts with them (case-insensitive), wrapping; the typed text resets after a short pause; a node that still matches a longer text stays active; typing one letter again cycles through the matches. Hidden descendants of closed branches, loading rows, and error rows are skipped. Each key costs at most one pass over the visible rows, comparing labels normalized once when they are set.
- Keys bound for the tree do not reach the window around it.

## Row menu

`TreeView::with_row_menu(build)` gives every node a context menu. The builder receives an empty menu and a `RowMenu { row, rows }`: the node the menu was opened on, and the nodes its items act on.

```rust
TreeView::new("files", roots, cx)?.with_row_menu(|menu, target, _, _| {
    let rows = target.rows.clone();
    menu.entry("Remove", move |_, cx| remove(&rows, cx))
})
```

- **By pointer:** a right-click (and `ctrl`-click on macOS) focuses the tree and makes the row active. A selection that holds the row stays; otherwise the row becomes the selection. With `TreeSelectionMode::None`, `rows` is that row alone. The view does not move, and no branch opens or closes.
- **By key or a screen reader:** `shift-f10`, the Menu key (Windows and Linux), and the "show context menu" action open it under the active row, which is first shown with the least scroll. A tree without an active row takes its first one.
- The builder runs once each time the menu opens, after focus and selection are set, and may read and update the tree. A menu without items opens nothing.
- Loading and error rows, and the space below the rows, have no menu. A tree without a builder leaves these events to the elements around it.
- Closing the menu gives focus back to the tree, unless the chosen item moved it.

## Accessibility

- The tree is a `Tree` named by the application, multi-selectable in `Multiple`, with the active row as its active descendant. It carries no set size: the pinned UIA and AT-SPI adapters read an item's set size from its container, so a count on the tree would be reported for every item.
- Each built row is a `TreeItem` with its label, level, position among its siblings and their count, expanded (branches), and selected (when selectable), with the expand and collapse actions.
- A loading or error row shown among a branch's children (as when a reload keeps the old children visible) counts as one of those siblings, so positions and counts agree.
- The active row's description says what the pinned adapters drop (level, open or closed or loading, position, selected), localized.
- The pinned adapters do not pass everything; the gaps are recorded and do not block the feature.

## Logging

| Group | When |
|---|---|
| `tree-set-roots{roots}` | the roots are replaced; a refusal is a `WARN` |
| `tree-edit{edits}` | a list of small edits; a duplicate id is a `WARN`, another refusal is at `debug` |
| `tree-expand{depth, lazy}` | a branch opens |
| `tree-collapse{depth, hidden_rows}` | a branch closes |
| `tree-expand-siblings{depth, expanded}` | `*` |
| `tree-load-children{depth}` | a lazy load runs (spawned inside the group): loaded, cancelled at `debug`, failed at `WARN` |
| `tree-activate{depth, via}` | a node is activated (`via` is `key` or `click`) |

Movement, a requested reveal, selection, type-to-find, and rows built log at `trace`. No label, id, typed text, data, or error text appears in any log line.

## Tests

- **Model:** 0, 1, and 100,000 nodes over several levels, with the built rows bounded; expand, collapse, `set_roots`, set children, duplicate ids refused; a density and UI font size change.
- **Edits:** every edit and refusal, lists that stop part way, one rebuild for each call, the active row and the selection, loads of removed and moved nodes, and kept children in each way of replacing them.
- **Lazy:** loading row, loaded, empty result, failure and retry, cancel on collapse and on reload, a slow load finishing after collapse (ignored).
- **Selection:** every gesture and key in each mode; pruning on collapse; events.
- **Keyboard:** every key above, `*` with lazy siblings, type-to-find (prefix, pause, cycling, wrap, skipping hidden rows), no key leak, focus return.
- **Accessibility:** roles, names, levels, positions, expanded, selected, actions, active descendant and its description.
- **Logging,** in a file of its own, run 20 times.

### The test extension

`examples/tree_view_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Tree view** tab, opened from the Tours list or with **Tours: Open Tree view**; it does nothing until the tab is first selected, and `TREE_VIEW_TOUR=<case>` opens the tab on that case at startup. All data is made up in memory; nothing reads the disk.

| Case | What it shows |
|---|---|
| `large` | 100,000 nodes over several levels: open and close all, jump to a deep node, indent guides on and off; the visible count, active depth, and built range in a status line. |
| `lazy` | A file-system-like tree: lazy folders, an empty one, a slow one (loading row, cancel by closing), a failing one (error row; retry succeeds), and Reload. |
| `selection` | `Single`, `Multiple`, and `None` trees: pointer and keys, `*`, type-to-find; the selection, active node, and last event in a status line. |
| `empty` | An empty tree with its text, a one-node tree, and removing the active node while focused. |
| `edit` | A lazy folder whose loaded children are added to, renamed, moved, and removed, five nodes added in one call, and a refresh of the roots that keeps the folder open. |

## Stages

Done. `yard_ui/tree_view` was written in `src/dev/` and promoted (`34fedff`). The production part it changed, `yard_ui/theming` (the tree's keys), was stamped after review; the `yard_ui` locales gained the tree's strings.

## Parts

- **A:** the model, flattening, rows, disclosure, indent guides, scroll, the empty state, and logging for expand and collapse.
- **B:** lazy children, selection, keys, and type-to-find.
- **C:** accessibility and the tour.

## Not in this slice

- Drag and drop and reordering (#66 `clipboard-dnd`).
- An editor in a row to rename a node (`TreeEdit::Rename` changes its label), and focusable controls inside rows.
- Rows of different heights, columns (a tree grid), sticky ancestors, folding single-child chains, and tri-state checkboxes.
- A filter bar (type-to-find only moves).
- A spinner for loading rows (#65 `feedback`).
