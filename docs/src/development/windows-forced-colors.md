# windows-forced-colors: drawing with the user's Windows contrast theme

<p><img src="../images/tours/windows_forced_colors_tour.gif" alt="Windows forced colors: Toggle the switch and checkbox in the system-color control preview." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Windows forced colors</b>: Toggle the switch and checkbox in the system-color control preview.</sub></p>

A person who uses a Windows contrast theme (Aquatic, Desert, Dusk, Night sky, or their own) expects every application to use those exact colors. WinUI and Chromium do; YARD switches to its own bundled high-contrast palette instead, so its colors differ from everything else on the screen. `windows-forced-colors` makes YARD draw with the eight system colors of the active contrast theme, and follow it live.

The research behind this contract is kept by the lead. Its sources:
- YARD's `a11y-preferences` (the Windows watcher, `accessibility.high_contrast`), the theme and color registry (`theme_setting`, `colors`, the bundled high-contrast themes and their contrast checks), `ui-design-rules.md`, and the components that pair text with backgrounds (buttons, menus, switches, the text input, icons);
- GPUI at the pin, which reads light or dark only; Zed's theme tables, as design only (GPL);
- Windows: `SPI_GETHIGHCONTRAST`, `GetSysColor` and its eight roles, `UISettings.UIElementColor` and `ColorValuesChanged`, `WM_SYSCOLORCHANGE` and `WM_SETTINGCHANGE`; WinUI's `HighContrast` theme dictionary; Chromium's Windows color mixers and CSS forced colors; Electron's `inForcedColorsMode`.

## When it applies

- On Windows, when the system says a contrast theme is on, its colors can be read, and `accessibility.high_contrast` is `system` or `on`. With `off`, YARD ignores the system's contrast theme. With `on` and no system contrast theme, YARD keeps today's bundled palette.
- macOS (Increase Contrast) and Linux (the portal's contrast preference) keep today's behavior: they give a preference, not a palette.
- The user's theme, settings, and color customizations are kept and come back as soon as the contrast theme is turned off; while it is on, the system colors win over customizations for the roles below, because a single customized color could break a required pair.

## The eight roles and what they color

| System role | YARD uses it for |
|---|---|
| Window / WindowText | every surface (window, panels, bars, tabs, menus, tooltips, dialogs) and its text, icons, borders, dividers, and fields; status colors (info, success, warning, error), which keep their icons and labels |
| ButtonFace / ButtonText | filled controls and their labels, glyphs, and outlines |
| Highlight / HighlightText | hover, pressed, selected, the selection in text, the active search match, and drop targets, always as a pair: what is drawn on Highlight uses HighlightText |
| GrayText | disabled text, icons, and borders (no transparency fades) |
| Hotlight | links (with their underline) and accents on a window surface, `accent_color` at every index included |

- **Focus** is two strokes, WindowText outside and Window inside (as WinUI does), visible on resting and selected rows alike.
- **States that would share a color** keep a shape: a hover outline, a pressed edge, a check or rail for selected, a marker for the active tab; raised surfaces get an outline instead of a shadow.
- **Images and photos** keep their pixels; monochrome icons take the color of what they sit on.
- Syntax, terminal colors, and other colors with no system role are left as they are (YARD draws none of them today).

## Reading the colors

- `GetSysColor` for all eight roles at once, with the contrast flag, on the UI thread; the existing hidden window also wakes on `WM_SYSCOLORCHANGE` and `WM_SETTINGCHANGE`, and `UISettings.ColorValuesChanged` is one more wake signal. A change of palette while the flag stays on (Aquatic to Dusk) is seen. A partial read is never applied.
- One theme rebuild and one redraw of all windows per real change; nothing is read per frame.
- No new package: one more feature of the `windows` crate (`Win32_Graphics_Gdi`).

## Logging

The existing `a11y-preferences{source}`, `a11y-apply`, and `color-snapshot` groups, plus a read of the palette with fixed fields (startup or notification, available, changed); one `WARN` per kind of handled failure. No color values, theme names, or setting paths appear in any line.

## Tests

- **Source:** color decoding (including black), inactive and active, a palette change with the same flag, duplicates, bursts, a failed read, nothing partial.
- **Theme:** eight distinct sentinel colors to catch a role used for the wrong thing; `system`, `on`, and `off`; a chosen high-contrast theme; macOS and Linux unchanged; customizations kept and restored; reloading the theme while active; two windows redrawn once.
- **Components:** the contrast check for text and essential edges (both focus strokes), selected text drawn in HighlightText on Highlight, disabled controls, status cues, the text input's selection and input-method marks, images untouched.
- **Windows runner:** each built-in contrast theme and a custom one, switched live with the same windows open, compared with an independent read of the system colors; screenshots of a card, focus and selection, and an open menu.
- **Logging,** run 20 times.

### The test extension

`examples/windows_forced_colors_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Windows forced colors** tab, opened from the Tours list or with **Tours: Open Windows forced colors**; it does nothing until the tab is first selected, and `WINDOWS_FORCED_COLORS_TOUR=<case>` opens the tab on that case at startup. It never changes the Windows contrast theme: `live` only reads it, and the other cases feed fixed palettes (those of the four built-in themes, a custom one, and none) through the same path, on any system. A fixed palette replaces the system reader until the application quits. The tour's `case` field names the case the developer chose, so a fixed case such as `dusk` appears there; it is never a reading of the system's theme, and no other field or line names a contrast theme.

| Case | What it shows |
|---|---|
| `live` | The active system palette in swatches and the controls drawn with it. |
| `aquatic`, `desert`, `dusk`, `night-sky`, `custom` | The same card with each palette. |
| `transition` | One palette, another with the flag still on, a duplicate, then off. |
| `unavailable` | No palette: today's bundled high-contrast theme. |

## Stages

- **New part,** written in `src/dev/` and promoted after review: `yard_ui/forced_colors` (the palette, its mapping to the theme, and the native reader). Promoted: production builds install the reader and the overlay in `yard_ui::init`; the test source `set_system_forced_colors_for_test` exists only with `test-support`.
- **Production parts changed,** stamped after review: `yard_ui/a11y_preferences` (the wake signals and the palette in the snapshot), `yard_ui/theme_setting` and `yard_ui/colors` (the overlay and its precedence), the components that pair foreground and background (`yard_ui/button`, `yard_ui/menu`, `yard_ui/switch`, `yard_ui/text_input`, `yard_ui/icon`, `yard_ui/window_controls`, the raised frame) and the shell's rows and tabs, and `yard_ui`'s `Cargo.toml` feature.

## Parts

- **A:** reading the palette and delivering it.
- **B:** the mapping and the theme overlay.
- **C:** the components' pairs and states.
- **D:** the tour and the Windows runner checks.

Done. YARD-testing's `windows-forced-colors` cases run the fixed palettes, `unavailable`, and `transition` on Linux and Windows. On the Windows runner, `live` switches Aquatic, Desert, Dusk, and Night sky, then no contrast theme, while the window stays open. In each, the eight swatches match an independent `GetSysColor` read, and so do an open menu and a focused, selected row. The runner then restores the original theme. On both systems the cases also check that secondary text is WindowText on Window, that a menu bar item is WindowText on Window after its menu closes, and that a hovered row keeps Window: the first runner screenshots showed all three wrong, fixed in `4b4a602`. A custom contrast theme, Narrator, and several windows on a real desktop remain hand tests. Two defects found on the runner are outside this slice. A close request right after a dismissed close-guard prompt is dropped (YARD#46). A UI Automation Invoke on a button scrolled out of view does nothing (YARD#47).

## Not in this slice

- Native dialogs and the window frame Windows draws, a palette on macOS or Linux, a palette editor, and the theme's name.
- Accent colors outside contrast themes, recoloring extensions' own literal colors, and syntax or terminal colors.
