# workbench-frame: anchors in the window body that extensions contribute to

Today an application fills each window's body with one root node (`place_root`) and builds what it wants inside it. Extensions have no shared places to put their content beside each other. This slice adds those places, **anchors**, built on `yard_layout`: an Activity Bar, a side bar on each side, an editor area, and a panel at the bottom. Each is shown, hidden, resized, and focused the same way in every application.

The mechanism follows VS Code: extensions contribute into named anchors, and the user toggles and resizes them. The look does not copy VS Code. An anchor nothing contributes to takes no space and draws nothing. An application opts in; one that does not keeps working as it does today.

It is the frame only. What goes in it comes in later rows:
- view containers and views in the Activity Bar, side bars, and panel (#45);
- editor tabs (#46);
- the settings editor as a tab (#47);
- status bar items (#48), the title bar's layout controls (#49), and quick pick (#50).

## Design

- **Zed** keeps a `Workspace` with three `Dock`s (left, right, bottom), each sized and shown or hidden on its own, toggled and focused by actions, and remembered with the workspace. **VS Code** has five parts: the Activity Bar, the Primary Side Bar, the editor area, the Secondary Side Bar, and the Panel, with commands and keys to toggle and focus each.
- **YARD builds it from what it has:** `yard.row` and `yard.column` splits with fixed and flexible sizes, the sash between children, snap-hide, hide and show, and the user layer that remembers them. The shell owns a fixed subtree of nodes; nothing new is stored.
- **The sources** are in the research (`~/riso-codex/out/workbench-frame-research.txt`): Zed's `workspace/dock.rs` and `persistence.rs`, VS Code's `layout.ts` and `layoutActions.ts`, and YARD's layout contracts.

## Opting in

```rust
// app/<name>/src/startup.rs
pub fn application() -> yard_app::Application {
    yard_app::application!().workbench()
}
```

- **`Application::workbench()`** turns the frame on for every window of the application: new, restored, and reopened. It is off by default.
- **`app/yard` and the `new-app` template** turn it on.
- **An application that does not opt in** is unchanged: its body is the root it places, as today. Two things are shared by every application:
  - GPUI knows action types for the whole process, so the frame's action names exist everywhere; without the frame they have no handler, no default key, and no place in the command palette, and a user binding to one does nothing.
  - VS Code themes (#42) set the frame's colors in every application, so a theme's `activityBar.*`, `sideBar.*`, and `panel.*` colors are read (and a malformed one warned about) whether or not the frame is on.
- **`Application` gains a public field, `workbench`.** Applications build it with `yard_app::application!()`, which sets it; code that writes the struct out by hand must add `workbench: false`.

## The frame

```text
┌──┬──────────┬──────────────────────────┬──────────┐
│A │ Primary  │ Editor area              │ Secondary│
│c │ Side Bar │                          │ Side Bar │
│t │          ├──────────────────────────┤          │
│. │          │ Panel                    │          │
└──┴──────────┴──────────────────────────┴──────────┘
```

The title bar above and the status bar below stay where they are, outside the frame.

### Its nodes

The shell places these nodes before any extension's `init` runs. Their ids are reserved in a window with the frame: an extension that places or adds a node with one of them is refused with an `ERROR`, as for any duplicate id.

| Node | Component | Holds |
|---|---|---|
| `yard-workbench` | `yard.row` | the whole frame, as the body's root |
| `yard-activity-bar` | the Activity Bar | nothing yet (#45 adds a button per view container) |
| `yard-primary-side-bar` | `yard.tabs` | nodes extensions place in it |
| `yard-workbench-center` | `yard.column` | the editor area over the panel |
| `yard-editor-area` | the editor area | the application's root |
| `yard-panel` | `yard.tabs` | nodes extensions place in it |
| `yard-secondary-side-bar` | `yard.tabs` | nodes extensions place in it |

- **The application's root:** with the frame, `place_root` puts its node in the editor area instead of the body. Everything the application builds under its root works as before. The editor area holds one root, as the body did.
- **Placing in a side bar or the panel:** in this slice, with the existing `place(node, component, parent, "children")`, as in any `yard.tabs`. #45 replaces this with view containers and views.
- **An empty anchor draws nothing:** an anchor nothing has been placed in takes no space. It has no rail, no tab bar, no placeholder text, and no sash next to it.
  - It appears as soon as something is placed in it, and goes away when its last node is removed.
  - Being empty is not hiding it: its shown or hidden state and its size are kept for when it has content again.
  - The Activity Bar has nothing to hold until #45, so it is never drawn in this slice.
  - An empty editor area is drawn as plain background, with no text.
  - An empty anchor cannot be zoomed. A zoomed anchor that loses its last node ends the zoom in the same frame, so it is never drawn empty. Whether an anchor is empty is judged from the last drawn frame: a zoom request in the same update as a change to the anchor's content is judged on the frame before it. Such a request may replace the current zoom with one that the next frame ends, and it is still never drawn empty.
- **Protected:** the frame's nodes cannot be removed, moved, or dragged, and a dropped tab cannot wrap one of them in a new split. Tabs can still be dropped into a side bar's or the panel's tab bar, and moved among them. The frame's nodes are not `required`: the shell can hide and show them.

### What is shown at first

- **Shown:** the Activity Bar, the Primary Side Bar, and the editor area, each drawn only once it has content.
- **Hidden:** the Secondary Side Bar and the Panel.
- **The editor area is always shown.** It cannot be hidden, by an action or by snapping.

### Sizes

| Part | Default | Minimum | Resizable |
|---|---|---|---|
| Activity Bar | `3rem` wide | — | no |
| Primary and Secondary Side Bar | `16rem` wide | `10rem` | yes |
| Panel | `12rem` tall | `6rem` | yes |
| Editor area | the rest | the component default (`5rem` × `6.25rem`) | — |

- **In rems,** so they follow the UI font size and the system text scale (#34).
- **Dragging a sash** with the primary mouse button resizes a side bar or the panel and is remembered, as for any fixed child. Other buttons do nothing on a frame sash.
- **A part shown or hidden during a drag** (by its key) ends the drag without recording it, so what is drawn and what is saved agree.
- **Snap-hide** works as in any split: dragging a side bar or the panel below half its minimum hides it. Unlike other splits, a hidden part of the frame leaves no grab line; it is shown again by its action or key.
- **Double-clicking a sash** next to a side bar or the panel resets that part to its default size and nothing else.
- **A narrow window** shrinks the side bars and the panel down to their minimums before the editor area gives up its own; the remembered sizes are not changed by it.

### What is remembered

- **Nothing new is stored.** A part's size and whether it is shown are layout operations in the window's user layer, saved and restored as today, per window and per named layout.
- **In rems:** the frame's splits (`yard-workbench`, `yard-workbench-center`) keep their parts' sizes in rems in their `sizes` prop, so a remembered width follows the UI font size like the default does. Other splits keep pixels, as before.
- **No saved format changes,** so no migration (#31) is needed.
- **A saved operation that took a frame id:** an operation in a saved user layer or a named layout that adds a node with one of the frame's ids is refused with a `WARN`, and every later operation that refers to that node, or places into it, is refused too, so a saved layout cannot reach the frame through an old id. The refused ids are kept for the whole of one window's restore: a named layout's definition, its saved user layer, and the session, in that order, so an add refused in one and a show or add into it saved in another are both refused. An operation on any other node still applies. Each refusal logs a `WARN` and a `tracing::info!` with the reason.
- **A named layout that still takes a frame id:** its definition is replayed on every restore, so the id is refused each time, and so is every operation on that frame part saved in that layout, including ones saved after the restore (the saved format cannot tell an old operation from a new one with the same target). Such a definition must be fixed; until it is, each restore logs a `WARN` naming the refused id.
- **Saved layouts from before the frame:** opening `app/yard` with a layout saved before it replays the user layer on the new tree. Operations on the application's own nodes still apply, since their ids are unchanged. An operation that no longer fits (for example on the old root's place in the body) is dropped with a `WARN`, as the layout engine does for any operation that no longer applies. The saved file is not rewritten until the user's next change.

## Actions and keys

Registered only in an application with the frame, and listed in the command palette with translated names.

| Action | macOS | Windows and Linux |
|---|---|---|
| `yard::TogglePrimarySideBar` | `cmd-b` | `ctrl-b` |
| `yard::ToggleSecondarySideBar` | `cmd-alt-b` | `ctrl-alt-b` |
| `yard::TogglePanel` | `cmd-j` | `ctrl-j` |
| `yard::ToggleActivityBar` | — | — |
| `yard::FocusActivityBar`, `FocusPrimarySideBar`, `FocusEditorArea`, `FocusPanel`, `FocusSecondarySideBar` | — | — |
| `yard::FocusNextPart`, `FocusPreviousPart` | `f6`, `shift-f6` | `f6`, `shift-f6` |

- **The keys follow VS Code.** Any existing binding of the same keys is listed in `deviations` by the code worker and resolved before the code.
- **Toggling** shows a hidden part or hides a shown one, as `yard::Hide` and showing do, recorded in the user layer. Toggling an empty anchor records the change, so it applies when the anchor gets content, and draws nothing; it logs `info!` that the anchor is empty.
- **Focusing a part:**
  - shows it if hidden; an empty anchor cannot take the focus, and focusing it is refused with an `info!`;
  - focuses the node in it that last had the focus, or the part itself when none did.
- **Hiding the part that has the focus** moves the focus to the editor area: by its toggle, `yard::Hide`, snapping, or switching to a named layout that hides it. When the editor area is empty too, the focus goes to the window.
- **Remembered focus:** a part remembers the node in it that last had the focus, even in a tab that is no longer selected; focusing the part selects that tab again. A removed node is forgotten.
- **`tab` and `shift-tab` inside a part** wrap around within it.
- **`f6` and `shift-f6`** move the focus through the shown parts that have content, in this order: Activity Bar, Primary Side Bar, editor area, Panel, Secondary Side Bar, wrapping around.
  - This is the only cycle between parts. `tab` and the arrow keys (#33) still move within one.
  - A modal (#33's focus trap) or the command palette keeps the focus: `f6` does nothing while one is open.
- **Zoom** (`yard::ToggleZoom`) works inside the parts as it does in any body node. Zooming a part itself fills the body with it. An empty anchor cannot be zoomed, by the action, by the shell, or by a restored session.

## Colors

The frame's parts use colors registered by the platform through #41, in its reserved `yard` namespace. Their defaults point at existing built-in colors, so every theme keeps its look until it sets them.

| Color | Default |
|---|---|
| `yard.activity-bar-background` | `title_bar_background` |
| `yard.activity-bar-border` | `border` |
| `yard.side-bar-background` | `panel_background` |
| `yard.side-bar-border` | `border` |
| `yard.panel-background` | `panel_background` |
| `yard.panel-border` | `border` |

- **VS Code themes** (#42) set them: `activityBar.background`, `activityBar.border`, `sideBar.background`, `sideBar.border`, `panel.background`, and `panel.border`. The mappings they set today stay.
- **Users** override them in `color_customizations`, as any registered color.
- **The editor area** keeps `editor_background`.

## Accessibility

Each part is one named region in the accessibility tree, and a hidden part is absent from it:
- the Activity Bar is a toolbar, "Activity Bar";
- the side bars and the panel are groups, "Primary Side Bar", "Secondary Side Bar", "Panel";
- the editor area is the main region, "Editor".

Names are translated. Resizing a part from the keyboard is not in this slice: toggling is.

## Logging

- **`workbench-place`** surrounds placing the frame's nodes in the startup layout, once at startup, with `debug!` for each part and whether it starts shown. Each window starts from that layout, so opening a window places nothing more.
- **`workbench-toggle{part, shown}`** and **`workbench-focus{part}`** surround the actions, with `debug!` for the outcome, such as a part shown so it could be focused, or the focus falling back to the editor area.
- **`workbench-reset-size{part}`** surrounds a double-click reset.
- **A refused change** to a frame node (remove, move, wrap, a reserved id) is a `tracing::info!` with the reason; a reserved id taken by an extension is an `ERROR`, as any duplicate.
- **Resizing while dragging** logs only at `trace`.

## Tests

Written first, by a worker who does not write the code.

- **Opting in:** without `workbench()` the body is the application's root, unchanged; with it, the tree above in every new, restored, and reopened window; `place_root` lands in the editor area.
- **Parts:**
  - shown and hidden at first;
  - the editor area never hidden, by action or by snapping;
  - an empty anchor taking no space and drawing nothing (no tab bar, no sash, no text), appearing when a node is placed in it and going away when its last node is removed, its shown state and size kept; the Activity Bar never drawn; an empty editor area with no text; placing in a side bar or the panel;
  - reserved ids refused; frame nodes not removable, movable, or wrappable; tabs dropped into a part's tab bar accepted.
- **Sizes:**
  - defaults and minimums in rems, following the UI font size;
  - a sash drag remembered; snap-hide with no grab line; the double-click reset of one part only; other mouse buttons doing nothing; a toggle during a drag ending it unrecorded;
  - a narrow window not changing remembered sizes.
- **Remembering:** sizes and visibility restored after a restart, per window and per named layout; a saved add with a frame id refused, with every later operation on that node or into it, also when the add is in a named layout's definition and the later operations are in its saved user layer or the session, while operations on other nodes apply; a layout saved by `app/yard` before the frame replayed with its own nodes' operations kept and the others dropped with a `WARN`.
- **Actions:** each toggle and focus action; focus showing a hidden part and returning to the last focused node; hiding the focused part; `f6` and `shift-f6` order and wrap, skipping hidden parts; nothing while a modal or the palette is open; the actions absent without the frame; the keys on each system.
- **Colors:** the registered defaults; a VS Code theme setting them; a user override.
- **Accessibility:** each part's role and name; a hidden part absent.
- **Logging** in a file of its own, run 20 times: `workbench-place` once at startup, not per window.

### The test extension, `examples/workbench_tour`

Without `WORKBENCH_TOUR` it does nothing, and `cargo run -p yard dev` shows only the editor area, since nothing contributes to the other anchors. With `on`, it places a list in the Primary Side Bar, a node in the Secondary Side Bar, two tabs in the panel, and a root with a text input in the editor area, so each part, the keys, and focus can be tried.

## Stages

- **Production parts changed in place,** stamped after each part's review by the standing approval: `yard_shell/shell`, `yard_app/startup`, and the `yard_ui` parts the frame draws with (for example `colors` and `theme_catalog`), plus a new part for the frame if it is split from `shell`.
- **`app/yard` and the `new-app` template** opt in; the template's tests change with them.
- **The test extension** is listed in `review.rs` while under review.

The slice is built in two parts:
- **Part A:** opting in, the frame and its nodes, `place_root`, empty parts, protection, sizes, sashes and reset, remembering, the toggle actions and their keys, and colors.
- **Part B:** the focus actions, `f6` and `shift-f6`, focus fallbacks, and accessibility.

## Not in this slice

- View containers and views (#45), editor tabs (#46), the settings tab (#47), status bar items (#48), the title bar's layout controls (#49), quick pick (#50).
- Moving the side bars to the other side, the Activity Bar's position, the panel's position, alignment, and maximizing.
- Hiding the editor area.
- Resizing a part from the keyboard.
- A user setting to turn the frame on or off.
