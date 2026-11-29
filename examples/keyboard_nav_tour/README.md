# keyboard_nav_tour

A test extension for `keyboard-navigation`. When `app/yard/src/dev/review.rs` lists it as `("keyboard_nav_tour", keyboard_nav_tour::init)`, `cargo run -p yard dev` loads it into the running app.

Without `KEYBOARD_NAV_TOUR` it does nothing, so a plain `cargo run -p yard dev` shows only what the app really does. An unknown case does nothing either. Use a fresh home: `YARD_HOME=/tmp/yard-keys`. `YARD_LIFECYCLE=info,yard_shell=trace,yard_ui=trace,keyboard_nav_tour=debug` shows the focus moves (`focus moved`, `modal focus moved`, at `TRACE`).

## Part A

| Command and keys | What to look for |
|---|---|
| `cargo run -p yard dev` | Nothing from the tour. |
| `KEYBOARD_NAV_TOUR=controls cargo run -p yard dev`, then `Tab` repeatedly | A ring in the theme's focus color moves through Button, the `+` icon button, the switch, the `Alpha` dropdown, and the text input, then wraps to Button. "Disabled" is skipped. No control changes size. A mouse click shows no ring. |
| The same, `Shift+Tab` | The same order backwards. |
| `Space` or `Enter` on each control | Button and the icon button show their toast once. The switch toggles once. The dropdown opens. `Enter` in the text input confirms it. |
| `Tab` out of the text input | No tab character is inserted, and the focus moves on. |
| On the open dropdown menu: `Down`, `End`, `Home`, `Space`, then `Tab` | The highlight moves. `Space` chooses and shows a toast. `Tab` closes the menu, with the ring on `Alpha` again. |
| `KEYBOARD_NAV_TOUR=modal cargo run -p yard dev`, `Tab` to "Open modal with fields", `Enter` | A modal with two fields and Done. `Tab` and `Shift+Tab` stay inside it and wrap (`wrapped=true` in the trace). `Escape` closes it, and the ring is back on the button that opened it (`focus restored`). |
| "Open modal without controls" | `Tab` keeps the focus on the modal, with no loop. `Escape` closes it, and the focus returns to its button. |
| `cmd-shift-p` (palette), then `Tab` and `Shift+Tab` | The focus stays in the palette's query. |
| `cmd-,` (settings), then `Tab` | The focus goes through the sections, then each field and "Reset" of the open section, and scrolls a hidden field into view. |

With VoiceOver on, the focus VoiceOver reads follows the ring.
