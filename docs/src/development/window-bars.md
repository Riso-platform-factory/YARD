# window-bars: the window's regions take typed contributions from extensions

<p><img src="../images/tours/window_bars_tour.gif" alt="Window bars: Reveal the left and right sidebars, then open Recent Files from the status bar." width="960" /></p>
<p><sub><code>WINDOW_BARS_TOUR=plain cargo run -p yard dev</code>: Reveal the left and right sidebars, then open Recent Files from the status bar.</sub></p>

The user set the direction in four points:
1. **The regions are always there.** A window has a title bar, an Activity Bar, a left side bar, a body, a right side bar, and a status bar. A region shows only when an extension contributes to it.
2. **Contributions are typed.** An extension contributes only what YARD provides a component for, and each region takes its own kinds. A tree in the title bar is not possible.
3. **Controls follow from contributions.** A side bar that has a view gets its toggle in the title bar. While the toggle is on, the view's icon and the view's body show. While it is off, both are hidden.
4. **The pages open in the body show as tabs in the middle of the title bar** ([page-tabs](./page-tabs.md)), and the selected page may take the middle of the status bar, pushing the other items to the two sides, as Orca puts its tab navigation in the title bar.

This belongs to the window and the layout. There is no workbench layer above them.

## The regions

```text
┌────────────────────────────────────────────────────────────────────┐
│ ●●● [items] ◧ │      the page's zone (tabs…)      │ ▣ ▢ [items] ◨ │  title bar
├───┬───────────┼───────────────────────────────────┼───────────────┤
│ ▣ │ left      │ body                              │ right         │
│ ▢ │ side bar  │ (the open page)                   │ side bar      │
│   │           │                                   │               │
├───┴───────────┴───────────────────────────────────┴───────────────┤
│ [items]              the page's zone                      [items] │  status bar
└────────────────────────────────────────────────────────────────────┘
  ▣ ▢ view icons    ◧ ◨ side bar toggles    the narrow column on the left is the Activity Bar
```

- **The regions belong to the shell,** as `window`, `title_bar`, `body`, and `status_bar` do today. An extension cannot place, move, or remove them, or place nodes in them with `ext.place`.
- **A region nothing contributes to draws nothing** and takes no space: no Activity Bar, no side bar, no status bar.
- **The title bar is the exception:** it is always drawn, because it holds the window controls, the area that drags the window, and the window's title.
- **There is no `Application::workbench()`.** The body holds the application's root (`place_root`).

## What an extension can contribute

| Region | Contribution | What it is made of |
|---|---|---|
| Title bar, status bar | **Item** | an icon, a short text, a tooltip, and a click that runs an action or opens a popup |
| Activity Bar | **Item** | an icon and a tooltip, with the same click |
| Left side bar, right side bar | **View** | an icon, a title, and a body view, which is the extension's own |
| Body | **Page** | a title and a body view, which is the extension's own |
| The middle of the title bar | the page tabs, one per open page | the shell |
| The middle of the status bar, by the selected page | **Tabs**, **Item** | YARD's bar components |

- **The API's types enforce this.** The function that registers into a bar takes an `Item`. There is no way to pass it a view.
- **Free content has two homes:**
  - the body view of a side bar view or of a page;
  - a popup opened from an item.
- **More bar components** (a search field, breadcrumbs, a progress mark) are added as YARD components when an application needs them, not drawn by extensions.

## What the shell derives

The extension draws none of these.

- **A toggle for each side bar** that has at least one view. It sits in the title bar on that side bar's side. With no view, there is no toggle.
- **The view icons of the right side bar** show in the title bar above it, only while it is open. Clicking one selects that view.
- **The view icons of the left side bar** show in the Activity Bar. The Activity Bar stays while the left side bar is closed: clicking an icon opens the side bar on that view, and clicking the icon of the shown view closes it.
- **One view shows at a time** in each side bar.
  - A view's entity is created the first time it shows.
  - It is kept while the window lives, so its state survives switching and closing.

## The title bar's three groups

- **Left group:** the window controls on macOS, then the items placed on the left, then the left side bar's toggle.
- **Middle:** with no page open, the window's title, then the items placed in the center. While a page is open, the window's page tabs ([page-tabs](./page-tabs.md)), one per open page, and the title is not drawn; items placed in the center go to the end of the left group, or right after it when it has a fixed width (joined to a side bar). The strip paints no background of its own, so the title bar's color shows through.
- **Right group:** the right side bar's view icons while it is open, then the items placed on the right, then its toggle, then the window controls on Windows and Linux.
- **Blank space** anywhere in the bar drags the window, and a double-click maximizes or restores it.
- **YARD moves the window itself on macOS and Linux,** whether the bar is `Plain` or `Joined`: a press on blank space followed by a move with the button down starts it. On macOS the window options say that the application owns the title bar's drag, so AppKit neither moves the window from a control nor delays a click in the bar. In fullscreen, dragging the bar does nothing. On Windows the system moves the window.

The status bar has the same three groups, without toggles, view icons, or window controls. While a shortcut waits for its next key, the shell shows the keys pressed so far at the start of the right group, in that window, written as in menus. This never makes a hidden status bar appear.

## The body's page and the middle of the bars

```rust
ext.register_page(cx, Page::new("workspace").title("Workspace"),
    |window, cx| cx.new(|cx| Workspace::new(window, cx)).into());

ext.open_page(window, cx, "workspace");

// From the page, while it is selected in that window:
ext.set_page_bars(window, cx, "workspace", PageBars::new()
    .status_bar(Tabs::new([Tab::new("a.rs", "a.rs"), Tab::new("b.rs", "b.rs").closable()])
        .selected("a.rs")
        .on_select(|id, window, cx| ..)
        .on_close(|id, window, cx| ..)));

ext.close_page(window, cx, "workspace");
```

**A page's id is unique in the application:** a second extension registering a taken id is refused with an `ERROR` (also in the diagnostic log), and the first stays. The same extension registering it again replaces it.

**Every open page is a tab in the title bar; the selected one shows** ([page-tabs](./page-tabs.md)):
- The application's root (`place_root`, with its layout tree) has no tab: the body shows it while no page is open, and closing the last page shows it again ([tours-sidebar](./tours-sidebar.md)).
- `open_page` adds the page's tab right after the selected tab and selects it. Opening a page that is already open selects its tab.
- `close_page`, the tab's close button, a middle click and `yard::ClosePage` close it; the tab selected before it is selected again, else its left neighbour.
- `yard::SelectNextPage` / `yard::SelectPreviousPage` (`ctrl-tab` / `ctrl-shift-tab`) switch tabs; `yard::CloseTab` (`cmd-w` on macOS and `ctrl-w` elsewhere) closes the selected page, and with no page open the layout tab in use. They do nothing while a modal is open.
- A page's view is created the first time it opens in a window, and kept while the window lives, so its state survives closing and opening.
- The root's layout tree stays alive while a page is shown. Zoom and layout actions refuse with an `INFO` meanwhile.

**The selected page may claim the middle of the status bar** (the title bar's middle belongs to the page tabs):
- The middle takes a `Tabs` or a list of `Item`s.
- `Tabs` is a tab navigation the shell draws, with a selected tab, closable tabs, and select and close callbacks. A page's items work as bar items do (clicks, popups), and belong to the page; their placement is ignored.
- It cannot give a view.

**While the middle is claimed:**
- It takes all the room between the two groups.
- Items placed in the center move to the end of the left group's items.
- When room runs short, the tabs scroll first, then the groups clip as they do today.

**Releasing:**
- The claim ends when the page closes, when another tab is selected, or when it calls `set_page_bars` with `PageBars::new()`. The middle returns to what it held.
- The page changes its claim by calling `set_page_bars` again, for example when its tabs change. A page that shows again gets its last claim back.

**Focus across pages:**
- **When a tab is selected, or the last page closes:** the focus moves to the control that last had it in that page (or the root), or its first focusable control, or out of the body if it has none. This happens when the focus was in the body, or nowhere. Each page, the root included, remembers its last focused control as the focus moves; a remembered control that is gone counts as none.
- **Focus elsewhere is left alone:** a focus in a bar or a side bar stays where it is, and nothing moves while a modal is open.
- **A deliberate focus change wins:** focusing another control in the same update as a page operation keeps that focus. A blur in the same update is not told apart from the shell's own fallback, so the page transition still runs; to keep the focus out of the page, focus something else. `TODO(window-bars)`: tell an explicit blur apart once GPUI reports why the focus was lost.
- **Page tabs, and tabs and items in a claimed middle,** are controls: pressing them does not drag the window, and selecting one does not leave the focus on it. The blank space still drags.

**Remembered per window, in the session:** the pages open above the root, in order. A remembered page that is no longer registered is skipped.

## Items and popups

```rust
ext.register_item(cx, Item::new("sync")
    .at(Bar::Status(Side::Right))
    .icon(IconId::parse("sync.cloud")?)
    .text("Synced")
    .tooltip("All changes are saved")
    .order(10)
    .on_click(Click::popup(|window, cx| cx.new(|cx| SyncDetails::new(window, cx)).into())));

ext.register_item(cx, Item::new("new-file")
    .at(Bar::Activity(End::Top))
    .icon(IconId::parse("files.new")?)
    .tooltip("New File")
    .on_click(Click::action(NewFile)));

ext.update_item(cx, "sync", |item| item.text("Syncing…"));
ext.set_item_hidden(cx, "sync", true);
```

**Placement:**
- `Bar::Title(Side)` or `Bar::Status(Side)`, with `Side::Left`, `Side::Center`, or `Side::Right`. `Bar::Activity(End)` takes `End::Top` or `End::Bottom`.
- A wrong pairing cannot be written.
- A lower order is drawn first; ties go by id.
- In the Activity Bar, items come after the view icons at the top, or sit at the bottom.
- `Bar::tabs("<node>")` puts an item at the end of a `yard.tabs` node's bar in the body, with the same renderer, popups, and logging (`bar = "tabs"`, `side` = the node id): [tabs-trailing-actions](./tabs-trailing-actions.md).

**What an item must have:**
- At least an icon or a text; a text that is empty or only spaces counts as none. In the Activity Bar, an icon. With a view, a text or a tooltip, so that it has a name.
- An item without them is refused with an `ERROR` in its `item-register` group.
- An item id is unique in the application: a second extension registering a taken id is refused the same way, and the first stays. Refusals are also written to the diagnostic log. The same extension registering its id again replaces the item and keeps its hidden state.

**How items are drawn and used:**
- **The shell draws every item the same way:**
  - with its text on one line, at most `15rem` wide and cut at its end with an ellipsis;
  - with its tooltip, else the whole text when it is cut. No tooltip shows while the item's popup is open;
  - as a focus stop that `enter` and `space` activate;
  - with an accessible name: its whole text, else its tooltip, else its id.
- **Hidden items** are not drawn and take no focus.
- **The user hides a status bar item** (`c5-item-hide`) from the bar's menu: a right-click on an item or on the empty space, `shift-f10` or the menu key on a focused item.
  - The menu has one checked or unchecked entry for each item that extensions offer in the status bar, in its order and under its accessible name. An item that its extension hides is not listed; nor are the items of a page's claim.
  - The ids are in the setting `status_bar.hidden_items`, the only place that knows them: the items read it when they are drawn, in every window. The Settings page lists them under Appearance, which is the way back when no bar is left. An id that no item has is kept and ignored.
  - An open popup of a hidden item closes (`reason=hidden`). A list that a command opened without its item stays.
  - Logging: `items-hidden-by-user{count}` with `debug` "applied" when the setting changes; the write is logged by the settings.
- **An item's view** (`Item::view`, `c5-item-view`) is drawn inside the button in place of the icon and the text, clipped to the same `15rem`.
  - It is made once for each window, when the item is first drawn there, and kept while the item is hidden or updated. It is dropped with its window, when the item is registered again, when an update gives another view, and in the Activity Bar.
  - When it notifies, only the window that holds it is drawn again.
  - The button, its name, tooltip, keys, click, and popup stay the shell's. The tooltip is the item's, else its text.
- **A bar** shows while it holds a visible item. The title bar always shows.
- **Updates** reach every window, and redraw only the bars. An update that changes nothing does nothing, so an item may be updated as often as its source changes. An open popup stays open, with its content and focus, when the icon, text, tooltip, or order changes; a new popup given to the click is used at the next opening.
- **A click:**
  - `Click::action` dispatches the action from the item;
  - `Click::popup` opens or closes the item's popup. The shell draws the popup's raised frame; the content draws none.

**A popup:**
- **Placement:** it opens toward the inside of the window, attached to its item:
  - below an item in the title bar;
  - above an item in the status bar;
  - to the right of an item in the Activity Bar.
  - Its edge lines up with the item's edge on the item's side, or its center with the item's center for a center item.
  - It flips or moves to stay inside the window, as Zed's `PopoverMenu` does.
- **Its size** is at most the window less `0.5rem` on each side; content beyond that scrolls inside it.
- **One at a time per window:** opening another closes the first.
- **Closing:**
  - `escape`, a click on its item, the view's `DismissEvent`, or the focus leaving it for anything but its item;
  - a click outside;
  - its item loses its popup, moves to another bar, is registered again, is hidden, or is no longer shown;
  - a modal opening in its window. A popup never draws over a modal;
  - no room for it in the window.
  - It stays open when the window stops being the active one.
- **Focus:**
  - It goes into the popup when it opens.
  - It comes back to the item when the popup closes by `escape`, by its item, or by `DismissEvent`. If the item is hidden or clipped, it goes to what had the focus before the popup opened. The focus is not taken from another control that is shown.
  - A click outside acts as it would without the popup, so what was clicked takes the focus.
- **The view** is an entity that is `Focusable` and emits `DismissEvent` (Zed's `ManagedView`), given with `.into()`.
- **The view is created each time the popup opens,** and dropped when it closes.

**Free nodes in the bars:**
- `ext.place` into `title_bar` and `status_bar` is refused with an `INFO`. The bars take only items.
- **Saved layouts:** operations that add or move a node into those slots are skipped with an `INFO` when replayed, and drop out at the next save.
- `yard.toggle` stays a component for the body.

**Extensions turned off:** an extension turned off (#21) takes its items, views, and pages with it.

## Side bar views

```rust
ext.register_view(cx, View::new("explorer")
    .at(SideBar::Right)
    .icon(IconId::parse("explorer.files")?)
    .title("Explorer")
    .order(10),
    |window, cx| cx.new(|cx| Explorer::new(window, cx)).into());

ext.set_view_badge(cx, "explorer", Some(3));
```

- **`View::title_key(key)`** names the view by a catalog key instead of a fixed `title`, so its icon name, tooltip and side bar name follow a live language switch. `title` sets a fixed title again.
- **`ext.show_view_at_first(cx, id)`** opens the side bar on one of the extension's own views in every window opened afterwards. Windows already open, and restored windows, keep their state. A view the extension does not own is refused with an `INFO`.
- **Showing a view later:** `ext.show_view(window, cx, id)` opens its side bar on it, `ext.toggle_view(window, cx, id)` closes the side bar when the view is the one shown in it and shows it otherwise, and `ext.focus_view(window, cx, id)` shows it and moves the keyboard to the control that `f6` would reach there. They act on the given window only, also an inactive one, in one step. When the focus is in the view already it stays on its control; a view without a control, or an open modal, leaves the focus where it is. An unknown view, another extension's, or one whose side bar the application left out is refused with an `INFO`.
- **`View::on_visible(|visible, window, cx| ..)`** tells a view when it becomes the shown one of an open side bar in a window, and when it stops being it, whatever caused it: once for each real change, the view that goes first. It runs after the update that caused it, with the new state already readable, so it may use the calls above. A window that closes calls nothing. Use it to stop a timer or a query while nobody looks.
- **A view is made** the first time it is shown in a window, where the shown view changes and never while the window is drawn. A window that opens with a side bar open has its view in the first frame.

- **A view's id is unique in the window.** When a second extension registers an id already taken, it is refused with an `ERROR` in its `view-register` group. The first registration stays, and the second extension's badge calls do nothing.
- **A badge** shows its count up to 99, and `99+` above, in a pill at the icon's top-right corner that does not cover the glyph. The accessible description keeps the exact count.

- **A fresh window:** each side bar that has views starts closed, with its first view selected. The application can open one at first with `Bars::default().open_at_first(SideBar::Left)`.
- **Remembered per window, in the session:** for each side bar, the selected view, whether it is open, and its width in rems. A remembered view that no longer exists falls back to the first. The remembered id stays in the session, so the view comes back when its extension is turned on again. A saved width is read clamped to `10rem`–`100rem`; a width that is not a finite number gives `16rem`.
- **Sizes:**
  - the Activity Bar is `3rem` wide;
  - a side bar starts at `16rem`, at least `10rem`;
  - dragging its sash resizes it, up to `100rem`, and double-clicking resets it;
  - dragging it below `10rem` closes it, and it reopens at its width from before the drag;
  - a drag ends at the mouse-up, at a move with no button pressed, at a new press elsewhere, when the window is deactivated, and when its side bar opens, closes, or switches view.
- **Keys:**

  | Action | macOS | Windows and Linux |
  |---|---|---|
  | `yard::ToggleLeftSideBar` | `cmd-b` | `ctrl-b` |
  | `yard::ToggleRightSideBar` | `cmd-alt-b` | `ctrl-alt-b` |

## Arranging (optional, the developer's choice)

A developer who writes nothing gets the default. Users cannot change any of this.

- **How a bar meets the side bars:**
  - **`Plain`,** the default for both bars: one surface across the window. No bar runs over another.
  - **`Joined`:** the group above (or below) an open side bar is as wide as that side bar and takes its color (on the left, the segment covers the Activity Bar and the left side bar; a closed side bar has no segment), and the side bar's border runs through the bar. The side bar and its part of the bar read as one column, as in Orca. This replaces #53's `Span::Inset`.

  ```rust
  yard_app::application!().bars(Bars::default().title_bar(Meet::Joined))
  ```
- **Where a side bar's view icons show:** the Activity Bar or the title bar. The default is the Activity Bar for the left and the title bar for the right: `Bars::default().view_icons(SideBar::Left, ViewIcons::TitleBar)`.
- **Leaving a region out** of the application, whatever extensions contribute: `Bars::default().without(Region::RightSideBar)`. Contributions to it are logged at `INFO` and not shown. The title bar and the body cannot be left out: asking for it logs a `WARN` at startup and changes nothing.

## Focus and accessibility

- **`f6` and `shift-f6`** move through the regions that show and hold something focusable, wrapping around: title bar, Activity Bar, left side bar, body, right side bar, status bar.
- **Each region is named,** and the names are translated:

  | Region | Role | Name |
  |---|---|---|
  | Title bar | group | "Title Bar" |
  | Activity Bar | toolbar | "Activity Bar" |
  | Side bar | group | the shown view's title |
  | Body | main | the open page's title |
  | Status bar | toolbar | "Status Bar" |

- **Derived controls:**
  - a toggle says which side bar it controls and whether that side bar is open;
  - a view icon says whether it is selected, as a toggle button that is pressed while its view shows (a button's "selected" state is not reported on Windows);
  - the tabs in the page's zone are a tab list.
- **A click on blank space** in a bar does not take the focus, except a right-click in the status bar: it opens the menu of the items, and closing the menu gives the focus back. A click on an item, a toggle, or a view icon moves the focus to it, and a fully clipped one takes no focus and does nothing.

## Colors

`yard.activity-bar-background`, `yard.activity-bar-border`, `yard.side-bar-background`, and `yard.side-bar-border` stay. `yard.panel-background` and `yard.panel-border` go away, with their VS Code mappings.

## Saved files

- **The layout format does not change.** Operations a saved layout holds on the removed anchors (`yard-workbench`, `yard-workbench-center`, `yard-editor-area`, `yard-panel`, `yard-primary-side-bar`, `yard-secondary-side-bar`, `yard-activity-bar`) are skipped with an `INFO` when replayed, and drop out at the next save. So are the operations on nodes that were added under them, across a named layout's definition and its user layer, until a `Remove` of such a node or an `Add` of its id that applies: from then on it is a new node and is kept. An id that names a live node is never treated as removed. An `Add` placed before or after a removed node is skipped the same way. An `Add` of a removed id that is kept for later, as operations are kept while an extension is off, carries the operations after it; one that is dropped leaves the id removed. Nothing is converted.
- **The removed anchors' ids are reserved.** Placing or adding a node with one of them is refused with an `INFO`, so no saved change can be skipped on the next start.
- **The side bars' state and the open page** are new entries in the window's session. A session without them gives the fresh-window defaults. If the session file's version must change, #31 `data-migrations` handles it.

## Logging

| Group | When |
|---|---|
| `item-register{extension, id, bar, side}` | registering an item; a refused one is an `ERROR` |
| `item-update{extension, id}` | updating or hiding an item |
| `item-popup{extension, id, open}` | opening or closing a popup |
| `item-click{extension, id}` | an item's action dispatched |
| `view-register{extension, id, side_bar}` | registering a view |
| `side-bar-show{side_bar, view, open}` | opening, switching, or closing a side bar |
| `view-show{extension, id, by}` | `show_view`, `toggle_view`, or `focus_view` (`by`: `show`, `toggle`, `focus`); a view told that it is shown or hidden is `view visible {id, visible}` at `debug` |
| `page-register{extension, id}` | registering a page |
| `page-open{page}`, `page-close{page}` | opening or closing a page |
| `page-bars{page, title_bar, status_bar}` | a page claiming or releasing the middle of a bar |
| `window-focus-region{region}` | `f6` moving the focus |

Drawing logs only at `trace`.

## Tests

Written first, by a worker who does not write the code. Each part's tests come before its code.

- **Regions:**
  - with no contribution, the window is a title bar over the body;
  - each region appears with its first contribution and goes with its last;
  - `ext.place` into a region is refused;
  - the old workbench APIs are gone.
- **Typed contributions:** a compile-fail test, or the absence of any such API, shows that a view cannot go into a bar.
- **Derived controls:**
  - no toggle without a view;
  - the toggle appears with the first view;
  - the right side bar's view icons show only while it is open;
  - the Activity Bar's icons stay while the left side bar is closed;
  - a click on an icon opens, switches, or closes as specified.
- **The page's zone:**
  - a claim takes the middle, and center items move to the left group;
  - tabs select, close, and scroll;
  - releasing, closing the page, and opening another page give the middle back;
  - a view cannot be claimed.
- **Items and popups:**
  - order, update, and hide;
  - icon only, text only, both, and neither (refused);
  - an action click;
  - a popup's placement, flipping, one at a time, each way of closing, and focus.
- **Side bars:**
  - the fresh-window defaults;
  - remembered per window, with the fallback for a missing view;
  - sizes, reset, and snap-close;
  - the view entity kept.
- **Arranging:**
  - `Plain` and `Joined`, for each bar and each side bar open or closed;
  - the view icons' place;
  - a region left out.
- **Window chrome:**
  - the window controls keep their room in the title bar;
  - blank space drags the window;
  - the narrow-window behavior.
- **Focus and accessibility:**
  - the `f6` order with each region present and absent;
  - the names and states.
- **Saved files:** a saved layout and session with operations on every removed anchor.
- **Logging:** each group, in a file of its own, run 20 times.

### The test extension

`examples/window_bars_tour` shows the regions. In `cargo run -p yard dev` it is the **Window bars** tab, with a **Run in its own window** button per case; with `WINDOW_BARS_TOUR` set it runs as below. With a value it registers:
- **an "Explorer" view** in the right side bar and a second view beside it;
- **two views** in the left side bar, one with a badge;
- **items** on each side of the title bar and the status bar: one opens a popup with a list in it, and one updates its text every second;
- **an Activity Bar item** that opens a page;
- **that page,** which claims the status bar's middle with tabs.

The value names the arrangement: `plain` or `joined`.

## Stages

- **Production parts changed,** stamped after review by the standing approval: `yard_shell/shell`, `yard_app/startup`, `yard/startup`, and `yard_test/harness`. Also, where they change: `yard_ui/colors`, `yard_ui/theme_catalog`, `yard_ui/title_bar`, `yard_ui/status_bar`, `yard_ui/tabs`, `yard_ui/client_decorations`, and `yard_ui/window_controls`.
- **New parts** (the popup and the bar tabs in `yard_ui`, and the items, views, and pages in `yard_shell` if they are parts of their own) are written in `dev/` and promoted after review.
- **The template's startup** (`tooling/xtask/templates/new-app`) drops `.workbench()`.

The slice is built in three parts:
- **Part A, the regions:**
  - the workbench taken apart;
  - the side bars with views, toggles, and view icons;
  - the Activity Bar;
  - the title bar's groups, `Plain` and `Joined`;
  - focus, accessibility, and colors;
  - saved files.
- **Part B, items and popups** in the title bar, the status bar, and the Activity Bar.
- **Part C, pages** in the body, and the page's zone with `Tabs` and `Item`s.

## Documentation

When done:
- `docs/src/layout.md` and `docs/src/windows.md` describe the regions and what each takes;
- `docs/src/key-bindings.md` lists the actions.

On the wiki:
- Window Regions describes the window's regions and contributions;
- Arrange the Layout keeps its place as the first, optional step under Develop, with `Plain` and `Joined`.

## Not in this slice

- A bottom panel.
- Users moving items or hiding them from a menu.
- Bar components other than `Item` and `Tabs`.
- Badges other than numbers.
