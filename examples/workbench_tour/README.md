# workbench_tour

The test extension for [`workbench-frame`](../../docs/src/development/workbench-frame.md): the VS Code-style frame that `app/yard` turns on with `Application::workbench()`.

Without `WORKBENCH_TOUR` it does nothing, and `cargo run -p yard dev` shows only the editor area, as plain background: nothing contributes to the other anchors, and an empty anchor draws nothing.

With `WORKBENCH_TOUR=on` it places:
- a "Files" list in the Primary Side Bar;
- an "Outline" note in the Secondary Side Bar;
- "Output" and "Problems" tabs in the Panel;
- a text input as the application's root, which lands in the editor area.

## Cases

Use a fresh home, so your own layout stays out of it:

```sh
YARD_HOME=/tmp/yard-workbench YARD_LIFECYCLE=info,yard_shell=debug WORKBENCH_TOUR=on cargo run -p yard dev
```

### 1. The frame at first

Look for:
- the Primary Side Bar with "Files" and the editor area with the text input, with no rail on the left (nothing contributes to the Activity Bar yet);
- no Secondary Side Bar and no Panel;
- `workbench-place` once in the startup trace, with a `debug` line per part and whether it starts shown.

### 2. Toggling each part

Press `cmd-b`, `cmd-alt-b`, and `cmd-j` on macOS (`ctrl-b`, `ctrl-alt-b`, `ctrl-j` on Windows and Linux), each twice. 

Look for:
- the Primary Side Bar, the Secondary Side Bar with "Outline", the Panel with "Output" and "Problems" shown and hidden in turn;
- the editor area filling what they leave;
- `workbench-toggle{part, shown}` for each.

### 3. Resizing

With the Panel and both side bars shown:
- drag the sash beside each side bar and above the Panel;
- double-click a sash next to a side bar: only that side bar returns to its default width;
- drag a side bar shut past half its minimum: it hides, and leaves no grab line; `cmd-b` brings it back at its remembered width.

### 4. Remembered

Quit and start again with the same command: each part's size and whether it is shown are as you left them.

### 5. Nothing contributed

Run the plain `cargo run -p yard` with `YARD_HOME` pointing at a fresh folder: only the editor area, as plain background. No rail, no empty tab bar, no placeholder text. Press `cmd-b`: nothing is drawn, and the trace says the anchor is empty.

### 6. A layout saved before the frame

Quit, and write this to the layout file of a fresh home (`/tmp/yard-workbench-old/data/layout.json`):

```json
{
  "version": 1,
  "operations": [
    { "op": "hide", "node": "workbench-tour-files" },
    { "op": "move", "node": "workbench-tour-editor", "parent": "body", "slot": "children", "index": 0 },
    { "op": "add", "node": "yard-panel", "component": "workbench_tour.note", "extension": "workbench_tour", "parent": "yard-primary-side-bar", "slot": "children" },
    { "op": "show", "node": "yard-panel" }
  ]
}
```

Start with `YARD_HOME=/tmp/yard-workbench-old` and the same variables. Look for:
- "Files" hidden: the operation on the tour's own node applies;
- a `WARN` for the move into the body, for the add that takes the frame's id `yard-panel`, and for the show that follows it;
- the Panel still hidden;
- the file unchanged until you change the layout.
