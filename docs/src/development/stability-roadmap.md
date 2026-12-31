# Stability roadmap (phase 3): a platform others can build on

## Goal

Phase 2 (the [platform roadmap](./platform-roadmap.md)) gives YARD its features. Phase 3 makes it a base an application can be built on without losing its user's work or being broken by every change.

Rows come from two reviews of the design, an architecture review and a review of the whole design, and from the user. The "Review" column gives each row's section or finding id (R1, D2, P1, and so on), or "user".

## Decisions

- **No release.** The first application is built locally and used to find and fix YARD's bugs. Nothing is published, signed, or updated automatically.
- **No paid developer accounts**, for Apple or for Windows. No notarization, Developer ID, or store submission.
- **YARD-testing runs Linux and Windows only.** macOS is checked on the lead's machine.
- **Work safety before restructuring.** Saved data, in-app Settings, and privacy come before the shell split. S2 is not a prerequisite of S3, S8, or S9.

## How this roadmap is followed

- **Order:** rows run in waves. Waves 0 to 2b are done, so the first local end-app can start; the waves after them run beside it.
  1. **Wave 0–1 (done):** the first batch of fixable YARD issues, then S24 to S27, S10, and S19.
  2. **Wave 2 (done):** the remaining batches of fixable issues, with S33 and S34.
  3. **Wave 2b, tabs and showcase (done):** S43, S44, S45, S46, and S47.
  4. **Wave 3, the user's work (in progress: S9, S11):** S9, S28, S3, S4, S6, S29 to S32, S11.
  5. **Wave 4, checks:** S17, S20 to S23, S18.
  6. **Wave 5, structure:** S2, S5, S8, S12, S13, S35 to S37. S14 was moved ahead of it, to core round 2 below.
  7. **Deferred while nothing is released:** S15, S16, S38 to S42.
- **Process:** each row follows Workflow B in `AGENTS.md`.
- **Refactors:** a refactor that only moves code is stamped as moved once `S12` lands. Until then, it is shown to the user as a move.

## Fixing the core against Zed

A review of YARD's core against Zed (2026-12-22) found 254 problems and 70 refactors. Each is in a YARD issue that says "From a review of YARD's core against Zed", with a checklist when it groups several. They are fixed in core rounds, numbered C0 to C8 so they are not confused with the waves above. A refactor goes with the round that fixes the same code, so no file is changed twice.

| Round | What | Issues | Status |
|---|---|---|---|
| C0 | Coding rules in `AGENTS.md`, lints, and build profiles | #200 | done: the 18 coding rules are in `AGENTS.md` ("Writing the Code"); dev and release keep line tables, with a `dbg` profile for a debugger; `clippy.toml` refuses blocking calls outside tests (#223 lists those on the UI thread); bundles keep debug info and publish the symbols beside each package (`.dSYM`, PDB folder) |
| C1 | Bugs to fix at once: a migration that deletes child rows, two panics that end the app, typed numbers and dates that are dropped, palette search without accents, the Linux proxy | #126, #127, #131 to #133, #140 to #142, #148, and items of #165, #166, #169, #171, #188, #196, #197, #199 | done |
| C2 | The GPUI pin move (S14) | #199, #160 | in progress: the pin, the privacy filter's crate names, test loggers before `main`, asynchronous `open_window`, and Zed's crate patches are done; known breaks, one check for Zed's element types (#122 closed), the upstream notes walked at the new pin, saved window bounds and the UI gallery checked, the [pin procedure](./zed-pin-procedure.md) written (#199 closed), and YARD names for the two theme colour keys that named Zed's editor (`content_background`, `content_foreground`, with the old names as aliases); left is #160 |
| C3 | Saving and settings (S9, S11) | #95, #118, #169, #170, #172, #173, #186, #188 | in progress: quit waits for saves, one save queue, layout saved in the background, JSONC, one wrong field keeps its section, files read off the UI thread, settings written off the UI thread with one write result (#170, #118 closed), a broken `settings.json` told and repaired in the app with a backup, renamed settings fields and actions read under their former names (#186 closed), full-text search tables (`fts5`) for an extension's own data (#169 closed), a run that did not end cleanly, a size limit for the trace, Copy System Information, and hangs and frame timing in the local log (#173), file watches that survive a removed folder and follow symlinks on reused check threads, and drafts of unsaved documents kept across a crash (#172 closed); left is #173 item 6 (one `report_error`, adopted as parts change) |
| C4 | Lists and text editing | #107, #108, #114, #115, #134 to #138, #149 to #151, #182, #183, #191, #193 | in progress: a drag after a double or triple click goes on by words or lines, a double-click at a word's edge takes the word, and Backspace and Delete group into one undo step (#149 to #151 closed); VirtualList, DataTable, and TreeView reveal the active row with the least scroll and only for the user's own moves, and keep the rows in view when data changes (#107, #134 to #137 closed); every selection change in TextInput and TextArea takes one path that counts direction and affinity, wakes the caret, moves the IME anchor, and reveals only when its caller asks (#114, slice 1 of 5); an edit names its origin, which decides both the undo step and whether completion may open, in place of a flag set before the call (#114, #115, slice 2); TextInput and TextArea share one caret blink, whose timer runs only while the field has focus, and one definition of the word classes (#114, slices 3 and 4); one function works out what a deletion removes for both, word deletion stops at a line break and at a run of spaces, and the missing deletion and clipboard keys are there (#114, #115, slice 5); a drag ends when its button is no longer held, an input method's range counts from its marked text, one rule cleans every text that enters a field, and a selection without focus is drawn at half its opacity (#191, items 3, 7, 11, 12); VirtualList follows the end through one state (following, reading a tall last row, paused) and keeps a row's height while it is remeasured, and Enter or a double click opens a DataTable row (#108, #138 closed); TreeView takes small edits (insert, remove, rename, move) in one call with one rebuild, and a loaded lazy branch keeps its children when its parent is replaced (#183, second finding); a wheel event never jumps over VirtualList rows that were not measured, and the keys read a row taller than the view before they move on (#182, findings 1 to 3); an application adds its own items to the menu of a DataTable or TreeView row, for the rows the menu acts on (#183, first finding) |
| C5 | Tabs, panes, modals, and error messages | #90 to #92, #96, #111, #139, #143 to #147, #159, #161 to #164, #196, #198 | planned |
| C6 | Themes, images, and OS services | #103, #128 to #130, #152, #157, #160, #166, #174 to #176, #180, #181 | in progress: images load with separate network and decode limits, cache responses with a named `Vary`, and decode photos up to 64 MP scaled to the result limits (#128 to #130 closed); hosts can be reached without the proxy (`network.no_proxy`), and a body that stops arriving ends after 60 seconds (#180, first and third findings); a stream tries every route of the system's answer, goes on after a proxy that is away for a moment, and adds its jitter after the limit (#181, first, third, and fourth findings) |
| C7 | Code base and performance (S2, S3, S18) | #93, #94, #102, #106, #109, #110, #112, #113, #115, #116, #119, #121, #123, #124, #173, #197, #201 | in progress: the table and the tree share one row selection, and the table's rows live in one model (#109 closed); most of the refactors are left |
| C8 | What applications need | #159, #161, #166, #169, #172, #177, #181, #183, #184, #187, #189, #191, #198, #203, #204 | planned; the new controls of #165 and shortcuts in the app (#188) are done |
| Beside | Requirements for the contracts of #86 to #89 | #125, #153 to #156 | planned |
| Later | Small findings, fixed with the code they touch | the remaining items of the issues above | — |

## Rows

Status is one of the statuses of the platform roadmap.

| # | Slug | What it does | Review | Size | Needs | Status |
|---|---|---|---|---|---|---|
| S1 | `gpl-notice` | Says on the first page of the builder's docs, and in the generated application's `README.md`, that an application built on YARD is GPL-3.0-or-later while `yard_ui` links Zed's `ui` and `theme`. | §5.1 | S | none | done |
| S2 | `shell-split` | Splits the part `yard_shell/shell` (about 13,000 lines) along the seams it already has: registry, window state, layout runtime, containers (split, tabs, drag and drop), item slots, routing (URLs, files), stores (state file, extension store), and the extension handle. Each becomes a part of its own. No behaviour changes. | §1.1 | L | none | planned |
| S3 | `explicit-window` | Every per-window call takes the window (`&Window`, or a `WindowHandle` in async code): `set_props`, `remove`, `move_node`, `set_hidden`, zoom, `node_bounds`, `is_hidden`, and the rest. The ambient "current window" becomes private to code that runs inside a window callback. | §2.1, A1 | L | none | planned |
| S4 | `api-results` | Layout and registration calls return `Result<_, LayoutError>` and keep their logging. Typed ids at the public surface (`NodeId`, `ComponentId`, `SlotName`). One reserved-name list, checked when an extension is created (adding `update`, `theme`, `accessibility`, `language`). One namespacing rule for components, nodes, items, views, and pages. `yard_settings::try_get` beside `get`. | §2.2, §2.3, §2.6 | M | S3 | planned |
| S5 | `extension-crate` | Moves the extension handle to a small crate (`yard_extension`, with a public `name()`), and the OS services (tray, autostart, secrets, notifications, external open, single instance) to `yard_os`. Each adds its methods through an extension trait. `yard_shell` keeps windows and layout, and `yard_update` no longer depends on the whole shell. | §1.2, §1.3 | L | S2 | planned |
| S6 | `per-window-contributions` | A bar item's text and visibility can differ per window. View, item, and page texts take a closure or a catalog key, so they follow a live language switch (a view's title already does, with `View::title_key`). | §2.4, §6 | M | S3 | planned |
| S8 | `layout-compaction` | Compacts the saved layout's operation log on save. It drops operations on removed nodes, keeps the last props per key, and keeps hide and show operations whose replay changes the result. Compaction is accepted only when replay gives the same layout. The write moves off the UI thread. The retired-anchor replay becomes migration step 1→2, and the shim in the shell goes. | §3.1, D6 | M | S9 | planned |
| S9 | `save-queue` | One save-queue type for the session, the state file, and the extension stores. Quit waits for the pending writes and checks their results before the system ends the process; a failed write keeps the app open with a retry. Joining after the run returns is not enough: AppKit does not run code after its event loop on a normal quit. | §3.2, D2 | M | none | in progress: quit, last window and update restart done ([Data store](./data-store.md)); Dock, logout and shutdown wait for [YARD#17](https://github.com/Riso-platform-factory/YARD/issues/17) |
| S10 | `data-folder-lock` | An advisory lock in the data folder on every system. The lock is taken before migrations, log setup, and extensions start. A second process on the same folder forwards its request and exits; there is no shared read-only mode. | §3.3, D1 | M | none | done: [data-folder-lock](./data-folder-lock.md) |
| S11 | `settings-lenient` | Parses `settings.json` as JSON with comments and trailing commas, as Zed does, and the app's writes keep the comments and every byte outside the edited value. `keymap.json` stays strict JSON until its editor can keep comments on write. Shows a toast when the file cannot be read. Watches the file instead of polling. In-app repair is S33. | §3.4 | M | none | in progress: JSONC read and write, one wrong field keeping its section, reads and writes off the UI thread, the toast and in-app repair for an unreadable file, and renamed fields ([#186](https://github.com/Riso-platform-factory/YARD/issues/186), closed) done; watching instead of the once-a-second check is left |
| S12 | `ledger-coverage` | `production.json` also fingerprints each crate's `Cargo.toml`, `build.rs`, assets, and locales, plus the templates and `Cargo.lock`. A stamp can record "moved, content unchanged". The staging indirections left in production code are removed: the `dead_code` allowances, the type-erased HTTP slot, `run_with_preparation`, and the dev hooks in crate roots. Promotion gains a step that removes them. | §4.3, §4.5, §4.6 | M | none | planned |
| S13 | `tooling-stage` | `tooling/` has no stage: the stage check skips it, and `xtask`'s code moves out of `dev/` and drops its `dev` feature. | §4.4 | S | none | planned |
| S14 | `zed-pin-procedure` | Writes the procedure for moving the GPUI/Zed pin, and runs it once: move the pin, fix `yard_ui`, walk the "waits on GPUI" list, and run the three systems. The pinned revision goes into the ledger. Theme keys that use Zed's internal names in users' files get a YARD name. | §5.2, §5.3 | L | none: the core review moved it ahead of S12 | in progress: GPUI is `zed-industries/gpui` `ae352876` with Zed `51241d4560`, moved by the [procedure](./zed-pin-procedure.md) ([#199](https://github.com/Riso-platform-factory/YARD/issues/199)); the two theme colour keys that named Zed's editor are `content_background` and `content_foreground`, with the old names as aliases ([theme-color-registry](./theme-color-registry.md)); left is the ledger entry, which waits for S12 |
| S15 | `release-tags` | Tags releases. `cargo xtask update` takes the newest tag by default. A changelog has a "breaking" section per tag. Public APIs of `yard_shell`, `yard_app`, and `yard_ui` are marked stable or unstable in rustdoc, with unstable items behind a feature. A `yard_app::prelude` re-exports the GPUI types an application needs. | §8.1 | M | S3, S4 | deferred: nothing is released |
| S16 | `standalone-app` | A second shape for an application: its own repository, depending on YARD's crates by git tag, beside today's copy of the monorepo. | §8.2 | M | S15 | deferred: nothing is released |
| S17 | `three-system-checks` | Runner checks on Linux and Windows in the public YARD-testing repository (macOS on the lead's machine): build, `cargo test -p yard_shell`, start the sample, open and close a window, a native probe of the window chrome per system, and a two-process test for saved files. | §7.3 | M | none | in progress |
| S18 | `logging-tests-merge` | Moves logging tests onto `capture_trace` and merges them into one test binary per crate. They assert on group names, fields, and levels, not on message text. | §7.2 | M | none | planned |
| S19 | `docs-drift` | Brings the docs back in line with the code: `getting-started.md` and the template, closing the last window on macOS, the crate list, and the store's unsupported-version rule. Opening a window does not panic on a bad saved display. | §3.5, §8.4 | S | none | done: [docs-drift](./docs-drift.md) |
| S20 | `runner-all-features` | The features checked once in the backfill join the list run on every push, on Linux and Windows. Results are written back to their issues. | — | M | none | planned |
| S21 | `runner-visual-checks` | Runner checks read text colour and contrast in screenshots, not only logs and single pixels: one helper for every tour. | — | M | none | planned |
| S22 | `hand-tests-to-runner` | Every hand-test item the runner can do becomes a runner case. Only what needs a real desktop stays with a person. | — | M | none | planned |
| S23 | `wayland-runner` | One Linux job runs a small set of cases under a headless Wayland compositor. | — | M | none | planned |
| S24 | `starter-tests` | The starter's tests compare the current action names (`yard::Undo`). The test that generates, builds, and tests a new app runs instead of being ignored. | Q1 | S | none | done |
| S25 | `starter-settings` | A new app and Pocket Tasks include the settings editor, removable, with a Settings menu entry and Cmd/Ctrl+,. Pocket Tasks registers one editable setting. User settings files get no `$schema` key. | P2 | M | none | done: [starter-settings](./starter-settings.md) |
| S26 | `proxy-credentials` | The proxy setting refuses a URL with a username or password. A saved value that has one is found and never shown. | P1 | M | none | done: [proxy-credentials](./proxy-credentials.md) |
| S27 | `log-privacy` | Notification titles and tags stay out of logs. Dependency log lines that carry a dropped URL are filtered. Checked with fake private strings in the real log file. | Q2 | S | none | done: [log-privacy](./log-privacy.md) |
| S28 | `window-identity` | Session and state use durable window ids in one snapshot, not matching by position. Old files that do not match keep their originals and drop the uncertain links. | D3 | L | S9 | planned |
| S29 | `schema-handle` | A data handle is bound to its declared schema, version 0 included, and checks the stored version before use. The migration result reaches the app. | D4 | M | none | planned |
| S30 | `save-failure-visible` | A store that cannot be written (newer file, failed backup, corruption) reports a read-only state to the app and the user instead of looking saved. Backups do not overwrite each other. | D5 | M | none | planned |
| S31 | `required-extensions` | The disable list cannot remove a required extension. Dependencies are checked before initialization, with a recovery start. | A2 | M | none | planned |
| S32 | `name-preflight` | Every extension's claimed names (settings, catalogs, `update` and `updates`, prefixes) are checked before any initializer runs, with structured errors. | A3 | M | none | planned |
| S33 | `settings-sources` | The editor knows where each value comes from: an override or the default, valid or not, locked and why. Reset follows the override; an optional boolean can follow the system; a broken section is repaired in the app without touching other values. | P3 | M | none | done: [settings-page](./settings-page.md) |
| S34 | `settings-screen-reader` | Settings fields expose their help, errors, and invalid state to screen readers. Linux gets text runs and selection. The palette announces its highlighted command. | U1 | L | none | done: [settings-screen-reader](./settings-screen-reader.md) |
| S35 | `app-locales` | The app declares the languages it supports. One extension's catalog no longer offers its language for the whole app. | U2 | M | none | planned |
| S36 | `extension-colors-forced` | Extension colours come in foreground and background pairs under forced colours, and meaning never rests on colour alone. | U3 | M | none | planned |
| S37 | `profile-identity` | Data folders follow the product identifier, not its display name, so a rename keeps the data. | R3 | L | none | planned |
| S38 | `update-publisher-check` | The macOS updater checks the publisher's code requirement, not only a valid signature. A feed without a verifier only notifies. | R1 | L | none | deferred: nothing is released; done first if the updater is ever turned on |
| S39 | `update-restart-guard` | Restart after an update goes through the close guard, as Quit does. | R2 | M | none | deferred: only reachable from the updater's toast |
| S40 | `update-setting-truth` | The update setting shows only when an updater runs, and turning it off stops it. | P4 | M | none | deferred: nothing is released |
| S41 | `release-features` | A release build uses the app's own features and the lock file, and writes a build manifest. | R4 | M | none | deferred: nothing is released |
| S42 | `required-policy` | Managed policy can be required for chosen operations, and a policy that cannot be read is reported. | P5 | M | none | deferred: no managed deployment |
| S43 | `page-tabs` | Every open page (Settings included) is a tab in the middle of the title bar, closable, switched by click and keys, remembered in the session. The middle of the title bar belongs to the tabs, and Escape does not close a page. | user | M | none | done: [page-tabs](./page-tabs.md) |
| S44 | `settings-groups` | Settings arranged as Orca arranges its own: a side bar with search and grouped pages, each page with a breadcrumb, a description, and sub-groups in framed cards of rows; "Advanced" folds rare settings; Accessibility gets its page. | user | M | S43 | done: [settings-groups](./settings-groups.md) |
| S45 | `tour-tabs` | `cargo run -p yard dev` opens one window; each tour opens as a page with its tab and acts only when opened or when its buttons are pressed. Tours about the window or startup run in their own window from their tab. Variables still open their tab, so the runner keeps working. [Tour Tabs](./tour-tabs.md) | user | L | S43 | done: [tour-tabs](./tour-tabs.md) |
| S46 | `tour-gifs` | `examples/screenshot` records each tour's storyboard off screen into `docs/src/images/tours/<tour>.gif`, shown at the top of the feature's page and on a Tours page, as the README shows the sample app. [Tour GIFs](./tour-gifs.md) | user | L | S45 | done: [tour-gifs](./tour-gifs.md), [Every tour, recorded](../tours.md) |
| S47 | `tours-sidebar` | Only pages have tabs: the root has none, and with no page open the title bar shows the window's title. The tour list becomes a left side bar view with its Activity Bar icon; each tour opens its page and tab from it. [Tours Side Bar](./tours-sidebar.md) | user | M | S43, S45 | done: [tours-sidebar](./tours-sidebar.md) |

## Not in scope

- A non-GPL UI kit: YARD keeps Zed's GPL UI.
- Window kinds (a preferences or inspector window with its own root): there is one kind of window, and Settings is a page, shown as a tab, in the main window. A row of its own when an application needs another kind.

## Source

Both reviews are kept outside the repository, with the lead. Each row's "Review" column names its section or finding id. Findings the review marked "well designed" are not rows. They include:
- atomic writes;
- the never-overwrite-a-newer-file rule;
- the migration engine;
- the settings writer's compare-and-swap;
- product config and packaging;
- namespaces claimed before extension code runs.
