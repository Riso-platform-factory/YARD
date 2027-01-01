# tours-sidebar: the tour list is a side bar view, and the root has no tab

Stability row S47. It changes [page-tabs](./page-tabs.md) (S43) and [tour-tabs](./tour-tabs.md) (S45).

Every tour is an extension (the user's direction), so it should open the way any extension opens its work. The list sits in the side bar, with its icon in the Activity Bar. A tour opens its page in the body, and the page's tab goes in the title bar. That is what [window-bars](./window-bars.md) sets out.

## The problem

- **The root is a tab that is not a page.**
  - S43 made the application's root (`place_root`, the root of the layout tree) the first page tab.
  - The root has no title, so the tab is labelled with the window's title ("yard"), and it has no close button.
  - The tab names the application, not what is under it. In `cargo run -p yard dev`, the tab "yard" shows the list of tours.
- **The tour list is the root.** A navigator that opens pages belongs in a side bar view, as the Explorer does in VS Code. Here it fills the body instead, and every tour opened from it hides it.

## The contract

### 1. Only pages have tabs (replaces page-tabs points 1, 3, 4, 7 and 10 where they speak of the root)

**The strip:**
- The middle of the title bar holds one tab per open page, in the order they were opened (`open_page` still adds after the selected tab).
- The root has no tab.

**While no page is open:**
- The body shows the root.
- The middle of the title bar shows the window's title as a `Label`, centered, as it was before S43.
- Items placed in the title bar's center sit in the middle, after the title.
- There is no tab list.

**While at least one page is open:**
- Exactly one page is selected, and the body shows it.
- The window's title is not drawn. Items placed in the center move as page-tabs point 1 says.

**Closing:**
- Closing the selected page selects the page that was selected before it, else its left neighbour, else its right neighbour.
- Closing the last page shows the root again.
- Closing a page that is not selected keeps the selection.

**Keys:**
- `yard::ClosePage` with no page open is refused with an `INFO`.
- `yard::SelectNextPage` and `yard::SelectPreviousPage` cycle through the pages only. With no page open they do nothing.
- The root is not in the cycle: the person reaches it by closing the pages.

**The root's tree:** it stays alive while a page is shown and counts as hidden, as today.

**Focus:**
- When the last page closes, focus returns to the root's remembered control, else its first focusable control. This applies when the focus was in the body, or nowhere.
- The other focus rules of page-tabs point 7 stay.

**Session:**
- Each window remembers its open pages in order, and which one is selected.
- A session written before this row may remember the root as selected while pages are open. It restores those pages with the last one in order selected.

**Logging:**
- `page-select` keeps its fields.
- Closing the last page logs a `debug` line, "root shown", in the close group; it opens no `page-select` group.
- A refused `ClosePage` logs an `INFO`.

**Accessibility:**
- The tab list named "Pages" exists only while a page is open.
- With no page open, the title is plain text in the title bar group.
- The body (`main`) is named by the selected page's title. With no page open, it is named by the root's title when the root gives one (`register_title`), else by the window's title.

### 2. The Tours view (replaces tour-tabs point 1's "Its root lists every tour")

**The view:**
- In `cargo run -p yard dev`, the dev extension `tour_list` registers a **left side bar view**, id `tours`, titled **Tours**.
- Its icon comes from Zed's set through `yard_ui` and reads as a list. It shows in the Activity Bar.

**The view's body** is the tour list of tour-tabs point 1, with the same content and behaviour:
- the search field;
- the seven groups under section headers;
- for each row: its title, its one-line description, and its tag (**Own window** or **Uses the system**);
- "No tours match" when nothing matches;
- Up and Down to move between rows.

**Drawn as a side bar list**, as Zed's project panel and S44's Settings side bar are:
- rows fill the side bar's width, with no card around the list;
- a description that does not fit is cut with an ellipsis, and the row's tooltip gives it whole;
- the tag is a small muted label on the row;
- it follows `ui-design-rules.md`.

**The row of the selected page:**
- The row of the tour whose page is selected is drawn selected, as the Explorer marks the open file.
- With no tour page selected, no row is.

**Opening a tour:**
- A click on a row opens or selects that tour's tab, as before. The focus stays on the row, so the person can keep browsing.
- Enter on a row opens or selects the tab, and moves the focus into the page, to its remembered control or else its first focusable control.

**The command palette** keeps **Tours: Open <title>**.

**When the side bar is open:**
- A fresh window with no tour variable set opens with the left side bar shown on Tours.
- A fresh window with a page tour's variable set opens with the side bar closed. The Activity Bar still shows its Tours icon, and the variable's tabs open as tour-tabs point 6 says.
- A restored window keeps the side bar state it had (window-bars: remembered per window).

**The root in `cargo run -p yard dev`:** `tour_list` places a root that shows only a centered, muted `Label`: "Choose a tour in the Tours side bar". Without that label, the body would be blank and nothing would say where to go.

**Own-window tours** with their variable set behave exactly as today:
- the tour claims the root;
- `tour_list` registers neither the view nor its root.

**Where the change is made:**
- No production behaviour of `cargo run -p yard` changes, except point 1.
- Opening the left side bar at first must come from the dev side, not from `app/yard`'s production startup. A shell API that the dev side needs for this must be general, documented, and usable by any extension, for example letting an extension show one of its own views in a window.

### 3. Logging

| What | Group | Level | Fields |
|---|---|---|---|
| A tour opens from the view | `tour-open` | INFO | `tour`, `via` = `list` (unchanged) |
| The view's body is created in a window | `tour-list-view` | DEBUG | none |

Search is not logged, as before.

### 4. Accessibility and language

**Accessibility:**
- The view's body is the list named "Tours", with its groups as groups, as before.
- Its rows are list items: the name is the title, the description is the description, and the selected state follows the selected page.
- The Activity Bar icon is named "Tours".

**Language:** the new strings are in the `yard` dev catalog in en and vi:
- "Choose a tour in the Tours side bar";
- the view's title, reusing "Tours".

## Not in this row

- One Activity Bar icon per tour. There are 56 tours, and the Activity Bar holds the application's few views.
- Turning the own-window tours into pages.
- Changes to Settings' own side bar (S44).

## Tests

**`yard_shell` tests (page tabs):**
- A window with only the root shows no tab list and shows the window's title in the title bar's middle.
- Opening a page shows its tab and hides the title. Closing the last page shows the root and the title again, and focus returns to the root's control.
- Closing order: before, else the left neighbour, else the right neighbour.
- `ctrl-tab` and `ctrl-shift-tab` cycle through pages only and do nothing with no page.
- `cmd-w` / `ctrl-w` with no page closes the layout tab in use; with none, it is refused with an `INFO`.
- Center items: in the middle after the title with no page, and moved to the left group while a page is open.
- Session: a new session restores pages and selection. A pre-S47 session with the root selected restores its pages with the last one selected.
- Accessibility: no "Pages" tab list with no page; the body is named by the window's title with no page.
- Logging: the "root shown" line; the refused close `INFO`.
- The page-tabs tests that assert a root tab are changed to this contract, not deleted.

**`app/yard` tests (tours):**
- Without variables:
  - a `tours` view exists in the left side bar with its Activity Bar icon;
  - the side bar is open on it in a fresh window;
  - the root shows the hint label;
  - no page is open.
- A row click opens the tab and keeps the focus in the view. Enter opens it and moves the focus into the page. A second click only selects the tab.
- The selected page's row is drawn selected, and the selection follows `ctrl-tab` and closing.
- Search and "No tours match" still work inside the view.
- With a page tour's variable set:
  - the side bar starts closed with the Tours icon present;
  - the variable's tab is open and selected.
- With an own-window tour's variable set: no `tours` view, and the tour has the root.
- Logging: `tour-open` with `via=list` from the view; `tour-list-view`.
- en and vi strings.
- The S45 tests (`app/yard/tests/tour_tabs*.rs`) that say "the tour list is the root" are changed to this contract.
- The tour card tests (`tour_cards*.rs`) and `tour_gifs` still pass. A test that relied on the root tab is changed.

## Parts

- **`yard_shell/shell`:** the page strip, closing, the keys, focus, the session, and any general view API. Production; it is restamped.
- **`yard_shell` catalogs,** if a string changes.
- **`yard/dev`:** the `tour_list` extension and its catalogs.
- **The recorder's storyboards and GIFs:** the lead records them again on macOS, since the dev window now has the Activity Bar.

## Documents

Updated by the lead when the code is done:
- `page-tabs.md`: points 1, 3, 4, 7 and 10, and its tests.
- `tour-tabs.md`: point 1 and its tests.
- `window-bars.md`: the title bar's middle, and the pages paragraph.
- `layout.md`: Pages.
- `getting-started.md` and `AGENTS.md`: Running.
- The wiki pages that show the root tab or the tour list as root.
- `tours.md` and every feature page's GIF, recorded again.

## Status

Done. `yard_shell/shell` and `yard_ui/text` were changed, reviewed, and stamped again. New public API: `View::title_key`, `Extension::show_view_at_first`, `Extension::focus_page`, `Label::truncate`.
