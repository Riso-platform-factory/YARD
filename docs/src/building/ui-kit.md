# UI Kit

`yard_ui` is YARD's base component library and theme boundary. It wraps Zed's `ui` and `theme` crates behind YARD's own types so no other crate in the workspace depends on Zed's GPL crates (enforced by the `gpl_boundary` test).

Components in extensions and applications should draw using `yard_ui` components, `yard_ui::palette(cx)`, and `rem` units rather than hardcoding pixel font sizes or colors.

## Layout Helpers and Text

- **Layout helpers:** `h_flex()` and `v_flex()` return plain GPUI flex containers (a centered horizontal row and a vertical column).
- **Text:** `Label::new(text)` (`LabelSize`: `Large` `1rem`, `Default` `0.875rem`, `Small` `0.75rem`, `XSmall` `0.625rem`) and `Headline::new(text)` (`HeadlineSize`: `XSmall` `0.88rem`, `Small` `1rem`, `Medium` `1.125rem` default, `Large` `1.27rem`, `XLarge` `1.43rem`). A label that does not fit on one line is cut with an ellipsis: `.truncate()` at its end, `.truncate_start()` at its start (a path, whose end tells it apart: `…/src/main.rs`), or `.truncate_middle()` in its middle (a file name, keeping its start and its extension: `report-fi…l.pdf`). The last one set wins. The full text stays the label's accessible name, and the cut is made by grapheme, never inside a character.
- **Colors:** `TextColor` maps semantic roles to the active theme (`Default`, `Muted`, `Accent`, `Disabled`, `Placeholder`, `Error`, `Warning`, `Success`, `Info`).
- **Code font:** `yard_ui`'s `ThemeSettingsProvider` gives Zed's components the code font of the settings as `buffer_font`, and 15/16 of the UI font size as `buffer_font_size` (see [Code Font and Fallback Fonts](../themes.md#code-font-and-fallback-fonts)).

## Component Guides

| Page | Covers |
|---|---|
| [Buttons, Icons, and Dividers](./ui-kit/buttons-and-icons.md) | `Button`, `IconButton`, `ElevationIndex`, `Icon`, `IconName`, `Assets`, `Divider` |
| [Inputs, Lists, and Scrolling](./ui-kit/inputs-and-lists.md) | `TextInput`, `List`, `ListItem`, `Picker`, `ScrollArea`, `ScrollList` |
| [Overlays, Key Hints, and Tooltips](./ui-kit/overlays-and-hints.md) | `Modal`, `ModalSurface`, `KeyHint`, `key_hint_text`, `Tooltip`, `Toast` |

## Shell and Window Primitives

`yard_ui` also provides the low-level widgets used by `yard_shell`:

- **Tabs:** `Tab`, `TabBar`, `tab_bar_height(cx)` — supports icons, hover close buttons (`on_close`), middle-click close, a dot for unsaved work (`edited`), drag-and-drop, horizontal scrolling (`track_scroll`), and trailing end children (`end_child`).
- **Splits:** `axis`, `Axis`, `AxisChild`, `AxisSize` (`Flex`, `Fixed`), `Resized` (`Dragged`, `Reset`) — handles flexible/fixed sizing, per-child minimums, double-click reset, and snap-hide/snap-open.
- **Window chrome:** `TitleBar`, `titlebar_options`, `StatusBar`, `WindowButtons`, `WindowsWindowButtons`, `WindowControlAction`, `default_button_layout`, `parse_button_layout`, `client_decorations`, `window_background`.

## Theme Helpers

- `yard_ui::palette(cx) -> Palette`: exposes `background`, `text`, `border`, and `drop_target` colors from the active theme.
- `yard_ui::ui_font(cx)` and `yard_ui::ui_font_size(cx)`: current UI font and size, with the system's text scale and the interface size in it.
- `yard_ui::code_font(cx)`: current code font. `yard_ui::missing_ui_font(cx)` and `yard_ui::missing_code_font(cx)` give a configured family that is not installed, and `yard_ui::MissingFontChanged` says when either answer changes.
- `yard_ui::interface_scale(cx)` and `yard_ui::change_interface_scale(cx, InterfaceScale::Increase | Decrease | Reset)`: the [interface size](../themes.md#interface-size) in percent, for an application that offers its own control for it.
- `yard_ui::active_theme(cx) -> String`: name of the currently active theme.
- `yard_ui::theme_list(cx) -> Vec<ThemeEntry>`: all registered themes (`ThemeAppearance::Dark` first, then `Light`, sorted alphabetically).
- `yard_ui::load_user_themes(cx, dir) -> usize`: loads custom theme files from `dir` (normally `Paths::themes_dir()`) and returns the number of registered themes. See [Themes](../themes.md#bundled-and-user-themes) for file format and collision rules.
- `yard_ui::choose_theme(cx, name)`: writes the chosen theme into `settings.json` and updates `mode` when needed. If `name` is not registered, it logs an `ERROR` and writes nothing.
- `yard_ui::preview_theme(cx, name) -> ThemePreview`: shows a theme without writing it, for as long as the returned value is held. Dropping it brings the configured theme back; when a newer preview has replaced it, dropping it changes nothing.
- `yard_ui::toggle_theme_mode(cx)`: switches between light and dark, as the command `yard::ToggleThemeMode` does.

## Component Gallery (`examples/ui_gallery`)

`examples/ui_gallery` is a test extension that displays every base component and its variants across 11 tabs (`text`, `icon`, `button`, `divider`, `modal`, `list`, `text-input`, `scroll`, `key-hint`, `tooltip`, and `window-controls`).

When `ui_gallery` is enabled in `app/yard/src/dev/review.rs`, run it with:

```sh
YARD_HOME=/tmp/yard-gallery UI_GALLERY=all cargo run dev
```

Without `UI_GALLERY` set, the extension places nothing.
