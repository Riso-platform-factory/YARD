# Buttons, Icons, and Dividers

## Buttons

`yard_ui` provides labelled `Button::new(id, label)` and compact `IconButton::new(id, icon)` controls.

Both share the same style, size, surface layer, state, and interaction builders:

- **Style (`.style(ButtonStyle)`):** `Filled`, `Tinted(TintColor)`, `Outlined`, `Subtle` (default), or `Transparent`. `TintColor` defaults to `Accent` and also offers `Error`, `Warning`, and `Success`.
- **Size (`.size(ButtonSize)`):** `Large` (`2rem`), `Medium` (`1.75rem`), `Default` (`1.375rem`), `Compact` (`1.125rem`), or `None` (`1rem`).
- **Elevation layer (`.layer(ElevationIndex)`):** `Background`, `Surface`, `ElevatedSurface`, or `ModalSurface` to match the surface behind the button.
- **States:** `.disabled(bool)`, `.toggle_state(bool)`, and `.selected_style(ButtonStyle)`.
- **Interaction:** `.on_click(|window, cx| ...)` and `.tooltip(...)` (tooltips also display when a button is disabled). `.on_click_event(|event: &ClickEvent, window, cx| ...)` takes the place of `.on_click` when the callback needs the click: its modifier keys and click count. A keyboard or accessibility activation gives default modifiers. The last of the two that is set is the one called.

`Button` adds `.start_icon(icon)` and `.end_icon(icon)`, each taking a built-in `IconName` or a registered `IconId`. `.key_hint(action)` shows the keys bound to a GPUI `Action` after the label, as a plain-text `KeyHint` in the button's text color (dimmed when disabled), and gives them to assistive technology as the button's keyboard shortcut; when the action has no binding, nothing is shown and no space is taken. It also has `.truncate(bool)` for a label that can be long (a name from data: it is cut at its end with an ellipsis, and the button shrinks in a bounded container; a fixed label is never truncated), `.full_width(bool)` to fill a bounded column, and `.loading(bool)` for a button that waits for a result: it keeps its width, focus, and tab stop, shows a spinner in place of its start icon (or of its label when it has none), and takes no clicks. Say what it waits for in the label ("Saving…"); busy is not announced as a state. `IconButton` adds `.icon_size(IconSize)`, `.icon_color(TextColor)`, and `.shape(IconButtonShape)` (`Wide` by default, or `Square`).

Clicking a `Button` or `IconButton` wraps its callback in `tracing::debug_span!("button-click", id = %id)`.

## Icons

`Icon::new(icon)` draws an icon using `.size(IconSize)` (default `IconSize::Medium`, `1rem`) and `.color(TextColor)` (default `TextColor::Default`). The icon is one of the 12 built-in ones (`IconName`) or one an extension registered (`IconId`); every place that takes an icon takes either.

- **Ids:** every icon has an `IconId`. Built-in icons are `yard.<name>` in snake case (`yard.close`, `yard.chevron_down`); registered ones are `<extension>.<name>`. `yard_ui::icon_id(cx, "<id>")` finds an icon by its id, and `IconId::as_str` gives it back.
- **One color:** an icon is drawn in one color, its `TextColor` resolved from the theme. The colors inside the SVG are ignored; only its shape counts.

- **`IconName` variants:** `Check`, `ChevronDown`, `ChevronRight`, `Close`, `GenericClose`, `GenericMaximize`, `GenericMinimize`, `GenericRestore`, `Info`, `Plus`, `Warning`, `XCircle`.
- **Enumeration and paths:** `IconName::ALL` lists all 12 variants; `IconName::path(self) -> &'static str` returns the bundled asset path (for example `"icons/check.svg"`).
- **`IconSize` values:** `Indicator` (`0.625rem`), `XSmall` (`0.75rem`), `Small` (`0.875rem`), `Medium` (`1rem`, default), `XLarge` (`3rem`).
- **Assets:** Pass `yard_ui::Assets` to GPUI's `Application::with_assets` at startup so bundled icons resolve.

## Your Own Icons

An extension registers its icons in `init`, from SVG files compiled into it:

```rust
pub fn init(cx: &mut App, ext: &Extension) {
    let Ok(files) = ext.register_icon(cx, "files", include_bytes!("../icons/files.svg")) else {
        return;
    };
    // keep `files` and draw it later
    // Icon::new(files.clone()).color(TextColor::Muted)
    // IconButton::new("open-files", files)
}
```

- **When:** only during `init`. A later call is refused.
- **Its id** is `<extension>.<name>`, where `<name>` follows `[a-z][a-z0-9_-]*`. An extension registers only in its own namespace.
- **Refused, with a `WARN` and an `Err(IconError)`:** a bad name; an empty file or one over 16 KiB; a file that does not parse; a file with an `<image>` or `<feImage>` element, or an `href` that points outside the file (only `#…` references are allowed); an id already registered (the first one stays).
- **Drawing the SVG:** self-contained vector shapes in one color, on a 16 × 16 `viewBox`, with no scripts, images, or text.
- **Licences:** draw your own icons or use ones whose licence you can meet. Zed's icons are GPL-3.0-or-later and may not be copied outside `yard_ui`.

## Product Icon Themes

A product icon theme replaces icons by id, built-in or registered. An icon a theme does not replace keeps its default shape.

```rust
ext.register_product_icon_theme(cx, ProductIconTheme::new("Outline")
    .icon("yard.close", include_bytes!("../icons/outline/close.svg"))
    .icon("my_extension.files", include_bytes!("../icons/outline/files.svg")));
```

The user picks one in `settings.json`, or in the settings editor's Theme section:

```json
{ "theme": { "product_icon_theme": "Outline" } }
```

- **`"Default"`** (the default) replaces nothing, and no theme can take that name. A second theme with a name already used is refused.
- **Each icon** is checked like a registered one. An invalid icon, or an id no icon has once every extension has initialized, is dropped with a `WARN`, and that id keeps its default.
- **An unknown name** shows the default icons, with a `WARN`.
- **A change applies at once** in every window; icons keep their size and color.
- **Where it applies:** every icon `yard_ui` draws, including the tab close button, the dropdown's chevron, the modal's and the toast's buttons, and the window buttons YARD draws itself. The checkmark in a dropdown's open list and the system's own window buttons keep their shapes.

## Dividers

`Divider` draws a thin hairline separator between sections:

- **Solid:** `Divider::horizontal()`, `Divider::vertical()`
- **Dashed:** `Divider::horizontal_dashed()`, `Divider::vertical_dashed()`
- **Modifiers:** `.inset()` pads the ends along the divider's axis; `.color(DividerColor)` picks `Border`, `BorderFaded`, or `BorderVariant` (default).

## Reference

### Defaults

| Type | Default |
|---|---|
| `ButtonStyle` | `Subtle` |
| `TintColor` | `Accent` |
| `ButtonSize` | `Default` (`1.375rem`) |
| `IconButtonShape` | `Wide` |
| `IconSize` | `Medium` (`1rem`) |
| `DividerColor` | `BorderVariant` |

### Lifecycle Trace Groups

| Group | Level | Fields | Emitted when |
|---|---|---|---|
| `button-click` | `DEBUG` | `id` | A `Button` or `IconButton` click handler runs |
| `tab-click` | `DEBUG` | `id` | A `Tab`'s click handler runs, from the mouse or the accessibility `Click`; what the handler logs, such as the shell's `tab selected`, is inside it |
| `icon-register` | `INFO` | `extension`, `name` | An extension registers an icon |
| `product-icon-theme-register` | `INFO` | `extension`, `theme`, `count` | An extension registers a product icon theme |
| `product-icon-themes-finish` | `INFO` | — | Every theme's ids are checked, after every extension's `init` |
| `product-icon-theme-apply` | `INFO` | `theme` | The `theme.product_icon_theme` setting changes |

Each icon drawn logs one `TRACE` line with its id, size, and color.
