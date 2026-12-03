# App menu bar tour

This tour exercises `app-menu-bar` (#58): the application's menus drawn in the title bar on Linux and Windows (part A, the drawn bar; part B, the keyboard, comes later).

Without `APP_MENU_BAR_TOUR=1`, it does nothing. With it, it adds two menus to the sample application's own menus. On macOS, it also forces the drawn bar, which production never shows there, so the bar can be reviewed.

## Running it

```sh
APP_MENU_BAR_TOUR=1 YARD_LIFECYCLE=debug cargo run -p yard dev
```

## What it adds

- **A menu "&Review"** (marked access key `R`):
  - "Run Sample", checked;
  - "Unavailable Command", disabled;
  - a separator;
  - a submenu "Samples" with "Run Nested Sample".
- **A menu "Unavailable",** disabled as a whole.
- **A card**, on the tour card template (`docs/src/development/ui-design-rules.md`): the title "App menu bar" and the hint "Focus the text field to enable Cut, Copy, and Paste in the Edit menu.", then two groups:
  - **Edit and language fixtures:** a framed text field holding "Select and copy this text.", and a button "Switch to Vietnamese" ("Chuyển sang tiếng Anh" in Vietnamese), which writes the language setting;
  - **Sample commands:** the number of sample runs.

## Cases

| Case | What to do | What to look for |
|---|---|---|
| The bar | Open the window wide. | The application's menus are drawn at the start of the title bar's left group, in the order the application set them: the product menu, File, Edit, View, Window, Review, Unavailable. On Linux they come after any left caption buttons. On Windows they stay clear of the caption buttons on the right. The trace has `menu-bar-build{menus=…, collapsed=false}` at `debug`. |
| Open and switch | Click "Review", then click it again. Open "File" and move the pointer to "Edit" without clicking. | A click opens the menu and a second click closes it. While one menu is open, hovering another opens it instead. The trace has `menu-open{id=app-menu-<index>, via=pointer}` and no label. |
| Items | Open "Review". | "Run Sample" has a check mark. "Unavailable Command" is disabled. "Samples" opens its submenu. Running "Run Sample" or "Run Nested Sample" adds one to the count on the card. |
| Disabled menu | Click "Unavailable". | It is drawn disabled and does not open. |
| Availability | Start a fresh window. Before clicking anything, open Edit. Then click into the text field, select a word, and open Edit again. | Before the field has had focus, Cut, Copy, and Paste are disabled. With the field focused, they are enabled, and Copy copies the selected word from the field. (Clicking the card does not take focus away from the field, so check the disabled state first.) |
| Redraw | Press "Switch to Vietnamese". | The bar is redrawn at once with the Vietnamese menu names ("Kiểm tra" for Review, with K as its access key). Press the button again to return to English. |
| Collapse | Make the window narrow. | When the menus do not fit, the bar becomes one "Application menu" button. Its menu lists the top-level menus as submenus, with "Samples" inline under a header. Every command still runs. The button keeps its width and never covers the caption buttons. The joined arrangement with an open left side bar collapses the same way; the tour does not set it up, and the headless tests cover it. |
| The window | Drag the empty title bar beside the menus, double-click it, and press the caption buttons. | The window drags and maximizes as before. Pressing a menu never drags the window. |
| One overlay | Open a menu, then right-click the text field. Then open the text field's menu and click a menu in the bar. With a menu open, press `ctrl-shift-p` (`cmd-shift-p` on macOS) for the command palette. | Opening one closes the other. The command palette closes the menu. (Bar-item popups follow the same rule; the tour has none, and the headless tests cover them.) |
| Accessibility | Read the tree with Accessibility Insights (Windows) or Accerciser (Linux). Make the window narrow and, with the screen reader or the inspector, expand "Application menu", then File, then run New Window. | A menu bar named "Application menu" holds menu items named without `&`, with their positions. On Windows, enabled items offer expand and collapse, and "Unavailable" is disabled. On Linux, AT-SPI at the pinned AccessKit still reports disabled items as enabled (known: YARD#27), and has no popup or expanded state. The collapsed path runs the command. |

The keyboard (`f10`, `alt`, access keys, and arrows in the bar) comes in part B.
