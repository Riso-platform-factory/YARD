# workbench-arrangement: the developer arranges the workbench's bars

> **Replaced by [#54 `window-bars`](./window-bars.md)** (the user, 2026-11-30): YARD drops the workbench layer. The window's regions take typed contributions from extensions instead. #54 part A (e503105) removed this code; the contract is kept as a record.

The workbench (#44) has one shape. The title bar and the status bar span the window, the side bars sit between them, and the panel sits between the side bars. Some applications want another: a status bar across the whole window with the side bars stopping above it, or side bars running to the top beside a title bar, as many macOS applications do. This slice lets the **developer** choose, in the application's code.

- **It is layout, not theme.** It decides which bar runs past which, not the colors.
- **Users never change it.** No setting, no action, no menu.
- **By default no bar runs over another,** so an application that does not choose keeps #44's shape.

## Design

- **What can be chosen:** for each horizontal bar (the title bar, the status bar, and the panel), whether it spans the window or sits between the vertical bars, separately on the left and on the right.
  - **The left flank** is the Activity Bar and the Primary Side Bar.
  - **The right flank** is the Secondary Side Bar.
- **The precedents:** Zed's `bottom_dock_layout` (`contained`, `full`, `left_aligned`, `right_aligned`) and VS Code's `workbench.panel.alignment` (`center`, `justify`, `left`, `right`). Both apply this choice to the panel alone, and both expose it to users. YARD applies it to every horizontal bar and keeps it with the developer.
- **The logical tree does not change.** The anchors keep their ids and their parents in the layout tree. The arrangement only changes how the shell lays them out in the window. So saved layouts, named layouts, and sizes stay as they are, and no migration (#31) is needed.
- **The sources** are in the research (`~/riso-codex/out/workbench-arrangement-research.txt`): Zed's `workspace.rs` (`bottom_dock_layout`), VS Code's `layout.ts` and `layoutActions.ts`, and YARD's shell.

## What a developer writes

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

- **`Span::Full`:** on that side, the bar spans the window. The flank on that side stops at the bar.
- **`Span::Inset`:** on that side, the bar sits between the flanks. The flank runs past it.
- **`BarSpan::new(left, right)`** sets each side; **`BarSpan::both(span)`** sets both.
- **`.workbench()`** stays, and means `.workbench_with(Arrangement::default())`.
- **The default:**

  | Bar | Left | Right |
  |---|---|---|
  | Title bar | `Full` | `Full` |
  | Status bar | `Full` | `Full` |
  | Panel | `Inset` | `Inset` |

- **`Application`'s field `workbench`** becomes `Option<Arrangement>`. `None` turns the workbench off. Code that writes the struct out by hand writes `workbench: None`.

### Arrangements that are refused

The window is laid out by cutting it into bands and flanks, one at a time, each across the whole space that is left. An arrangement that cannot be cut that way is refused. That happens in two cases:

- **The panel spans a side that the status bar does not.** The panel would cut the flank in two.
- **Crossed corners.** For example, the title bar spans only the left side and the status bar only the right: no bar or flank spans the whole window to start from.

A refused arrangement is a mistake in the application's code. At startup it logs an `ERROR` naming the bars and sides that conflict, and the default arrangement is used.

## The title bar and the status bar

They hold contributions in their slots, on the left, in the center, and on the right. The title bar already had all three. The status bar had `left` and `right`, and gains `center`, as in the title bar: its items sit in the middle of the bar when they fit there without reaching a side's items, otherwise they move aside, staying between the two sides; it shrinks and clips as the left side does. The existing slots, their ids, and what extensions place in them do not change.

- **The status bar** draws nothing when nothing is placed in any of its three slots, as today.
- **The title bar is always drawn:** it carries the window's title, the window controls, and the area that drags the window. With no contributions it shows the title, as today.

### A flank beside an inset title bar

When a flank runs to the top, its content runs to the top too: the space beside the title bar is the flank's, not an empty band.
- **The tab bar of each anchor in the flank** (the Activity Bar, a side bar) sits at the top of the window, in line with the title bar. It is drawn at least as tall as the title bar, so its bottom edge lines up with the title bar's. Below it the anchor's content starts, as in the default arrangement.
- **Room for the window controls** is reserved inside that tab bar, at its outer end, only where the system puts controls on that side:
  - on macOS, the traffic lights at the start of the left flank's tab bar; the first tab starts after them;
  - on Windows, the window controls at the end of the right flank's tab bar;
  - on Linux where the window controls are drawn, at the end of the tab bar on the side where the desktop puts them.

  A flank on a side without controls reserves nothing: its first tab starts at the edge.
- **Blank space in that tab bar is title area:** a press and drag there moves the window, and a double-click maximizes or restores it, as in the title bar. A tab is still a tab: clicking selects it, dragging it moves it, and dropping a dragged tab on the blank space appends it, as in [Layout](../layout.md).
- **Colors:** the tab bar keeps the flank's colors, and the flank's border runs from the top of the window, so the flank can be seen running past the title bar. Until the Activity Bar can hold contributions (#54 `window-bars`), the Activity Bar takes no space and the side bar's tab bar is the left flank's top row.

When that flank is hidden or empty, it takes no space, and the title bar reaches the edge of the window again with its controls. The window controls are never lost and never covered.

- **A window too narrow for an inset title bar:** the room the window controls need is reserved first. When the flanks' minimums leave no room for the controls in a flank's tab bar or in the title bar, the window lays the title bar out `Full` on that side until it is wide enough again. Nothing is saved by this.
- **Who drags the window:** what moves the window stays as it was before this slice, except where an inset title bar needs the blank space of a flank's tab bar.
  - **macOS:** AppKit drags the window, unless the application's arrangement has an inset title bar. Then YARD drags it from the title bar and that blank space, also while a narrow window lays the title bar out `Full`, because GPUI sets this when it creates the window.
  - **Linux:** YARD's own move handlers, as before, now also in that blank space.
  - **Windows:** the system's caption hit testing, as before, now also in that blank space and on the controls in the tab bar.
- **Only the flanks' tab bars change:** the full-width title bar, the client decorations on Linux, and how presses reach them stay as they were, unless the title bar is inset.
- **Accessibility:** the window controls in a flank's tab bar belong to the "Title Bar" group; the tabs belong to their anchor, as before.
- **Focus:** with the workbench, clicking blank space in the title bar or the status bar does not take the focus, and `f6` lands on a control that a contribution placed there. Without the workbench, such a click behaves as before this slice.
- **A window narrower than its controls:** at a very large UI font, the window controls can be wider than the window itself, and they are clipped as a full-width title bar clipped them before this slice. This slice does not change that.

## Zoom, focus, and accessibility

- **Zoom** fills the area between the title bar and the status bar, as in #44, whatever the arrangement. Both bars stay visible.
- **`f6` and `shift-f6`** keep #44's order and add the two bars when they hold something the keyboard can reach: title bar, Activity Bar, Primary Side Bar, editor area, Panel, Secondary Side Bar, status bar. The order does not depend on the arrangement.
- **Accessibility:** the title bar is a group named "Title Bar", and the status bar keeps its toolbar, named "Status Bar". Names are translated.

## Logging

- **`workbench-place`** gets an `arrangement` field: the span of each bar on each side.
- **A refused arrangement** is an `ERROR` in `workbench-place`, naming the bars and sides.
- **Nothing is logged** while laying out a frame.

## Tests

Written first, by a worker who does not write the code.

- **The default:** the same geometry as #44, pixel for pixel, with `.workbench()` and with `.workbench_with(Arrangement::default())`.
- **Every combination:** a table of all 64 combinations of spans, each accepted or refused as the rule says.
- **The status bar and the panel together:** customized on the same side, in both mirror images, with every cut checked.
- **Each bar alone:** for the title bar, the status bar, and the panel, each of the four spans (both `Full`, both `Inset`, `Full` on one side only); the bounds of every anchor checked against the expected cuts.
- **Refused arrangements:** the panel spanning a side the status bar does not, and crossed corners; each with its `ERROR` and the default arrangement used.
- **Edges that meet:** with a fractional UI font size, or a saved size in rems, the anchors on either side of each cut meet with no gap and no overlap, and the sash sits on the cut.
- **The status bar's content** stays inside its band: wider content is clipped, and the flank beside it still gets the clicks.
- **Hidden and empty flanks:** a hidden or empty flank takes no space in any arrangement, and an inset title bar reaches the window's edge.
- **Saved layouts:** the same user layer, named layout, and session restored under two arrangements. Sizes, visibility, and contributions are the same; the saved files are unchanged.
- **Sizes:** a sash drag, reset, snap-hide, and the narrow-window rule under a non-default arrangement.
- **Zoom** under a non-default arrangement keeps both bars.
- **Focus and accessibility:** the `f6` order with the title bar and status bar; their region names.
- **Native chrome** (part B), on macOS by hand: the traffic lights at the start of the left flank's tab bar, dragging and double-clicking its blank space, the flank hidden and the controls back in the title bar.
- **Logging** in a file of its own, run 20 times.

### The test extension, `examples/arrangement_tour`

Without `ARRANGEMENT_TOUR` it does nothing. With a value, it places content in every anchor, and a label in each of the three slots of the title bar and of the status bar ("Title left", "Title center", "Title right", "Status left", "Status center", "Status right"), so where each bar starts and ends is visible. The value names a preset arrangement. Part A: `default`, `status-inset` (the side bars run down beside the status bar), `panel-justify` (the panel spans both sides), `panel-left` (the panel spans the left side only), and `refused` (an arrangement that is refused). Part B adds `orca` (the side bars run to the top beside the title bar; the status bar spans the window). `app/yard` reads the value at startup, while under review only, to pick the arrangement.

## Stages

- **Production parts changed in place,** stamped after each part's review by the standing approval: `yard_app/startup`, `yard_shell/shell`, `yard_ui/axis`, and, for part B, the `yard_ui` parts that draw the bars (`title_bar`, `window_controls`, `client_decorations`, `status_bar`).
- **The test extension** is listed in `review.rs` while under review.
- **The template's tests** change only if the `Application` field's type forces them to.

The slice is built in two parts:
- **Part A:** the API, validation, laying out the body, the panel, and the status bar, saved layouts, zoom, and logging. The title bar stays `Full` on both sides; asking for `Inset` logs an `ERROR` until part B, and the default is used.
- **Part B:** an inset title bar with native chrome in a flank's tab bar (traffic lights, window controls, dragging, Linux decorations), the `f6` order with both bars, and accessibility.

## Documentation

When the slice is done, the wiki gets a page as the first, optional step under **Develop**: "Arrange the layout". It covers the default, how to let a bar take more room, and the refused arrangements.

## Not in this slice

- Users changing the arrangement.
- Moving the side bars to the other side, or the Activity Bar's position.
- Items contributed by extensions to the bars (#54).
- Arrangements that cannot be cut into bands and flanks.
