# documents: recent documents, unsaved documents and their drafts, file watching, and a data folder per extension

<p><img src="../images/tours/documents_tour.gif" alt="Documents: Open two notes with the same filename and inspect the recent-document entries." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Documents</b>: Open two notes with the same filename and inspect the recent-document entries.</sub></p>

A document application remembers what the user opened, asks before closing unsaved work and names what is unsaved, notices when a file changes on disk, and keeps its own files somewhere safe. YARD opens files through associations and has an edited marker per window, but no recent list, no per-document unsaved state, no watcher, and no folder for an extension's own files. `documents` adds these to the extension handle.

The research behind this contract is kept by the lead. Its sources:
- GPUI at the pin: `add_recent_document` (macOS only; a no-op elsewhere), `set_dock_menu`, `update_jump_list` (folders only on Windows), `PathPromptOptions` (no file type filters), and `set_window_edited` (Apache-2.0);
- Zed's recent projects and Open Recent picker, its jump list history, its dirty-items prompt (Save All, Discard All, Cancel), and its file watcher over `notify` with a 100 ms batch, as design only (GPL);
- YARD's file associations and `on_open_files`, close-guard, file dialogs, the data store, `cache-dir`, and `yard_paths`;
- `notify` 8.2.0 (CC0-1.0, with `notify-types` MIT OR Apache-2.0); AppKit `NSDocument` and `NSDocumentController`, Windows `SHAddToRecentDocs` and jump lists, GTK's recent manager, Electron, Qt `QFileSystemWatcher`.

## What waits for GPUI or a later slice

- **The system's own recent lists** (macOS Open Recent and Finder, the Windows Recent list and document jump list, Linux's shared `recently-used.xbel`) are not written in this slice: GPUI writes macOS only, cannot clear it, and has no Windows or Linux path; Linux's list is shared by every application. YARD keeps its own list; writing the system's lists waits for an app-scoped add and clear on each system (`TODO(documents-system-recents)`).
- **File type filters** in the open and save dialogs are unavailable at the pin (`TODO(documents-dialog-filters)`), as `file-dialogs.md` already says.

## Recent documents

- `ext.record_recent_document(cx, path)`, called by the extension after it really opened or first saved a document; YARD records nothing by itself (not on a dispatch, an import, a failed read, or a watch event). The path is absolute and of a type the extension handles. An extension may choose not to record a sensitive document.
- **The list:** the application's 20 most recent, newest first, shared by its windows and extensions, kept in the application's `data.sqlite` under the shell's namespace. A path is kept as the system gave it (non-UTF-8 names too); exact duplicates collapse.
- **File → Open Recent…** opens a picker (as Zed's): file names, a short parent folder where two names are the same (with as many folders above it as it takes to tell them apart), and **Clear Recent Documents**. A query field above the list finds a document by words of its name or of its path, in any case and without accents; the arrow keys move the selection while the field keeps the keyboard. On macOS the Dock menu has the same **Open Recent…** item. The menu items do not change with the list; the picker reads it when it opens.
- **Choosing an entry** checks it again off the UI thread and reopens it through its extension's file handler, opening a window first if none is open. A file confirmed missing is removed with a short message; a file on a disconnected drive or without permission stays and can be retried. An entry whose extension is disabled is hidden, not removed.
- **Clear** removes the whole list, including hidden entries, and nothing cleared comes back from work already queued. A recording of a document whose reopen started before the clear is dropped, even when the extension records it after reading the file.
- **Missing or unavailable:** an entry is removed as missing only when YARD is sure: the file is absent, its folder is reachable, and it is on the same volume it was on when recorded. Anything less certain (an unreachable folder, a different volume, a link to somewhere unreachable, a failed database read) keeps the entry as unavailable. The message for a missing file is kept for the next window if the last one closed meanwhile.
- **The picker** is used from the keyboard and by screen readers: the selected row is announced as it moves, and Clear is reachable. Two names that read the same (non-UTF-8 bytes shown the same way) are told apart by their escaped bytes.
- **Only where it can act:** without the part installed, there is no Open Recent item in File or the Dock and no command in the palette.

## Unsaved documents

- `ext.track_document(window, cx, title, save)` registers a document in one window (the first call wires the documents check into close-guard, as `on_close_request` does) and returns a handle: `set_dirty`, `set_clean`, and `remove`; it is removed when its window closes. The document is not its path, so untitled documents and Save As work. `save` returns a task with the result.
- `set_clean(revision)` cleans only the exact revision its `set_dirty` returned. A document linked to an undo stack ([undo-stack](./undo-stack.md), "Saved state") is owned by that stack while the link lasts: only the stack sets its revision and unsaved state, its own `set_dirty` and `set_clean` are refused, Save All leaves it to its callback, and when the link ends it is standalone again and no earlier revision cleans it. `revision(cx)` reads the current revision.
- **Revisions:** each change is a revision; a save marks clean only the revision it saved, so an edit during the save stays unsaved.
- **The window's edited marker** shows when any document is dirty or any extension marked the window edited, as today.
- **On close and quit,** close-guard runs one documents check per window, before the extensions' own guards: one prompt listing that window's unsaved titles, with **Save All**, **Discard All**, and **Cancel** (the cancel role). After saving, the window closes only if every save succeeded and nothing new is unsaved; a failed save keeps it open. Discarding applies only to the revisions shown; nothing is thrown away until the close happens, so a later guard that refuses leaves the documents as they were. The background jobs check keeps its place, last. When no window concerned has a dirty document, close and quit behave exactly as without the documents check, same-turn Close and Quit included; a document becoming dirty before the close commits is caught then. The check's outcome is `discarded` only when the close really happens; a later refusal makes it `kept-open`.

## Drafts of unsaved documents

An unsaved edit survives a crash, as Zed's hot exit keeps an editor's contents in its database (`crates/editor/src/items.rs`, the `editors` table). It is opt-in per document.

- `tracked.keep_drafts(cx, key, snapshot)` keeps a draft of the document under a key that is stable across runs and unique within the extension (an untitled document's id, a file's own id). `snapshot` returns the document's bytes; it runs on the UI thread and must be quick. It returns an `Entity<bool>` that is true once the current edit is written, and false again at the next edit.
- **When:** a draft is captured half a second after the last edit, and at most 5 seconds after the first edit of a burst (the save queue's rule), then written in the background to the application's data store, table `yard.unsaved_drafts` (one row per extension and key). The table is made by the first `keep_drafts`. An extension cannot reach it through its own data; only `on_recovered_drafts` gives its drafts back.
- **Size:** a snapshot over 16 MiB is not written; the key's older draft is removed, and one `WARN` gives the byte count.
- **Removed** when the document is saved (`set_clean` with the current revision, or its undo stack's saved state), when the close check's **Discard All** really closes the window or quits (a draft waiting to be written is dropped when Discard All is chosen, and written after all if a later guard refuses), when the document is removed, and when the extension calls `RecoveredDraft::discard`. A normal close or quit with Save All leaves none.
- **A busy database:** a call waits one second for the file, and then ends as busy, with a `WARN`. Drafts ask again until the file is free: a write waits one second, starts its delay again, and captures the document as it is then, unless the document was saved, edited, or removed meanwhile; a removal and the read at start are tried again after one second, and a removal stops when a newer draft is written under its key. Any other error is not tried again. A quit does not wait for a retry; what is still waiting when the application ends is lost.
- **Given back at the next start:** `ext.on_recovered_drafts(cx, handler)`, called during startup, receives the extension's drafts once, after the extensions are loaded and the files to open are handed over, newest first. Each `RecoveredDraft` has its `key()`, `title()`, and `bytes()`. A draft stays until it is discarded or its document is saved, so a draft the extension ignores is offered again at the next start. A draft that was already written or removed again in this run, while a busy database delayed the read, is left out. Only an enabled extension with a handler gets its drafts; a second handler, or one registered after startup, is refused with an `ERROR`. When there is no data file, startup does not touch the database, and a missing table means no drafts.
- **Not kept:** a draft is the document's bytes and its title, not its path, its selection, or its undo history; the extension restores those from the key if it wants them. There is no setting to turn drafts off, and no total size limit.

## File watching

- `ext.watch_file(cx, path, callback)` watches one file and returns a subscription; dropping it stops the watch. Events arrive on the UI thread in batches, 100 ms after the first change: **Changed**, **Removed**, **Renamed** (old and new path, when the system says so reliably), and **Rescan** (when events were lost).
- YARD watches the file's folder, so a file replaced by an editor's save is still watched; a file deleted and created again is seen again. When the folder itself goes away, the subscription gets **FolderRemoved** once and stays: YARD releases the folder, checks its path again after 5, 10, 20 and 40 seconds, then every 60 seconds, and when a folder is there again it watches it and sends one **Rescan**. If the folder limit is full by then, the watch goes on with the 5-second check instead of being refused.
- **Off the UI thread:** registration, the watcher, batching, and checks of the file all run in the background; folders are shared between subscriptions. Checks run on a reused set of at most 32 named threads (`yard-file-watch-check-<n>`), which end when no watch is left.
- **Limits:** 64 subscriptions per extension and 256 watched folders in the application; beyond them, a typed refusal. Under too many events, subscriptions get one Rescan instead of an unbounded queue.
- **Polling** once a second, on request (`ext.watch_file_polling(cx, path, callback)`), for files on network or virtual drives where the system's events are unreliable; it counts against the same limits.
- **What the system's events can miss:** YARD uses `notify` 9.0.0, which reports the losses older versions dropped as a rescan: a Windows buffer overflow or malformed notification, a macOS FSEvents loss flag on an ancestor folder or the root, and the gap while macOS restarts its stream. A watch whose native watcher cannot start (FSEvents, an inotify walk) logs one `WARN`, stays alive on a check every 5 seconds, and registers again after 5, 10, 20 and 40 seconds, then every 60 seconds; when it succeeds the subscription gets one `Rescan`. A watch that cannot go on at all (for example the folder limit) ends its subscription with `Refused(..)` and one `WARN`, never with `Rescan`; a stopped watcher or a worker thread that cannot start refuses the call itself with `Unavailable`. YARD still checks every natively watched file every 30 seconds, off the UI thread, as a safety net: a different identity (file id), size, or modification time is reported as Changed, and an absent file as Removed.
- **The folder is the one registered:** YARD keeps the identity of the folder it registered (device and file id), not only its path. When the path stops leading to it (a symlink retargeted or removed, the folder replaced or moved), the subscription gets FolderRemoved as if the folder went away, and then watches the folder the path leads to, as above. The system's watcher does not see a link in front of the folder change, so a watch whose path reaches its folder through a symlink or a junction is checked every 5 seconds instead of 30. A moved ancestor folder is seen at once on macOS (FSEvents reports the root's change) and refused on Windows while the folder is watched; on Linux, inotify reports nothing for the watched folder, so the next safety check sees it, within 30 seconds. The quota counts real folders: two paths to one folder are one.
- **A file that is a symlink:** YARD follows the link, up to 8 links deep, and watches the target's folder too, so an edit of the target arrives in the same 100 ms batch. Retargeting the link moves that watch and releases the old folder when nothing else uses it. A cycle or a broken link is not an error: the watch stays on its safety check. A target folder counts once against the folder limit; when the limit is full, it is not watched and the link is checked every 5 seconds. No path of a link or its target is logged.
- **Names as the volume compares them:** on a volume that ignores case, an event for `Memo.note` reaches a watch of `memo.note`; on one that does not, they stay apart. Rename events keep the caller's paths.
- **A rename then a new file with the old name** in one batch gives both: the rename and a Changed for the new file.
- **A slow drive never stalls the others:** checks and polling run with a time limit, on their own, so a disconnected network share delays only its own subscriptions, and a dropped subscription is released at once.
- **Polling** compares identity, size, and modification time; a replacement with the same size and time but another identity is seen; where a volume gives no identity, a same-size, same-time replacement may be missed.
- YARD never reloads a document or changes its path by itself; the extension decides.

## A data folder per extension

- `ext.data_dir(cx)` returns, off the UI thread, `<data>/extensions/ext-<name>/` in the application's data folder, created when first asked for. The `ext-` prefix keeps names such as `con` valid on Windows.
- A symlink or junction in its place is refused, at `extensions` and at `ext-<name>`, as found when YARD checks them. The application's data folder itself is trusted as configured: it may be a link the user chose (as macOS's `/var` is). Another process of the same user changing links between the check and the creation is out of scope: it already has the user's rights. A folder removed while the application is stopped is created again, empty.
- Disabling an extension or removing the application does not delete it; there is no delete call in this slice.

## Logging

| Group | When |
|---|---|
| `recent-record{extension}` | a document is recorded; the list's size after it |
| `recent-open` | an entry is chosen; it ends with a `debug` line carrying `result` (`opened`, `missing`, `unavailable`, `hidden`) |
| `recent-clear` | the list is cleared |
| `document-close-check{documents}` | the documents check runs for a window; it ends with a `debug` line carrying `answer` (`save-all`, `discard-all`, `cancel`) and `outcome` (`saved`, `discarded`, `cancelled`, `kept-open`) |
| `document-drafts-prepare` | the table is made by the first `keep_drafts` |
| `document-draft-write{extension, bytes}` | a draft is captured and written; a write that fails, or a snapshot over the limit, is one `WARN`; a busy one adds a `debug` line that it is tried again |
| `document-draft-delete{extension}` | a draft is removed; a `debug` line carries the number of rows |
| `document-drafts-recover{extension, count}` | an extension's drafts are read at startup; `count` is 0 when there is no data file or table |
| `document-save` | a save asked for by the check runs; it ends with a `debug` line carrying `result` (`saved`, `failed`, `cancelled`); a failed save is one `WARN` with a fixed reason, in the diagnostic log and the trace |
| `file-watch{extension, polling}` | a subscription starts and lives; its registration, checks, batches (at `trace` with counts by kind), and callbacks run inside it; a refusal is an `info` with a fixed reason; a failure that touches several subscriptions is one diagnostic `WARN` and a trace `WARN` in each group concerned |
| `extension-data-dir{extension}` | the folder is resolved or created; a `debug` line says which (`created`, `existing`); a refusal or error is one diagnostic `WARN` with a fixed reason, forwarded into the group |

No path, file name, title, folder name, or system error text appears in any line; `notify`'s own logs are dropped at every level; YARD reports a watcher failure itself, with a fixed reason. The public types print without their paths (`Debug` is redacted). No source in YARD calls a system recent list; a source check enforces it. Window and document ids may appear.

## Tests

- **Recent:** only explicit recording; order and the cap of 20; duplicates; a non-UTF-8 path on Unix; clear and restart; a disabled extension; missing, unmounted, and denied paths; a stale picker entry; reopening through the handler, with no window open; clear racing an open; and no call to any system recent list (a recording seam).
- **Unsaved:** two documents and two extensions in one window; the marker; one prompt with the right titles; escape; saves that succeed, one that fails, an edit during a save; discard followed by a refusing guard; closing one window and the last; quit over several windows; the order with the jobs check.
- **Drafts:** the debounce and the 5-second burst; the oversized snapshot; removal on save, Discard All, remove, and discard; an undo stack's saved state; recovery once per extension, for an enabled extension with a handler, kept until discarded; and a child process aborted (`SIGABRT`) or killed (`SIGKILL`) after a write, whose draft the next start gives back.
- **Watching:** a fake backend and clock: batching, renames paired and not, delete and recreate, lost events, the folder going away, sharing and release, the limits, cancel races, polling; callbacks on the UI thread and file checks off it; one real check in a temporary folder with two atomic replaces.
- **Data folder:** two extensions, absent and recreated, a reserved Windows name, a file in the way, a symlink refused, and an error retried.
- **Logging,** in a file of its own, run 20 times, with planted paths, names, and titles that must not appear.

### The test extension

`examples/documents_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Documents** tab, opened from the Tours list or with **Tours: Open Documents**; it does nothing until the tab is first selected, and `DOCUMENTS_TOUR=<case>` opens the tab on that case at startup. Each run uses a fresh temporary `YARD_HOME`, and the tour touches only files it creates inside it. It never calls the system's recent lists, never opens Finder, Explorer, or a system file dialog, and passes its own temporary paths to the application through buttons.

| Case | What it shows |
|---|---|
| `recent` | Two notes with the same name in different folders and one missing; open them, Open Recent, reopen, the missing one removed, clear, restart with the same home. On macOS, the Dock menu's Open Recent. |
| `unsaved` | Edit two notes; close shows both names; cancel; a save that fails; save; discard on another run and the original bytes. |
| `drafts` | Type in a note until "Draft saved"; "Abort the app"; run again with the same home and Restore or Discard; Save All and Discard All leave no draft. |
| `watch` | Buttons change, replace twice, rename, delete, and recreate a note; the events in a status line; closing the card ends the watch; a polling case. |
| `data` | The extension's folder created on first use, a marker written and read, kept after a restart, created again after removal, and a file in the way. |

## Stages

Done. `yard_shell/documents` (recents, the picker, unsaved documents), `yard_shell/file_watch`, and `yard_shell/extension_data` were written in `src/dev/` and promoted (`00a7623`); production startup installs them. The production parts it changed were stamped after review: `yard_shell/close_guard` (the documents check), `yard_shell/shell` (the File and Dock items and the picker's command, dropped while absent), `yard/menus` (the File item), `command_palette/palette` (the command's label), `yard_app/startup` (the Dock menu, the data folder root, and the installation), `yard_log/diagnostic_log` and `yard_log/lifecycle_trace` (dropping `notify`), and the `yard_shell` locales.

## Parts

- **A:** recent documents and Open Recent.
- **B:** unsaved documents and the close check.
- **C:** file watching.
- **D:** the data folder per extension.
- **E:** the tour.

## Not in this slice

- Writing the system's recent lists and the Windows document jump list, a per-file menu, pinned items, and the Linux shared list.
- Dialog file type filters (until GPUI has them).
- Autosave (a draft is kept, the file is not written), a document shared by several windows, watching whole folders recursively, and a setting to turn history off.
