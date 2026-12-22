# data-folder-lock: one process writes a profile

Stability row S10 (design review finding D1).

## Problem

YARD's saved files assume one writer: the session and state files, the extension stores, `settings.json`, the logs, and the SQLite database with its migrations. Nothing enforces it.

- **macOS** has no single-instance guard. `open` on a bundle reuses the running app, but starting the binary directly or with `cargo run` starts a second process on the same folders.
- **Linux and Windows** forward a second start to the running instance. When that machinery fails (a long socket path, a socket that cannot be made private, a listener that does not start), the second start runs anyway (`Instance::Alone`).

Two processes then rotate each other's logs, migrate a file the other has open, and each save their own stale snapshot over the other's. Atomic replacement prevents torn files, not lost writes.

## Contract

1. **A lifetime lock on the profile.** Startup takes an exclusive lock on `<data>/profile.lock` with the standard library's file lock (`File::try_lock`), and keeps the file open until the process exits. A held lock is tried again every 50 ms for up to 2 seconds before it counts as held, so a copy that is still quitting does not make a new start fail. A lock that cannot be taken for another reason is not tried again. The operating system releases it when the process dies, so a crash leaves no stale lock. `<data>` is the resolved data folder, so `<PREFIX>_HOME` and the product's folders select the profile.
2. **Before anything writes.** The lock is taken after the single-instance check and before `open_log_files`, settings, migrations, the schema file, file watchers, and every extension's `init`. Nothing in the profile is written before it, except creating the data folder and the lock file.
3. **A second process does not run.**
   - On Linux and Windows the single-instance check still runs first and forwards the start when it can. While the lock is held, each retry first tries to forward the start again; a start forwarded then exits as a forwarded start does. The lock refuses only a start that could not be forwarded within the 2 seconds. A start listens for later starts only once it holds the lock, so a waiting or refused start never takes their requests, and it creates or changes nothing in the data folder before then (its single-instance probe only reads). When the lock cannot be taken at all (`Unavailable`, for example a folder where `profile.lock` should be), the start runs and listens as before, with its `WARN`.
   - When the lock is held, the second process writes nothing else. It first writes `<Name> is already running` to standard error, then starts the platform, opens one small window without saved state, and shows a native prompt on it (GPUI has no prompt without a window): `<Name> is already running`, with the detail `Quit the other copy of <Name>, then open it again.` and one button, `OK`. Then it exits with code 1. The window is not restored next time and is not recorded in the session. The prompt's texts come from YARD's catalogs (English and Vietnamese). Where a prompt cannot be shown, it exits right after the standard error line.
   - There is no read-only mode and no shared mode.
4. **Errors.** A lock that cannot be opened or taken for another reason than "held" (a read-only folder, a file system without locks) is logged once as `WARN` with the reason, and startup continues without the lock, as today. This is the only fall-back.
5. **Logging.** A lifecycle group `profile-lock` with `debug` `taken`, or `info` `held` after the last retry and before the prompt, or the `WARN` above. Each retry is a `debug` `retry` with the attempt number. The path is not logged.
6. **No root.** On Unix, a start whose effective user is root writes `<Name> cannot run as root. Set <PREFIX>_ALLOW_ROOT=true to allow it.` to standard error and exits with code 1. It does so first, before the trace, the single-instance check, the lock, or any folder is made. Only the exact value `true` allows it; then it starts as for any user. The variable's name comes from the product, as `<PREFIX>_HOME` does. Windows has no such check.
7. **Open files.** On Unix, startup raises the soft limit on open files to the smaller of the hard limit and 10,240 on macOS or 65,536 elsewhere, before the single-instance check, the lock, and any thread it starts. It never lowers a higher limit. A failure is one `WARN` and startup continues. A lifecycle group `open-file-limit` has `debug` `raised` with the old and new limits, or `debug` `kept` when the limit is already enough.

## Tests (before the code)

- In `yard_app` (or the crate that owns the lock): taking the lock twice on the same folder from two handles: the second is refused as held; after the first handle drops, it succeeds. A lock file in a read-only folder gives the `WARN` path and lets startup continue.
- Two real processes of the sample app with the same `YARD_HOME` (an integration test that starts the built binary, as the two-process tests do): the first runs; the second writes the already-running line to standard error within a few seconds and, while it waits on its prompt, has not rotated the first one's log file (its bytes and modification time unchanged) nor touched `settings.json`, the session, state, or the database; the test then ends it. Its exit code 1 is checked where no prompt can be shown. On Windows the single-instance check forwards a second start before the lock, so the lock is covered there by the unit tests. Run on macOS by the lead, and on Linux by the YARD-testing runner.
- `data-store.md`'s statement that two processes may open the database is changed, and its two-process walkthrough becomes "the second copy says it is already running".

## Parts

`yard_app/startup` and the part that holds the lock code (a new `yard_paths/profile_lock` if it fits there). Docs: `data-store.md`, `data-migrations.md` (the one-writer rule is now enforced), `building/windows-and-quitting.md` or the startup guide, and the stability roadmap.
