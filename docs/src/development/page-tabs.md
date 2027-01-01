# page-tabs: every open page is a tab in the title bar

Stability row S43. YARD's design is tabs everywhere (the user's direction), so Settings, and every other page, opens as a tab. The shell's page stack is a tab strip that every application gets, whether or not its own layout has a `yard.tabs` container.

## Problem

- A page (`register_page`, `open_page`) covers the body. The user sees no sign of the pages under it, and reaches them only by closing the one on top.
- Settings is such a page. It opens over the application, and Escape takes it away.
- A page can put its own `Tabs` in the middle of the title bar, so two kinds of tab navigation compete for the same place.

## Contract

1. **The page tabs.** The middle of the title bar always holds the window's page tabs, one per open page, in a tab list the shell draws with the same component as today's claimed `Tabs`.
   - The root (`place_root`, the layout tree) is not a page and has no tab ([tours-sidebar](./tours-sidebar.md), S47). While no page is open, the body shows the root, the middle of the title bar shows the window's title, and items placed in the center sit after it.
   - Every open page has a tab, labelled with the page's title (`Page::title`), with a close button on hover and on the selected tab, and closing on a middle click.
   - While at least one page is open, exactly one is selected and the body shows it.
   - While a page is open, the window's title is not drawn. Items placed in the center of the title bar move to the end of the left group. When the left group has a fixed width (joined to a side bar), they go right after it instead, before the tabs, so nothing in the left group is clipped by them.
   - When the tabs need more room than the middle has, the strip scrolls as claimed tabs scroll today, and the selected tab is scrolled fully into view, also when the strip gets narrower without a new selection (the window shrinks, a side bar opens).
   - The strip never gets narrower than its selected tab. When the title bar runs short of room, the application menu bar collapses into "Application menu" first ([app-menu-bar](./app-menu-bar.md)), then the groups clip as they do today. A left group joined to an open side bar keeps that side bar's width and color: the menu bar collapses when it does not fit in it, as `app-menu-bar.md` says, and nothing of the group spills past the side bar's edge.
   - The strip paints no background of its own: the title bar's color (the theme's, or the one an application sets, such as a VS Code theme's `titleBar.activeBackground`) shows in its empty space and behind unselected tabs. The selected tab keeps the tab component's selected look. In forced colors the tabs follow the forced-colors rules of the tab component.
2. **Opening.** `open_page` adds the page's tab right after the selected tab and selects it. Opening a page that is already open selects its tab and moves nothing.
3. **Closing.** `close_page`, the tab's close button, a middle click, and `yard::ClosePage` close a page:
   - The tab is removed. If it was selected, the open page used most recently before it is selected again, also after several were closed in a row; else its left neighbour, else its right neighbour. The order of use is kept per window and is not saved. Closing the last page shows the root, and logs "root shown" at `debug`.
   - The page's view is kept while the window lives, so its state survives closing and opening again (as today).
   - A page may be registered with `Page::on_close(|reason, window, cx| ..)`. It runs in that window when the page's tab closes (`PageClose::Tab`), when the window closes with the tab open (`PageClose::Window`), and when the application quits with the tab open (`PageClose::Quit`), so the page can stop what it holds (timers, servers, system items) while its view is kept. It runs once per close, after the tab is removed. While a window is closing, opening a page in it is refused with an `INFO`. (Added for row S45, [tour-tabs](./tour-tabs.md).)
   - `yard::ClosePage` with no page open is refused with an `INFO`.
4. **Switching.**
   - A click on a tab selects it.
   - `yard::SelectNextPage` and `yard::SelectPreviousPage` select the next and previous tab, wrapping around: `ctrl-tab` and `ctrl-shift-tab` on every system.
   - `cmd-w` on macOS, `ctrl-w` on Linux and Windows run `yard::CloseTab`, which closes the selected page and, with no page open, the layout tab in use ([Tab Bar Behavior](../layout.md#tab-bar-behavior), #198). `yard::ClosePage` closes only a page and has no default key. Closing the window stays on `cmd-shift-w` / `ctrl-shift-w`.
   - The layout's own `yard::SelectNextTab` and `yard::SelectPreviousTab` are unchanged: they act on the focused `yard.tabs` container of the root, not on page tabs.
   - The sample application's Window menu (`app/yard/src/menus.rs`), and the menus `cargo xtask new-app` generates, list Select Next Page, Select Previous Page, Close Tab, and Reopen Closed Tab.
   - While a modal is open, these actions do nothing: the modal keeps the keys, and the pages under it do not change.
   - The command palette lists them by their translated names (en and vi), the same names the Window menu shows.
5. **Escape no longer closes a page.** Escape belongs to the controls inside it (a popup, a search field). Settings closes with its tab.
6. **The title bar claim goes away.** `PageBars::title_bar` is removed: the middle of the title bar belongs to the page tabs. `PageBars::status_bar` stays as it is: the selected page may still claim the middle of the status bar, and the claim follows the selected tab.
7. **Focus.**
   - Selecting a tab moves the focus to the control that last had it in that page, or the page's first focusable control the first time, or out of the body if it has none. This happens when the focus was in the body, or nowhere; focus in a bar, a side bar, or a modal is left alone (as today).
   - Each page remembers the last control inside it that had the focus, as the focus moves, so a page left while the focus is in a bar or a side bar still gets back its control. The root keeps its own remembered control: when the last page closes, it gets it back, else its first focusable control. The shell's fallback focus after a blur is never remembered. A remembered control that is gone (its pane hidden, or its view closed) counts as none.
   - A click on a tab, or a key, that selects a tab does not leave the focus on the tab itself, so typing goes to the page. Tab and arrow-key navigation inside the tab list (F6 to the title bar, then arrows) still reaches each tab.
8. **The root under a page.** The root's layout tree stays alive while a page is shown, and counts as hidden. Zoom and layout actions refuse with an `INFO`, as they do under a page today.
9. **Accessibility.** The page tabs are a tab list named "Pages"; each tab is a tab with its title as its name and its selected state; each close button is named "Close <title>". The body (`main`) is named by the selected page's title, as today. The names are translated (`yard_shell` catalogs, en and vi).
10. **Session.** Each window remembers its open pages in tab order, and which tab is selected. A remembered page that is no longer registered is skipped. A window restored with a remembered selected page shows it. A session that remembers pages but no selected page (one written before S47, when the root could be selected) selects the last page. A page may be registered with `Page::restore_span(|| ..)`: each time its tab is restored into a window, the restore runs inside the span it returns, in that window, so the page's own restore group is logged once per window. (Added for row S45, [tour-tabs](./tour-tabs.md).)
11. **Logging.** Selecting a tab runs in a `page-select` group (INFO, fields `page`, `via`: `click`, `key`, `open`, `close`, `restore`; arrows, Home, End, Enter and Space in the tab list are `key`); closing in the existing close group, with `via`. A refused close is an `INFO`. Page ids are logged; titles are not.

## Not in this row

- Dragging page tabs to reorder them, or out into another window.
- Several instances of one page (for example one tab per document). A page id stays unique in the application. A row of its own when an application needs it.
- Settings' own layout (row S44, [settings-groups](./settings-groups.md)).

## Tests

- A window with only the root shows no tab list and shows the window's title in the title bar's middle.
- `open_page` adds a tab after the selected one and selects it; opening it again only selects it.
- Closing the selected tab selects the open page used most recently before it, else the left, else the right neighbour; closing an unselected tab keeps the selection; closing the last page shows the root, the title, and the root's remembered control; `yard::ClosePage` with no page is refused.
- `ctrl-tab` / `ctrl-shift-tab` wrap through the pages only; `cmd-w` / `ctrl-w` close the selected page; the layout's `cmd-}` still switches the root's own `yard.tabs`.
- Escape inside Settings does not close it.
- Focus returns to the control that had it when a tab is selected again; focus in a side bar is not moved.
- The title bar's configured color shows in the strip's empty space and behind unselected tabs.
- Items placed in the title bar's center show at the end of the left group, or right after a fixed-width left group; with no page open they sit after the window's title.
- Many pages scroll the strip and keep the selected tab in view, also after the window narrows with the selection unchanged.
- In a narrow window the application menu bar collapses before the selected tab is cut, on every system's caption layout (the menu bar tests keep their pre-S43 widths); with `Meet::Joined` and an open left side bar, the joined segment keeps the side bar's width and color with the menu bar in it.
- Focus: leaving a page through a side bar, switching pages, and coming back restores that page's last control; closing the last page after a blur still restores the root's remembered control.
- With a modal open, `ctrl-tab` and `cmd-w` / `ctrl-w` change no page.
- The palette shows the three actions in Vietnamese under `vi`.
- Selecting a tab with arrows after F6 logs `via=key`.
- The status bar claim follows the selected tab.
- Accessibility: a tab list named "Pages", tabs with names and selected state, close buttons named, in English and Vietnamese.
- The session restores the tabs, their order, and the selected tab.
- The `page-select` group and its fields; a refused close logs an `INFO`.

## Parts

`yard_shell/shell` (the page stack, the tab strip, the actions and keys, the session), `yard/menus` and the `new-app` template (the Window menu), `yard_i18n` catalogs of `yard_shell`, `settings_editor/editor` (Escape no longer closes it), `command_palette/palette` (the actions' names), and the window bars tour (`examples/window_bars_tour`) whose title bar claim moves to the status bar. Docs: `window-bars.md`, `layout.md`, `settings-page.md`, `key-bindings.md`, the wiki pages that show `PageBars::title_bar`.

## Status

Done. The change was made in the production parts listed above, reviewed, and stamped again. The middle of the title bar no longer has a claim; `window_bars_tour` claims the status bar instead.
