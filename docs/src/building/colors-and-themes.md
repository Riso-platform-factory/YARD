# Colors and Themes

## An Extension's Own Colors

When an extension needs a color the theme does not name (a badge, a chart series), it registers one with a value for each appearance; users can override it in their settings.

```rust
use gpui::{App, Hsla, rgb};
use yard_shell::Extension;
use yard_ui::{Color, ColorDefinition};

fn init(cx: &mut App, ext: &Extension) { // registered as "notes"
    ext.register_colors(cx, &[
        ColorDefinition::new("badge", "Notes badge fill")
            .light(rgb(0xdbeafe))
            .dark(Color::Token("element_background")),
    ]);
}

fn badge(cx: &App) -> Hsla {
    yard_ui::color("notes.badge", cx).unwrap_or_else(|| yard_ui::palette(cx).background)
}
```

- Names are `<extension>.<name>`, lower case. Light and dark are required; high-contrast light and dark are optional. A value is a color or a reference to another color (`Color::Token`).
- **Status colors** need no color of your own: `yard_ui::color("warning_background", cx)` and the other keys of `error`, `warning`, `success`, and `info` (each alone, with `_background`, and with `_border`) read the theme, and a registered color can refer to them.
- **To tell things apart** (the series of a chart, the levels of a tree), use `yard_ui::accent_color(index, cx)`: the theme's accents, starting again after the last. Never give an accent a meaning.
- **Order:** the user's override for the theme, the user's global override (`theme.color_customizations` in settings, hex), the theme's own value, then the registered default.
- A duplicate, a broken reference, or a cycle makes the color unavailable (`None`) with a `WARN`.

## Shipping a Theme

```rust
use gpui::App;
use yard_shell::Extension;
use yard_ui::ThemeAsset;

fn init(cx: &mut App, ext: &Extension) {
    ext.register_theme(cx, ThemeAsset::vscode("Notes Dark", include_bytes!("../themes/notes-dark.json")));
}
```

- A theme is a Zed theme family (`ThemeAsset::zed`) or a VS Code color theme (`ThemeAsset::vscode`, JSON or JSONC, with `.include(path, bytes)` for its includes). Register themes in `init`.
- Users can also drop theme files in their themes folder; they reload live. For the same name, a user file wins over an extension's theme, which wins over a built-in one.
- `yard_ui::theme_list(cx)` lists the themes, `choose_theme(cx, name)` selects one (and switches light or dark mode if needed), and `active_theme(cx)` names the one in use. Users pick themes in the theme picker and the settings editor.

- Controls are drawn in `element_background` under the normal `text` color, so give that key a neutral fill, not an accent. A VS Code theme sets it with `checkbox.background` or `input.background`; its `button.*` colors are not used.
- `background`, `surface_background`, `elevated_surface_background` and `panel_background` of a theme are always opaque: an alpha is dropped, not blended. Give the color you want to see.
- Text with no color of its own is drawn in the theme's `text` color; set a color only for a reason.
- A theme need not name every color. A missing one is derived from the theme's own colors where YARD draws it: `pane_group_border` from `border`, `panel_overlay_background` from `panel_background`, `panel_overlay_hover` from `panel_background` with `element_hover` over it (only when the theme names both; otherwise the default), and `element_selection_background` from the first player's selection. Any other missing color takes the light or dark default. The theme's `accents` array sets its accent colors; an invalid accent is skipped with a `WARN`, and a theme without `accents` keeps the default ones.

## Logging

`color-register{extension, count}`, `color-snapshot{theme}`, `theme-register{extension}`, `theme-load{source, count}`, `theme-apply{mode, theme}`, and `theme-choose{name}`; colors themselves are not logged. The contracts are [`theme-color-registry.md`](../development/theme-color-registry.md) and [`vscode-themes.md`](../development/vscode-themes.md); users read [Themes](../themes.md).
