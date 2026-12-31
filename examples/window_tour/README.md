# window_tour

A test extension for the window engine. When `app/yard/src/dev/review.rs` lists it as `("window_tour", window_tour::init)` among the extensions it passes to the startup, and `app/yard/Cargo.toml` depends on it as an optional dependency turned on by `dev`, `cargo run dev` loads it into the running app. Every feature it covers is in production. It is loaded by `app/yard/src/dev/review.rs` with the other tours.
In `cargo run -p yard dev` it is the **Window** tab: open it from the Tours list, or with **Tours: Open Window** in the command palette. It does nothing until its tab is first selected. `WINDOW_TOUR=<case>` opens its tab on that case at startup. With a case, it registers components and places nodes through the handle the startup gives it, as any extension would.

Its card follows the tour card template (`docs/src/development/ui-design-rules.md`): a title naming the feature, section headings for its case groups, and each group's status line inside the group. Test-only fixtures sit in their own group.

It grows with the window engine, one case per feature. Its components are test items: a card shows its node ID and its own size, and the bar items stand for no feature.

It has no stage and is never in production.

## Cases

The case is chosen with the environment variable `WINDOW_TOUR`. An unknown case logs a WARN that names the known ones. Every case runs inside a `window-tour` group. Use a fresh home: `YARD_HOME=/tmp/yard-window`.

### Feature 1: title-bar

`WINDOW_TOUR=title-bar` places a card as the root, and registers two items: `window_tour` (text) on the bar's left, and `ping` on its right, whose click logs `ping`.

| Command and action | What to look for |
|---|---|
| `cargo run dev` | The bar, drawn by yard, with the traffic lights and `yard` on the left. `window-frame` in the trace, with the `root-place` of `window` and the `node-place` of `title_bar` and `body` inside it. |
| `WINDOW_TOUR=title-bar cargo run dev` | `window_tour` on the left and `ping` on the right; `yard`, the window's title, stays in the middle. The card fills the body, below the bar. |
| Click `ping` | `ping` inside `item-click{extension=window_tour, id=ping}`, and the window does not move. |
| Drag the bar | The window moves. Double-click it: the window zooms, or minimizes, as macOS is set. |
| `LAYOUT_TOUR=zoom cargo run dev`, zoom `b` | `b` fills the body, under the bar. |
| `{"theme": {"mode": "light"}}`, and `{"theme": {"ui_font_size": 20}}` in `$YARD_HOME/config/settings.json` | The bar follows the theme, and grows with the font size: 35px at 20px. |

### Feature 2: status-bar

`WINDOW_TOUR=status-bar` places a card as the root, and registers two status bar items: `window_tour` on the left, and `ping` on the right, whose click logs `ping`. The card has a button `hide status items`, which hides both items with `set_item_hidden` and then reads `show status items`; every window's card shows the same state. `WINDOW_TOUR=status-items` places only the two items, with no root, to run beside `layout_tour`.

| Command and action | What to look for |
|---|---|
| `cargo run dev` | No status bar: the body reaches the bottom of the window. `window-frame` holds four placements. |
| `WINDOW_TOUR=status-bar cargo run dev` | The status bar at the bottom, `window_tour` on its left and `ping` on its right. The card's size ends above the bar. |
| Click `ping` | `ping` inside `item-click{extension=window_tour, id=ping}`. |
| Click `hide status items`, then `show status items` | The bar goes and the card grows to the bottom, then the bar comes back and the card shrinks. |
| `LAYOUT_TOUR=zoom WINDOW_TOUR=status-items cargo run dev`, zoom `b` | `b` fills the body, between the title bar and the status bar. |
| `{"theme": {"mode": "light"}}`, and `{"theme": {"ui_density": "compact"}}` | The bar follows the theme, and its padding the density. |

### Feature 3: modal-layer

`WINDOW_TOUR=modal-layer` places a card as the root with three buttons, `open modal`, `open dimmed modal`, and `Open form`. Each opens a modal drawn with the UI kit's `Modal`: the headline `window_tour`, a line of text, a close button, and a footer button `Done`. Its close button and `Done` each log `modal closed`.

| Command and action | What to look for |
|---|---|
| `WINDOW_TOUR=modal-layer cargo run dev`, click `open modal` | The modal, centred near the top of the window, over the card; the window is not dimmed. `modal-show{modal=…}` in the log. |
| Press escape | It closes. `modal-hide{…, reason=escape}`, then `focus restored`. |
| Open it, click outside it | It closes, `reason=click-outside`, and the button under the click is not pressed. |
| Open it, click `Done`, then open it and click its close button | It closes each time, `reason=dismiss-event`, with `modal closed` from the extension. |
| Click `open dimmed modal` | The window behind is dimmed, as Zed's faded background. |
| Click `Open form`, leave it empty, press escape | It closes, and the card says which way it closed. |
| Open it, type a word, then press escape, or click outside | It stays, `modal kept open{…, reason=escape}` (or `click-outside`) in the log without a `modal-hide` group, and a prompt asks. `Cancel` keeps the form with its text; `Discard` closes it, `reason=dismiss-event`. |
| Open it, type a word, click `Open another modal` | The same prompt, `reason=replaced`; the other modal does not open. With an empty form it does. |
| Make the window lower than the modal | The header and the footer stay; the part between them scrolls. |
| `{"theme": {"mode": "light"}}` | The modal and the dimmed background follow the theme. |

### Feature 4: toasts

`WINDOW_TOUR=toasts` places a card as the root with three buttons, `info`, `warning`, and `error`, which show a toast of each kind with a line of text. The error toast has a button `Retry`, which logs `retry clicked`.

| Command and action | What to look for |
|---|---|
| `WINDOW_TOUR=toasts cargo run dev`, click `info` | The toast rises near the bottom of the window, centred, with the muted `Info` icon. `toast-show{kind=info}` in the log. |
| Wait 10 seconds | It goes away. `toast-hide{kind=info, reason=timeout}`. |
| Click `warning`, keep the pointer over the toast for 15 seconds, then move it away | It stays while the pointer is over it, and goes away a few seconds after. `timer paused`, `timer resumed`. |
| Click `error`, then `Retry` (close any toast in front of it first) | `toast-action{kind=error}` with `retry clicked` inside, then `reason=action`. |
| Click `info`, then `warning` | The warning waits behind the information (`toast-enqueue{kind=warning, waiting=1}`) and appears when the information leaves, with its own 10 seconds. |
| Click a toast's close button | It closes, `reason=dismiss-button`. |
| `{"theme": {"mode": "light"}}` | The toast follows the theme. |

### Feature 5: prompts

`WINDOW_TOUR=prompts` places a card as the root with two buttons. `ask` asks a warning, `Save changes?`, with the detail `Your changes will be lost if you don't save them.` and the buttons `Save`, `Don't Save`, and `Cancel`. `ask twice` asks `First question`, with the button `OK`, and right after it `Second question`, with `Yes` and `No`. Each answer logs `answered` with its label.

| Command and action | What to look for |
|---|---|
| `WINDOW_TOUR=prompts cargo run dev`, click `ask` | An alert in the middle of the window: the message in bold, the detail, and `Save`, `Don't Save`, `Cancel` stacked, `Save` in the accent color and the keyboard focus on `Don't Save`. Clicking `ask` again does nothing while it is shown. `prompt{level=warning, buttons=3}` opens in the log. |
| Click `Don't Save` | The alert goes. `answered{answer=1, label=Don't Save}`, then the tour's own line, inside the group, which closes. |
| Click `ask`, press return; click `ask`, press escape | `Save` is chosen, then `Cancel`. |
| Click `ask twice` | `First question`; once it is answered, `Second question` appears, with `No` and `Yes` side by side, `Yes` on the right. Two groups, each with its own answer. |
