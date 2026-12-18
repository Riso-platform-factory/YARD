# Windows forced colors tour

This tour exercises `windows-forced-colors` (#52): in a Windows contrast theme, YARD draws with the eight system colors of that theme and follows it live.

In `cargo run -p yard dev` it is the **Windows forced colors** tab: open it from the Tours list, or with **Tours: Open Windows forced colors** in the command palette. It does nothing until its tab is first selected. `WINDOWS_FORCED_COLORS_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Windows forced colors". An unknown case logs one `WARN`, without the value, and draws nothing. The tour never changes the Windows contrast theme: `live` only reads it, and the other cases feed a fixed palette through the same delivery path the Windows reader uses, so they run on any system.

The card shows eight swatches, one per system role (Window, WindowText, ButtonFace, ButtonText, Highlight, HighlightText, GrayText, Hotlight), labelled with the role name and never a color value. Below them, the controls drawn with the palette: a filled and a subtle button, a selected and a resting row, a switch, a checkbox, a text input with a selection, a link, a disabled button, a status callout, and an image.

## Running it

From the repository root:

```sh
WINDOWS_FORCED_COLORS_TOUR=<case> YARD_LIFECYCLE=debug YARD_HOME=$(mktemp -d) cargo run -p yard dev
```

PowerShell: `$env:WINDOWS_FORCED_COLORS_TOUR = "<case>"` first.

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `live` | On Windows, turn a contrast theme on in Settings → Accessibility → Contrast themes, start the tour, then switch to another contrast theme and back to none while the window stays open. | The swatches and every control take the active theme's colors, and change within a moment of each switch, without restarting. With no contrast theme the card says no palette is active and the window uses YARD's own theme. On macOS and Linux the card says no palette is active. |
| `aquatic`, `desert`, `dusk`, `night-sky`, `custom` | Look at the card; hover, press, and tab through the controls. | Each swatch shows its role. Text on Window is WindowText, a filled button is ButtonFace with ButtonText, the selected row is Highlight with HighlightText and a leading rail, the disabled button is GrayText without fading, the link is Hotlight, the callout keeps its icon and label in WindowText, and the image keeps its pixels. Focus is two strokes; hover and press add an outline and an edge; menus and tooltips have an outline, no shadow. |
| `transition` | Press **First**, **Second**, **Duplicate**, then **Off**. | First shows Aquatic, Second Dusk, Duplicate changes nothing, Off brings back YARD's own theme. One `windows-forced-colors-tour-step{case, step}` group per press; one `a11y-apply` and one `color-snapshot` with `forced_colors` for each real change, none for Duplicate. |
| `unavailable` | Look at the card. | The card says no palette is active, and the window uses YARD's bundled high-contrast theme. |

In every case the lifecycle trace has `windows-forced-colors-tour-init{case}`, and the palette read logs `trigger`, `available`, and `changed` only. No color value, contrast theme name, or setting path appears in any line, in the trace or in `<Name>.log`. The one exception is `case` itself: it names the case you chose, which for a fixed palette is that palette's name, never what the system reports.

A fixed palette replaces the system reader for the rest of the run; quit to read the system again.

YARD-testing's `windows-forced-colors` cases run the fixed palettes on the Linux and Windows runners, and `live` on Windows with each built-in contrast theme switched while the window is open.
