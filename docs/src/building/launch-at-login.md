# Launch at Login

An application can offer to start when the user logs in. YARD reads and changes the system's own setting; it adds no switch or setting by itself, so the application shows one where it fits (for example in its settings section).

```rust
use gpui::{App, Task};
use yard_shell::{AutostartError, AutostartStatus, Extension};

fn set(ext: &Extension, cx: &App, enabled: bool) -> Task<Result<AutostartStatus, AutostartError>> {
    ext.set_launch_at_login(enabled, cx)
}
```

- `launch_at_login(cx)` reads the current state: `Enabled`, `Disabled`, `PathMismatch` (the entry starts another copy, for example the place the application was moved from; enabling again repairs it), `NeedsApproval` (the user must allow it in the system's settings), or `NotSupported`. Show what it returns, not what was asked for, and read it again when your view appears: the user can change it outside the application.
- `set_launch_at_login(enabled, cx)` returns the new state, or `NotSupported`, `NeedsApproval`, or `Failed`.
- Both return a `Task` and work in the background, one after another in the order asked. A change is carried out even when its task is dropped.

## Systems

| System | Mechanism |
|---|---|
| macOS 13 and later | `SMAppService` for a bundled `.app`; the user may need to approve it in System Settings → General → Login Items |
| Windows | the per-user `Run` key, respecting Task Manager's Startup apps setting |
| Linux | a desktop entry in `~/.config/autostart` |

On Windows and Linux the entry points to the executable: after the application is moved, the state reads `PathMismatch` until it is enabled again. YARD does not repair it by itself; an application that wants to can do so at start.

## Logging

`autostart-status{extension}` and `autostart-set{extension, enabled}`. The contract is [`autostart.md`](../development/autostart.md).
