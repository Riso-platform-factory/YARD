# Windows and Quitting

## Asking Before a Window Closes

An extension with unsaved work registers one close guard. It runs when a window is about to close and when the application is about to quit.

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
- `ext.set_window_edited(window, true, cx)` marks unsaved work; the window shows it (the dot in the close button on macOS) while any extension marks it.
- Guards run in registration order, one per extension; the first `Cancel` stops the close. Quit asks every window, the active one first.
- The window's close button, `yard_shell::CloseWindow`, and `yard_shell::Quit` go through the guards. Quitting from the Dock, logging out, a forced quit, or calling `cx.quit()` directly do not.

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

## Logging

`close-guard-register{extension}`, `window-edited{window, extension, edited}`, `window-close-request{window, intent}`, `app-quit{windows}`, `last-window-policy-set{policy}`, `keep-alive-set{extension, keep_alive}`, `last-window-closed`, and `app-reopen`. The contracts are [`close-guard.md`](../development/close-guard.md) and [`app-lifecycle.md`](../development/app-lifecycle.md).
