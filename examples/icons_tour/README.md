# icons_tour

The test extension for [`icon-registry`](../../docs/src/development/icon-registry.md): icons an extension registers, and product icon themes.

Its card follows the tour card template (`docs/src/development/ui-design-rules.md`): a title naming the feature, section headings for its case groups, and each group's status line inside the group. Test-only fixtures sit in their own group.

In `cargo run -p yard dev` it is the **Product icons** tab: open it from the Tours list, or with **Tours: Open Product icons** in the command palette. It does nothing until its tab is first selected. `ICONS_TOUR=<case>` opens its tab on that case at startup.

With `ICONS_TOUR=on` it registers:
- two icons of its own, `icons_tour.beacon` and `icons_tour.orbit`;
- a product icon theme, "Tour Outline", that replaces `icons_tour.beacon`, `yard.close`, and `yard.plus`.

It then shows a panel with:
- four rows of icons, each in one color (default, muted, accent, success): beacon, orbit, the built-in plus, and the built-in close;
- an icon button (orbit) that hides and shows a tab;
- a tab with the beacon icon and a close button;
- a dropdown;
- a button with a plus at its start and the chosen icon at its end, which shows a toast.

Every icon in the tour is an original drawing made for it.

## Cases

### 1. Registered icons follow the theme

```sh
YARD_HOME=/tmp/yard-icons YARD_LIFECYCLE=info,yard_ui=debug,icons_tour=debug ICONS_TOUR=on cargo run -p yard dev
```

A fresh home keeps your own settings out of it; the settings file is `/tmp/yard-icons/config/settings.json`.

Look for:
- the beacon and orbit icons in each row, tinted with that row's color, beside the built-in plus and close;
- the same icons in the light and the dark theme when `theme.mode` changes in `settings.json`, recolored and unchanged in shape;
- `icon-register{extension=icons_tour, name=beacon}` and `{…name=orbit}` in the lifecycle trace, each with a `registered icon` line.

### 2. A product icon theme, switched while the app runs

With the app from case 1 still running, write in `settings.json`:

```json
{ "theme": { "product_icon_theme": "Tour Outline" } }
```

Look for:
- the beacon, the plus, and the close icons in the outline shapes, at the same size and in the same colors;
- the orbit icon unchanged, since the theme does not replace it;
- the outline close on the tab's close button, and the outline plus on the button;
- the toast's dismiss button showing the outline close (click "Show toast");
- `product-icon-theme-apply{theme=Tour Outline}` in the trace.

Set it back to `"Default"`: the original shapes return.

### 3. An unknown theme

Write `"product_icon_theme": "Nothing"`. The default icons are shown, and one `WARN` names `"Nothing"`.

### 4. The settings editor

Open the settings editor and find the theme section's product icon theme: it offers "Default" and "Tour Outline".
