# themes_tour

A test extension for `vscode-themes`. When `app/yard/src/dev/review.rs` lists it as `("themes_tour", themes_tour::init)`, `cargo run -p yard dev` loads it into the running app.

Its card follows the tour card template (`docs/src/development/ui-design-rules.md`): a title naming the feature, section headings for its case groups, and each group's status line inside the group. Test-only fixtures sit in their own group.

In `cargo run -p yard dev` it is the **Registered themes** tab: open it from the Tours list, or with **Tours: Open Registered themes** in the command palette. It does nothing until its tab is first selected. `THEMES_TOUR=<case>` opens its tab on that case at startup. With `THEMES_TOUR=on`, it:

- registers the color `themes_tour.swatch` (light `#888888`, dark `#444444`);
- registers two themes from embedded files with `Extension::register_theme`: "Themes Tour VS Code" (a VS Code theme including a base file) and "Themes Tour Zed" (a Zed theme family). Each sets `themes_tour.swatch` through `yard.colors`;
- shows the swatch with its id, and a group of ordinary controls (a radio group, a checkbox, a filled button, a progress bar) with the name of the theme in use.

Use a fresh home: `YARD_HOME=/tmp/yard-themes`. `YARD_LIFECYCLE=info,yard_ui=debug` shows `theme-register{extension=themes_tour}`, the bundled loads, `themes-watch`, and `themes-reconcile{added, changed, removed}`. Edit `config/settings.json` and `config/themes/` while the app runs; changes apply within a second or two.

| Settings or action | What to look for |
|---|---|
| `{"theme": {"mode": "dark", "dark": "Dark Modern"}}` at startup | VS Code's Dark Modern, with no "missing theme" warning; the swatch is `#444444`. |
| **Controls**, in Dark Modern and then in Light Modern: rest on **Next level**, press it, choose a level, clear **Show percentage** | The button's text is easy to read at rest, under the pointer and pressed; the radio dot, the check mark and the progress stand out from what they are drawn on. No control is filled with the theme's blue button color. |
| `"dark": "Themes Tour VS Code"` | The extension's theme; the swatch takes the theme's `yard.colors` value. |
| Settings › Theme, the Dark dropdown | The bundled dark themes (Dark+, Dark Modern, Dark High Contrast with "(High Contrast)"), One Dark, and "Themes Tour VS Code". |
| The Light dropdown | Light+, Light Modern, Light High Contrast with "(High Contrast)", One Light, and "Themes Tour Zed". |
| `{"theme": {"mode": "light", "light": "Themes Tour Zed"}}` | The extension's Zed theme; the swatch takes that theme's `yard.colors` value. |
| Add `config/themes/mine.json` (a VS Code theme named "Mine", with `editor.background` and a `yard.colors` value) and set `"dark": "Mine"` | The theme applies: `themes-reconcile{added=1, …}`. |
| Edit its `editor.background` | The background changes live: `themes-reconcile{changed=1, …}`. |
| Delete the file | One Dark takes over, with one `WARN` that "Mine" is not registered; `settings.json` still says "Mine". |
| Put the file back | "Mine" applies again. |
