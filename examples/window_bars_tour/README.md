# Window bars tour

This tour exercises `window-bars` (#54): the window's regions, side bar views, toggles, view icons, how the bars meet the side bars, items with popups, and a page that opens as a tab and claims the middle of the status bar.

In `cargo run -p yard dev` it is the **Window bars** tab, which explains each case and has a **Run in its own window** button per case; the tab itself does nothing. With `WINDOW_BARS_TOUR` set, it runs as below, and the tour list does not claim the root.

Its card follows the tour card template (`docs/src/development/ui-design-rules.md`): a title naming the feature, section headings for its case groups, and each group's status line inside the group. Test-only fixtures sit in their own group.

Without `WINDOW_BARS_TOUR` it registers nothing, so plain `cargo run -p yard dev` shows only what the application itself contributes.

To start from a fresh home, set `YARD_HOME` to an empty folder, for example `YARD_HOME=$(mktemp -d)`. The session is then written to `$YARD_HOME/data/session.json`. Logs go to `$YARD_HOME/logs/`, or to the terminal when `RUST_LOG=info` is set.

## What it registers

- **Right side bar:** two views, "Explorer" and "Outline".
- **Left side bar:** two views, "Tasks" and "Search". "Tasks" has a badge of 3. "Search" holds a text field and counts how often it was shown.
- **Items:** a text item on each side and in the middle of the title bar and of the status bar. Each one names its bar and group, except the left one of the title bar, "Toggle Search", and the right one, "Focus Search", which act on the "Search" view. The title bar's middle holds the page tabs, so "Title Bar · Middle" shows at the end of the left group.
- **A ticking item:** "Status Bar · Right" counts seconds through `update_item`, so you can see that the window keeps redrawing.
- **An item with a view:** "Open 12s", at the end of the status bar, is drawn by a view of the tour (`Item::view`). Each window has its own, so each shows how long it has been open.
- **Popups:**
  - "Status Bar · Left" opens a "Recent Files" list. Choosing a row closes it.
  - Opened with Enter, the first row has the focus. Up and Down move, Enter or Space chooses, and Escape closes the popup and returns to the item.
- **A page:** the Activity Bar item at the top (`+`, tooltip "Workspace") opens the page "Workspace" through the action `window_bars_tour::OpenWorkspace`.
  - The page shows a "Workspace" heading, "Tab: <selected>", and a "Close page" button.
  - It opens as a tab "Workspace" in the title bar's page tabs, after the root's tab ([page-tabs](../../docs/src/development/page-tabs.md)).
  - It claims the status bar's middle with the document tabs `a.rs`, `b.rs`, and `c.rs`; `c.rs` can be closed.
  - The tabs and the selection are shared by every window.

## Cases

| Case | Command | What to look for |
|---|---|---|
| Plain | `WINDOW_BARS_TOUR=plain cargo run -p yard dev` | See "Plain" below. |
| Joined | `WINDOW_BARS_TOUR=joined cargo run -p yard dev` | See "Joined" below. |
| Remembered | Quit either case with both side bars open, then run it again with the same `YARD_HOME`. | See "Remembered" below. |
| Keys | In either case, press `cmd-b` and `cmd-alt-b` on macOS, or `ctrl-b` and `ctrl-alt-b` on Windows and Linux. | See "Keys" below. |
| Off | `cargo run -p yard dev`, with `WINDOW_BARS_TOUR` unset | Only the title bar and an empty body. No Activity Bar, no side bars, no status bar, no toggles. |

### Plain

**At start:**
- The title bar and the status bar each span the whole window.
- The Activity Bar sits on the left with the icons for "Search" and "Tasks". The "Tasks" icon has a "3" badge in its top-right corner.
- Both side bars are closed.
- Each side of the title bar ends with a toggle, after its label.

**Clicking a toggle:**
- The left toggle opens the left side bar on "Search", the first view by id.
- The right toggle opens the right side bar on "Explorer". Its two view icons appear in the title bar, before the right label.
- Clicking either toggle again closes its side bar.
- When the right side bar closes, its view icons leave the title bar.

**Clicking an icon in the Activity Bar:**
- With the left side bar closed, it opens the side bar on that view.
- With the side bar open on another view, it switches to that view.
- On the shown view, it closes the side bar.

**The sashes:**
- Dragging a sash resizes its side bar.
- Double-clicking a sash resets the side bar to `16rem`.
- Dragging a sash below `10rem` closes the side bar. It reopens at its width from before the drag.

**Blank space:** dragging blank space in the title bar moves the window, and double-clicking it zooms the window.

**The trace:** each open, close, and switch logs one `side-bar-show{side_bar, view, open}` group. Resizing logs none.

### Joined

**With a side bar open:**
- **Left:** the title bar and the status bar take the side bar's color over the Activity Bar and the left side bar. The side bar's border runs through both bars.
- **Right:** the same, over the right side bar.
- **The middle:** the middle group starts where the left segment ends and stops where the right segment begins.

**With a side bar closed:** the bars on that side look as in Plain.

**macOS:** double-clicking the blank space right of the traffic lights zooms the window.

### Items and popups

| Action | What to look for |
|---|---|
| Click "Status Bar · Left" | "Recent Files" opens above the item, its left edge in line with the item's, at least `0.5rem` from the window's edge. `item-popup{extension=window_bars_tour, id=tour-status-left, open=true}`. |
| Open "Recent Files", then press `escape` | The popup closes (`reason=escape`) and the focus is back on the item. |
| Open a popup, then click the body | The popup closes (`reason=click outside`) and the body takes the focus. |
| Open a popup, switch to another application, and come back | The popup is still open, with its focus. |
| Look at "Status Bar · Middle", and rest on it | Its text is cut with an ellipsis; the tooltip shows all of it. |
| Click "Status Bar · Right", whose text counts the seconds, and rest on it | Its popup stays open while the text changes, and the item shows no tooltip until the popup is closed. |
| Open a popup, then press `f6` | The popup closes and the focus moves to the next region. |
| Watch "Status Bar · Right" | Its count goes up every second, also while the window is in the background. |
| Open a second window, and compare "Open …s" in both | Each window counts from when it was opened. The log has one `item view created{id=tour-status-view}` per window. |
| Tab to an item and press `enter` or `space` | It acts as a click. |

### Showing a view

| Action | What to look for |
|---|---|
| Click "Toggle Search" | The left side bar opens on "Search", and "Shown" goes up by one. Click it again: the side bar closes. With "Tasks" shown, it switches to "Search". `view-show{extension=window_bars_tour, id=search, by=toggle}`. |
| Click "Focus Search", from any of these states | The left side bar shows "Search" and its text field has the focus. On a view that is already shown, only the focus moves. `view-show{by=focus}`. |
| Open "Search", click "Focus Search", and type | The text goes into the field. |
| Close the side bar while the field has the focus | The focus goes back to the body. |
| Quit with "Search" open, and start again with the same `YARD_HOME` | "Search" is there in the first frame, and "Shown" is 1. |

### The page

| Action | What to look for |
|---|---|
| Click `+` in the Activity Bar | A "Workspace" tab opens after the root's tab in the title bar and is selected; "Workspace" fills the body. The status bar's middle holds the tabs `a.rs`, `b.rs`, `c.rs` instead of "Status Bar · Middle", which moves to the end of the left group. `page-open{page=workspace}`, `page-select{page=workspace, via=open}` and `page-bars{page=workspace, status_bar=tabs}`. |
| Click `b.rs` in the status bar | The tab is selected and the page shows "Tab: b.rs" (`window-bars-tour-select{tab=b.rs}`). |
| Click the root's tab, then "Workspace" again | The root's body comes back with "Status Bar · Middle"; selecting "Workspace" brings back the page and its status bar tabs. `page-select{via=click}`. |
| Hover `c.rs` and click its close button | `c.rs` leaves the tabs (`window-bars-tour-close-tab{tab=c.rs}`). |
| Click "Close page" (or the tab's close button, or `cmd-w` / `ctrl-w`) | The "Workspace" tab goes, the root's body comes back, and the status bar's middle shows what it held before. `page-close{page=workspace}`. |
| Open three pages (for example with two tours from the Tours list), select the first, the third, then the second, and close two | After the second closes, the third shows; after the third, the first: always the page used last. `page-select{via=close}`. |
| Open the page, quit, and start again with the same `YARD_HOME` | The page's tab is open again and selected. `session.json` holds it under `windows[n].pages` and `selected_page`. |
| Open the page, then press `shift-escape` (`yard::ToggleZoom`) | Nothing zooms. An `INFO` says layout actions are refused under a page. |

### Remembered

- Each side bar comes back as it was: open or closed, the same view, the same width.
- `session.json` holds them under `windows[n].side_bars`.

### Keys

The two keys toggle the left and the right side bar, as the toggles do.
