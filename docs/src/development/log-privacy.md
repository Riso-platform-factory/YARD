# log-privacy: no private text in the logs

Stability row S27 (design review finding Q2). The diagnostic log is written on every run, release builds included. The lifecycle trace is written to `lifecycle.jsonl` in debug builds and whenever `<PREFIX>_LIFECYCLE` is set. Either file can be attached to a bug report, so neither may hold what the user wrote or which files they used.

## What leaks today

- **Notifications:** the `notification` group's fields carry the extension's `tag`, and its `posted` line carries the notification's `title` (`crates/yard_shell/src/notification.rs`). A title usually names a document, a person, or a task. The tag is the extension's own key, often built from a record's name.
- **Refused drops on Linux:** GPUI logs `Failed turn {url:?} into a file path` at `error` when a dropped URL is not a file path, on X11 and on Wayland, before YARD sees the drop (`gpui_platform_linux`, `x11/client.rs` and `wayland/client.rs`). An `error` record reaches the diagnostic log, so the URL is written to disk.
- **Unknown clipboard formats on Windows:** a paste with an unsupported format logs `Try to paste with unsupported clipboard format: {id}, {name}.` at `warn` for each format on the clipboard (`gpui_platform_windows`, `clipboard.rs`). Registered format names are chosen by other applications and can carry identifying text.

Both were `TODO(gpui-drop-clipboard-private-log)`, [YARD#33](https://github.com/Riso-platform-factory/YARD/issues/33). GPUI's other clipboard and drop errors carry error kinds, not content (`Utf8Error`, pipe errors), and stay.

## Contract

- The `notification` and `notification-response` groups keep `extension`, `kind`, and `action`. They no longer carry `tag`. The `posted` line keeps the number of actions and drops the title. `dismissed` is unchanged.
- The diagnostic log's sink drops two record shapes and writes, in their place, one `warn` line per shape per run from YARD's own target:
  - from `gpui_platform_linux`, a message that starts with `Failed turn ` and ends with ` into a file path`: `a dropped item was not a file (message withheld)`;
  - from `gpui_platform_windows`, a message that starts with `Try to paste with unsupported clipboard format: `: `the clipboard held a format YARD cannot read (names withheld)`.

  The lifecycle trace applies the same rule to the same records. Each log has its own once-per-run flag. The replacement line goes through the log's filter like any other `warn` from `yard_log`, so a filter that hides those warnings hides it too; the private text is withheld either way.
- Nothing else is filtered. Other GPUI lines keep their text, since most of them help diagnose a failure and do not carry user data. A new leaking line is handled the same way, by its shape, and listed in this file.

## Tests (before the code)

- A notification with a synthetic private title and tag (for example `Quarterly report for Jane Doe`, tag `jane-doe-42`), shown and dismissed, then a response: the captured trace contains neither string, and still has the group with `extension`, `kind`, and the action count.
- A `log::error!` record with target `gpui_platform_linux::linux::x11::client` and the message `Failed turn Url { scheme: "https", ... "private.example/jane" } into a file path`, sent through the diagnostic sink twice: the log file on disk does not contain `private.example` or `jane`, and contains the withheld-message `warn` line once. The same with a Wayland target.
- A record `Try to paste with unsupported clipboard format: 49161, Jane Doe Private Format.` with target `gpui_platform_windows::clipboard`, sent three times: the file holds no `Jane`, and the withheld-names line once.
- A different `error` record from the same targets is written unchanged.

Logging tests run in their own files and 20 times.

## Parts

`yard_shell/notification` and `yard_log/diagnostic_log` (also `yard_log/lifecycle_trace` if the trace filter lives there). The docs `building/notifications.md` and `development/os-notifications.md` drop the "titles are logged" text. When this is done, `TODO(gpui-drop-clipboard-private-log)` in `crates/yard_ui/src/drag_drop.rs` and `crates/yard_shell/src/clipboard.rs` is removed and YARD#33 is closed with the upstream line still noted: the lines are still emitted by GPUI, but YARD no longer stores them.
