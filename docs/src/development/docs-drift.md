# docs-drift: docs that match the code, and a restore that does not panic

Stability row S19.

## Docs

A read-only audit at `ddae38c` compared the docs with the code and found 30 stale statements. They are corrected in the same change:

- `getting-started.md`: the generated app's real files, `src/lib.rs` included.
- What happens when the last window closes, in `windows.md`, `app-lifecycle.md`, and `close-guard.md`: the window's session and state are kept; macOS stays running by default and Linux and Windows quit, unless the application's policy or an extension's keep-alive says otherwise.
- The crate lists in `README.md`, `development.md`, and `development/roadmap.md`: `yard_data`, `yard_http`, `yard_i18n`, `yard_migrate`, `yard_test`, `settings_editor`, and Pocket Tasks.
- Saved files in `data-store.md`, `data-migrations.md`, `building/storing-data.md`, and `building/extensions.md`: an unreadable or newer JSON file is left untouched for the run, a corrupt one is moved to `.corrupt.bak`, a migrated file replaces the original only if it did not change meanwhile, reads and writes both run in transactions, the schema table is readable, the data parts' real paths, and the profile lock.

Contract pages keep their "Problem" paragraphs as history, worded in the past tense.

## Restore without a panic

**Problem.** `open_session_window` (`yard_app/startup`) panics when the platform refuses to open a saved window, for example bounds on a display the system no longer accepts or a size GPUI rejects. The application then never starts until the user deletes `session.json` by hand.

**Contract.**

1. A saved window that fails to open is opened once more with the default bounds and no saved placement, logged as `WARN` `a saved window could not be opened; opened with default bounds` (no bounds or paths in the message).
2. If that also fails, the next saved window is tried; if no window at all could be opened, startup opens one fresh default window, and only if that fails does it panic as today (the platform cannot open any window).
3. The session file as it was at startup is kept: before the session is next saved, a copy is written to `session.json.failed.bak` once per run, so the user's layout can be inspected or restored by hand. Nothing else in the session changes because of the failure.
4. A window opened with default bounds is saved with its new bounds like any other window.

**Tests (before the code).** With a test platform whose `open_window` fails for a chosen window (or bounds that `try_open_window` refuses, for example a non-finite size in the saved entry): startup opens the window with default bounds and logs the `WARN`; with every saved window failing, one default window opens; `session.json.failed.bak` holds the original bytes; no panic.

**Parts.** `yard_app/startup`.
