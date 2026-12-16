# Roadmap

YARD is organized into focused engines, all in production. This page summarizes them and lists what waits by need or is not yet scheduled.

Platform features are tracked in the [Platform Roadmap](./platform-roadmap.md).

## The Engines

| Engine | Crates | Role | State |
|---|---|---|---|
| Product build config | `yard_build_config`, `yard_product` | Product identity (`name`, `version`, `identifier`, `url_scheme`, `icon`, `update_url`, `[release]`), build script, and derived names | production |
| Log | `yard_log` | Diagnostic log (`<Name>.log`) and lifecycle trace (`lifecycle.jsonl`) | production |
| Files | `yard_paths` | Platform directories, `<NAME>_HOME`, file names, and atomic writes | production |
| Startup | `yard_app` | Initialization sequence: logs, single instance, engines, extensions, session restore, updates; the sample `app/yard` keeps only its composition (application value and extensions) | production |
| Layout | `yard_layout`, `yard_shell` | Per-window component tree, splits, tabs, drag-and-drop, sizing, snap-hide, contexts, item slots, named layouts, user layers | production |
| Settings | `yard_settings`, `extensions/settings_editor` | Typed JSON sections in `settings.json`, extension sections, live reload, atomic writes, value checks before writing, and the in-app Settings editor | production |
| Data | `yard_data`, `yard_migrate` | The application's SQLite database (one owner thread, per-extension tables and migrations) and versioned migrations of the saved JSON files | production |
| Network | `yard_http` | The shared HTTP client (system certificates, proxy setting), WebSocket and server-sent events | production |
| Translations | `yard_i18n` | String catalogs per extension, the app's languages, live language switch, locale formats | production |
| Testing | `yard_test` | Headless test kit for extensions: a booted test app, log and trace capture | production |
| Theme | `yard_ui` | Colors, system appearance, user themes, UI font, UI density, theme list | production |
| UI kit | `yard_ui` | Base components wrapped from Zed's `ui` and GPUI, plus `examples/ui_gallery` | core components in production; additional components by need |
| Keymap | `yard_keymap`, `yard_shell`, `extensions/command_palette` | Focus, directional focus, actions, default keys, extension actions, `keymap.json` with live reload, command palette | production |
| Window | `yard_shell`, `yard_ui` | Frame (title bar, body, status bar), drawn controls on Linux and Windows, modals, toasts, prompts, menus, multiple windows, bounds and session restore | production |
| State | `yard_state`, `yard_shell` | Per-node state (`state.json`), debounced saves, tab/zoom view state, per-extension key-value store | production (`item-state` waits by need) |
| Packaging, scaffolding, and updates | `tooling/xtask`, `yard_update`, `yard_shell` | `cargo xtask new-app`, `cargo xtask bundle` (macOS, Linux, Windows, signing), custom URL schemes, single instance, macOS update check and install | `yard_update` and URL handling in production; `xtask` scaffolding and bundling in `dev` |

Not engines of the platform: projects, file trees, editors, terminals, git, and search belong to applications built on YARD as extensions.

## Features Waiting by Need

Features marked "by need" wait for their first real user before being designed and built.

| Engine | Slug | What it adds | Waits for |
|---|---|---|---|
| State | `item-state` | Persist state per item-slot copy | The first extension that needs it |

## Later Ideas (Unscheduled)

Items noted across engine roadmaps that are not yet scheduled:

- **Layout:** single-operation undo; replacing a node's component; wrapping a node; edit mode with outlines and slots; collapsible accordion container; per-extension mutation permissions; per-project layouts; dragging non-tab nodes; animations.
- **Settings:** comments and trailing commas in `settings.json` (stability roadmap S11); per-project override files; key migration on rename.
- **Theme:** per-color `theme_overrides` in settings; additional bundled theme families (Ayu, Gruvbox); named syntax colors; file-type icon themes.
- **Keymap:** base keymaps for other editors and Vim modes; keymap editor UI; key-chord continuation popup; keyboard commands to resize splits and move nodes.
- **Window:** macOS window tabs; dragging nodes between windows.
- **Packaging and platform:** a command-line launcher opening files or folders in the running instance. Platform features are in the [Platform Roadmap](./platform-roadmap.md).
