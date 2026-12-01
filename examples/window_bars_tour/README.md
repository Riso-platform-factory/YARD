# Window bars tour

This tour exercises parts A and B of `window-bars` (#54): the window's regions, side bar views, toggles, view icons, how the bars meet the side bars, and items with popups.

Without `WINDOW_BARS_TOUR` it registers nothing, so plain `cargo run -p yard dev` shows only what the application itself contributes.

To start from a fresh home, set `YARD_HOME` to an empty folder, for example `YARD_HOME=$(mktemp -d)`. The session is then written to `$YARD_HOME/data/session.json`. Logs go to `$YARD_HOME/logs/`, or to the terminal when `RUST_LOG=info` is set.

## What it registers

- **Right side bar:** two views, "Explorer" and "Outline".
- **Left side bar:** two views, "Tasks" and "Search". "Tasks" has a badge of 3.
- **Items:** a text item on each side and in the middle of the title bar and of the status bar. Each one names its bar and group.
- **A ticking item:** "Status Bar · Right" counts seconds through `update_item`, so you can see that the window keeps redrawing.
- **Popups:**
  - "Status Bar · Left" opens a "Recent Files" list. Choosing a row closes it.
  - An Activity Bar item at the top (`+`, tooltip "New") opens a list of File, Folder, and Window.

Pages come in part C.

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
| Click the `+` item in the Activity Bar | The first popup closes and "New" opens to the right of `+`, tops in line. |
| Press `escape` | The popup closes (`reason=escape`) and the focus is back on `+`. |
| Open a popup, then click the body | The popup closes (`reason=click outside`) and the body takes the focus. |
| Open a popup, then press `f6` | The popup closes and the focus moves to the next region. |
| Watch "Status Bar · Right" | Its count goes up every second, also while the window is in the background. |
| Tab to an item and press `enter` or `space` | It acts as a click. |

### Remembered

- Each side bar comes back as it was: open or closed, the same view, the same width.
- `session.json` holds them under `windows[n].side_bars`.

### Keys

The two keys toggle the left and the right side bar, as the toggles do.
