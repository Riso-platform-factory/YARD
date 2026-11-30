# arrangement_tour

The test extension for [`workbench-arrangement`](../../docs/src/development/workbench-arrangement.md): the developer choosing which bars span the window.

Without `ARRANGEMENT_TOUR` it does nothing, and `app/yard` starts with the default arrangement.

With a value, it places content in the side bars, the editor area, and the panel, and a bordered label in each of the three slots of the title bar and of the status bar: "Title left", "Title center", "Title right", "Status left", "Status center", "Status right". Where the labels start and end shows where each bar starts and ends. While the tour is under review, `app/yard` also reads the value to choose its arrangement. A real application writes the arrangement in its own code.

| Value | Arrangement |
|---|---|
| `default` | `Arrangement::default()`: the title bar and status bar span the window, the panel sits between the side bars |
| `status-inset` | the status bar `Inset` on both sides: the side bars run down beside it |
| `panel-justify` | the panel `Full` on both sides: it spans under the side bars, above the status bar |
| `panel-left` | the panel `Full` on the left only |
| `refused` | the panel `Full` on a side where the status bar is `Inset`: refused, and the default is used |
| `orca` | the title bar `Inset` on both sides and the status bar `Full`: the side bars run to the top beside the title bar, and the status bar spans the window |

The Activity Bar stays empty: it holds nothing until `sidebar-views` (#45).

## Cases

Use a fresh home for each run:

```sh
YARD_HOME=/tmp/yard-arrangement YARD_LIFECYCLE=info,yard_shell=debug ARRANGEMENT_TOUR=<value> cargo run -p yard dev
```

The tour starts with every anchor shown, the panel and the secondary side bar included, so every cut is visible at once. Use `cmd-j` and `cmd-alt-b` (`ctrl-j`, `ctrl-alt-b` on Windows and Linux) only for the toggle cases.

### 1. `default`

The same window as without the tour. Look for `workbench-place{arrangement=…}` naming both bars `Full` on both sides, and the panel `Inset`.

### 2. `status-inset`

The side bars run to the bottom of the window. The status bar sits between them, under the editor area and the panel: "Status left" starts after the left side bar, "Status right" ends before the right one, and "Status center" is in the middle of that band.

### 3. `panel-justify` and `panel-left`

The panel runs under the side bar on each side it spans. The side bar stops above it. The status bar still spans the window.

### 4. `refused`

The default arrangement is shown, and one `ERROR` in `workbench-place` names the panel and the side that conflicts with the status bar.

### 5. Sizes, toggles, and zoom under an arrangement

With `panel-justify`:
- drag the sash above the panel and beside each side bar;
- toggle each bar with its key;
- zoom a tab with `shift-escape`: it fills the area between the title bar and the status bar.

Quit and start again with `default`: the same sizes and visibility come back. The saved files are not changed by the arrangement.

### 6. `orca`: side bars to the top

Look for:
- both side bars running to the top of the window, in their own color, with their borders running from the top; the title bar only between them ("Title left" starts after the left side bar, "Dump accessibility tree" ends before the right one); and the status bar across the whole window;
- the side bars' tab bars at the top of the window, in line with the title bar, with nothing empty above them;
- on macOS, the traffic lights at the start of the left side bar's tab bar, its first tab after them; the right side bar's first tab at its left edge;
- on Windows, the window controls at the end of the right side bar's tab bar; on Linux with drawn controls, at the end of the tab bar on the side the desktop puts them;
- double-click the blank space after the last tab: the window maximizes; double-click again: it restores;
- drag that blank space: the window moves; click a tab: it is selected, and the window does not move;
- hide a side bar (`cmd-b`, `cmd-alt-b`): the title bar reaches that edge again, with the controls on it;
- make the window very narrow: the controls stay usable, and the title bar spans that side until the window is wide enough again.

### 7. Focus and the accessibility tree under `orca`

- `f6` goes Title Bar, Primary Side Bar, editor area, Panel, Secondary Side Bar, Status Bar, and wraps; the empty Activity Bar is skipped. The tour puts a button after the labels in the title bar's right slot and one in the status bar's right slot, so both take part.
- Clicking blank space in the title bar or the status bar leaves the focus where it was.
- With VoiceOver or Accessibility Inspector on, press `cmd-shift-f12` (`ctrl-shift-f12` on Windows and Linux): the tree is printed between `ARRANGEMENT_A11Y_BEGIN` and `ARRANGEMENT_A11Y_END`. Save it as `en-inset-bars.json`, switch `"language": {"locale": "vi"}`, and save the second as `vi-inset-bars.json`. Run `WORKBENCH_A11Y_DUMPS=<that directory> cargo test -p yard --test workbench_accessibility inset_title_and_status_bars_have_translated_accessibility_names -- --ignored`. On Windows, or on Linux with drawn controls, also capture `en-inset-tab-bar-controls.json` with the window not maximized and the three window controls in the side bar's tab bar on the side the system puts them (the right on Windows; the desktop's side on Linux), and run the same command with the filter `inset_tab_bar_controls_belong_to_the_title_group_and_tabs_to_their_flank`. Look for "Title Bar" (a group holding the window controls, also those in a side bar's tab bar) and "Status Bar" (a toolbar), and their Vietnamese names.
