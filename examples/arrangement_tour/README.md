# arrangement_tour

The test extension for [`workbench-arrangement`](../../docs/src/development/workbench-arrangement.md): the developer choosing which bars span the window.

Without `ARRANGEMENT_TOUR` it does nothing, and `app/yard` starts with the default arrangement.

With a value, it places content in the side bars, the editor area, the panel, and both status bar slots. While the tour is under review, `app/yard` also reads the value to choose its arrangement. A real application writes the arrangement in its own code.

| Value | Arrangement |
|---|---|
| `default` | `Arrangement::default()`: the title bar and status bar span the window, the panel sits between the side bars |
| `status-inset` | the status bar `Inset` on both sides: the side bars run down beside it |
| `panel-justify` | the panel `Full` on both sides: it spans under the side bars, above the status bar |
| `panel-left` | the panel `Full` on the left only |
| `refused` | the panel `Full` on a side where the status bar is `Inset`: refused, and the default is used |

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

The side bars run to the bottom of the window. The status bar sits between them, under the editor area and the panel.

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
