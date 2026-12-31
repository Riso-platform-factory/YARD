# keyboard_nav_tour

A test extension for `keyboard-navigation`. When `app/yard/src/dev/review.rs` lists it as `("keyboard_nav_tour", keyboard_nav_tour::init)`, `cargo run -p yard dev` loads it into the running app.

Its card follows the tour card template (`docs/src/development/ui-design-rules.md`): a title naming the feature, section headings for its case groups, and each group's status line inside the group. Test-only fixtures sit in their own group.

In `cargo run -p yard dev` it is the **Keyboard navigation** tab: open it from the Tours list, or with **Tours: Open Keyboard navigation** in the command palette. It does nothing until its tab is first selected. `KEYBOARD_NAV_TOUR=<case>` opens its tab on that case at startup. An unknown case does nothing either. Use a fresh home: `YARD_HOME=/tmp/yard-keys`. `YARD_LIFECYCLE=info,yard_shell=trace,yard_ui=trace,keyboard_nav_tour=debug` shows the focus moves (`focus moved`, `modal focus moved`, at `TRACE`).

## Part A

| Command and keys | What to look for |
|---|---|
| `cargo run -p yard dev` | Nothing from the tour. |
| `KEYBOARD_NAV_TOUR=controls cargo run -p yard dev`, then `Tab` repeatedly | A ring in the theme's focus color moves through Button, the `+` icon button, the switch, the `Alpha` dropdown, and the text input, then wraps to Button. "Disabled" is skipped. No control changes size. A mouse click shows no ring. |
| The same, `Shift+Tab` | The same order backwards. |
| `Space` or `Enter` on each control | Button and the icon button show their toast once. The switch toggles once. The dropdown opens. `Enter` in the text input confirms it. |
| `Tab` out of the text input | No tab character is inserted, and the focus moves on. |
| On the open dropdown menu: `Down`, `End`, `Home`, `Space`, then `Tab` | The highlight moves. `Space` chooses and shows a toast. `Tab` closes the menu, with the ring on `Alpha` again. |
| `KEYBOARD_NAV_TOUR=modal cargo run -p yard dev`, `Tab` to "Open modal with fields", `Enter` | A modal with 20 fields and Done. In a window lower than the form, the header and Done stay, and each field that takes the focus is scrolled into view, in both directions. `Tab` and `Shift+Tab` stay inside it and wrap (`wrapped=true` in the trace). `Escape` closes it, and the ring is back on the button that opened it (`focus restored`). |
| "Open modal without controls" | `Tab` keeps the focus on the modal, with no loop. `Escape` closes it, and the focus returns to its button. |
| `cmd-shift-p` (palette), then `Tab` and `Shift+Tab` | The focus stays in the palette's query. |
| `cmd-,` (settings), then `Tab` | The focus goes through the sections, then each field and "Reset" of the open section, and scrolls a hidden field into view. |

With VoiceOver on, the focus VoiceOver reads follows the ring.

## Part B

| Command and keys | What to look for |
|---|---|
| `KEYBOARD_NAV_TOUR=composites cargo run -p yard dev`, then `Tab` | The tab bar is one stop: the ring lands on the selected tab, `Alpha`. |
| `Right`, `Right`, `End`, `Home` | The ring moves, and the tab under it becomes the selected one (`Gamma`, then back to `Alpha`). `roving focus {index}` at `TRACE` for each move. |
| `Tab`, then `Down`, `Down`, `Enter` | The list is one stop: the ring lands on Row 1, moves to Row 3, and `Enter` shows "Row 3"'s toast. `Up` at Row 1 and `Down` at Row 5 stay put. |
| `Tab`, then `Right` three times, then `Left` | The ring lands on One; the arrows move to Two and Three and stop there, then go back to Two. Each toolbar button is also its own `Tab` stop, so `Tab` from Two goes to Three, then to the text input beside the toolbar, then wraps to the tab bar. The toolbar itself never takes the focus. |
| In the text input, `Left`, `Right`, `Home`, `End` | The caret moves; the toolbar's focus does not change. |
