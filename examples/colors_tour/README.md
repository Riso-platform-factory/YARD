# colors_tour

A test extension for `theme-color-registry`. When `app/yard/src/dev/review.rs` lists it as `("colors_tour", colors_tour::init)`, `cargo run -p yard dev` loads it into the running app.

Its card follows the tour card template (`docs/src/development/ui-design-rules.md`): a title naming the feature, section headings for its case groups, and each group's status line inside the group. Test-only fixtures sit in their own group.

In `cargo run -p yard dev` it is the **Colors** tab: open it from the Tours list, or with **Tours: Open Colors** in the command palette. It does nothing until its tab is first selected. `COLORS_TOUR=<case>` opens its tab on that case at startup. With `COLORS_TOUR=on`, it registers two colors and shows a swatch for each, plus one for the built-in `border_focused`. A second group shows the twelve status colors and the first six accents of the theme:

- `colors_tour.accent`:
  - light `#2563eb`;
  - dark a reference to `border_focused`;
  - high-contrast dark `#ffffff`.
- `colors_tour.badge`: light `#dbeafe`, dark `#1e3a8a`.

Use a fresh home: `YARD_HOME=/tmp/yard-colors`. `YARD_LIFECYCLE=info,yard_ui=debug` shows `color-register{extension=colors_tour, count=2}` and each `color-snapshot`. Edit `config/settings.json` while the app runs; every change applies within a second.

| Settings | What to look for |
|---|---|
| `{"theme": {"mode": "dark"}}` | `accent` has the same color as `border_focused`; `badge` is dark blue. |
| Add `"color_customizations": {"border_focused": "#f97316"}` | `border_focused` and `accent` both turn orange. |
| Add `"[One Dark]": {"colors_tour.badge": "#16a34a"}` inside `color_customizations` | `badge` turns green, under One Dark only. |
| Add `"background": "not-a-color"` and `"colors_tour.missing": "#000"` | Both entries are ignored, each with a `WARN` naming the key and never the value; the other overrides still apply. |
| Switch `mode` to `light` | `accent` is `#2563eb`, `badge` is `#dbeafe` (the One Dark override no longer applies), and `border_focused` stays orange (global). |
| Add `"error": "#d946ef"` and `"info_background": "#164e63"` | Only the swatches `error` and `info_background` change, in every theme. |
| Choose another theme in Settings | The status and accent swatches follow it, except the two customized ones. |
| Remove `color_customizations` | Every swatch is back to its default. |
