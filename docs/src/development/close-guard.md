# close-guard: asking before a window closes or the application quits

<p><img src="../images/tours/close_tour.gif" alt="Close: Edit the document, then save it and watch the dirty status clear." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Close protection</b>: Edit the document, then save it and watch the dirty status clear.</sub></p>

An application made from YARD edits things: a note, a form, a document. Before this slice a window closed as soon as the user asked, and the application quit on Cmd+Q / Ctrl+Q without asking any extension, so unsaved work was lost. Window closes and YARD's Quit now run the registered guards; after an allowed close of the last window, the last-window policy and keep-alive decide whether the application quits ([app-lifecycle](./app-lifecycle.md)).

This slice lets an extension do two things:

- **Mark a window as edited.** On macOS this shows the dot in the close button.
- **Guard a close or a quit.** The guard answers allow, cancel, or ask the user through YARD's prompt, and the answer can wait for a save.

The design follows Zed's `workspace` (`prepare_to_close`, `CloseIntent`, `prepare_windows_to_quit`) and GPUI's window-close hook. It was read in the research for this slice; the sources are in the proposal.

## What GPUI gives

- **Closing a window can be cancelled.** `Window::on_window_should_close` returns `false` to keep the window. YARD already answers every close request itself (`window-close-request`), and closes the window later with `remove_window`.
- **Quitting cannot be cancelled.** `App::on_app_quit` runs after the decision. So, as in Zed, the guard runs before YARD calls `cx.quit()`: in the `yard::Quit` action (Cmd+Q / Ctrl+Q, the app menu's Quit) and on the last-window path.
- **The edited dot.** `Window::set_window_edited` shows it on macOS and does nothing on Linux and Windows.

## What an extension writes

```rust
pub fn init(cx: &mut App, ext: &yard_shell::Extension) {
    let notes = ext.clone();
    ext.on_close_request(cx, move |intent, window, cx| {
        if !has_unsaved_notes(window, cx) {
            return CloseDecision::Allow;
        }
        CloseDecision::prompt(
            Prompt::new(PromptLevel::Warning, "Save your notes before closing?", &["Save", "Don't Save", "Cancel"]),
            move |answer, window, cx| match answer {
                Some(0) => CloseOutcome::Wait(save_notes(window, cx)), // Task<bool>
                Some(1) => CloseOutcome::Allow,
                _ => CloseOutcome::Cancel,
            },
        )
    });
}

// When a note changes, or is saved:
ext.set_window_edited(window, true, cx);
```

- **`Extension::set_window_edited(window, edited, cx)`** records the window as edited for this extension.
  - The window shows edited while any extension says so, so two extensions never overwrite each other.
  - GPUI's `set_window_edited` is called only when that changes.
  - `yard_shell::is_window_edited(window, cx)` reads the combined state.
- **`Extension::on_close_request(cx, guard)`** registers one guard per extension, as `on_open_url` does; a second one is refused with an `ERROR`.
  - The guard gets the `CloseIntent`: `CloseWindow` when one window closes, `Quit` when the application quits.
  - It returns a `CloseDecision`: `Allow`, `Cancel`, `Wait(Task<bool>)`, or `Prompt`.
  - `Prompt` shows YARD's prompt (`yard_shell/prompt`) on that window, and the extension's answer gives a `CloseOutcome`: `Allow`, `Cancel`, or `Wait`.
  - Closing the prompt without an answer counts as `Cancel`.
- **`Extension::on_view_close_request(view, window, cx, revision, guard)`** registers a guard of one view, in the window where it is made. YARD holds the view weakly and drops the guard when the view or its window goes. An extension may have any number; a second one for the same view is refused with an `ERROR`.

## How guards run

- **In the order the extensions are listed**, one after the other, on the window being closed.
  - `Allow` goes on to the next guard.
  - `Cancel` stops at once, and the window stays.
  - `Wait` waits for its task, with no time limit, as Zed does. After 5 seconds the window shows a toast that names the extension, with **Close Anyway** (**Quit Anyway** during a quit):
    - the button ends the wait as if the guard had allowed: the next guards still run, and the task goes on by itself until it ends or the application exits. Its late result is ignored;
    - closing the toast keeps waiting. The toast goes when the task ends, and its result counts as always;
    - a window without YARD's shell has no toasts, and waits.
  - The window closes only when every guard allowed.
- **Every way to close a window goes through the guards:**
  - the system's close (the red button, the Windows caption button, WM_CLOSE, Wayland and X11 close);
  - the `yard::CloseWindow` action;
  - **the Linux drawn close button**, which today calls `remove_window` directly and skips them. It will dispatch `yard::CloseWindow`, as Zed's does.
- **Quit** (`yard::Quit`, Cmd+Q / Ctrl+Q, the app menu):
  - Guards run with `Quit` on every open window, the active window first. A window is brought to the front before its prompt.
  - If any guard on any window cancels, the quit stops and every window stays open.
  - A window closed during the pass is skipped, not counted as a cancel. A guard's `Wait` task still runs to its end first, so a save is never cut off. A prompt whose window goes away stops waiting for its answer, and the window counts as gone: a native prompt (the macOS sheet) is never answered once its window is closed.
  - A window opened during the pass gets its guards too: the pass checks the open windows again until none is left unchecked, at most 8 rounds. After that the quit is cancelled with an `info` `windows keep opening`.
  - Only when every window allowed does YARD save: it captures the session and window state, then waits for every pending file save, the queued `settings.json` writes, and the data store's queued requests, at most 3 seconds in all, off the UI thread. Then it calls `cx.quit()`, and the session keeps every window as today.
  - If that save fails or times out, the application stays open and one prompt asks "Some changes may be lost if you quit before saving finishes." with **Retry** and **Quit Anyway**. Retry saves again; Quit Anyway quits. With no window to ask in, the application stays open and shows the same text as a warning toast in the next window. The `app-quit` group logs `save drain finished` at `debug`, with `result` (`ok`, `failed`, `timeout`) and `elapsed_ms`. When the last window closes, the same line is in that window's `window-close-request` group, and no `app-quit` group runs.
  - Restarting after an update and the last-window quit go through the same save.
- **The last window.** Closing it runs the guards once with `CloseWindow`. When they allow, the window closes without asking again, and the application quits only when its last-window policy and keep-alive allow it.
- **One at a time.** A second close request for a window whose guards are still running is ignored with an `info`, and so is a second quit. A quit while a window's close guards run is ignored with an `info` `a close is in progress`. Nothing stacks two prompts.
  - When a question is open, the repeated request brings the window that asks it to the front, so a user who closed or quit from another window sees what is waited for. A close request does it for that window's own question; a quit does it for whichever window is asking. While a guard's `Wait` runs, the request does the same and shows the wait's toast at once, also before the 5 seconds; after that only another request shows it again. While the save drain runs there is nothing to show, and the request is only logged.
  - An answer that is given but not yet read is not lost: a second close request made then runs the guards again if the first attempt ends without closing the window.
- **One state per closing window.** `CloseGuards` keeps one attempt for each window being closed: its phase (checking, asking, answered) and whether to run again. One function ends an attempt, before the window is removed, so nothing of it can stay behind and block a later close (#96).
- **Views have guards of their own** (`c5-view-close-guard`). The guards of a window are its extensions' guards and those of the views registered in it, read again each time they are needed: a view made during the pass is asked before anything closes, and a view that is released needs no allowance any more. A question or wait that a view's guard began still decides, even when the view goes away meanwhile.
- **An extension turned off** in the settings (extension-toggle) registers no guard.

## What cannot be guarded (GPUI limits)

None of these runs the guards; each is a TODO with its upstream cause:

- **macOS:** the Dock's Quit, logout and shutdown, and a quit Apple Event. GPUI's application delegate has no `applicationShouldTerminate:`.
- **Windows:** logout and shutdown. GPUI answers `WM_QUERYENDSESSION` with yes.
- **Linux:** session logout and `SIGTERM`. GPUI has no session-manager hook.
- **Every system:** force quit and power loss.

Extensions keep data safe there by saving as they go: the store and node state already do, and `data-store` writes at once.

## Logging

- `close-guard-register{extension}`: `debug` registered; an `ERROR` in the diagnostic log (`log::error!`, which the lifecycle trace receives once) for a second guard of the same extension or of the same view. A view's guard has `view` = true.
- `window-edited{window, extension, edited}`: `debug` when the window's combined state changes, `trace` otherwise.
- `window-close-request{window}`, already there:
  - gains `intent`;
  - a `debug` per guard (`allowed`, `cancelled`, `prompted`, `waiting`), `debug` "still waiting" when the toast of a wait is shown, and `info` "not waited for" when its button ends the wait, each with `extension`;
  - `info` `cancelled` with the extension that cancelled;
  - `info` `already in progress` for a repeated request.
- `app-quit`, already there: it now surrounds the guard pass over the windows, with `windows` and its outcome (`quitting` or `cancelled`).

## Parts

The change goes through production parts, as `extension-toggle` did: the close request lives in `yard_shell/shell`, and the drawn controls in `yard_ui`. Each changed production part is shown to the user and stamped again only after approval.

- **`yard_shell/close_guard`** (new dev part, `crates/yard_shell/src/dev/close_guard.rs`): `CloseIntent`, `CloseDecision`, `CloseOutcome`, `Extension::on_close_request`, `Extension::set_window_edited`, `is_window_edited`, and running the guards. Production code cannot use dev code, so the next item is needed.
- **`yard_shell/shell`** (production, changed): the close request and `yard::Quit` call the guard runner through a hook that `close_guard` installs. Without a guard registered, they behave exactly as today. It also handles `yard::CloseWindow` as a close request of the active window.
- **`yard_ui/window_controls`** (production, changed): it defines the action `yard::CloseWindow`, because `yard_ui` sits below `yard_shell`, which handles it. The Linux drawn close button dispatches it instead of calling `remove_window`.
- **Acceptance tests**, written first by a worker that does not write the code, with GPUI's test platform (`simulate_close`, `simulate_prompt_answer`):
  - no guard: closing and quitting are as today;
  - one guard each of `Allow`, `Cancel`, `Prompt` answered with each button, and `Wait` true and false;
  - two extensions' guards, in order, the first cancelling;
  - quit with two windows, the second cancelling: both stay;
  - the last window allowed: with the `Quit` policy and no keep-alive, the application quits once, with no second pass; with the macOS default or `KeepAlive`, it stays running;
  - a repeated request while a prompt is open: one prompt;
  - `set_window_edited` from two extensions: the combined state and the calls to GPUI;
  - a second guard of the same extension refused;
  - the groups, fields, and levels above, in their own files.
- **Test extension** `examples/close_tour`, named in `review.rs`. In `cargo run -p yard dev` it is the **Close protection** tab, opened from the Tours list or with **Tours: Open Close protection**; it does nothing until the tab is first selected, and `CLOSE_TOUR=<case>` opens the tab on that case at startup. With `CLOSE_TOUR=on` it places a card with an **Edit** button (marks the window edited) and a **Save** button (clears it). Its guard asks "Save changes?" with Save, Don't Save, and Cancel; Save waits one second, then allows. The README walks through:
  - the edited dot;
  - each button, with the red button, Cmd+Q, and the menu's Quit;
  - two windows on Cmd+Q;
  - the last window;
  - `CLOSE_TOUR=cancel`, which always cancels;
  - turning the tour off in the settings;
  - the Dock's Quit, which is not guarded (shown as the documented limit).
- **Run by the lead on macOS** with `cargo run dev`. The Linux and Windows runners run the same cases from YARD-testing's `features/close-guard/`.

## Not in this slice

- Guarding the Dock's Quit, logout, and shutdown. `TODO(close-guard-session-end)`: they need `applicationShouldTerminate:` on macOS, `WM_QUERYENDSESSION` on Windows, and a session-manager hook on Linux in GPUI.
- An edited mark in the drawn title bar on Linux and Windows (macOS's dot only).
- Quitting with no window open (roadmap #30 `app-lifecycle`).
- A "confirm quit" setting. An application can write it as a guard.
