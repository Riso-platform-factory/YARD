# Tour Tabs

Row S45 of the [stability roadmap](./stability-roadmap.md). It needs [Page Tabs](./page-tabs.md) (S43).

## The problem

Every test extension in `examples/` is turned on by its own variable, and without it does nothing. To see a part, the person must know the variable and its values, start the application again for each one, and cannot compare two parts side by side. `cargo run -p yard dev` with no variable shows an empty window.

## The contract

`cargo run -p yard dev` opens one window. Its left side bar lists every tour, in the **Tours** view ([tours-sidebar](./tours-sidebar.md), S47). Each tour is a page, so it opens as a tab beside the others.

### 1. The tour list

When no tour claims the root (point 5), a dev-only extension `tour_list` registers a left side bar view `tours`, titled **Tours**, with its icon in the Activity Bar. A fresh window without a variable opens with it shown. The root shows only a hint: "Choose a tour in the Tours side bar".

The view holds:
- a search field;
- the tours, grouped under muted headings, in this order:
  - **Window and layout**
  - **Controls**
  - **Text and input**
  - **Data and files**
  - **Look and language**
  - **Accessibility**
  - **System**

Each row shows:
- the tour's title;
- its one-line description;
- a tag, either **Own window** (point 5) or **Uses the system**. **Uses the system** marks a tour with a button that reaches outside the application, such as the clipboard, the tray, notifications, secrets, print, file dialogs, a login item, the network, the file manager, or the browser.

Rows are sorted by title inside a group.

Behaviour:
- Search matches title and description, ignoring case and accents. A group with no match is hidden. With no match at all, the view shows "No tours match".
- Clicking a row, or pressing Enter on it, opens the tour's tab. Arrow keys move between rows.
- The command palette has one command per tour, **Tours: Open <title>**, which does the same.

All of it is built from YARD components; nothing is drawn by hand.

### 2. The catalog

`app/yard/src/dev/tours.rs` holds one entry per tour:
- extension name and `init`;
- page id `tour:<name>`;
- title, description, group;
- kind: **page** or **own window**;
- its variable and its cases, in the order the tour's README gives them.

`review.rs` takes its extensions from this catalog, so a tour cannot be listed in one place and missing from the other.

The catalog covers every tour crate in `examples/`. It also covers the ones not yet listed in `review.rs`:
- `migrate_tour`
- `file_open_tour`
- `lifecycle_tour`
- `log_tour`
- `settings_editor_tour`

It leaves out the tools and fixtures, which are not tours:
- `screenshot`
- `pocket_tasks`
- `ui_gallery`
- `layout_guest`
- `layout_inspector`
- the three packaging fixtures

`layout_guest` and `layout_inspector` stay what they are today, helpers of `layout_tour`.

### 3. A tour is a page

A page tour registers its page at `init`, titled with its card's title. Its card's heading stays in the card; a tab label never replaces it.

At `init` a tour only registers: its page, components, actions, keys, catalogs, colors, icons and settings descriptions.

It does nothing else until its tab is first selected:
- no file is written;
- no secret, setting or system service is touched;
- no server or timer is started;
- nothing is added to a bar.

Some tours act as soon as they open:
- `data_tour` loads its notes.
- `external_open_tour` creates its samples in a new temporary folder.
- `websocket_tour` starts its loopback server.
- `images_tour` writes its cached image and, for `remote`, starts its loopback server.
- `system_events_tour` starts observing.
- `spellcheck_tour` checks its seeded field.
- `window_bars_tour` starts its one-second timer.

These act when the tab is first selected. Anything that reaches the system, or changes the application's settings, secrets or global state, acts only when the person presses a button in the tab:
- `cache_tour` writes its sample on **Write sample**.
- `secrets_tour` clears its old entry on **Start clean**.
- `printing_tour` creates its export folder on the first export.
- `windows_forced_colors_tour` applies a fixed palette only from its case buttons, and **Live** puts the system reader back.
- `a11y_tour` adds its status item when its tab is selected and removes it when its tab is closed. It does this through the page's status-bar zone ([Page Tabs](./page-tabs.md) point 6).

A tour that holds something stops it when its tab closes. That covers a server, a timer, an observation, a keep-awake, a registered shortcut, a tray icon, or a fixed palette. When its view is kept ([Page Tabs](./page-tabs.md) point 3), it starts again the next time its tab is selected. Quitting stops all of them, as today.

### 4. Cases

A page tour with more than one case shows them at the top of its page, with YARD's `Tabs` component (not closable):
- In order, the case that is selected is the one its variable names, else the first.
- Changing the case rebuilds the card below.
- What the old case held is stopped first, as in point 3.
- The case is logged (point 8).

A case that only makes sense at startup is not a page case. It belongs to an own-window tour (point 5). For example:
- `managed_config_tour`'s policy files are read before any extension runs;
- `migrate_tour`'s files are written before startup.

### 5. Own-window tours

These tours are about the window, the startup, or the application itself:

| Tour | Subject |
|---|---|
| `layout_tour` | the root and its slots |
| `keys_tour` | the root and its slots |
| `toggle_tour` | the root, its slots, and turning an extension off |
| `app_menu_bar_tour` | the window's menus |
| `window_bars_tour` | the window's bars |
| `lifecycle_tour` | quitting and staying alive |
| `log_tour` | panics and exits |
| `migrate_tour` | files written before startup |
| `managed_config_tour` | policies read before startup |
| `file_open_tour` | files handed over by the system |
| `settings_editor_tour` | sections added to Settings |

They keep their variables, unchanged: with the variable set, they behave exactly as today, and `tour_list` registers neither its view nor its root.

Without the variable, each still has a tab. The tab shows:
- what the tour demonstrates;
- its cases, each with what to look for (from its README);
- a **Run in its own window** button per case.

The button starts a new process of the same dev binary:
- `std::env::current_exe()` with the argument `dev`;
- only that tour's variable set to that case;
- a new temporary `<PREFIX>_HOME`;
- any companion variable the README gives, such as the policy file.

It never runs `cargo`, and nothing about the running application changes. The started process is the tour's; closing it is the person's.

A start that fails shows an error toast with the reason, and an `ERROR` line.

### 6. Variables still open tabs

With a page tour's variable set, that tour's tab is open and selected at startup, on the case the variable names, before the first frame. Several variables open several tabs, in catalog order, with the last one selected.

An unknown case value behaves as before for that tour:
- If the tour refused it, it is refused the same way, with a `WARN` and the tour's tab showing the refusal.
- If the tour ignored it, its tab opens on the first case.

The runner's cases keep working with the variables they set today. Their init traces (`<tour>-init`) move from `init` to the first selection of the tab, so a tour whose tab is never opened writes no init trace.

The native window's title stays the product's name.

### 7. Session

Open tour tabs and the selected one are restored as [Page Tabs](./page-tabs.md) point 10 says. A restored tab that is not selected does nothing until it is selected (point 3).

When a variable is set, no window restores the session's tabs: the first window opens the variables' tabs, and any other restored window opens with its root alone. A run with a variable always starts the same way.

### 8. Logging

| What | Group | Level | Fields |
|---|---|---|---|
| A tour opens | `tour-open` | INFO | `tour`; `via`: list, palette, variable, restore |
| A tour's case changes | `tour-case` | INFO | `tour`, `case` |
| Its holdings stop | `tour-stop` | DEBUG | `tour`, `reason`: close, case, quit |
| An own-window run starts | `tour-run` | INFO | `tour`, `case`, `pid` |
| An own-window run fails | `tour-run` | ERROR | `tour`, `case`, the error |

Search is not logged.

### 9. Accessibility and language

- The tour list is a list named "Tours", with its groups as groups.
- Each row's name is its title, and its description is the row's description.
- The case tabs are a tab list named "Cases".
- **Run in its own window** buttons are named "Run <case> in its own window".
- Tour titles, descriptions and cases stay in English, as the tours are. The list's own labels are in the `yard` dev catalog in en and vi: Tours, the group headings, the tags, "No tours match", and the button.

## Not in this row

- A layout runtime inside a page, which would let the own-window tours become pages.
- Recording the tours as GIFs, which is [Tour GIFs](./tour-gifs.md) (S46).
- Production builds, which have no tours.
- `pocket_tasks`, which is its own application.

## Tests and Parts

**Tests** in `app/yard/tests/tour_tabs*.rs`.

Catalog:
- Every tour crate is in the catalog, and nothing else is.
- `review.rs` lists exactly the catalog.

The tour list:
- It is the `tours` side bar view, shown in a fresh window without variables, over a hint root.
- It lists the groups and rows in order, with their tags.
- Search filters it; "No tours match" shows when nothing matches.
- Click, Enter and the palette each open the tab.

No side effects without opening:
- Each tour's `init` leaves no file in a temporary home.
- `init` leaves no secret, no tray icon, no shortcut and no status item.
- `init` writes no init trace.

Opening and closing:
- Opening a tab writes its init trace.
- Closing it stops a timer and a server.
- A case switch rebuilds the card and stops the old case.

Variables:
- With a variable set, the tab opens and is selected on that case; two variables open two tabs.
- An own-window tour's variable gives today's root.

Own-window runs:
- **Run in its own window** calls the process starter with the right program, argument, variables and a new home, through a seam the test replaces.
- A failing start shows an error toast.

Session, logging, accessibility, en and vi: as above.

The existing tour tests (`app/yard/tests/tour_cards_*.rs` and each tour's own) are updated where the side effect moved from `init` to opening.

**Parts**
- `yard/dev` (`review.rs`, the new `tours.rs`, the `tour_list` extension).
- `yard_shell/shell`, only if opening a page before the first frame needs it.
- Every tour crate listed in point 2.

Tour crates have no stage.

**Documents**
- `AGENTS.md`:
  - Workflow B step 4: a test extension registers a tab in the dev tour list and acts only when its tab opens or its buttons are pressed; with its variable, its tab opens at start.
  - Step 6's `UNDER_REVIEW` line.
  - The Running section: `cargo run -p yard dev` opens the tour list.
- `docs/src/getting-started.md`.
- Every development page's sentence "Without `<VAR>` it does nothing", which becomes: the tour's tab and what its variable selects.
- The wiki's Getting Started.
