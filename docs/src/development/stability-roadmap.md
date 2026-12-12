# Stability roadmap (phase 3): a platform others can build on

## Goal

Phase 2 (the [platform roadmap](./platform-roadmap.md)) gives YARD its features. Phase 3 makes it a base that other people can build an application on without being broken by every change.

The work comes from an independent architecture review of 2026-12-01. It was done by a reviewer who had not built YARD, from the code at `577af0a`. Its verdict: the small engines are well made, but the platform as a whole is not yet a safe base for someone else's application. There are three reasons:
- It has no stable surface.
- Its centre is one 10,000-line module, with an implicit "current window".
- Its checks are narrower than they look.

## How this roadmap is followed

- **Order:** rows run in the order of the table. The reviewer's order is:
  1. the licence notice first;
  2. then the shell and its API, before any application is written on the current shape;
  3. then versions, because the first tag should be of the API YARD means to keep.

  The persistence and verification rows can run beside them.
- **Process:** each row follows Workflow B in `AGENTS.md`.
- **Refactors:** a refactor that only moves code is stamped as moved once `S12` lands. Until then, it is shown to the user as a move.

## Rows

Status is one of `planned`, `decision` (waits on the user), or the statuses of the platform roadmap.

| # | Slug | What it does | Review | Size | Needs | Status |
|---|---|---|---|---|---|---|
| S1 | `gpl-notice` | Says on the first page of the builder's docs, and in the generated application's `README.md`, that an application built on YARD is GPL-3.0-or-later while `yard_ui` links Zed's `ui` and `theme`. Records whether a non-GPL UI kit is a goal. | §5.1 | S | none | done: the notice is in Getting Started and the new-app `README.md`; a non-GPL UI kit is not a goal for now (the user, 2026-12-12) |
| S2 | `shell-split` | Splits the part `yard_shell/shell` (about 13,000 lines) along the seams it already has: registry, window state, layout runtime, containers (split, tabs, drag and drop), item slots, routing (URLs, files), stores (state file, extension store), and the extension handle. Each becomes a part of its own. No behaviour changes. | §1.1 | L | none | planned |
| S3 | `explicit-window` | Every per-window call takes the window (`&Window`, or a `WindowHandle` in async code): `set_props`, `remove`, `move_node`, `set_hidden`, zoom, `node_bounds`, `is_hidden`, and the rest. The ambient "current window" becomes private to code that runs inside a window callback. | §2.1 | L | S2 | planned |
| S4 | `api-results` | Layout and registration calls return `Result<_, LayoutError>` and keep their logging. Typed ids at the public surface (`NodeId`, `ComponentId`, `SlotName`). One reserved-name list, checked when an extension is created (adding `update`, `theme`, `accessibility`, `language`). One namespacing rule for components, nodes, items, views, and pages. `yard_settings::try_get` beside `get`. | §2.2, §2.3, §2.6 | M | S3 | planned |
| S5 | `extension-crate` | Moves the extension handle to a small crate (`yard_extension`, with a public `name()`), and the OS services (tray, autostart, secrets, notifications, external open, single instance) to `yard_os`. Each adds its methods through an extension trait. `yard_shell` keeps windows and layout, and `yard_update` no longer depends on the whole shell. | §1.2, §1.3 | L | S2 | planned |
| S6 | `per-window-contributions` | A bar item's text and visibility can differ per window. View, item, and page texts take a closure or a catalog key, so they follow a live language switch. | §2.4, §6 | M | S3 | planned |
| S7 | `window-kinds` | Decides whether window kinds are in scope: a preferences or inspector window beside the main one, each with its own root, toasts, modals, and session restore. | §2.5 | M | S3 | decided (the user, 2026-12-12): not now; one window kind, Settings stays a page in the main window, and a row of its own when an application needs another kind |
| S8 | `layout-compaction` | Compacts the saved layout's operation log on save. It drops operations on removed nodes, keeps the last props per key, and cancels hide/show pairs. The write moves off the UI thread. The retired-anchor replay becomes migration step 1→2, and the shim in the shell goes. | §3.1 | M | S2 | planned |
| S9 | `save-queue` | One save-queue type for the session, the state file, and the extension stores. Node state goes inside each window's session entry, or the windows get a stable id. Pending writes are joined after the run returns, not inside GPUI's 200 ms quit window. | §3.2 | M | S2 | planned |
| S10 | `data-folder-lock` | An advisory lock in the data folder on every system. A second process on the same folder forwards and exits, or runs with saved files read-only. macOS has no single-instance guard today. | §3.3 | M | none | planned |
| S11 | `settings-lenient` | Parses `settings.json` and `keymap.json` as JSON with comments and trailing commas, as Zed does. Shows a toast when the file cannot be read. Watches the file instead of polling. Plans the layer model (defaults, managed policy, user) that #36 `managed-config` needs. | §3.4 | M | none | planned |
| S12 | `ledger-coverage` | `production.json` also fingerprints each crate's `Cargo.toml`, `build.rs`, assets, and locales, plus the templates and `Cargo.lock`. A stamp can record "moved, content unchanged". The staging indirections left in production code are removed: the `dead_code` allowances, the type-erased HTTP slot, `run_with_preparation`, and the dev hooks in crate roots. Promotion gains a step that removes them. | §4.3, §4.5, §4.6 | M | none | planned |
| S13 | `tooling-stage` | Either promotes `new-app`, `update`, and `bundle` (including signing) to production, or states in `AGENTS.md` that `tooling/` has no stage. | §4.4 | S | none | decided (the user, 2026-12-12): `tooling/` has no stage; `AGENTS.md` and the docs say so, and the stage check and `xtask`'s `dev/` folder follow |
| S14 | `zed-pin-procedure` | Writes the procedure for moving the GPUI/Zed pin, and runs it once: move the pin, fix `yard_ui`, walk the "waits on GPUI" list, and run the three systems. The pinned revision goes into the ledger. Theme keys that use Zed's internal names in users' files get a YARD name. | §5.2, §5.3 | L | S12 | planned |
| S15 | `release-tags` | Tags releases. `cargo xtask update` takes the newest tag by default. A changelog has a "breaking" section per tag. Public APIs of `yard_shell`, `yard_app`, and `yard_ui` are marked stable or unstable in rustdoc, with unstable items behind a feature. A `yard_app::prelude` re-exports the GPUI types an application needs. | §8.1 | M | S3, S4 | planned |
| S16 | `standalone-app` | A second shape for an application: its own repository, depending on YARD's crates by git tag, beside today's copy of the monorepo. | §8.2 | M | S15 | planned |
| S17 | `three-system-checks` | Runner checks on macOS, Linux, and Windows again, even a small set: build, `cargo test -p yard_shell`, start the sample, open and close a window. Adds a native probe of the window chrome per system and a two-process test for saved files. | §7.3 | M | none | decided (the user, 2026-12-12): Linux and Windows run in the public YARD-testing repository (free runners), macOS on the lead's machine |
| S18 | `logging-tests-merge` | Moves logging tests onto `capture_trace` and merges them into one test binary per crate. They assert on group names, fields, and levels, not on message text. | §7.2 | M | none | planned |
| S19 | `docs-drift` | Brings the docs back in line with the code: `getting-started.md` and the template, closing the last window on macOS, the crate list, and the store's unsupported-version rule. Opening a window no longer panics on a bad saved display. | §3.5, §8.4 | S | none | planned |

## Decisions the user owns

- **S1:** whether non-GPL applications are a goal, which would need a `yard_ui` back end without Zed's GPL crates (decided 2026-12-12: not for now; YARD keeps Zed's GPL UI). The notice itself does not wait.
- **S7:** whether window kinds are in scope (decided 2026-12-12: not now).
- **S13:** whether tooling has a stage (decided 2026-12-12: no).
- **S17:** how runner checks come back while the Actions quota is short (decided 2026-12-12: in YARD-testing).

## Source

The full review is kept outside the repository, with the lead. Each row's "Review" column names its section. Findings the review marked "well designed" are not rows. They include:
- atomic writes;
- the never-overwrite-a-newer-file rule;
- the migration engine;
- the settings writer's compare-and-swap;
- product config and packaging;
- namespaces claimed before extension code runs.
