# vscode-themes: VS Code themes, themes from extensions, and live reload

<p><img src="../images/tours/themes_tour.gif" alt="Switch to dark mode, select the registered dark theme and compare its swatch." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Registered themes</b>: Switch to dark mode, select the registered dark theme and compare its swatch.</sub></p>

YARD loads Zed theme families from `<config>/themes/` at startup only. It cannot read a VS Code color theme, an extension cannot ship a theme, and a theme cannot give values for the colors extensions register (#41). This slice adds all three, reloads the themes folder live, and bundles VS Code's default themes, keeping One Dark and One Light as the defaults.

## Design

- **A VS Code color theme** (`type`, `colors`, `include`) is read beside Zed's format, as VS Code reads `contributes.themes`. Its workbench colors are mapped onto Zed's `ThemeColors` by a table of YARD's own: Zed's `theme_importer` is a GPL command-line program with private modules, not a library to call. The table follows the same idea, for the surfaces YARD draws.
- **One catalog** in `yard_ui` holds every theme with its source (bundled, an extension, a user file), a stable name, its appearance, its contrast, and its values for registered colors. Every source goes through it, so precedence and reload behave the same everywhere.
- **The GPL boundary:** parsing into Zed's types stays in `yard_ui`. The public API is YARD's own.
- **The sources** are in the proposal and the research (`~/riso-codex/out/vscode-themes-research.txt`).

The slice is built and committed in two parts.

## Part A: reading VS Code themes, and themes setting registered colors

### The VS Code format

- **Recognized** in `<config>/themes/*.json` when the file is not a Zed theme family: a VS Code theme has `colors` or `include`, and optionally `name`, `type`, `tokenColors`, `semanticTokenColors`. One classifier decides for top-level files and for `include` targets alike: a `themes` field makes a Zed family only when it has a Zed family's shape.
- **JSON with comments and trailing commas** is accepted, as VS Code writes its themes.
- **`name`** names the theme; without it, the file's name does.
- **`type`:**
  - `dark` and `light` map to YARD's appearances;
  - `hc-black` is dark with high contrast, and `hc-light` is light with high contrast;
  - without `type`, the type of an included file is used, or else dark, as VS Code does.
- **`include`:**
  - a path resolved from the including file's folder; its real target (after symlinks) must be inside the themes folder, so an absolute path elsewhere, a `..` that leaves the folder, or a symlink whose target is outside it is refused. This confinement applies to `include` targets only; a top-level theme file may still be a symlink to anywhere, as before, so a Zed family linked from a dotfiles folder keeps loading;
  - the included theme's colors apply first and the including theme's on top, per id;
  - a cycle, or a chain deeper than 8, refuses the theme with a `WARN`;
  - VS Code's `"default"` value removes an inherited color.
- **`tokenColors` and `semanticTokenColors` are ignored:** YARD has no code editor. The theme keeps Zed's default syntax colors.
- **Values:** `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`. An invalid one is ignored with a `WARN` naming the key.

### The mapping

Each VS Code id sets the YARD built-in key (#41) on the right. Where a line gives a fallback, the fallback id is used when the first is absent.

| VS Code | YARD key |
|---|---|
| `foreground` | `text` |
| `disabledForeground` | `text_disabled` |
| `descriptionForeground` | `text_muted` |
| `input.placeholderForeground` | `text_placeholder` |
| `icon.foreground` | `icon` |
| `textLink.foreground` | `text_accent` |
| `textLink.activeForeground` | `link_text_hover` |
| `editor.background` | `background`, `content_background` |
| `editor.foreground` | `content_foreground`, and `text` when `foreground` is absent |
| `sideBar.background` (else `panel.background`) | `panel_background` |
| `panel.background` | `surface_background` |
| `dropdown.background` (else `quickInput.background`) | `elevated_surface_background` |
| `checkbox.background` (else `input.background`) | `element_background`, made opaque over `surface_background`; `element_hover` and `element_active` are that color with 4 % and 8 % of `text` over it |
| `list.hoverBackground` | `element_hover` of a theme that names neither of the two above |
| `list.hoverBackground` | `ghost_element_hover` |
| `list.activeSelectionBackground` | `element_selected`, `ghost_element_selected` |
| `list.inactiveSelectionBackground` | `element_selection_background` |
| `list.dropBackground` | `drop_target_background` |
| `focusBorder` (else `contrastActiveBorder`) | `border_focused` |
| `contrastActiveBorder` | `border_selected` |
| `contrastBorder` (else `panel.border`) | `border_variant` |
| `panel.border` | `border` |
| `statusBar.background` | `status_bar_background` |
| `titleBar.activeBackground` | `title_bar_background` |
| `titleBar.inactiveBackground` | `title_bar_inactive_background` |
| `breadcrumb.background` | `toolbar_background` |
| `editorGroupHeader.tabsBackground` | `tab_bar_background` |
| `tab.activeBackground` | `tab_active_background` |
| `tab.inactiveBackground` | `tab_inactive_background` |
| `editorGroup.border` | `pane_group_border` |
| `scrollbarSlider.background`, `.hoverBackground`, `.activeBackground` | `scrollbar_thumb_background`, `…_hover_background`, `…_active_background` |

Keys a theme does not set keep the values of One Dark or One Light, by the theme's appearance. Other VS Code ids (`button.*`, `minimap.*`, `terminal.*`, …) are ignored, and are logged once at `debug!` with a count, not each id.

- **Why not `button.background`:** in VS Code it is a strong accent, made for the white text of `button.foreground`. YARD draws the normal text on `element_background`, as Zed does, so that key needs a neutral fill. The fill, its hover and its pressed state keep the text at 4.5:1 or more in every bundled theme, and the radio dot, the check mark and the progress fill at 3:1 or more. A theme of the user's own is drawn as it is written.
- **Opaque backgrounds:** `background`, `surface_background`, `elevated_surface_background` and `panel_background` lose their alpha when a theme is loaded, in both formats, before any color is derived from them. The window is opaque, so there is nothing to show behind them. Every other color keeps its alpha, and so do the user's own color customizations. `background.appearance` of a Zed theme (`transparent`, `blurred`) is not supported.

### Themes setting registered colors

- **Both formats can carry `"yard.colors"`:**
  - a Zed theme family: inside each theme entry;
  - a VS Code theme: at the top level, inherited through `include`.

  It maps registered ids (`<extension>.<name>`) to colors.
- **Separate from VS Code ids:** VS Code ids inside `colors` are never read as registered ids, so the two never collide.
- **The tier #41 reserved:** these values fill the "the active theme's own value" tier of #41's resolution order, after the user's overrides and before the registered defaults.
- **Unknown ids** are kept, for extensions that register later or are disabled, and resolve nothing.

### Contrast

A theme's own high contrast (from `hc-black`/`hc-light`, or `"contrast": "high"` in a Zed entry) combines with #41's `set_high_contrast`: either one selects the registered colors' high-contrast defaults. Detecting the system's setting stays with #34.

### Precedence

Names are the settings' identity, as today. For two themes with the same name, the last wins in this order:
1. bundled;
2. extensions, in their order;
3. user files, in the order of their names.

### Tests (part A)

- **Fixtures for:**
  - both formats, the four types, and JSONC;
  - hex forms with alpha;
  - `include` overlays, the `"default"` value, cycles, a path escaping the folder, and depth;
  - each mapping line and its fallbacks;
  - `yard.colors` in both formats, unknown ids, and the resolution order with #41's overrides;
  - same-name precedence, and existing Zed families unchanged;
  - the GPL boundary.
- **Logging,** in a file of its own, run 20 times.

## Part B: themes from extensions, live reload, bundled themes, and the picker

### `Extension::register_theme`

```rust
ext.register_theme(cx, ThemeAsset::vscode("Lab Dark", include_bytes!("../themes/lab-dark.json"))
    .appearance(Appearance::Dark)                // optional, overrides the file's type
    .include("base.json", include_bytes!("../themes/base.json")));
ext.register_theme(cx, ThemeAsset::zed(include_bytes!("../themes/lab.json")));
```

- **Embedded bytes:** a theme is compiled into the extension, and includes are named assets of the same theme. No runtime path into a source checkout.
- **When:** registered during the extension's `init`. A disabled extension registers nothing.
- **Startup order:** the catalog is finalized after every extension initialized, then the configured theme is resolved, before the first window opens. So a theme from an extension can be the configured one, with no "missing theme" warning on the way.

### Live reload of `<config>/themes/`

- **The folder is watched,** at the settings' cadence (one second), with the reading and parsing off the UI thread. A file is read again only when its length, its modification time, or the place a link leads to has changed, when its last read failed, or while its modification time is less than two seconds old; each read logs `theme file read {file}` at `trace`. So a file replaced by another one of the same length and the same old time is not noticed until it changes again or the application starts again.
- **A file is edited or added:** its themes are replaced or added.
- **A file is broken:**
  - an edit that breaks it keeps the last good version of its themes;
  - a new broken file adds nothing.

  Each logs one `WARN` per change.
- **A file is removed:** its themes go, and a theme it shadowed (same name, earlier in precedence) comes back.
- **An included file changes:** the themes that include it reload too.
- **The active theme disappears:** One Dark or One Light, by the configured appearance, takes over. The setting on disk keeps its name, and when the theme reappears it is used again.
- **What is rebuilt:** the color snapshot (#41) is rebuilt once per change that affects the active theme. The theme list refreshes for any change.

### Bundled VS Code themes

- **Six themes are bundled:** Dark+, Light+, Dark Modern, Light Modern, Dark High Contrast, and Light High Contrast, from VS Code's `extensions/theme-defaults` at a pinned commit, about 60 KB in all.
- **Base files:** `dark_vs` and `light_vs` are included by them and are not offered as choices.
- **The licence:** MIT. The upstream text and the source commit sit beside the files (`crates/yard_ui/assets/themes/vscode/NOTICE`). Bundles add the notice to the app's resources: macOS `Contents/Resources`, the Linux app folder, and the Windows install folder.
- **One Dark and One Light stay the defaults.**

### The theme picker and the settings editor

- **The theme list:** each theme is shown with its appearance, and with "High Contrast" (localized) when it has high contrast.
- **The settings editor:** `theme.dark` and `theme.light` become choices from the live catalog.
  - A configured name that is missing stays shown and selected, marked missing, and is never reset.
  - The settings schema suggests the names; it does not refuse others, since a theme may come later.
  - An open theme dropdown closes when the catalog changes, as an open dropdown closes on a language change (#21), so it never offers a theme that is gone.
  - The schema file is rebuilt in memory and written off the UI thread, only when its suggestions change. A write still pending when the app quits may be lost: the schema is rewritten at every startup, so the next launch repairs it, and it only feeds an editor's suggestions.

### Tests (part B)

- **`register_theme`:** both formats, includes, and a disabled extension.
- **Startup:** a theme from an extension as the configured theme.
- **The watcher,** with virtual time:
  - edit, add, break, and remove;
  - an include changing;
  - shadowed themes coming back;
  - the active theme disappearing and coming back;
  - no reload when nothing changed.
- **Bundles:** the six bundled names, and their notice in each bundle (the bundle tests).
- **The picker and editor choices,** with a missing name.
- **Logging.**

### The test extension, `examples/themes_tour`

In `cargo run -p yard dev` it is the **Registered themes** tab, opened from the Tours list or with **Tours: Open Registered themes**; it does nothing until the tab is first selected, and `THEMES_TOUR=<case>` opens the tab on that case at startup. With `THEMES_TOUR=on`, it registers one VS Code theme and one Zed theme from embedded files, both setting a `yard.colors` value for a color it registers, and shows that color's swatch. The lead switches themes in the settings editor, and edits a theme file in `config/themes/` while the app runs.

## Logging

- **Groups:** `theme-load{source, count}` (bundled, an extension, the folder; the count is known only when loading ends, so it is also in the group's `debug!` line, which the lifecycle trace shows), `theme-register{extension}`, `themes-watch`, `themes-reconcile{added, changed, removed}`, and `theme-apply` (as today) surround their work.
- **`WARN`:** a recoverable problem (a broken file, a cycle, an escaping include, an invalid value) is a `WARN`, once per file and error until that file changes or the error goes away, across reloads. A recoverable problem in a bundled theme is a `WARN` too.
- **Hard to read:** a theme of the user or of an extension whose `text` on its `background` has a contrast under 4.5:1 (WCAG AA) is loaded as it is, with a `WARN` that names the file, the theme, and the ratio. It is checked once the theme is complete (inherited and derived colors, a translucent text laid over the background), before customizations and the system's high contrast. It is repeated only when the ratio changes, or comes back after a repair. Bundled themes are checked by tests, not here.
- **`ERROR`:** only a broken bundled theme or an internal failure is an `ERROR`.
- **No color values in logs.**

## Stages

- **Production parts changed in place,** stamped after each part's review by the standing approval:
  - `yard_ui`: `theming`, `user_themes`, `theme_setting`, `theme_list`, `colors`, and a new part for the VS Code reader and the catalog;
  - `yard_shell/shell` (`register_theme`);
  - `yard_app/startup`;
  - `settings_editor/editor` (part B);
  - the bundle tooling (part B).
- **The test extension** is listed in `review.rs` while under review.

## Not in this slice

- **Syntax colors** from `tokenColors`/`semanticTokenColors`; YARD has no code editor.
- **Icon themes and product icon themes** (#43).
- **Detecting the system's high-contrast setting** (#34).
- **VS Code's newer bundled themes,** beyond the six; adding one later is a new pinned file and a line in the notice.
- **Downloading or installing themes** from a marketplace.
