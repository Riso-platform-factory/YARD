# settings-groups: Settings arranged as Orca arranges its own

Stability row S44. The user, on 17 December 2026, asked that the Settings editor be arranged as Orca arranges its settings. Screenshots of Orca's Settings (General, Appearance) are kept by the lead. Settings opens as a tab (row S43, [page-tabs](./page-tabs.md)).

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
     | Preferences | Appearance | Theme (`theme.mode`, `theme.light`, `theme.dark`, `theme.product_icon_theme`); Font and spacing (`theme.ui_font_family`, `theme.ui_font_size`, `theme.ui_density`); Advanced (`theme.color_customizations`, collapsed) |
     | Preferences | Accessibility | Accessibility (`accessibility.high_contrast`, `accessibility.reduce_motion`, `accessibility.text_scale`) |
     | System | Network | Proxy (`network.*`) |
     | System | Extensions | Extensions (`extensions.*`) |

   - An application's own sections form a last group headed by the product's name. Each section is one page, titled by its section title, with the generic settings icon, in registration order, and with one sub-group holding all its fields.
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
4. **Advanced.** A sub-group marked advanced shows one row, "Advanced ›", which expands its fields in place and collapses them again. It opens by itself when one of its fields is modified, invalid, or matches the search.
5. **Search.** Typing in the side bar's search shows, on the right, every matching field from every page. They are grouped under breadcrumbs "<page> › <sub-group>", with the same rows. In the side bar, pages without a match are dimmed. An empty result shows "No settings match", as today. Clearing the search returns to the selected page.
6. **Repair** (`settings-page.md` point 5). A section that cannot be read shows its warning and repair controls at the top of the page that holds it.
7. **Size.**
   - The side bar has a fixed width from the spacing scale, and scrolls on its own.
   - The page column has a bounded width and is start-aligned (`ui-design-rules.md`); it scrolls on its own.
   - In a compact window (today's `compact` threshold), the side bar shows icons only, each with its title as a tooltip and accessible name.
8. **Keyboard and screen readers.**
   - The side bar is a list of pages, grouped. Each group is named by its heading, and each page has its title as its name and its selected state.
   - Arrow keys move between pages; Enter or a click selects; Tab moves from the side bar to the page.
   - Each sub-group is a group named by its heading. Each row's control keeps the name, help, and invalid state it has today (`settings-screen-reader.md`).
   - "Advanced" is a button with its expanded state.
9. **Translation.** Every heading, group, page title, description, "Advanced", and breadcrumb is in the catalogs, in English and Vietnamese.
10. **Logging.** Selecting a page runs in a `settings-page-select` group (INFO, field `page`). Expanding "Advanced" is a DEBUG line with `page` and `expanded`. Values and search text are never logged (as today).

## Not in this row

- Changing what any setting does, or its default.
- Sub-groups and icons chosen by an application for its own sections (an API for this comes when an application needs it).
- Orca's rows that open a sub-page ("Workspace folder ›"), and its segmented controls. YARD's controls stay as they are.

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
