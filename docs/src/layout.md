# Layout

The body of every window holds a tree of layout containers and views. Extensions define the default layout, and users can split, rearrange, resize, hide, show, and zoom nodes. Changes are recorded in a user layer and saved between runs.

## Splits and Tabs

The shell provides three built-in layout containers:

- **Row (`yard.row`):** Arranges children horizontally from left to right.
- **Column (`yard.column`):** Arranges children vertically from top to bottom.
- **Tabs (`yard.tabs`):** Displays a tab bar at the top and shows one selected child at a time.

### Tab Bar Behavior

- **Titles and icons:** Each tab shows its node's title and optional icon (or the node ID if the component provides no title). The selected tab's title uses the default text color; inactive tabs use the muted text color.
- **Overflow:** Tabs keep their natural width. When tabs exceed the bar's width, the tab bar scrolls horizontally with a trackpad gesture or mouse wheel (horizontal or vertical). Selecting a tab automatically scrolls it fully into view. Tab-bar scroll position is not saved between runs.
- **Closing tabs:** Hovering over a tab reveals a close button (`Close Tab` tooltip) on the right side of the tab. Clicking the close button or middle-clicking the tab removes the node. Required nodes have no close button and ignore middle clicks. Closing, hiding, or losing the selected tab falls back to selecting the first shown tab.
- **Item tabs:** Tabs backed by an extension's dynamic item list (such as open documents) show a `+` button (`New Item`) at the end of the bar outside the scrolling area, and closing a tab asks the owning model to close that item.
- **Keyboard switching:** Move between tabs in the focused container with `yard::SelectNextTab` (`cmd-}` / `alt-cmd-right` on macOS, `ctrl-pagedown` on Linux and Windows) and `yard::SelectPreviousTab` (`cmd-{` / `alt-cmd-left` on macOS, `ctrl-pageup` on Linux and Windows).

## Drag to Move and Split on Drop

Any tab in a `yard.tabs` container can be dragged to another place in the same window. Moving a node preserves its view and state.

While dragging, valid drop zones highlight using the theme's `drop_target` color:

- **Tab bar:** Dropping onto another tab inserts the node at that tab's position; dropping onto the empty space at the end of the bar appends it last.
- **Center of a tabs container:** Dropping onto the center of a tabs container's content moves the node into that container as the last tab and selects it.
- **Edges of a split child or tabs container:** Each edge zone is the outer 20% of the node's shorter side (highlighting that half of the node):
  - Dropping on an edge **along** the parent split's axis (left/right in a row, top/bottom in a column) moves the node directly into that split before or after the child.
  - Dropping on an edge **across** a split's axis, or on **any** of the four edges of a tabs container, creates a new `yard.row` or `yard.column` around the target with equal shares and places the dropped node in a new `yard.tabs` container on that side. New containers receive node IDs `split-<n>` and `tabs-<n>` using the first unused positive integer `<n>`, and an emptied source `yard.tabs` container stays in place.

Drops that would create a cycle (dropping a node onto itself or into its own subtree) or violate a slot or context rule are refused without changing the layout.

## Resizing Splits and Snap-Hide

Children in a row or column can be either **flexible** (sharing remaining space by weight, default share `1`) or **fixed** (keeping a pixel width or height, or a component's preferred size in rems). When a child appears in both `sizes` and `shares`, `sizes` takes precedence.

- When a window grows, flexible children absorb the extra space while fixed children keep their size.
- When a window shrinks, flexible children shrink down to their minimums first; only then do fixed children shrink proportionally, never below their own minimums.
- In a split where every shown child is fixed, the last shown child absorbs any remaining or deficit space so the split always fills its area.
- Every component has a minimum size in rems (default `5rem` wide by `6.25rem` tall, which is `80px` by `100px` at a `16px` UI font). Container minimums come from their shown children (or the component's own `min` hint if larger):
  - **Splits:** the sum of shown children's minimums along the split's axis, and the largest shown child minimum across it.
  - **Tabs:** the largest minimum among its children, plus the tab bar's height.

### Dragging and Resetting Handles

- Drag the `4px` resize handle centered on the `1px` divider between two children to resize them. Releasing the mouse records the resulting shares and fixed sizes in the user layer.
- Double-click a handle to reset flexible shares in that split back to equal proportions (fixed sizes remain fixed).
- **Snap-hide:** Dragging a divider so a child would become smaller than half its minimum snaps that child shut. Releasing hides the child (`hide` operation) while keeping its previous share or fixed size. Dragging back past half the minimum before releasing cancels the snap. Required nodes cannot be snapped shut and stop at their minimum.
- **Snap-open:** Any hidden child in a split (whether hidden by snapping or by an action) leaves a thin grab line at its position. Dragging that line out past half the child's minimum shows the child again (`show` operation).

## Zoom

Focusing any node inside the window body and running `yard::ToggleZoom` (`shift-escape` or **View > Zoom**) expands that node to fill the entire body while keeping the title bar and status bar visible. Running `yard::ToggleZoom` again restores the full layout.

- A zoom target must be a shown body node with an existing view. Zooming a node in the title bar or status bar, the body's root node, a hidden node, or an item-slot copy is refused.
- Zoom automatically ends if the zoomed node is hidden, removed, or becomes empty, on a layout reset, or when switching named layouts.

## Hiding, Showing, and Toggle Buttons

- `yard::Hide` (**View > Hide Node** or via the Command Palette) hides the focused node. Hidden nodes retain their view and in-memory state, take no space in splits, preserve their split share or fixed size, and drop their tab from tab bars. Hiding a container hides its entire subtree without altering descendants' own hidden flags.
- Required nodes (and any ancestor containing a required node) cannot be hidden or removed.
- Extensions can place `yard.toggle` buttons (commonly in the status bar) that show or hide a target node on click. A toggle configured with `alone: true` hides other visible siblings in the same slot before showing its target.
- Components that report themselves empty take no space in splits and tabs automatically without recording a hide operation; they reappear as soon as they have content again.

## Saving, Restoring, and Resetting

Layout changes made by the user (moves, splits, resizes, hides, shows, closed tabs) are stored as a sequence of operations in a **user layer** on top of the default layout:

- The main window saves its default layout's user layer to `layout.json` in the application's data directory.
- Other [named layouts](./layout/named-layouts.md) save their user layers to `layouts/<name>.json`.
- Multi-window sessions store each window's per-layout user layers in `session.json` (see [Windows](./windows.md#window-bounds-and-session-restore)).
- Selected tabs (`yard.tabs`) and zoom state (`yard.window`) are saved in `state.json` and restored on startup.
- Resetting the layout discards the current layout's user layer, clears zoom, and restores the default layout (or the active named layout's definition).

### Saved File Format and Replay

Layout files use version `1` JSON with an `"operations"` array:

```json
{
  "version": 1,
  "operations": [
    { "op": "hide", "node": "sidebar" },
    { "op": "move", "node": "notes", "parent": "main_tabs", "slot": "children", "after": "editor" }
  ]
}
```

- Supported `"op"` values are `"add"`, `"remove"`, `"move"`, `"hide"`, `"show"`, and `"props"`.
- `"add"` records `"node"`, `"component"`, the originating `"extension"`, `"parent"`, `"slot"`, optional `"props"`, and an optional position.
- Position on `"add"` and `"move"` uses at most one of four mutually exclusive fields: `"index"`, `"first"`, `"before"`, or `"after"`. Omitting them places the node last.
- If a file is unreadable, malformed JSON, or has an unsupported version, YARD logs a `WARN` and falls back to the default layout.
- On restore, each well-formed operation is validated against current shell rules; any refused operation (for example, a missing node or a newly required node) is skipped with an `INFO` reason and drops out on the next save while the remaining operations still apply. While an extension is turned off in the settings (see [Settings](./settings.md#turning-extensions-off)), skipped operations are kept in their place instead and written back, so turning the extension on again restores the layout; the `restored` line counts them as `kept`.

## The Workbench

> **Being replaced by [#54 `window-bars`](./development/window-bars.md):** YARD drops the workbench layer for the window's regions, which take typed contributions from extensions. This section describes what is in production until #54 lands.

An application can turn on the workbench: places in every window's body that extensions put their content in, beside each other.

```rust
// app/<name>/src/startup.rs
pub fn application() -> yard_app::Application {
    yard_app::application!().workbench()
}
```

`app/yard` and applications made with `cargo xtask new-app` turn it on. An application that does not keeps its body as it is: the root it places.

### Anchors

| Anchor | Node | Holds |
|---|---|---|
| Activity Bar | `yard-activity-bar` | nothing yet |
| Primary Side Bar | `yard-primary-side-bar` (`yard.tabs`) | nodes extensions place in it |
| Editor area | `yard-editor-area` | the application's root |
| Panel | `yard-panel` (`yard.tabs`) | nodes extensions place in it, under the editor area |
| Secondary Side Bar | `yard-secondary-side-bar` (`yard.tabs`) | nodes extensions place in it |

- **The application's root:** with the workbench, `place_root` puts its node in the editor area.
- **Putting content in a side bar or the panel:** `ext.place(cx, "<node>", "<component>", "yard-primary-side-bar", "children")`, as in any `yard.tabs`.
- **An empty anchor draws nothing:** an anchor nothing has been placed in takes no space. It shows no rail, no tab bar, no text, and no sash. It appears when something is placed in it, and keeps its shown state and size while empty.
- **Reserved:** these ids belong to the shell. An extension cannot use them, and the anchors cannot be removed, moved, or wrapped in a new split. A layout saved with one of them is refused with a `WARN`.

### Showing, Hiding, and Sizes

| Action | macOS | Windows and Linux |
|---|---|---|
| `yard::TogglePrimarySideBar` | `cmd-b` | `ctrl-b` |
| `yard::ToggleSecondarySideBar` | `cmd-alt-b` | `ctrl-alt-b` |
| `yard::TogglePanel` | `cmd-j` | `ctrl-j` |
| `yard::ToggleActivityBar` | — | — |

- **At first:** the Primary Side Bar and the editor area are shown; the Secondary Side Bar and the Panel are hidden.
- **The editor area** is always shown.
- **Sizes:** the side bars start at `16rem` wide (at least `10rem`), the Panel at `12rem` tall (at least `6rem`). Dragging a sash resizes them; double-clicking it resets that one; dragging one shut hides it, with no grab line left. Sizes are remembered in rems, so they follow the UI font size.
- **Remembered** per window and per named layout, like any layout change.

### Arranging the Bars

The developer, not the user, decides which bars span the window, in the application's code:

```rust
use yard_app::{Arrangement, BarSpan, Span};

pub fn application() -> yard_app::Application {
    yard_app::application!().workbench_with(
        Arrangement::default()
            .title_bar(BarSpan::both(Span::Inset))   // side bars run to the top
            .status_bar(BarSpan::both(Span::Full)),  // the status bar spans the window
    )
}
```

- **`Span::Full`** on a side: the bar spans the window there, and the side bars stop at it. **`Span::Inset`**: the bar sits between the side bars, which run past it. `BarSpan::new(left, right)` sets each side.
- **The default** (`.workbench()`): the title bar and the status bar span the window, and the panel sits between the side bars. No bar runs over another.
- **An inset title bar:** a side bar running to the top has its tab bar at the top of the window, in line with the title bar. The window controls (the traffic lights on macOS) have their room in it, and its blank space drags the window.
- **Refused at startup** with an `ERROR`, the default used instead:
  - a panel spanning a side the status bar does not;
  - crossed corners, which cannot be cut into bands and side bars.

See [workbench-arrangement](./development/workbench-arrangement.md) for every rule.

### Focus

- **`f6` and `shift-f6`** move the focus through the anchors with content: Activity Bar, Primary Side Bar, editor area, Panel, Secondary Side Bar, wrapping around. Nothing happens while a modal or the command palette is open.
- **`tab` and `shift-tab`** move within an anchor and wrap around inside it.
- **Focusing an anchor** from the command palette shows it if hidden and returns to the node that last had the focus there.
- **Hiding the anchor that has the focus** moves the focus to the editor area.
- **Accessibility:** each anchor with content is a named region: the side bars and the Panel are groups, and the editor area is the main region.

See [Key Bindings](./key-bindings.md#the-workbench) for every action.

### Colors

`yard.activity-bar-background`, `yard.activity-bar-border`, `yard.side-bar-background`, `yard.side-bar-border`, `yard.panel-background`, and `yard.panel-border` are registered colors (see [Themes](./themes.md)). VS Code themes set them from `activityBar.*`, `sideBar.*`, and `panel.*`.

## Reference

### Lifecycle Trace Groups

| Group | Fields | When |
|---|---|---|
| `layout-save` | `operations` | Saving a window's user layer to disk |
| `layout-restore` | `file`, or `layout` for a window that keeps its named layouts' user layers in memory | Restoring a saved user layer |
| `layout-reset` | `extension` | Discarding the active layout's user layer |
| `split-on-drop` | `node`, `target`, `edge` | Splitting a target on drag-and-drop |
| `zoom` | `node`, `extension` | Zooming a node |
| `zoom-out` | `extension` | Exiting zoom |
