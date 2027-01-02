# settings-groups: Settings arranged as Orca arranges its own

Stability row S44. The user asked that the Settings editor be arranged as Orca arranges its settings. Screenshots of Orca's Settings (General, Appearance) are kept by the lead. Settings opens as a tab (row S43, [page-tabs](./page-tabs.md)).

## What Orca does

- **A side bar on the left.** At the top, a search field. Below it, the pages, in groups under small muted headings: Preferences (General, Appearance, Chat UI, Input & Editing, Notifications, Shortcuts…), then AI Capabilities, Set Up, Workflows, Remote Hosts, Privacy & Security, Advanced, Experimental, Projects. Each page has an icon and a title. The selected page is highlighted.
- **The page on the right.**
  - A breadcrumb, "Settings › General".
  - The page's title as a headline, then one muted line saying what the page holds ("Theme, zoom, app and terminal appearance, sidebars, and status bar.").
  - Then sub-groups. Each has a small heading ("Interface", "Terminal", "Tabs", "Confirmations") above **one framed card**.
  - Each card holds rows divided by a line. A row has the setting's title, with its help below it in muted text, on the left, and its control on the right.
  - Rarely used settings sit behind an "Advanced ›" row at the end of a card, which opens them in place.
- **One column of bounded width.** The page scrolls on its own, and the side bar scrolls on its own.

## Problem

YARD's editor (`extensions/settings_editor/src/editor.rs`) shows a flat list of sections on the left (Language, Network, Updates, Theme, Extensions) and, on the right, every field of the selected section in one long column, with no sub-groups and no description. The `accessibility` section is not shown at all, although every setting is meant to be changed in the app.

## Contract

1. **The side bar.**
   - At the top, the search field. Today it sits above both columns; it moves into the side bar.
   - Below it, groups with a heading each. The headings are muted small labels, not selectable.
   - Under each heading, the group's pages, each with an icon (`yard_ui::Icon`, Zed's set) and a title.
   - The platform's pages and their groups are:

     | Group | Page | Sections and sub-groups |
     |---|---|---|
     | Preferences | General | Language (`language.locale`); Updates (`updates.*`) |
     | Preferences | Appearance | Theme (`theme.mode`, `theme.light`, `theme.dark`, `theme.product_icon_theme`); Font and spacing (`theme.ui_font_family`, `theme.code_font_family`, `theme.font_fallbacks`, `theme.ui_font_size`, `theme.ui_density`); Advanced (`theme.color_customizations`, collapsed) |
     | Preferences | Accessibility | Accessibility (`accessibility.high_contrast`, `accessibility.reduce_motion`, `accessibility.text_scale`) |
     | Preferences | Shortcuts | Every action's shortcuts, written to `keymap.json` ([shortcut-editor](./shortcut-editor.md)); shown when the application has a user keymap |
     | System | Network | Proxy (`network.*`) |
     | System | Extensions | Extensions (`extensions.*`) |

   - An application's own sections form a last group headed by the product's name. Each section is one page, titled by its section title, with the generic settings icon, in registration order, and with one sub-group holding all its fields, or the sub-groups its schema declares ([below](#what-a-section-declares)). An application page never shares an identity with a platform page or sub-group, even when its section key is `general` or `accessibility`: its selectors are `settings-nav:app:<key>`, `settings-subgroup:app:<key>.<key>` and `settings-card:app:<key>.<key>`. A section the application owns appears only on its own page, never also on a platform page, in a page or in search.
   - A page none of whose sections are registered is not shown. A group with no page is not shown.
2. **The page.**
   - A breadcrumb, "Settings › <page>".
   - The page's title as a `Headline`, and below it one muted line describing the page. The line comes from the catalog (`settings_editor.page.<page>.description`); an application's section uses its schema description, or nothing.
   - The sub-groups, each with a small heading and one framed card (`ui-design-rules.md`: one frame for raised surfaces, the quiet `border_variant` edge).
3. **The rows.**
   - Each field is one row in its card, rows divided by a line.
   - The title and the help (muted) are on the left; the control is on the right, aligned to the card's end.
   - "Modified", Reset, an error, and a lock keep their meaning and sit in the row.
   - Lists, maps, nested objects, and long text controls go under the title, across the card's width, as they already wrap in a narrow window (`settings-page.md` point 3).
4. **Advanced.** A sub-group marked advanced shows one row, "Advanced ›", which expands its fields in place and collapses them again. It opens by itself when one of its fields is modified, invalid, or matches the search. A saved value is invalid when it breaks the published schema at any depth: an object's properties and other values, a list's items, and a union (`anyOf`, `oneOf`) none of whose branches it matches; a value the schema allows is never called invalid. So the check reads `oneOf` as `anyOf` (two matching branches are not an error), skips keywords it does not evaluate rather than guessing, reads `pattern` and `patternProperties` with their JSON Schema (ECMA 262) meaning, where `\d`, `\w` and `\b` are ASCII, and skips a pattern it cannot read that way, compares numbers exactly (distinct large integers stay distinct; `1` equals `1.0`), and stops with "valid" when a schema is too deep or a reference cycle would make the work unbounded.
5. **Search.** Typing in the side bar's search shows, on the right, every matching field from every page. They are grouped under breadcrumbs "<page> › <sub-group>", with the same rows. In the side bar, pages without a match are dimmed. An empty result shows "No settings match", as today. Clearing the search returns to the selected page.
6. **Repair** (`settings-page.md` point 5). A section that cannot be read shows its warning and repair controls at the top of the page that holds it. After a repair the focus goes where `settings-screen-reader.md` puts it: a repaired field keeps it; after a whole section is reset, the entry in the side bar of the page that holds that section takes it (also when the reset was done from search results while another page is selected), as the section's entry did before; when that control is gone, the nearest remaining control of the page does.
7. **Size.**
   - The side bar has a fixed width from the spacing scale, and scrolls on its own.
   - The page column has a bounded width and is start-aligned (`ui-design-rules.md`); it scrolls on its own.
   - In a compact window (today's `compact` threshold), the side bar shows icons only, each with its title as a tooltip and accessible name.
8. **Keyboard and screen readers.**
   - The side bar is a list of pages, grouped. Each group is named by its heading, and each page has its title as its name and its selected state.
   - Arrow keys move between pages and show the page they reach, as the section list does today (the selection follows the focus); Enter or a click selects too; Tab moves from the side bar to the page. Group headings are skipped.
   - Each sub-group is a group named by its heading. Each row's control keeps the name, help, and invalid state it has today (`settings-screen-reader.md`).
   - "Advanced" is a button with its expanded state.
9. **Translation.** Every heading, group, page title, description, "Advanced", and breadcrumb is in the catalogs, in English and Vietnamese.
10. **Logging.** Selecting a page runs in a `settings-page-select` group (INFO, field `page`). Expanding "Advanced" is a DEBUG line with `page` and `expanded`. Values and search text are never logged (as today).

## What a section declares

The Settings page holds no list of sections or fields. Each section says in its own JSON schema where it is shown and how, with `schemars`' `extend` on the settings type or on a field (#119, step 3, `c7-settings-sections`):

| Key | On | Meaning |
|---|---|---|
| `x-yard-page` | a section | The platform page that holds the section: `general`, `appearance`, `accessibility`, `network`, or `extensions`. Only YARD's own sections set it. A section without it, or with another name, is a page of its own under the product's name |
| `x-yard-groups` | a section | Its sub-groups in order: `{"key", "fields", "collapsed"}`. `collapsed` makes the sub-group an "Advanced" row. A field named in no sub-group goes at the end of the first one; a name that is not a field is skipped; a field named twice stays in the first sub-group that names it |
| `x-yard-control` | a field | The control, when the type does not say it: `language`, `theme-light`, `theme-dark`, or `ui-font` (a text field that says when the font is missing). Another value draws the control of the type |
| `x-yard-title`, `x-yard-help` | a field | The catalog key of the field's title and help, for a field whose name is data, such as an extension's switch |

An application's sub-group takes its heading from the catalog key `<section>.settings.group.<key>.title`, or the key made readable. A platform page's headings are in the editor's catalog (`settings_editor.subgroup.<page>.<key>`).

```rust
#[derive(Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(default)]
#[schemars(extend("x-yard-groups" = [
    {"key": "list", "fields": ["show_done", "sort"]},
    {"key": "advanced", "fields": ["page_size"], "collapsed": true}
]))]
struct TaskSettings { show_done: bool, sort: Sort, page_size: u32 }
```

## Not in this row

- Changing what any setting does, or its default.
- Icons chosen by an application for its own sections.
- Orca's rows that open a sub-page ("Workspace folder ›"), and its segmented controls. YARD's controls stay as they are.

**Kept across pages.** A refused value, its error, and its invalid state stay while the user visits other pages, until the value is accepted or reset (`settings-screen-reader.md`). A reset (a repair is a reset too), or a reload that brings a different value, drops the draft, its error, and any half-typed list or map entry of that field, and the control shows the effective value.

**Moving through a page.** Tab into a row that is not fully in view, in a page or in search results, scrolls just enough to show it; it never jumps back to the top. A row already in view does not move, so Tab into the first field leaves the page's header where it is. Reaching the page's (or the search results') first row from below scrolls to the top, so the header shows again with it.

**Search work.** A redraw that does not change the query, the language, or the settings computes the matches once at most, and shares them between the page, its sub-groups, and the side bar's dimming.

## Tests

- The side bar shows the groups and pages of the table, in order, with icons; Accessibility appears.
- Selecting a page shows its breadcrumb, title, description, sub-group headings, and one framed card per sub-group, with each field in its sub-group.
- A row puts its control at the card's end. A list control goes under its title. Rows are divided by lines.
- "Advanced" is collapsed at first, expands and collapses, and opens by itself for a modified field or a search match.
- Search groups matches under "<page> › <sub-group>", dims pages without a match, and shows "No settings match".
- An application section forms a page under the product's name.
- A broken section shows its repair controls on its page.
- Compact width shows the icon-only side bar with tooltips and names.
- Accessibility tree and keyboard: groups, pages, selected state, arrows and Enter, the "Advanced" expanded state, in en and vi.
- The `settings-page-select` group.

## Parts

`settings_editor/editor` (the layout, groups, rows, search, Advanced), `yard_settings/schema` if it needs to describe the `accessibility` section, `yard_ui/a11y_preferences` (describing it), the `settings_editor` catalogs. Docs: `settings-page.md`, `settings.md`, the wiki Settings page.

## Status

Done. Written in the production parts `settings_editor/editor`, `yard_settings/schema` (the schema check of saved values, with `regex` already in the lock) and `yard_shell/editable_settings` (a section an application owned was marked so, until a section's own schema said its page), reviewed three times, and stamped again. Since `c7-settings-sections` (#119) the pages, sub-groups and special controls come from each section's schema.
