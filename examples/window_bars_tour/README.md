# Window bars tour

This tour exercises part A of `window-bars` (#54): the window's regions, side bar views, toggles, view icons, and how the bars meet the side bars.

Without `WINDOW_BARS_TOUR` it registers nothing, so plain `cargo run -p yard dev` shows only what the application itself contributes.

To start from a fresh home, set `YARD_HOME` to an empty folder, for example `YARD_HOME=$(mktemp -d)`. The session is then written to `$YARD_HOME/data/session.json`. Logs go to `$YARD_HOME/logs/`, or to the terminal when `RUST_LOG=info` is set.

## What it registers

- **Right side bar:** two views, "Explorer" and "Outline".
- **Left side bar:** two views, "Tasks" and "Search". "Tasks" has a badge of 3.
- **Labels:** a bordered label on each side and in the middle of the title bar and of the status bar. Each label names its bar and group.
- **A ticking label:** "Status Bar · Right" counts seconds, so you can see that the window keeps redrawing.

Items, popups, and pages come in parts B and C.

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

### Remembered

- Each side bar comes back as it was: open or closed, the same view, the same width.
- `session.json` holds them under `windows[n].side_bars`.

### Keys

The two keys toggle the left and the right side bar, as the toggles do.
