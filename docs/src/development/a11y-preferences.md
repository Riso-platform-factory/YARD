# a11y-preferences: following the system's accessibility preferences

<p><img src="../images/tours/a11y_prefs_tour.gif" alt="A11y prefs: Show a toast using the effective accessibility preferences." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Accessibility preferences</b>: Show a toast using the effective accessibility preferences.</sub></p>

YARD follows the system's light or dark appearance, and nothing else. A user who turned on high contrast, reduced motion, or larger text in the system's settings gets none of it in a YARD application. This slice reads those preferences on each system, applies them, and lets the user override them. It also makes the native window frame on macOS follow the theme YARD shows.

## Design

- **GPUI at the pinned revision** exposes only light and dark (`WindowAppearance`) and a reduced-motion flag that it never sets itself (`App::set_reduce_motion`). So YARD reads the preferences from each system's own API, as Electron (`nativeTheme`), Flutter (`MediaQuery`), and Qt (`QStyleHints`) do:
  - **macOS:** `NSWorkspace.accessibilityDisplayShouldIncreaseContrast` and `accessibilityDisplayShouldReduceMotion`, refreshed on `NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification`. macOS has no general text-size setting for applications.
  - **Windows** (10, version 2004 and later):
    - `SystemParametersInfoW(SPI_GETHIGHCONTRAST)`, re-read on `WM_SETTINGCHANGE`;
    - `UISettings.AnimationsEnabled` and `TextScaleFactor`, with their change events.
  - **Linux:** the XDG Desktop Portal's `org.freedesktop.appearance` keys `contrast` and `reduced-motion`, with `SettingChanged`, through `ashpd`, already in `Cargo.lock`. Without a portal, or with an old one, nothing is detected. The portal has no text-size key.
- **One provider** in `yard_ui`, per system, gives a normalized snapshot: high contrast, reduced motion, and text scale, each detected or unsupported. Changes are applied on the app thread, and duplicates are dropped.
- **The sources** are in the proposal and the research (`~/riso-codex/out/a11y-preferences-research.txt`).

The slice is built and committed in two parts.

## Part A: high contrast, and the native frame

### The setting

```json
{ "accessibility": { "high_contrast": "system" } }
```

`"system"` (the default) follows the system; `"on"` and `"off"` decide whatever the system says.

### What high contrast does

- **The theme:** when high contrast is in effect and the chosen theme is not a high-contrast one, YARD shows the bundled high-contrast theme of the same appearance: "Dark High Contrast" for a dark theme, "Light High Contrast" for a light one. It picks them by their bundled source, so a user theme with the same name cannot stand in.
  - A chosen theme that is already high contrast stays.
  - The user's choice is never written over: `settings.json` keeps it, and when high contrast ends, it is shown again.
- **Registered colors** (#41) use their high-contrast defaults: `set_high_contrast` follows the effective state.
- **One rebuild:** the theme and the registered colors change in one color snapshot rebuild, not two.
- **User overrides** (`color_customizations`, #41) still apply on top, as for any theme.

### Meeting WCAG AA

The bundled VS Code high-contrast themes set few colors, so YARD's surfaces inherit One Dark's and One Light's elsewhere. Several pairs fall below WCAG 2.1 AA (4.5:1 for text, 3:1 for the borders and focus a user needs). For example, on the dark one, the focus ring is 2.20:1 and a border 1.43:1 against the panel surface; on the light one, placeholder text is 3.31:1.

- **YARD's own overrides:** YARD adds overrides to its two bundled high-contrast themes. They are kept in `crates/yard_ui/assets/themes/vscode/yard-hc-overrides.json`, not by editing the upstream files. They make each audited pair meet AA, and they apply only to those two bundled themes.
- **The audited pairs:**
  - `text`, `text_muted`, `text_placeholder`, `text_accent`, and `icon` over `background`, `surface_background`, `panel_background`, and `elevated_surface_background`: at least 4.5:1;
  - `border`, `border_variant`, and `border_focused` against the surfaces they sit on: at least 3:1.

  A test computes every ratio with WCAG's sRGB luminance, compositing alpha over the surface first.
- **The claim's scope:** these two bundled themes, unmodified by the user, on YARD's own surfaces. A user's overrides or other themes are outside it.

### The native frame on macOS

- **An explicit mode:** when the theme mode is explicit (`dark` or `light`), YARD calls `App::set_window_appearance` with that appearance, so the title bar and traffic lights match the theme YARD shows.
- **`system` mode:** the override is cleared (`None`), and the system appearance is read again before choosing the theme.
- **When it runs:** at startup before the first window opens, and when the mode, the theme, or high contrast changes. Never per frame.
- **Other systems:** `set_window_appearance` does nothing on Windows and Linux at the pinned revision; YARD calls it the same way.

## Part B: reduced motion and text size

### Reduced motion

```json
{ "accessibility": { "reduce_motion": "system" } }
```

- **The setting:** `"system"` (default), `"on"`, or `"off"`.
- **GPUI's flag:** the effective value sets GPUI's `App::set_reduce_motion`, which makes GPUI's animations jump to their end. That covers the toast's slide and fade, and the scrollbars fading out.
- **The text input's caret** stops blinking: it stays visible while the input has the focus.
- **For extensions:** `yard_ui::reduced_motion(cx) -> bool` tells them whether to animate.
- **Before the first reading:** where the system's answer arrives asynchronously (the Linux portal), motion counts as reduced until it arrives, for at most 500 ms, so nothing animates at startup for a user who asked for less motion.
- **A toast already in place stays in place:** an entrance completed under reduced motion does not resume if reduced motion is turned off a moment later.

### Text size

- **On Windows**, the system's text scale (`UISettings.TextScaleFactor`, 1.0 to 2.25; an invalid native value is ignored with one `WARN`, checked before any conversion) multiplies the UI font size: the effective size is the configured `ui_font_size` (clamped to 6–100 px as today) times the factor.
- **The setting on disk is never changed.**
- **What else scales:** the shell's and text input's sizes that follow the font size (`rem`) scale with it. Layouts must not clip text at 2.25.
- **Other systems:** on macOS and Linux, no system text scale is read (there is no general one); the factor is 1.
- **The user's way out:** `"accessibility": {"text_scale": "system" | "off"}`, where `"off"` ignores the system's factor.

## Logging

- **`a11y-preferences{source}`** surrounds reading the preferences at startup and on each change. It has `debug!` lines with the detected values and the effective ones.
- **`a11y-apply{high_contrast, reduce_motion, text_scale}`** surrounds applying them.
- **A preference a system does not support** is logged at `debug!` once.
- **A failure to read or subscribe** (a portal that errors, a call that fails) is a `WARN` once per cause, and the preference counts as not detected.
- **No per-frame logging.**

## Tests

Written first, by a worker who does not write the code.

- **A fake provider** feeds preferences through `yard_test`, so tests never depend on the machine's settings.
- **Part A:**
  - `system`/`on`/`off`;
  - startup and a live change;
  - the bundled high-contrast theme chosen by source, a same-name user theme not standing in, and a high-contrast choice kept;
  - the user's choice restored when high contrast ends, through a theme reload too;
  - registered colors using their high-contrast defaults;
  - one snapshot rebuild per change;
  - overrides still applying;
  - every audited AA pair computed;
  - `set_window_appearance` called with the explicit mode, and cleared in `system` mode before resampling (through a fake or the test platform);
  - logging.
- **Part B:**
  - reduced motion through `system`/`on`/`off`;
  - GPUI's flag;
  - the toast reaching its final state at once;
  - the caret steady and visible while focused;
  - `reduced_motion(cx)`;
  - the text scale multiplying the configured size without changing the setting, `off`, the 6–100 px clamp applying before the factor, an invalid factor ignored, and layouts at 2.25 not clipping a label;
  - logging.
- **Logging tests** in files of their own, run 20 times.
- **The decoders** for each system's values (portal numbers, Windows flags) are unit-tested.

### The test extension, `examples/a11y_prefs_tour`

In `cargo run -p yard dev` it is the **Accessibility preferences** tab, opened from the Tours list or with **Tours: Open Accessibility preferences**; it does nothing until the tab is first selected, and `A11Y_PREFS_TOUR=<case>` opens the tab on that case at startup. With `on`, it shows a text input, a toast button, a bordered panel with muted and placeholder text, and the current effective preferences. The lead turns on Increase Contrast and Reduce Motion in macOS's settings while the app runs.

## Stages

- **Production parts changed in place,** stamped after each part's review by the standing approval:
  - `yard_ui`: `theming`, `theme_setting`, `colors`, `theme_catalog`, `text_input`, `toast_layer`, and a new part for the provider;
  - `yard_app/startup`;
  - `yard_shell/shell` if needed.
- **The test extension** is listed in `review.rs` while under review.
- **Native code** lives behind each system's `cfg`.

## Not in this slice

- **Windows forced colors:** following the user's own colors in Windows high-contrast themes, as WinUI does. It is a separate roadmap row.
- **Reduce Transparency, inverted colors, and GNOME's own settings** without a portal.
- **A system text size on macOS and Linux.**
- **An AA claim for themes other than the two bundled high-contrast ones.**
