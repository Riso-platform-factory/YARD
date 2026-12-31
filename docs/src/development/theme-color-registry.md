# theme-color-registry: colors extensions own, and colors users change

<p><img src="../images/tours/colors_tour.gif" alt="Switch to the dark theme and watch the registered accent and badge swatches change." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Colors</b>: Switch to the dark theme and watch the registered accent and badge swatches change.</sub></p>

YARD's colors come from the active Zed theme. An extension cannot define a color of its own, with defaults for light and dark, that themes and users can change. A user cannot change one color without writing a whole theme. This slice adds both, as VS Code's color registry and `workbench.colorCustomizations` do. It is the first row of the window's regions (#41–#44, #53, #54), whose bars and views will register their colors here.

## Design

- **VS Code's model:**
  - extensions declare color ids with a default per theme type (`contributes.colors`: light, dark, high-contrast dark, high-contrast light), and a default may name another color;
  - users override single colors, globally or for one theme (`workbench.colorCustomizations`, with `"[Theme Name]"` scopes).
- **Zed's way of applying overrides:** Zed clones the base theme, applies `theme_overrides` globally and then for the exact theme name, and refreshes the windows. YARD does the same with Zed's `ThemeColors`, so every existing `yard_ui` component follows a changed built-in color.
- **The GPL boundary:** everything that touches Zed's `theme` crate stays in `yard_ui`. The public API uses YARD's own types and `gpui::Hsla` (Apache-2.0).
- **The sources** are in the proposal and the research (`~/riso-codex/out/theme-color-registry-research.txt`).

## What an extension writes

```rust
// in init
ext.register_colors(cx, &[
    ColorDefinition::new("badge", "The background of a badge")
        .light(rgb(0xdbeafe))
        .dark(Color::Token("element_background"))   // a built-in color
        .high_contrast_dark(rgb(0xffffff)),          // optional
]);

// when drawing
let badge = yard_ui::color("my_extension.badge", cx).unwrap_or(fallback);
```

- **Ids:** an extension's colors are `<extension>.<name>`. `<name>` follows `[a-z][a-z0-9_-]*`.
- **Ownership:** the shell claims each extension's namespace once, when it creates the extension's handle, before any extension's `init` runs, disabled extensions included; `yard.*` is reserved for the platform. Claiming returns an owner key that `yard_ui` gives out only once per name and that cannot be copied, and registering colors needs that key. Claims close when startup has reserved every configured and internal name, before any extension code runs: a later claim is refused. No public function registers colors by a name alone, so one extension cannot define, replace, or invalidate another's colors.
- **Defaults:**
  - **Light and dark** are required.
  - **High contrast:** high-contrast dark and high-contrast light are optional, and fall back to dark and light.
  - **What a default can be:** a color, or a reference to another color, either a built-in key (below) or a registered id. References may point forward: they resolve once every extension has initialized.
- **Bad registrations:** a duplicate id, a bad name, a reference to nothing, or a cycle (per appearance, including a color referring to itself) logs a `WARN` and makes that color resolve to nothing. It never panics.
- **No color math** (lighten, darken, transparent) in this slice.

## What a user writes

```json
{
  "theme": {
    "color_customizations": {
      "background": "#1e1e2e",
      "my_extension.badge": "#abcdef",
      "[One Dark]": { "border_focused": "#ff8800" }
    }
  }
}
```

- **Keys:**
  - **Built-in keys** are the field names of Zed's `ThemeColors` at the pinned revision, in snake_case, with two renamed for YARD, and twelve status colors, listed under "Built-in keys" below. A changed built-in color changes every component that uses it, including `Palette`.
  - **Registered ids** (`<extension>.<name>`).
  - **`"[Theme Name]"`** holds the same keys for that exact theme name.
- **Values:** `#rgb`, `#rrggbb`, or `#rrggbbaa`.
- **Leniency:** one bad entry is ignored with a `WARN` that names the key but not the value; the rest of the setting still applies. An unknown key is kept, since its extension may be disabled or come later, and logs a `WARN` once.
- **Live changes:** the overrides follow the settings file live. Editing them, or switching the theme and back, applies at once.
- **The settings editor** edits the color map as a list of key and value rows ([settings-page](./settings-page.md)); a per-theme `"[Theme Name]"` scope, which holds an object, shows "Edit in settings.json". The settings schema validates the values and suggests the built-in keys and registered ids with their descriptions.

### Built-in keys

The 144 field names of Zed's `ThemeColors` at the pinned revision (`crates/yard_ui/src/colors/builtin.rs` holds the list the code uses):

`border`, `border_variant`, `border_focused`, `border_selected`, `border_transparent`, `border_disabled`, `elevated_surface_background`, `surface_background`, `background`, `element_background`, `element_hover`, `element_active`, `element_selected`, `element_selection_background`, `element_disabled`, `drop_target_background`, `drop_target_border`, `ghost_element_background`, `ghost_element_hover`, `ghost_element_active`, `ghost_element_selected`, `ghost_element_disabled`, `text`, `text_muted`, `text_placeholder`, `text_disabled`, `text_accent`, `icon`, `icon_muted`, `icon_disabled`, `icon_placeholder`, `icon_accent`, `debugger_accent`, `status_bar_background`, `title_bar_background`, `title_bar_inactive_background`, `toolbar_background`, `tab_bar_background`, `tab_inactive_background`, `tab_active_background`, `search_match_background`, `search_active_match_background`, `panel_background`, `panel_focused_border`, `panel_indent_guide`, `panel_indent_guide_hover`, `panel_indent_guide_active`, `panel_overlay_background`, `panel_overlay_hover`, `pane_focused_border`, `pane_group_border`, `scrollbar_thumb_background`, `scrollbar_thumb_hover_background`, `scrollbar_thumb_active_background`, `scrollbar_thumb_border`, `scrollbar_track_background`, `scrollbar_track_border`, `minimap_thumb_background`, `minimap_thumb_hover_background`, `minimap_thumb_active_background`, `minimap_thumb_border`, `vim_normal_background`, `vim_insert_background`, `vim_replace_background`, `vim_visual_background`, `vim_visual_line_background`, `vim_visual_block_background`, `vim_yank_background`, `vim_helix_jump_label_foreground`, `vim_helix_normal_background`, `vim_helix_select_background`, `vim_normal_foreground`, `vim_insert_foreground`, `vim_replace_foreground`, `vim_visual_foreground`, `vim_visual_line_foreground`, `vim_visual_block_foreground`, `vim_helix_normal_foreground`, `vim_helix_select_foreground`, `content_foreground`, `content_background`, `editor_gutter_background`, `editor_subheader_background`, `editor_active_line_background`, `editor_highlighted_line_background`, `editor_debugger_active_line_background`, `editor_line_number`, `editor_active_line_number`, `editor_hover_line_number`, `editor_invisible`, `editor_wrap_guide`, `editor_active_wrap_guide`, `editor_indent_guide`, `editor_indent_guide_active`, `editor_document_highlight_read_background`, `editor_document_highlight_write_background`, `editor_document_highlight_bracket_background`, `editor_diff_hunk_added_background`, `editor_diff_hunk_added_hollow_background`, `editor_diff_hunk_added_hollow_border`, `editor_diff_hunk_deleted_background`, `editor_diff_hunk_deleted_hollow_background`, `editor_diff_hunk_deleted_hollow_border`, `terminal_background`, `terminal_foreground`, `terminal_bright_foreground`, `terminal_dim_foreground`, `terminal_ansi_background`, `terminal_ansi_black`, `terminal_ansi_bright_black`, `terminal_ansi_dim_black`, `terminal_ansi_red`, `terminal_ansi_bright_red`, `terminal_ansi_dim_red`, `terminal_ansi_green`, `terminal_ansi_bright_green`, `terminal_ansi_dim_green`, `terminal_ansi_yellow`, `terminal_ansi_bright_yellow`, `terminal_ansi_dim_yellow`, `terminal_ansi_blue`, `terminal_ansi_bright_blue`, `terminal_ansi_dim_blue`, `terminal_ansi_magenta`, `terminal_ansi_bright_magenta`, `terminal_ansi_dim_magenta`, `terminal_ansi_cyan`, `terminal_ansi_bright_cyan`, `terminal_ansi_dim_cyan`, `terminal_ansi_white`, `terminal_ansi_bright_white`, `terminal_ansi_dim_white`, `link_text_hover`, `version_control_added`, `version_control_deleted`, `version_control_modified`, `version_control_renamed`, `version_control_conflict`, `version_control_ignored`, `version_control_word_added`, `version_control_word_deleted`, `version_control_conflict_marker_ours`, `version_control_conflict_marker_theirs`, and `editor_code_lens_foreground`.

`content_background` and `content_foreground` are Zed's `editor_background` and `editor_foreground`: YARD has no editor, and these color the content surface, such as a Markdown code block. The old names still work as aliases in the settings, in `yard_ui::color`, and in a registered default's token. An old key logs one `WARN` per run that names the new key; when an old and a new key are both in one scope, the new one wins. The schema lists only the new names.

`editor_code_lens_foreground` is optional in Zed's theme; when a theme leaves it unset, YARD reads it as `text_muted`. If a later Zed revision renames a field, the old key becomes unknown and is warned about, so this list moves with the pinned revision.

Twelve more keys are the status colors, which Zed keeps apart from `ThemeColors`: `error`, `error_background`, `error_border`, and the same three for `warning`, `success`, and `info`. They are entries of the same table, so everything on this page holds for them: an override changes `TextColor::Error`, a callout, and a toast alike.

## Resolving a color

`yard_ui::color(id, cx) -> Option<Hsla>` returns, in order:

1. the user's override for the active theme;
2. the user's global override;
3. the active theme's own value for that id. Built-in keys have one; registered ids get one when #42 lets themes set them;
4. the registered default for the effective appearance.

References resolve through the same order, so an override of a built-in color also changes the registered colors that refer to it.

`yard_ui::accent_color(index, cx) -> Hsla` returns the active theme's accent at that index and starts again after the last one. Accents are a list, not keys: they cannot be customized one by one, and they tell things apart, never carry a meaning. Under forced colours every index is Hotlight.

- **Unknown or unresolved ids** return `None`.
- **The effective appearance** is light or dark from the theme, plus high contrast from an application-wide state, `yard_ui::set_high_contrast(cx, bool)`, off by default. #34 decides when to turn it on.
- **Resolution is cached:** one immutable snapshot per change of theme, appearance, contrast, overrides, or registry. A lookup is a map read, with no allocation and no group per frame.

### The existing bug this fixes

Applying the theme setting returns early when the theme's name has not changed, so overrides could never refresh. The comparison becomes the effective inputs (theme, appearance, contrast, overrides), and the theme is rebuilt from the pristine bundled or user theme, never from an already-overridden copy.

## Logging

- **`color-register{extension, count}`** surrounds a registration, with the accepted and refused counts.
- **`color-snapshot{theme}`** surrounds a rebuild, with `debug!` counts. Unresolved references and cycles log a `WARN` once per rebuild.
- **`color-resolve`** misses log at `trace!`, rate-limited.
- **No color value** from the settings appears in any log line.

## Tests

- **Units:**
  - defaults per appearance and the high-contrast fallback;
  - references, forward and missing;
  - cycles, including self-references;
  - id rules, and one extension unable to register another's id;
  - the resolution order.
- **Through `yard_test`:**
  - two extensions registering colors;
  - a preloaded override of a built-in color visible in `Palette` and in a rendered `yard_ui` component;
  - a registered color overridden globally and per theme;
  - a same-name edit of the settings file applying live;
  - switching theme and back;
  - removing an override;
  - one invalid entry not blocking the others;
  - the schema;
  - the setting shown as "Edit in settings.json".
- **Logging** in a file of its own, run 20 times.

### The test extension, `examples/colors_tour`

In `cargo run -p yard dev` it is the **Colors** tab, opened from the Tours list or with **Tours: Open Colors**; it does nothing until the tab is first selected, and `COLORS_TOUR=<case>` opens the tab on that case at startup. With `COLORS_TOUR=on`, it registers two colors and draws a swatch for each, plus one swatch of the built-in `border_focused`. The lead edits `color_customizations` in the running app and watches them change.

## Stages

- **Production parts changed in place:**
  - `yard_ui`: `theming`, `theme_setting`, `theme_description`, `user_themes`, and a new part `colors`;
  - `yard_settings/schema` (`describe_with_schema`, which publishes the runtime key descriptions);
  - `yard_shell/shell` (`Extension::register_colors`);
  - `yard_app/startup` (it claims every configured extension's namespace, disabled ones included, and the internal update handle's, then closes claims, before any extension's `init`);
- They are stamped again after the review, by the standing approval.

## Not in this slice

- **Themes setting registered ids,** VS Code theme files, and `Extension::register_theme` (#42).
- **Detecting the system's high-contrast mode**, and high-contrast themes (#34).
- **Color transforms** (lighten, darken, transparent).
- **`StatusColors` keys** (error, warning, …) as override keys.
- **Wildcard or multi-theme scopes** in overrides.
