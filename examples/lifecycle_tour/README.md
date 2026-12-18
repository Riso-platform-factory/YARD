# lifecycle_tour

A test extension for `app-lifecycle`. When `app/yard/src/dev/review.rs` lists it as `("lifecycle_tour", lifecycle_tour::init)`, `cargo run -p yard dev` loads it into the running app.

In `cargo run -p yard dev` it is the **Lifecycle** tab, which explains each case and has a **Run in its own window** button per case; the tab itself does nothing. With `LIFECYCLE_TOUR` set, it runs as below, and the tour list does not claim the root. Use a fresh home: `YARD_HOME=/tmp/yard-lifecycle`. `YARD_LIFECYCLE=info,yard_shell=debug,yard_app=debug` shows the decisions.

| Command and action | What to look for |
|---|---|
| `cargo run -p yard dev` on macOS, close the window | The process keeps running with no window: `last-window-closed{policy=PlatformDefault, keep_alive=false}` with `staying alive`. |
| Then click the app's Dock icon | The last window comes back with its bounds and layout: `app-reopen{windows=0}` with `restoring last window`. |
| Then `cmd-q` | The app quits. |
| The same on Linux or Windows | Closing the window quits: `quitting`. |
| `LIFECYCLE_TOUR=quit cargo run -p yard dev`, close the window | `last-window-policy-set{policy=Quit}` at startup; closing the window quits on every system. |
| `LIFECYCLE_TOUR=keep-alive cargo run -p yard dev`, close the window | `keep-alive-set{extension=lifecycle_tour, keep_alive=true}` at startup; the app stays alive on every system. On Linux or Windows, launching it again opens the window through the single-instance path (`app-reopen`). |
