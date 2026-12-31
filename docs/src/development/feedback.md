# feedback: progress, spinners, callouts, badges, empty states, and a toast queue

<p><img src="../images/tours/feedback_tour.gif" alt="Feedback tour: Advance the progress indicator and watch the result" width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Feedback</b>: Advance the progress indicator and watch the result.</sub></p>

An application tells the user what is happening: a download at 40 %, work of unknown length, a warning that stays until it is fixed, a count of unread items, an empty folder with a way forward, and short messages that come and go. YARD has toasts, but a second toast erases the first, and nothing else. `feedback` adds these components to `yard_ui` and turns the toast layer into a queue.

The research behind this contract is kept by the lead. Its sources:
- Zed's `ProgressBar`, loading icons and their rotation, `Callout`, `Banner`, `CountBadge`, panel empty states, and its notifications and status toasts, as design only (GPL);
- YARD's `toast_layer`, `a11y-preferences` (reduced motion), the icon registry, and `accessibility.md`;
- AccessKit at the pin and its adapters (progress indicators, live regions);
- Flutter `ScaffoldMessenger` and `Badge.count`, WinUI `InfoBar` and progress controls, VS Code's notification toasts, macOS notifications, and Carbon's empty-state pattern.

## Progress and spinner

- `ProgressBar::new(id, label, Progress::Determinate { value, max })` or `Progress::Indeterminate`; an optional visible percentage for determinate progress. Values are clamped; a missing, non-finite, or non-positive `max` is treated as indeterminate.
- **Look:** a full-width pill from the scale, a quiet track, the theme's accent fill, truly empty at zero. Indeterminate work shows a short segment moving across the track.
- `Spinner::new(id, label)`: Zed's loading circle through the icon registry (`yard.load_circle`), small or default size, muted, with a visible label; or decorative, beside a label that already says it.
- **Motion:** the moving segment and the rotating circle run continuously with a two-second cycle, as Zed's do; this is the one exception to the short animation times in `ui-design-rules.md`. With reduced motion on, nothing moves: the segment rests in the middle of the track and the circle stands still, and the label carries the meaning. A change of the preference while running takes effect at once.
- **Accessibility:** one `ProgressIndicator` with its label; determinate progress has its value, minimum, and maximum; indeterminate progress has none. A decorative spinner is not in the tree.

## Callout, badge, and empty state

- `Callout::new(id, severity, title)`: `Info`, `Success`, `Warning`, or `Error`; an optional body, one action, and an optional dismiss button. An inline, quiet surface with the severity's icon and colors from the theme. It stays until the application removes it. `.body_max_lines(n)` limits the body to `n` lines and scrolls the rest, for a text of unknown length; `.copyable()` adds a button that copies the title and the body. Accessibility: a group with its title and body; not announced by default, or announced politely (`.announce_politely()`) or urgently (`.announce_urgently()`) when the application asks. An announced callout's live node carries the whole text (title and body) as its name, so a change of the body alone is announced on every system.
- `Badge::count(id, count, label)`: a small pill with the count, `99+` above 99, and zero shown as zero; its accessible name is the full count with the label ("120 unread messages"), localized.
- `EmptyState::new(id, title)`: an optional icon, body, and one button, centered in the space it gets, with a readable width. Accessibility: a group with its title and body; the button is its own control.

## The toast queue

- Each window has a queue: one toast is visible, the others wait in order. `show_toast` adds to the queue; a toast that is shown gets its full time (30 seconds for an error, 10 for the others) from its first frame on screen, so work that blocks the window before it is drawn takes nothing from it.
- **Pausing:** the time stops while the pointer is over the toast (also while a button is held down over it), while focus is inside it, and while the window is not active; it resumes when none of these holds, with at least 800 ms left.
- **Order:** when the visible toast leaves, the oldest waiting error is next; without one, the oldest waiting toast. A visible toast is never interrupted.
- **Leaving:** a timeout, the close button, a middle-click, its action, `escape` while it has focus, or its owner hiding it each remove the visible toast and show the next one at once. Each removal happens once, whatever arrives late.
- **Capacity:** at most 20 toasts wait. When another comes, the oldest waiting toast that is not an error is dropped. When all 20 are errors, a new error drops the oldest one, and any other toast is refused. Each is an `info` with the kind.
- **Owner:** `Extension::show_toast` marks a toast as its extension's. `Extension::hide_toast` removes the visible toast only when it is the caller's own. In `yard_ui`, `Toast::owner(name)` and `ToastLayer::hide_owned(owner, key, cx)` do this.
- **Keys:** `Toast::key(id)` gives a toast a key. A keyed toast takes the place of the visible or waiting toast with the same owner and key: a waiting one keeps its place in the queue and counts with its new kind, and a visible one is replaced at once with its full time. Equal keys of two extensions, or of an extension and YARD's own notices, are two toasts. `Extension::hide_toast_key(key, window, cx)` removes the caller's toast with that key, visible or waiting, and does nothing when there is none; `ToastLayer::hide_key(id)` does it for a toast without an owner. Toasts without a key are never merged.
- **Long messages:** a toast is at most 30 rem wide and keeps 16 px from the window's sides. Its message wraps, also inside a long word, and scrolls when it is higher than 40% of the window. Its buttons are always visible, under the message when they do not fit beside it.
- **Copy:** an error has a Copy button between its action and its close button. It copies the whole message in the language shown, leaves the toast open, and shows a check for two seconds.
- **Keyboard:** a **Focus Toast** command in the command palette (no default shortcut) moves focus to the toast's action, or its close button, and does nothing while a modal is open; `tab` goes through the action, Copy, and the close button; when the toast leaves while it has focus, focus returns to where it was.
- **Accessibility:** each toast is announced once, when it is shown (information politely, warnings and errors urgently, as today); showing a toast never moves focus.
- **Compatibility:** the toast API keeps its signatures; `Replaced` is no longer emitted for ordinary toasts. `Extension::hide_toast` no longer closes the toast of another extension.

## Logging

| Group | When |
|---|---|
| `toast-enqueue{kind, waiting}` | a toast waits behind the visible one; dropping a waiting one, or refusing this one, is an `info` with the kind |
| `toast-show`, `toast-hide{reason}`, `toast-action` | as today, for the visible toast |

Timer pauses and resumes log at `debug` with the reason; rendering at `trace`. No message text or action label appears in any line. The components add no logging of their own; while an indicator moves, the labels and icons it draws log at `trace` as they always do, and GPUI's animation does its usual work per frame, as in Zed. A moving indicator stops scheduling frames when it leaves the screen and when reduced motion is on.

## Tests

- **Progress:** values at and beyond the bounds, non-finite values, indeterminate; reduced motion on at start and switched while running; two indicators at once; accessibility role, value, and range, and no value when indeterminate.
- **Callout, badge, empty state:** every severity, actions and dismissal, announcement modes; counts 0, 1, 99, 100, and the full localized name; empty states with and without a button; narrow width and large text.
- **Toast queue:** a burst keeps its order and each toast gets its full time; every way of leaving advances exactly once, also when late; pausing for hover, focus, and an inactive window, alone and together; an action that shows another toast; capacity and dropping; Focus Toast, `tab`, `escape`, focus return; two windows apart; the existing toast tests updated where they expected replacement.
- **Logging,** in a file of its own, run 20 times.

### The test extension

`examples/feedback_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Feedback** tab, opened from the Tours list or with **Tours: Open Feedback**; it does nothing until the tab is first selected, and `FEEDBACK_TOUR=<case>` opens the tab on that case at startup.

| Case | What it shows |
|---|---|
| `progress` | Progress at 0, partway, and complete, with a button that advances it; indeterminate progress; two spinners; reduced motion on and off. |
| `messages` | A callout of each severity, one with an action and one with dismiss, one announced politely and one urgently; badges at 0, 1, 99, and 100; an empty state for a first use (with a button) and for no results. |
| `queue` | A button that sends three toasts at once, one that sends a toast whose action sends another, one that sends 25, one that sends 25 and an error, and one that sends a long error; the waiting count in a status line. |

## Stages

Done. `yard_ui/feedback` (progress, spinner, callout, badge, empty state) was written in `src/dev/` and promoted (`3c5638c`). The production parts it changed were stamped after review: `yard_ui/toast_layer` (the queue and its waiting count), `yard_shell/shell` (Focus Toast and `toast_waiting_count`), `yard_ui/button` (the toast's close button label), `command_palette/palette` (the command's label), and `yard_ui/icon` (Zed's loading circle); the `yard_ui` and `yard_shell` locales gained their strings.

## Parts

- **A:** progress and spinner.
- **B:** callout, badge, and empty state.
- **C:** the toast queue.
- **D:** the tour.

## Not in this slice

- More than one visible toast, a notification center or history, and system notifications.
- Badge caps other than `99+`, and placing a badge over another element.
- A task manager for progress, and illustrations for empty states.
