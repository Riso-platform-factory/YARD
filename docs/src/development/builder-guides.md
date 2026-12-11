# builder-guides: guides for building an application, and a worked example

A developer building on YARD finds each engine's contract under `development/`, written for the people who build the platform. `builder-guides` adds, under "Building an Application", one guide per handle API that had only a contract, and one small application in `examples/` that uses them together, so a developer can read working code instead of assembling it from contracts.

The research behind this contract is kept by the lead. Its sources:
- YARD's contracts and production code for each API the guides cover, and `cargo xtask new-app`'s template (`tooling/xtask/templates/new-app`);
- Tauri's guides, Flutter's cookbook, and Qt's examples, for the shape of a guide and of a worked example.

## Part A: the guides

Done (`f108ee6`): storing data, secrets, translations, colors and themes, windows and quitting, the tray, notifications, launch at login, and testing, and a UI kit page for switches, dropdowns, and toolbars; the cache folder is in "Extensions". Each guide was checked against the production code.

## Part B: Pocket Tasks

`examples/pocket_tasks` is a to-do application shaped exactly like what `cargo xtask new-app` creates: a binary crate with `product.toml` (name "Pocket Tasks", identifier `vn.risotech.pockettasks`, scheme `pockettasks`), `build.rs`, `src/main.rs`, `src/menus.rs`, its own extension `tasks` in `extensions/tasks/`, English and Vietnamese catalogs, and tests. It depends on YARD crates with `default-features = false` only, so it uses production code alone, has no stage, and is never in `production.json`. It runs with `cargo run -p pocket_tasks`.

### What it does

- **A list of tasks:** a text field and **Add** (also `enter`) add a task to the end; each row has a checkbox that marks it done and a delete button with the built-in trash icon and a tooltip; an empty list says so. Controls are keyed by the task, not its place in the list, so focus stays on a task when another one goes; each delete button's accessible name names its task ("Delete <title>"), its tooltip stays short.
- **A toolbar:** a dropdown that shows all, open, or done tasks, and **Clear done**, disabled when nothing is done.
- **One change at a time, none lost:** changes are queued and applied in order; a toggle is decided from the task's state when it is applied, not from the frame that was clicked; `enter` and **Add** while a write is running queue the next task instead of dropping it.
- **Storing data** (`storing-data.md`): tasks live in the table `"tasks.items"` (id, title, done, position, created), created by one migration step; every change is a write task, and the view updates from its result. A failed write keeps the list as it was, keeps an unsaved title in the field for a retry, and shows the error in a status line that screen readers announce; a later success clears it. The next launch shows what was saved. Each write reads the whole list back in its transaction: fine for a small list, and the README says so.
- **Settings:** a section `tasks` with `"show_done": true`; turning it off hides done tasks under every filter, applied at once when the file changes.
- **Translations** (`translations.md`): every string comes from the catalogs; the Vietnamese catalog is complete.
- **Windows and quitting** (`windows-and-quitting.md`): while the text field holds text not yet added, the window is marked edited and closing or quitting asks whether to discard it ("Bỏ bản nháp chưa lưu?", **Bỏ bản nháp** / **Hủy** in Vietnamese), with **Cancel** as the prompt's cancel button in every language, so `escape` cancels. A title already submitted is not a draft. Closing the last window and quitting wait for queued writes to finish (the guard's `Wait`); a write that fails then keeps the window open with its status.
- **Tray** (`tray.md`): an icon with "Show Pocket Tasks" and "Quit"; showing brings a live window forward (restoring it when minimized) or reopens one when none is open.
- **UI:** the UI design rules: theme tokens and the spacing scale, `yard_ui` components only, the built-in icons.

### Logging

Its extension logs like any other: `pocket-tasks-load` (the number of tasks read is on its `debug` result, since a group's fields are fixed when it opens), `pocket-tasks-add`, `pocket-tasks-toggle{done}`, `pocket-tasks-delete`, `pocket-tasks-clear-done{count}`, each ending with a `debug` result; a failed write is a `WARN` with a fixed reason in both the diagnostic log and the operation's group. No task title appears in any line.

### Tests

With `yard_test`'s `TestApp` and a fresh home: adding (button and `enter`), empty titles refused, toggling, deleting, filtering, **Clear done**, order kept; the list surviving a restart on the same home; `show_done` applied when the setting changes; the Vietnamese catalog complete and used; the close guard with and without unsaved text; the tray menu set; logging in its own file, run 20 times, with planted titles absent from every line, each result and `WARN` reason checked exactly; changes made faster than writes finish (two adds, toggle then delete, `enter` during a write); a failed write's status, kept draft, the database's contents, and a successful retry; `escape` on the prompt in both languages; tray Show with a live and a minimized window; focus kept on a task after another is deleted; accessible names of the delete buttons and the status.

### Platform gaps it shows

The native prompt focuses its first non-cancel button, so `return` on the draft prompt discards; the prompt API cannot choose the initial focus (`TODO(prompt-initial-focus)`, in `yard_shell`'s prompt). With several windows, a window the close guard already allowed while quitting is not asked again if a draft is typed into it while another window's prompt is open. That is the close guard's (`yard_shell`), to be fixed there (`TODO(close-guard-revalidate)`); the example does not work around it.

### Running it

The example's `README.md` gives the commands (`cargo run -p pocket_tasks`, `cargo test -p pocket_tasks` first) and, for each feature, the guide it follows; it says that an application of one's own lives in `app/<name>/` with its extensions in `app/<name>/extensions/`, never under YARD's `examples/`, and that the tray needs a StatusNotifier host on Linux.

## Stages

Done. Guides are documentation (part A, `f108ee6`), and `examples/pocket_tasks` has no stage (part B, `8580255`). No production part changed; the two gaps above belong to `yard_shell`.

## Parts

- **A:** the guides (done, `f108ee6`).
- **B:** Pocket Tasks (done, `8580255`).

## Not in this slice

- Bundling the example as an installer, syncing tasks, due dates, reminders, and drag to reorder.
