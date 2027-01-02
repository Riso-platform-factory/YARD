# Layout

<p><img src="images/tours/layout_tour.gif" alt="Selecting the b, c and a cards in the layout's tabs" width="960" /></p>
<p><sub><code>LAYOUT_TOUR=tabs cargo run -p yard dev</code>: Select b, then c, then a, and read the selected card's node name.</sub></p>

The body of every window holds a tree of layout containers and views. Extensions define the default layout, and users can split, rearrange, resize, hide, show, and zoom nodes. Changes are recorded in a user layer and saved between runs.

## Splits and Tabs

The shell provides three built-in layout containers:

- **Row (`yard.row`):** Arranges children horizontally from left to right.
- **Column (`yard.column`):** Arranges children vertically from top to bottom.
- **Tabs (`yard.tabs`):** Displays a tab bar at the top and shows one selected child at a time.

### Tab Bar Behavior

- **Titles and icons:** Each tab shows its node's title and optional icon (or the node ID if the component provides no title). The selected tab's title uses the default text color; inactive tabs use the muted text color. A title takes at most 12 rem and is cut at its end with an ellipsis; resting on a tab whose title is cut shows all of it.
- **Unsaved work:** A tab whose view says that it holds unsaved work ([`Titled::edited`](building/extensions/layout-and-components.md)) has a small accent dot in front of its title, selected or not, and a screen reader says "Edited" after its name. The dot moves nothing in the tab. A page's own tab never has it; a page that edits documents marks them in its tabs (`Tab::edited`). Closing such a tab asks nothing by itself: that is [`on_tab_close`](building/extensions/layout-and-components.md#asking-before-a-tab-closes).
- **Overflow:** Tabs keep their natural width, up to that title width. When tabs exceed the bar's width, the tab bar scrolls horizontally with a trackpad gesture or mouse wheel (horizontal or vertical). Selecting a tab automatically scrolls it fully into view. Tab-bar scroll position is not saved between runs.
- **Closing tabs:** Hovering over a tab reveals a close button (`Close Tab` tooltip) on the right side of the tab. Clicking the close button, middle-clicking the tab, or running `yard::CloseTab` (`cmd-w` on macOS, `ctrl-w` elsewhere) removes the node. The key closes the selected tab of the innermost tabs container around the focus, or the selected [page](#pages) while one is open; it never closes the window. Required nodes have no close button and cannot be closed. The component's extension can refuse, or ask the user first, with [`on_tab_close`](building/extensions/layout-and-components.md#asking-before-a-tab-closes). When the selected tab is closed, hidden, moved away, or becomes empty, the tab used before it is selected again; without one, the nearest shown tab to its left, then to its right. Closing another tab keeps the selection. At startup without a usable saved selection, and after a reset, the first shown tab is selected.
- **A tab's menu:** Right-clicking a tab, or `shift-f10` or the Menu key on a tab that has the keyboard, opens a menu: **Close Tab**, **Close Others**, **Close Left**, **Close Right**, and **Close All**. It does not select the tab. An entry that would close nothing is disabled, and tabs without a close button stay. Several tabs close from left to right, each as by its own close button; when one is refused, or the user cancels its question, the rest stay. The tab of an item has only **Close Tab**.
- **Reopening a closed tab:** `yard::ReopenClosedTab` (`cmd-shift-t` on macOS, `ctrl-shift-t` elsewhere, and **Window > Reopen Closed Tab**) puts the last tab the user closed back at its place, with everything in it, and selects it. If its container is gone, it goes to the end of the one in use. Pressing it again brings back the one before; each window keeps the last 20. Its views are new: what a component saves with [`NodeState`](building/extensions/layout-and-components.md) or in its props comes back, anything else does not. The list is empty after Reset Layout, a switch of layouts, and a restart. Item tabs and pages are not in it.
- **Item tabs:** Tabs backed by an extension's dynamic item list (such as open documents) show a `+` button (`New Item`) at the end of the bar outside the scrolling area, and closing a tab asks the owning model to close that item.
- **Bar items:** Extensions can put items at the end of a tabs container's bar with `Bar::tabs("<node>")` (see [Bar Items](#bar-items)). They come after the `+`, stay put while the tabs scroll, and a tab dropped on them goes to the end of the bar.
- **Keyboard switching:** Move between tabs in the focused container with `yard::SelectNextTab` (`cmd-}` / `alt-cmd-right` on macOS, `ctrl-pagedown` on Linux and Windows) and `yard::SelectPreviousTab` (`cmd-{` / `alt-cmd-left` on macOS, `ctrl-pageup` on Linux and Windows).
- **Focus in tabs:** Selecting a tab puts the keyboard focus in its content: on the control that had it last in that tab, else on the first control that `Tab` would reach. Content without a control leaves the focus on the tabs container. This holds for a click on a tab or on the empty part of the bar, the keys above, a new item, and the tab that takes over when the selected one is closed, hidden, moved away, or becomes empty. It applies only while the focus is in the container: a tab selected from code never takes the focus from another node, a bar, a page, or a modal. On a tab reached with `Tab`, the arrows, `Home`, and `End` select tabs and the focus stays on the bar. What is remembered is per window and is not saved.

## Drag to Move and Split on Drop

Any tab in a `yard.tabs` container can be dragged to another place in the same window. Moving a node preserves its view and state.

While dragging, valid drop zones highlight using the theme's `drop_target` color:

- **Tab bar:** Dropping onto another tab inserts the node at that tab's position, and a line in `drop_target_border` shows on which side of that tab it will land; dropping onto the empty space at the end of the bar appends it last.
- **Center of a tabs container:** Dropping onto the center of a tabs container's content moves the node into that container as the last tab and selects it.
- **Edges of a split child or tabs container:** Each edge zone is the outer 20% of the node's shorter side (highlighting that half of the node):
  - Dropping on an edge **along** the parent split's axis (left/right in a row, top/bottom in a column) moves the node directly into that split before or after the child.
  - Dropping on an edge **across** a split's axis, or on **any** of the four edges of a tabs container, creates a new `yard.row` or `yard.column` around the target with equal shares and places the dropped node in a new `yard.tabs` container on that side. New containers receive node IDs `split-<n>` and `tabs-<n>` using the first unused positive integer `<n>`. The selected tab can be split out of its own container this way, when another shown tab stays behind.

When the user moves or closes the last tab of a tabs container that a drop made, that container goes too, and a row or column that a drop made with one child left is replaced by that child, at its place and size. So splitting a tab out and dragging it back gives the first layout again. It is one change, saved once. A container that an extension placed stays, also when it is empty, and so does one that still holds a hidden node.

Drops that would create a cycle (dropping a node onto itself or into its own subtree), leave a tabs container without a shown tab by splitting it from itself, or violate a slot or context rule are refused without changing the layout.

Pressing `escape` while dragging a tab cancels the drag: the highlight goes away, and nothing changes. The same press does nothing else, so an open popup stays open.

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

## From the Keyboard

The [default keys](./key-bindings.md#shell-and-command-palette) do the same work as the mouse, and the result is the same layout:

- **Split** (`cmd-k` or `ctrl-k`, then an arrow) takes the selected tab of the focused node's `yard.tabs` container out on that side, like a drop on that edge. At least one shown tab must stay behind.
- **Move tab** (the same with `shift`) puts it in the tabs container on that side, like a drop on its middle. A container around the tab's own one does not count as one on that side. With none there, the tab is split out.
- **Grow** and **shrink** move the divider of the nearest row or column around the focus by 2 rem. They stop at the minimum sizes, and never hide a child.
- **Reset** gives every row and column around the focus its even shares again.

The focus stays on the tab that moved. While a node is zoomed, these keys do nothing.

## Zoom

Focusing any node inside the window body and running `yard::ToggleZoom` (`shift-escape` or **View > Zoom**) expands that node over the entire body while keeping the title bar and status bar visible. The zoomed node is drawn as a card with a margin, a border, and a shadow, so it is clear that other nodes are hidden. A **Zoom Out** button is at the end of its tab bar, or, for a node without a tab bar, in a strip above it with the node's title. The button, or running `yard::ToggleZoom` again, restores the full layout; the focus stays in the node.

- A zoom target must be a shown body node with an existing view. Zooming a node in the title bar or status bar, the body's root node, a hidden node, or an item-slot copy is refused.
- Zoom automatically ends if the zoomed node is hidden, removed, or becomes empty, on a layout reset, or when switching named layouts.

## Hiding, Showing, and Toggle Buttons

- `yard::Hide` (**View > Hide Node** or via the Command Palette) hides the focused node. Hidden nodes retain their view and in-memory state, take no space in splits, preserve their split share or fixed size, and drop their tab from tab bars. Hiding a container hides its entire subtree without altering descendants' own hidden flags. When the hidden node had the focus, the focus moves to the next shown node beside it, else the one before it, else the nearest shown node around them; a row or a column passes it to its first shown child, and a tabs container to the content of its selected tab, or takes it itself when that has no control. So pressing Hide again hides that node too. Removing the focused node moves the focus the same way.
- Required nodes (and any ancestor containing a required node) cannot be hidden or removed.
- Extensions can place `yard.toggle` buttons (commonly in the status bar) that show or hide a target node on click. A toggle configured with `alone: true` hides other visible siblings in the same slot before showing its target.
- Components that report themselves empty take no space in splits and tabs automatically without recording a hide operation; they reappear as soon as they have content again.

## Saving, Restoring, and Resetting

Layout changes made by the user (moves, splits, resizes, hides, shows, closed tabs) are stored as a sequence of operations in a **user layer** on top of the default layout:

- The main window saves its default layout's user layer to `layout.json` in the application's data directory.
- Other [named layouts](./layout/named-layouts.md) save their user layers to `layouts/<name>.json`.
- Layout files are written in the background after a short pause (100 ms, capped at 2 s of continuous edits), and pending changes are written when the application quits. Several changes in one burst write the file once. Switching to another layout and back before a write finishes shows the pending changes.
- Multi-window sessions store each window's per-layout user layers in `session.json` (see [Windows](./windows.md#window-bounds-and-session-restore)).
- Selected tabs (`yard.tabs`) and zoom state (`yard.window`) are saved in `state.json` and restored on startup.
- Resetting the layout discards the current layout's user layer, clears zoom (also when there is no layout change to discard), and restores the default layout (or the active named layout's definition).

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

## The Window's Regions

Every window has the same regions:
- a title bar;
- an Activity Bar;
- a left side bar;
- the body;
- a right side bar;
- a status bar.

The regions belong to the shell. Each one shows only when something is contributed to it. The title bar is the exception: it is always drawn, because it holds the window controls. With no contribution, a window is a title bar over the body, and the body holds the application's root (`place_root`).

See [window-bars](./development/window-bars.md) for every rule. Side bars take views, the bars take items, and the body shows pages.

### Side Bar Views

An extension adds a view to a side bar. The view's body is the extension's own view:

```rust
ext.register_view(cx, View::new("explorer")
    .at(SideBar::Right)
    .icon(IconId::parse("explorer.files")?)
    .title("Explorer")
    .order(10),
    |window, cx| cx.new(|cx| Explorer::new(window, cx)).into());

ext.set_view_badge(cx, "explorer", Some(3));
```

In an application, give the view its title with `.title_key("<catalog key>")` instead of `.title(..)`: the title is read from the catalogs on each draw, so it follows a live language switch. Pages take `.title_key` the same way.

**What the shell draws for the views** (no extension draws these):
- **The toggle:** a side bar with a view gets its toggle in the title bar, on that side.
- **The left side bar's view icons** are in the Activity Bar.
  - They stay while the side bar is closed.
  - Clicking one opens the side bar on that view or switches to it.
  - Clicking the shown view's icon closes the side bar.
- **The right side bar's view icons** are in the title bar, and only while that side bar is open.

**How the views behave:**
- **One view at a time:** each side bar shows one view. A view is created the first time it shows, and kept while the window lives.
- **From your code:** `ext.show_view(window, cx, id)`, `ext.toggle_view(..)`, and `ext.focus_view(..)` do what a "Show Search" or "Find in Files" command needs, for the extension's own views.
- **While hidden,** a view need not work: `View::on_visible(|visible, window, cx| ..)` tells it when it is shown and hidden.
- **The first time a window opens,** each side bar starts closed, with its first view selected.
- **Remembered per window:** the selected view, whether the side bar is open, and its width.
- **Sizes:**
  - the Activity Bar is `3rem` wide;
  - a side bar starts at `16rem`, and can be `10rem` to `100rem`;
  - dragging a sash resizes the side bar, and double-clicking it resets the width;
  - dragging a sash below `10rem` closes the side bar.
- **A badge** shows a number on a view's icon, up to `99+`.

**Keys:**

| Action | macOS | Windows and Linux |
|---|---|---|
| `yard::ToggleLeftSideBar` | `cmd-b` | `ctrl-b` |
| `yard::ToggleRightSideBar` | `cmd-alt-b` | `ctrl-alt-b` |

### Bar Items

The title bar, the status bar, and the Activity Bar take **items**: an icon, a short text, a tooltip, and a click. The shell draws every item the same way. Nodes cannot be placed in the bars: `ext.place` into `title_bar` or `status_bar` is refused with an `INFO`, and such operations in a saved layout are skipped and drop out at the next save.

```rust
ext.register_item(cx, Item::new("sync")
    .at(Bar::Status(Side::Right))
    .icon(IconId::parse("sync.cloud")?)
    .text("Synced")
    .tooltip("All changes are saved")
    .on_click(Click::popup(|window, cx| cx.new(|cx| SyncDetails::new(window, cx)).into())));

ext.register_item(cx, Item::new("new-file")
    .at(Bar::Activity(End::Top))
    .icon(IconId::parse("files.new")?)
    .tooltip("New File")
    .on_click(Click::action(NewFile)));

ext.update_item(cx, "sync", |item| item.text("Syncing…"));
ext.set_item_hidden(cx, "sync", true);
```

**Placement and content:**
- **Where:** `Bar::Title(Side)` and `Bar::Status(Side)` take `Side::Left`, `Center`, or `Right`; `Bar::Activity(End)` takes `End::Top` or `Bottom`. A lower `order` comes first; ties go by id.
- **At the end of a tabs bar:** `Bar::tabs("<node>")` draws the item at the end of the bar of the `yard.tabs` node with that id, in every window that shows it, after the item tabs' `+`, with the `+`'s size. Where no such node is shown, the item is not drawn, and that is not an error; a blank node id is refused with an `ERROR`. Its popup opens under it, lined up with its right edge ([tabs-trailing-actions](./development/tabs-trailing-actions.md)).
- **Required content:** an item needs an icon or a non-empty text, or a view with a text or a tooltip. An Activity Bar item needs an icon.
- **Refusals:** an item without the content it needs, or with an id another extension has taken, is refused with an `ERROR`.
- **Long text:** the text is at most `15rem` wide, on one line, cut at its end with an ellipsis. An item without a tooltip then shows its whole text as one.
- **Updates:** `update_item` may be called as often as the source changes: an update that changes nothing does nothing, and an open popup stays open with its content and focus.
- **Hidden by the user:** a right-click on the status bar (or `shift-f10` on one of its items) lists its items with a check mark, and hides or shows one. The choice is kept in `settings.json` as `"status_bar": {"hidden_items": ["sync"]}` and is on the Settings page, under Appearance. An item shows when neither its extension nor the user hides it; `set_item_hidden(false)` does not bring back what the user hid.
- **Names and keys:** each item is a button named by its whole text, else its tooltip, else its id. `enter` and `space` activate it.
- **A view of your own:** `Item::view` draws your view inside the button in place of the icon and the text. Use it for what follows the window or changes by itself: the view observes its own source and calls `cx.notify()`, and only its window draws again.

  ```rust
  ext.register_item(cx, Item::new("encoding")
      .at(Bar::Status(Side::Right))
      .text("Encoding") // the name for a screen reader, and the tooltip
      .view(|window, cx| cx.new(|cx| EncodingLabel::new(window, cx)).into()));
  ```

  Each window gets a view of its own, kept while the item is hidden. The button stays YARD's: the view takes no focus and no clicks, and is at most `15rem` wide. The Activity Bar draws the icon instead of the view.

**Clicks:**
- **`Click::action`** dispatches an action from the item.
- **`Click::popup`** opens the item's popup. The shell draws its frame (surface, border, radius, shadow) and scrolls it when the window is small; the content draws no frame of its own.

**Popups:**
- **Position:** a popup opens toward the inside of the window and stays at least `0.5rem` inside its edges. Content that does not fit scrolls.
- **One per window.**
- **Closing:**
  - `escape`;
  - a click outside or on its item;
  - the focus leaving it;
  - the view's `DismissEvent`;
  - its item loses its popup, moves to another bar, is registered again, or is hidden;
  - a modal opening.

  It stays open when the user switches to another application.
- **The view** is a `Focusable` entity that emits `DismissEvent`, given with `.into()`.

### Pages

The body shows one **page** at a time in each window, and every open page is a tab in the middle of the title bar ([page-tabs](development/page-tabs.md)). The application's root (`place_root`, with its layout tree) is not a page and has no tab: the body shows it while no page is open. An extension can register its own pages and open them as tabs:

```rust
ext.register_page(cx, Page::new("workspace").title("Workspace"),
    |window, cx| cx.new(|cx| Workspace::new(window, cx)).into());

ext.open_page(window, cx, "workspace");
ext.set_page_bars(window, cx, "workspace", PageBars::new()
    .status_bar([Item::new("branch").text("main")]));
ext.close_page(window, cx, "workspace");
```

**The tabs:**
- `open_page` adds the page's tab after the selected one and selects it. Opening an open page selects its tab.
- `close_page`, the tab's close button, a middle click, or `yard::CloseTab` (`cmd-w` / `ctrl-w`) closes it (`yard::ClosePage` does the same and has no default key); the open page used most recently before it shows again, else a neighbour. Closing the last page shows the root.
- A page tab has the same menu as a [layout tab](#tab-bar-behavior), to close it, the others, those on one side, or all of them.
- `ctrl-tab` and `ctrl-shift-tab` (`yard::SelectNextPage`, `yard::SelectPreviousPage`) switch between pages. Escape does not close a page.
- A page's view is created when it first opens in a window, and kept while the window lives.
- The root's tree stays alive while a page is shown, but counts as hidden. Zoom and layout actions are refused meanwhile.
- The tabs open in each window, their order, and the selected one are remembered in the session.

**The middle of the bars:**
- With no page open, the title bar's middle shows the window's title and the items placed in the center. While a page is open, it holds the page tabs, and items placed in the center move to the end of the left group.
- The selected page may claim the middle of the status bar with `Tabs` (a tab list the shell draws) or with items. It takes all the room between the two groups.
- The claim ends when the page closes or another tab is selected, and comes back when the page is selected again.
- Tabs and items are controls. The blank space still drags the window.

**Focus:**
- **Opening a page:** if the focus was in the root, or nowhere, it moves to the page's first focusable control. The exact control that had it is remembered.
- **Closing the last page:** the remembered control takes the focus back, if the focus was inside the closed page.
- **Focus elsewhere** (a bar, a side bar, a modal) is left alone.

### Arranging the Bars

This is optional, and it is the developer's choice, not the user's. A developer who writes nothing gets the defaults.

```rust
use yard_app::{Bars, Meet, Region, SideBar, ViewIcons};

pub fn application() -> yard_app::Application {
    yard_app::application!().bars(
        Bars::default()
            .title_bar(Meet::Joined)
            .view_icons(SideBar::Left, ViewIcons::TitleBar)
            .without(Region::RightSideBar)
            .open_at_first(SideBar::Left),
    )
}
```

- **`Meet::Plain`** (the default) draws each bar as one surface across the window.
- **`Meet::Joined`:** above or below an open side bar, the bar takes that side bar's color and width.
  - On the left, this includes the Activity Bar.
  - The side bar's border runs through the bar.
- **`view_icons`** moves a side bar's view icons between the Activity Bar and the title bar.
- **`without`** leaves a region out, whatever extensions contribute. The title bar and the body cannot be left out.
- **`open_at_first`** opens a side bar in a new window.

### Focus

- **`f6` and `shift-f6`** move the focus through the regions that show and hold something focusable, wrapping around:
  1. the title bar;
  2. the Activity Bar;
  3. the left side bar;
  4. the body;
  5. the right side bar;
  6. the status bar.
- **A click on blank space** in a bar does not take the focus, except a right-click in the status bar: it opens the menu of the items, and closing the menu gives the focus back.
- **Accessibility:**
  - each region is named;
  - a toggle says which side bar it controls and whether that side bar is open;
  - a view icon says whether it is selected.

### Colors

`yard.activity-bar-background`, `yard.activity-bar-border`, `yard.side-bar-background`, and `yard.side-bar-border` are registered colors (see [Themes](./themes.md)). VS Code themes set them from `activityBar.*` and `sideBar.*`.

### Layouts Saved Before the Workbench Was Removed

The workbench (#44, #53) had anchors: `yard-workbench`, `yard-workbench-center`, `yard-editor-area`, `yard-panel`, `yard-primary-side-bar`, `yard-secondary-side-bar`, and `yard-activity-bar`. They are gone.

- **A saved layout's operations on them,** and on nodes added under them, are skipped with an `INFO`, and drop out at the next save.
- **Their ids are reserved:** an extension cannot use them.

## Reference

### Lifecycle Trace Groups

| Group | Fields | When |
|---|---|---|
| `layout-save` | `operations` | Saving a window's user layer to disk |
| `layout-restore` | `file`, or `layout` for a window that keeps its named layouts' user layers in memory | Restoring a saved user layer |
| `layout-reset` | `extension` | Discarding the active layout's user layer |
| `split-on-drop` | `node`, `target`, `edge` | Splitting a target on drag-and-drop: the operations of the split apply together or not at all, and a refused split logs its reason here once |
| `zoom` | `node`, `extension` | Zooming a node |
| `zoom-out` | `extension` | Exiting zoom |
