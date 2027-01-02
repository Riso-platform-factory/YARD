# Windows and Quitting

## Asking Before a Window Closes

An extension with unsaved work registers one close guard for the whole extension, or one for each view that holds such work ([below](#a-guard-of-one-view)). It runs when a window is about to close and when the application is about to quit.

```rust
use gpui::{App, PromptLevel};
use yard_shell::{CloseDecision, CloseOutcome, Extension, Prompt, is_window_edited};

fn init(cx: &mut App, ext: &Extension) {
    ext.on_close_request(cx, |_intent, window, cx| {
        if !is_window_edited(window, cx) {
            return CloseDecision::Allow;
        }
        CloseDecision::prompt(
            Prompt::new(PromptLevel::Warning, "Discard unsaved changes?", &["Discard", "Cancel"]),
            |answer, _, _| match answer {
                Some(0) => CloseOutcome::Allow,
                _ => CloseOutcome::Cancel,
            },
        )
    });
}
```

- A guard receives `CloseIntent::CloseWindow` or `CloseIntent::Quit` and returns `Allow`, `Cancel`, `Wait(task)` (true continues, false cancels), or a prompt. Dismissing the prompt cancels.
- A `Wait` has no time limit. After 5 seconds YARD tells the user which extension the window waits for and offers **Close Anyway**; asking again shows it at once. The task is not cancelled by that, so a save still runs to its end unless the application exits first.
- `ext.set_window_edited(window, true, cx)` marks unsaved work; the window shows it (the dot in the close button on macOS) while any extension marks it.
- Guards run in the order the extensions were registered: first the extension's own guard, then its views'. The first `Cancel` stops the close. Quit asks every window, the active one first.
- The window's close button, `yard_shell::CloseWindow`, and `yard_shell::Quit` go through the guards. Quitting from the Dock, logging out, a forced quit, or calling `cx.quit()` directly do not.

## The Prompt's Default Answer

`return` takes the prompt's first answer unless you name another:

```rust
Prompt::new(PromptLevel::Warning, "Discard the unsaved task?", &["Discard", "Keep Draft"])
    .default_answer(1)
```

- YARD shows the default where each system puts it, and your callback still gets the index you wrote (here `Some(1)` for "Keep Draft").
- Make the safe answer the default. It cannot be a cancel-role answer, and an index out of range is refused: the prompt is not shown, an `ERROR` is logged, and the callback gets `None`.

## Asking Again When the Work Changes

While quitting several windows, a window your guard allowed can change while another window's prompt is open. Give the guard a revision, any `u64` that changes whenever the work it protects changes, and YARD asks that window again:

```rust
ext.on_close_request_with_revision(
    cx,
    |window, cx| draft_revision(window, cx),
    |intent, window, cx| { /* as on_close_request */ },
);
```

- An allowance stands for the revision read before the guard ran. After every prompt or wait, and before quitting, a window whose revision changed is asked again; an unchanged one is not, so a Discard is not asked twice.
- After 8 rounds of changes the quit (or the close) is cancelled with an `info` "windows keep changing".

## A Guard of One View

A view that holds the unsaved work can guard it itself, so the extension keeps no list of its windows:

```rust
ext.register(cx, "notes.editor", &[], move |_, _, window, cx| {
    let editor = cx.new(|cx| Editor::new(window, cx));
    extension.on_view_close_request(
        &editor,
        window,
        cx,
        |editor, _| editor.revision(),
        |editor, intent, window, cx| { /* as on_close_request */ },
    );
    editor.into()
});
```

- Only the view's own window asks it. An extension may have any number of these guards, one for each view, beside its `on_close_request`.
- The guard never keeps the view alive, and it ends with the view or its window. There is nothing to unregister. A question it already asked is still answered.
- A page whose tab closes keeps its view, so its guard is not asked then; a layout tab has `on_tab_close`.
- Documents with a file have a ready question: `track_document` ([Documents](../development/documents.md)).

## Exports at Quit

A PDF export is a background job ("Export PDF" in the jobs list) from when its destination is known until its result is delivered. Quitting during one asks **Keep Open**, **Cancel Jobs and Quit**, or **Wait and Quit**; a cancelled export leaves no file and no staging folder. See [Background jobs](../development/background-jobs.md).

## After the Last Window

By default an application stays running on macOS and quits on Windows and Linux when its last window closes. Change it at startup:

```rust
use gpui::App;
use yard_shell::{Extension, LastWindowPolicy, set_last_window_policy};

fn init(cx: &mut App, _: &Extension) {
    set_last_window_policy(cx, LastWindowPolicy::Quit); // or KeepAlive, PlatformDefault
}
```

- `ext.set_keep_alive(true, cx)` keeps the application running regardless (for a tray icon, or work in progress); clear it when done.
- Reopening (the Dock on macOS, a second launch elsewhere) brings back the last closed window, or a new one.
- With no window, `yard_shell::dispatch_action` and application-level actions (`NewWindow`, `Quit`) still work.

## One Copy per Profile

One process owns a profile (its settings, saved data, and logs) at a time. On Linux and Windows a second launch hands its files and URLs to the running copy. When it cannot, or on macOS when the binary is started directly, the second copy says `<Name> is already running` and exits without touching the profile ([data-folder-lock](../development/data-folder-lock.md)). To run two copies side by side, give each its own profile with `<PREFIX>_HOME`.

## Logging

`close-guard-register{extension}`, `window-edited{window, extension, edited}`, `window-close-request{window, intent}` (with a `debug` `revision changed` when a window is asked again), `app-quit{windows}`, `last-window-policy-set{policy}`, `keep-alive-set{extension, keep_alive}`, `last-window-closed`, and `app-reopen`. The contracts are [`close-guard.md`](../development/close-guard.md), [`prompt-and-close-guard.md`](../development/prompt-and-close-guard.md), and [`app-lifecycle.md`](../development/app-lifecycle.md).
