# migrate_tour

A test extension for `data-migrations`. `app/yard/src/dev/review.rs` starts the app with `yard_app::dev::run_with_preparation(…, migrate_tour::init)`, which calls it after tracing starts and before any saved file is read, so the files it writes are there when startup reads them. `cargo run -p yard dev` then runs the app on them.

In `cargo run -p yard dev` it is the **Migrate** tab, which explains each case and has a **Run in its own window** button per case; the tab itself does nothing. With `MIGRATE_TOUR` set, it runs as below, and the tour list does not claim the root. With `MIGRATE_TOUR=<case>`, it writes saved files of a given kind into the app's data folder, in a `migrate-tour-init{case}` group, and the app starts.

It needs an explicit home, so the user's real files are never touched: without `YARD_HOME` it logs `MIGRATE_TOUR needs an explicit YARD_HOME` and writes nothing. Use, for example, `YARD_HOME=/tmp/yard-migrate`. Look at the files under `$YARD_HOME/data/` before and after, with `YARD_LIFECYCLE=info,yard_shell=debug,yard_app=debug,yard_migrate=debug` for the trace.

| Case | It writes | What to look for |
|---|---|---|
| none | nothing | No `migrate-tour-init`. |
| `MIGRATE_TOUR=newer` | `state.json` and `window.json` with `"version": 99` | One warning toast "Some saved files are from a newer version or could not be read. They were left untouched." with "Show folder", which opens the data folder. A `WARN` per file, and one `save skipped` `INFO` per file. After quitting, both files are byte for byte what the tour wrote. |
| `MIGRATE_TOUR=newer`, with `"language": {"locale": "vi"}` in `config/settings.json` | the same | The toast in Vietnamese: "Một số tệp đã lưu thuộc phiên bản mới hơn hoặc không đọc được. Chúng được giữ nguyên." with "Mở thư mục". |
| `MIGRATE_TOUR=corrupt` | `state.json` that is not JSON | No toast. `state.json.corrupt.bak` holds the tour's bytes, a `WARN` says the file was moved aside, and after quitting `state.json` is a fresh `"version": 1` file. |
| `MIGRATE_TOUR=old` | `state.json` with `"version": 0` | The same as `corrupt`: version 0 is not a version. |
| `MIGRATE_TOUR=clean` | removes `state.json` and `window.json` | The app starts as on a first run, with no toast. |

The other saved files (`layout.json`, `layouts/<name>.json`, `session.json`, and `store/<extension>.json`) follow the same rules. Their tests are in `crates/yard_app/tests/data_migrations*.rs`.
