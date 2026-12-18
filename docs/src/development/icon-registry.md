# icon-registry: icons extensions own, and product icon themes

<p><img src="../images/tours/icons_tour.gif" alt="Toggle the beacon tab with its registered icon button, then show a toast using registered product icons." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Product icons</b>: Toggle the beacon tab with its registered icon button, then show a toast using registered product icons.</sub></p>

YARD has twelve built-in icons (`yard_ui::IconName`), and an extension cannot add its own: it can draw raw SVG bytes with GPUI's `svg()`, but nothing names them, nothing tints them the way `yard_ui::Icon` does, and nothing lets a user swap them. The side bar (#54) needs one icon per view container, registered by the extension that owns it. This slice adds an icon registry beside `yard_ui`'s built-in icons, and product icon themes that replace icons by id, as VS Code's `productIconThemes` do.

## Design

- **GPUI already draws embedded bytes:** `svg().data(bytes)` parses an SVG, caches its rasterized mask by content and pixel size, and paints its alpha tinted with one color. So registered icons need no new asset source: the registry keeps each icon's `&'static` bytes, and `yard_ui::Icon` draws them through GPUI's embedded-bytes path. A composite `AssetSource` is not needed and is not added.
- **Icons are monochrome:** GPUI keeps only the alpha of an SVG and paints it with the icon's color (`TextColor`, resolved from the theme), so a registered icon follows the theme, hover, selected, and disabled states exactly as a built-in one does. The SVG's own colors are ignored. `currentColor` in the file is allowed and changes nothing.
- **The sources** are in the research (`~/riso-codex/out/icon-registry-research.txt`): GPUI's `svg.rs`, `window.rs` (`paint_svg`), `svg_renderer.rs`, Zed's `ui::Icon` and `IconTheme`, VS Code's `contributes.icons` and product icon themes.

## Icon ids

- **`yard_ui::IconId`:** an opaque value naming one icon. Every icon has one:
  - **A built-in icon:** `yard.<name>`, with the `IconName` in snake case (`yard.close`, `yard.chevron_down`). `IconName` converts into `IconId` (`From<IconName>`).
  - **A registered icon:** `<extension>.<name>`, where `<name>` follows `[a-z][a-z0-9_-]*`, as colors do (#41).
- **Built only by YARD:** an `IconId` comes from `IconName`, from a successful registration, or from looking up an id string (`yard_ui::icon_id(cx, "<extension>.<name>") -> Option<IconId>`, which finds only registered or built-in icons). So an `IconId` always names an icon that exists, and drawing one never has to guess.
- **Where ids are taken:** `Icon::new`, `IconButton::new`, and every `yard_ui` component that takes an icon accept `impl Into<IconId>`, so code passing an `IconName` keeps compiling.

## What an extension writes

```rust
// in init
let files = ext.register_icon(cx, "files", include_bytes!("../icons/files.svg"))?;

// when drawing
Icon::new(files).color(TextColor::Muted)
IconButton::new("open-files", files)
```

- **`Extension::register_icon(&self, cx, name, svg: &'static [u8]) -> Result<IconId, IconError>`**, during `init` only. The bytes are embedded (`include_bytes!`); no path, URL, or file is read.
- **Ownership:** registering uses the extension's namespace, claimed by the shell once before any extension's `init` runs, as colors are (#41). The shell holds the owner key; `yard_ui` gives no public function that registers by a name alone, so one extension cannot add or replace icons in another's namespace. `yard.*` is reserved.
- **Validation, before the icon is published:**
  - a valid name;
  - at most 16 KiB;
  - **nothing outside the file:** no `<image>` or `<feImage>` element, and no `href` or `xlink:href` other than a reference inside the file (`#…`). GPUI's parser (usvg) would otherwise read the files such an SVG names, both when it is validated and each time it is rasterized. This is checked by reading the XML (`roxmltree`, already in `Cargo.lock`, MIT or Apache-2.0) before the parser sees the bytes;
  - an SVG that GPUI's renderer parses.

  A refused icon logs a `WARN` with its id and the reason, and returns an error; nothing panics.
- **After `init`:** a registration after the extension's initialization has finished is refused with a `WARN`.
- **Who can reach this:** extensions are Rust code compiled into the application, and the functions the shell uses to open and close each extension's registration are public only so that `yard_app` can call them (`#[doc(hidden)]`). Claims close before any extension's `init` runs, so an extension cannot obtain another's owner key; opening registration a second time for the same extension does nothing and logs a `WARN`. Finishing the theme startup (`finish_theme_startup`) is for `yard_app` alone, after every extension's `init`; an extension calling it earlier would drop replacements for icons registered after it. This is the same boundary as colors (#41).
- **A duplicate id:** the first valid registration wins, and a second one is refused with a `WARN`. This differs from colors, where a duplicate makes the color resolve to nothing, because an extension already holds the `IconId` it was given and draws with it.
- **Guidance for authors** (in the building docs): self-contained vector shapes in one color, a 16 × 16 `viewBox`, no scripts, images, or text. Art copied from Zed's icons is GPL-3.0 and must not be used outside `yard_ui`'s boundary.

## Product icon themes

A product icon theme replaces icons by id: built-in ones (`yard.close`), registered ones (`my_extension.files`), or both. An icon a theme does not replace keeps its default.

```rust
// in init
ext.register_product_icon_theme(cx, ProductIconTheme::new("Outline")
    .icon("yard.close", include_bytes!("../icons/outline/close.svg"))
    .icon("my_extension.files", include_bytes!("../icons/outline/files.svg")));
```

```json
{ "theme": { "product_icon_theme": "Outline" } }
```

- **Registering:** during `init`, by an extension. Each icon is validated as above, including the rule against outside resources. An invalid icon, or an id no icon has once every extension has initialized, is dropped with one `WARN`, and that id keeps its default.
- **Names:** unique. A second theme with the same name is refused with a `WARN`; the first wins, in extension order. `"Default"` is reserved: it means no replacement.
- **The setting `theme.product_icon_theme`:** `"Default"` by default. An unknown name shows the default icons and logs one `WARN` each time the setting is applied. The settings editor (#25) offers the registered names.
- **A live change:** selecting another theme redraws every window at once. An icon keeps its size and color; only its shape changes.
- **Where a theme applies:** everywhere `yard_ui` draws an icon:
  - `Icon` and `IconButton`;
  - the tab close button;
  - the dropdown's chevron;
  - the modal's close button;
  - the toast's icon and its dismiss button;
  - the client-drawn window controls.

  Where a wrapped Zed component draws an icon internally, by Zed's own icon names, `yard_ui` draws that icon itself through `Icon`, so the theme reaches it. One is left: the checkmark in the dropdown's open list, drawn by Zed's context menu, keeps its default shape until the dropdown draws its own list.
- **The Windows-style window buttons** draw a text glyph from the system's icon font by default. A theme that replaces their ids makes them draw the SVG instead; a glyph is text, not an icon, and writes no icon trace line.
- **Native chrome is out:** the macOS traffic lights and the Windows and Linux native frames are drawn by the system, not by YARD.

## Logging

- **`icon-register{extension, name}`** surrounds each registration, with a `debug!` line for an accepted icon and a `WARN` with the reason for a refused one.
- **`product-icon-theme-register{extension, theme, count}`** surrounds registering a product icon theme, with `debug!` for its icons that passed validation and those dropped.
- **`product-icon-themes-finish`** surrounds checking every theme's ids once every extension has initialized, with `debug!` per theme for how many ids it keeps and a `WARN` (in the diagnostic log, naming the theme) per id no icon has. Finishing the theme startup a second time does nothing and logs a `WARN`.
- **`product-icon-theme-apply{theme}`** surrounds applying a change of the setting, with `debug!` for how many ids it replaces. At startup, `"Default"` replaces nothing and opens no group; a later change to `"Default"`, from any other value, opens one.
- **Drawing** logs one `trace!` line per icon drawn, with its id, size, and color, as built-in icons did before. It opens no group, and the line is not attached to whatever group is open while a frame is drawn.

## Tests

Written first, by a worker who does not write the code.

- **Ids:** every `IconName` has its `yard.<name>` id; `icon_id` finds built-in and registered ids and returns `None` for anything else; `IconName` passes wherever an `IconId` is taken.
- **Registering:**
  - accepted with a valid SVG;
  - refused: a bad name, an empty or oversized file, a file that does not parse, a file with an `<image>`, a `<feImage>`, or an outside `href`, a duplicate (the first still drawn), a registration after `init`, the `yard` namespace;
  - opening an extension's registration a second time, and finishing the theme startup a second time, change nothing;
  - one extension cannot register in another's namespace, including through the public API of `yard_ui`;
  - a disabled extension registers nothing;
  - logging.
- **Drawing:** a registered icon draws its own shape, at the size asked, tinted with the color asked; a theme change changes its tint. Checked by a record of draws kept only in test builds (`yard_ui`'s `test-support`), not by pixels on a screen; the lead's run of the test extension shows the pixels.
- **Product icon themes:**
  - replacing a built-in id and a registered id;
  - an id it does not replace keeps its default;
  - an invalid icon or an unknown id dropped, its default kept;
  - a duplicate name refused; `"Default"` reserved;
  - an unknown setting name showing the defaults with one `WARN`;
  - a live switch and back, at the same size and color;
  - every consumer listed above drawing the replacement; the Windows-style window buttons with only some ids replaced, the rest keeping their glyphs;
  - logging.
- **Logging tests** in files of their own, run 20 times: drawing logs at `trace` only, with no group and nothing at `debug` or above, also while another group is open; the finish group; a live change to `"Default"`.
- **Test icons** are original art written for the tests, not copied from Zed or VS Code.

### The test extension, `examples/icons_tour`

In `cargo run -p yard dev` it is the **Product icons** tab, opened from the Tours list or with **Tours: Open Product icons**; it does nothing until the tab is first selected, and `ICONS_TOUR=<case>` opens the tab on that case at startup. With `on`, it registers two icons and a product icon theme "Tour Outline" that replaces `yard.close`, `yard.plus`, and one of its own. It shows its icons beside built-in ones in several colors, an icon button, a tab, a dropdown, and a toast. The lead switches `theme.product_icon_theme` while the app runs.

## Stages

- **Production parts changed in place,** stamped after the review by the standing approval:
  - `yard_ui`: `icon`, `button`, `tabs`, `dropdown`, `modal`, `toast_layer`, `window_controls`, `theme_setting`, and a new part for the registry if it is split from `icon`;
  - `yard_shell/shell` for `Extension::register_icon` and `register_product_icon_theme`;
  - `yard_app/startup` if needed.
- **The test extension** is listed in `review.rs` while under review.
- **The GPL boundary:** the registry lives in `yard_ui`; no code outside it names Zed's `icons` or `ui` crates.

## Not in this slice

- **File icon themes** (icons for files and folders by name), until YARD shows files.
- **Product icon themes from a folder** on disk, a theme picker, and watching theme files.
- **Icon fonts, colored or animated icons.**
- **A per-icon opt-out** from product icon themes.
