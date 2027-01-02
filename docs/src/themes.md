# Themes

<p><img src="images/tours/theme_tour.gif" alt="Switch from the light theme to the dark theme and compare the text and palette samples." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Theme</b>: Switch from the light theme to the dark theme and compare the text and palette samples.</sub></p>

YARD's theme engine controls colors, the fonts, and spacing density across every window. All appearance options live in the `"theme"` section of [`settings.json`](./settings.md) and update live as soon as the file changes.

## Theme Configuration

```json
{
  "theme": {
    "mode": "system",
    "dark": "One Dark",
    "light": "One Light",
    "ui_font_family": "IBM Plex Sans",
    "code_font_family": "Lilex",
    "font_fallbacks": [],
    "ui_font_size": 16,
    "ui_density": "default"
  }
}
```

| Key | Values | Default |
|---|---|---|
| `mode` | `"system"`, `"dark"`, `"light"` | `"system"` |
| `dark` | Name of a registered theme used in dark mode | `"One Dark"` |
| `light` | Name of a registered theme used in light mode | `"One Light"` |
| `ui_font_family` | Installed or bundled font family name, or `".SystemUIFont"` for the system's own | `"IBM Plex Sans"` |
| `code_font_family` | Installed or bundled font family name for code, or `".SystemUIFont"` | `"Lilex"` |
| `font_fallbacks` | List of font family names, tried in this order for characters that the UI font or the code font does not have | `[]` |
| `ui_font_size` | Number in pixels, clamped to `6.0..=100.0` | `16` |
| `ui_density` | `"compact"`, `"default"`, `"comfortable"` | `"default"` |
| `product_icon_theme` | `"Default"`, or the name of a product icon theme an extension registered (see [Buttons, Icons, and Dividers](./building/ui-kit/buttons-and-icons.md#product-icon-themes)) | `"Default"` |

## System Appearance and Choosing a Theme

- When `mode` is `"system"`, YARD selects the theme named by `dark` or `light` to match the operating system's appearance. It reads the appearance when a window opens and switches whenever the OS appearance changes, also when it changed while no window was open.
- When `mode` is `"dark"` or `"light"`, YARD always uses the corresponding theme regardless of OS appearance.
- If a configured theme name is not registered, YARD logs a `WARN` and keeps the currently active theme.
- When a UI picker chooses a theme via `yard_ui::choose_theme`:
  - It writes the chosen theme name to `dark` (for a dark theme) or `light` (for a light theme) in `settings.json`.
  - If `mode` is `"system"` and the chosen theme matches the current OS appearance, `mode` stays `"system"`; otherwise `mode` switches to `"dark"` or `"light"` so the choice takes effect immediately.
  - The theme shows at once, before the file is written. If the write fails, the configured theme comes back.
  - Both fields are written in one change of the file, so a refused write leaves neither.
- On the Settings page, the list of themes for the appearance in use previews each theme as the highlight moves over it. Closing the list without a choice brings the configured theme back, and nothing is written. The list for the other appearance does not preview.
- **Switch Between Light and Dark Theme** (`yard::ToggleThemeMode`, in the command palette, with no default key) writes `mode` as `"light"` or `"dark"`. From `"system"` it goes to the opposite of what shows now.

## Interface Size

**View > Increase Interface Size**, **Decrease Interface Size** and **Reset Interface Size** (`cmd-=`, `cmd--` and `cmd-0`; `ctrl` on Linux and Windows) scale the whole interface of every window, in steps of 10 from 50% to 300%. The size is a multiplier of `ui_font_size`, so text and every size in `rem` follow.

It is for a moment, such as showing the screen to others: it is not saved, and the next start is at 100%. For a lasting size set `ui_font_size`. Zooming one node to fill the body is another action, `yard::ToggleZoom` ([Zoom](./layout.md)).

## Bundled and User Themes

YARD bundles Zed's **One Dark** and **One Light** themes and VS Code's default themes. An application's extensions can ship more.

To add your own, put theme files directly inside `<config>/themes/` (see [Product Config](./building/product-config.md#application-directories)). A file is a Zed theme family (a JSON object with `name`, `author`, and a `themes` array, where each entry has `name`, `appearance` (`"light"` or `"dark"`), and `style`) or a VS Code color theme (`.json` or `.jsonc`).

- Only files directly inside `<config>/themes/` are scanned. A missing `themes/` directory is normal.
- Themes load when the application starts, and the folder is watched while it runs: add, change, or remove a file and the theme list and the active theme follow, without a restart.
- For the same name, a file in your folder wins over an extension's theme, which wins over a built-in one. When two of your files define the same name, the later file in sorted order wins.
- An unreadable or invalid file logs a `WARN` and is skipped without affecting the others.
- A theme whose text is hard to read on its background (a contrast under 4.5:1) works as it is, and logs a `WARN` with its name and the ratio.
- A theme need not name every color: see [Colors and Themes](./building/colors-and-themes.md#shipping-a-theme).

## UI Font

YARD bundles **IBM Plex Sans** (Regular, Italic, SemiBold, and SemiBoldItalic) as the default UI font at `16px`.

- Changing `ui_font_family` switches all UI text to the requested font family at once. YARD then looks for the family in the background; when it is not installed, the text goes to `"IBM Plex Sans"`, a `WARN` is logged, and the Settings page says so at the field. The setting stays as written. `yard_ui::missing_ui_font(cx)` gives the name to code.
- Changing `ui_font_size` scales both text and every layout size defined in `rem` units (including title bar height, component minimums, and preferred sizes). Values outside `6.0..=100.0` are clamped with a `WARN`.

## Code Font and Fallback Fonts

YARD bundles **Lilex** (Regular, Italic, Bold, and BoldItalic) as the default code font. Code spans, code blocks, and everything drawn in `yard_ui::code_font(cx)` use it.

- `code_font_family` works as `ui_font_family` does: it applies at once, it is looked for in the background, and a family that is not installed gives `"Lilex"`, a `WARN`, and a message at the field on the Settings page. `yard_ui::missing_code_font(cx)` gives the name to code.
- `font_fallbacks` is one list for both fonts. Its families draw the characters that the font itself does not have, for example Chinese or emoji, before the system picks a font. A name that is not installed is skipped.
- Code inside a text has the size of that text. The code font size of the theme, which Zed's components read, is 15/16 of the UI font size.

## UI Density

`ui_density` adjusts spacing across UI kit components (such as status bar padding, tab bars, buttons, and lists):

- `"compact"`: tighter spacing.
- `"default"`: standard Zed spacing.
- `"comfortable"`: looser spacing.

## Reference

### Lifecycle Trace Groups

| Group | Fields | When |
|---|---|---|
| `theme-load` | `source`, `path`, `count` | Loading user theme files from `<config>/themes/` |
| `themes-watch` | `path` | Watching the themes folder |
| `themes-reconcile` | `added`, `changed`, `removed` | Applying a changed themes folder |
| `theme-apply` | `mode`, `theme` | Applying the active theme on startup or change |
| `appearance-change` | `appearance` | Responding to an operating system light/dark appearance change, or to a different appearance found when a window opens |
| `ui-font-apply` | `family`, `size`, `fallbacks` | Applying the UI font family, its size, and the number of fallback fonts |
| `code-font-apply` | `family` | Applying the code font family |
| `ui-font-check` | `family` | Looking for the configured UI font in the background: `installed` or `missing` |
| `code-font-check` | `family` | Looking for the configured code font in the background: `installed` or `missing` |
| `density-apply` | `density` | Applying UI density |
| `theme-choose` | `name` | Selecting a theme via `yard_ui::choose_theme` |
| `interface-scale` | `percent` | Changing the interface size |
