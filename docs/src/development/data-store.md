# data-store: a queryable store for an application's own data

<p><img src="../images/tours/data_tour.gif" alt="Data: Add two notes and watch the temporary database update the list." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Data store</b>: Add two notes and watch the temporary database update the list.</sub></p>

An application built on YARD keeps records, lists, and history: notes, tasks, a log of what the user did. Today an extension has the node state (`state.json`), its key-value store (`store/<extension>.json`), and the settings, all JSON files read whole into memory, with no query, no transaction, and no way to change their shape over time. This slice gives each extension an SQLite database through the extension handle: its own tables in one file per application, migrations it declares, every request off the UI thread, and the user's data never thrown away when something goes wrong.

The design follows Zed's `db` and `sqlez` (one SQLite file shared by every part of the application, migrations declared per domain and recorded in the database, a writer thread, a key-value table beside the relational ones), read in the research for this slice. Those crates are GPL, so YARD writes its own on [`rusqlite`](https://crates.io/crates/rusqlite) (MIT) with SQLite bundled, so no system library is needed on macOS, Linux, or Windows.

## What an extension writes

```rust
const MIGRATIONS: &[&str] = &[
    r#"CREATE TABLE "notes.items" (id INTEGER PRIMARY KEY, text TEXT NOT NULL)"#,
    r#"ALTER TABLE "notes.items" ADD COLUMN done INTEGER NOT NULL DEFAULT 0"#,
];

pub fn init(cx: &mut App, ext: &yard_shell::Extension) {
    ext.migrate_data(cx, MIGRATIONS);
}

// Later, from a view or an action:
let task = ext.write_data(cx, move |db| {
    db.execute(r#"INSERT INTO "notes.items" (text) VALUES (?1)"#, [text])?;
    Ok(())
});
let items = ext.read_data(cx, |db| {
    let mut query = db.prepare(r#"SELECT id, text, done FROM "notes.items" ORDER BY id"#)?;
    let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    rows.collect::<Result<Vec<(i64, String, bool)>, _>>()
});
```

- **One file per application**, `<data>/data.sqlite`, beside `state.json` and `store/`. The startup gives its path to the shell, as it gives the store folder (`set_data_file`). Release channels (#6) will give each channel its own data folder, so the name has no channel in it.
- **SQL, on the extension's own tables only.** The closure gets YARD's handle `Db`, not rusqlite's connection. `Db` has `execute`, `execute_batch`, `prepare`, `query_row`, and `last_insert_rowid`, with rusqlite's signatures. It has no way to the connection itself, so a closure cannot change a setting that every extension shares. `yard_shell` re-exports `Db`, `DataError`, and `rusqlite` (for parameters, rows, and errors), so an extension adds no dependency. Every table, index, view, and trigger an extension creates or touches is named `"<extension>.<name>"`, the shape of a component ID. An extension's name never has a `.` (YARD's slugs allow only letters, digits, `-`, and `_`), so the owner of a table is always the part before the first `.`, and SQL needs the quotes. The shell checks every statement with SQLite's authorizer: a statement on another extension's table, or on one without its owner's prefix, is refused before it runs, and the closure gets an error. The shell's own table, `"yard.migrations"`, can only be read by the shell.
  - **Allowed on the extension's own tables:** what SQLite allows, including the following.
    - `ALTER TABLE ... RENAME TO` another name the extension owns, and `RENAME COLUMN`.
    - `AUTOINCREMENT`, and `ANALYZE` of its own table.
    - Views and triggers over its own tables.
    - The table-valued functions `json_each` and `json_tree`.
    - Full-text search: an `fts5` virtual table named `"<extension>.<name>"` in `main`, with `MATCH`, `bm25`, `highlight`, and `snippet`. Its `content=` is empty (contentless) or names one of the extension's own tables, kept in sync by the extension's own triggers. Its shadow tables (`_data`, `_idx`, `_content`, `_docsize`, `_config`) can be read by the extension but change only through the virtual table, and dropping it in a later migration drops them. `PRAGMA main.data_version`, which FTS5 reads itself, is allowed: it shows only that the file changed.
  - **Refused**, each as a statement on a table the extension does not own:
    - a view, trigger, or foreign key (`REFERENCES`) that names another extension's table or `"yard.migrations"`;
    - direct writes to `sqlite_master`;
    - an `fts5` table in `temp`, under another extension's name, or whose `content=` names another extension's table or `"yard.migrations"`; every other virtual table module (`fts3`, `fts4`, `fts5vocab`, `rtree`, `dbstat`);
    - `dbstat` and the `pragma_*` functions;
    - `ATTACH`, `PRAGMA` (other than `main.data_version`), `VACUUM`, and transaction statements;
    - `load_extension`;
    - `changes()` and `total_changes()`, which would show another extension's activity on the shared connection.
  - `last_insert_rowid` starts at `0` in every request.
- **Migrations**, in `init`: an ordered list of SQL steps, each run once, in a transaction, recorded in `"yard.migrations"` (`extension`, `step`, `sql`). They only go forward: a step is never undone and never edited after it shipped; a new change is a new step. Requests of that extension wait until its migrations are done. A migration stopped by `Busy` runs again before that extension's next request. A step runs with SQLite's foreign keys off, as Zed's `sqlez` does, so the usual way to change a table (create the new one, copy the rows, drop the old one, rename the new one) keeps the rows of the tables that reference it, and their links. Before a step commits, YARD checks the foreign keys of that extension's tables (`foreign_key_check`); a step that leaves a row pointing at nothing is rolled back like a failing step, and no row is deleted to make it pass. Foreign keys are on again after every step, also when it fails or panics. With foreign keys off, a `DELETE` of parent rows in a step does not cascade: a step that deletes parents deletes their children itself, or it leaves orphans and is rolled back. A declared step is compared with the recorded one as SQL tokens: spaces, line endings, and comments outside string literals and quoted names are not a change; anything else is, including spaces inside a literal or a parameter (`$a::b`). Tokens follow SQLite's own rules: a `--` comment ends only at a line feed or the end of the step, so a lone carriage return does not end it. An extension that never calls `migrate_data` can still read and write tables made by its earlier steps; one without tables gets "no such table" from SQLite.
- **Never on the UI thread.** `read_data` and `write_data` return a `gpui::Task<Result<T, DataError>>`. One writer thread owns the read-write connection and runs every `write_data` and migration in the order they came. `read_data` runs on a small pool of read-only connections beside it (`query_only`, with the same authorizer), as Zed's `sqlez` does, so reads of one extension do not wait behind another extension's writes. Each extension's own requests keep their order:
  - a read waits for that extension's migrations and for its earlier writes;
  - a write waits for its earlier reads. It waits in that extension's own queue, so a slow read of one extension never holds back another extension's writes, migrations, or reads that go through the writer.
  
  A read after an extension created `TEMP` objects runs on the writer's connection, read-only, because those objects live only in that connection. Each request runs in a transaction; a `write_data` closure's transaction that is committed when it returns `Ok` and rolled back when it returns `Err` or panics. The file is in WAL mode with a busy timeout. Only one process opens it: every start takes the profile lock before opening it ([data-folder-lock](./data-folder-lock.md)). On Linux and Windows a second launch first hands its arguments to the running copy and exits; a second copy that cannot do that says it is already running and exits.
- **Quitting** through the application (`yard::Quit`, closing the last window when it quits, or restarting after an update) waits off the UI thread for the requests already queued, and for all pending file saves, at most 3 seconds in all, before it exits. A wait that times out or fails keeps the application open and asks the user to **Retry** or **Quit Anyway** ([close-guard](./close-guard.md)). Retry waits again; it never runs a request a second time.
- **A closure that panics** returns `DataError::Panicked`, and its transaction is rolled back. The panic hook logs only where the panic happened, never its message, which may hold SQL text or values.
- **The key-value store stays as it is.** `store/<extension>.json` keeps its synchronous reads for small values; the database is for data that is queried.

## When something goes wrong, the user's data is kept

| What happens | What YARD does | Logged |
|---|---|---|
| The file is not an SQLite database or is corrupt, found when opening it or later by a connection already open | The file is not touched. Every request of this run returns `DataError::Unavailable`. The user sees the saved-file notice ([data-migrations](./data-migrations.md)). | `ERROR` once in the diagnostic log; in the trace each refused request every time |
| The file cannot be opened for the moment (unreadable, a read-only disk at first open, out of memory, an I/O error) | The file is not touched. That request returns `DataError::Unavailable`; a later request opens it again, at most once a second for each connection, and works once the file can be opened; a migration refused this way runs before that extension's next request, as after `Busy`. When it is the writer's connection, the user sees the saved-file notice ([data-migrations](./data-migrations.md)). | `ERROR` for the first failure of each connection; in the trace each refused request every time |
| The file has more migration steps for an extension than it declares (written by a newer version of the application) | That extension's requests return `DataError::Newer`; its tables are not touched. The other extensions work. | `WARN` once, naming the extension and both step counts |
| A recorded step's SQL differs from the declared one in more than spaces, line endings, and comments (a shipped step was edited) | That extension's requests return `DataError::Migration`. | `ERROR` once: a bug of the application, naming the extension, the step, and where the first difference is, never the SQL |
| A step leaves a row whose foreign key points at nothing | Its transaction is rolled back, the step is not recorded, and the extension's requests return `DataError::Migration`. No row is deleted. | `ERROR` once, with the extension and the step, never a table name or a value |
| A migration step fails | Its transaction is rolled back, the step is not recorded, and the extension's requests return `DataError::Migration`. | `ERROR` once, with the step and SQLite's message |
| The file is locked by another process beyond the busy timeout | That request returns `DataError::Busy`; the next one tries again. | `WARN` |
| A statement on a table the extension does not own | Refused before it runs; the closure gets SQLite's authorization error. | `WARN`: a bug of the extension |
| Any other SQL error in a closure | Returned to the extension (`DataError::Sql`); YARD does not judge it. | `debug` |

| A closure panics | Its transaction is rolled back; the request returns `DataError::Panicked`. | `ERROR` with the panic's location only |

Nothing ever deletes, renames, or replaces `data.sqlite`: this file holds what the user made. (YARD's JSON files follow [data-migrations](./data-migrations.md): an unreadable or newer file is left untouched for the run, and a corrupt one is moved to `.corrupt.bak` before fresh state is saved.)

## Known limits

These are accepted for this slice. Each one that is deferred work has a `TODO` at its place and a YARD issue.

- **The authorizer guards against an extension's bugs, not against hostile code.** An extension is compiled into the application, and could open `data.sqlite` itself with rusqlite.
- **A read closure can write its own tables.** A read runs in a deferred transaction and a write in an immediate one; nothing else separates them.
- **`sqlite_master` is readable.** An extension can read every table's `CREATE` statement, other extensions' included, but not their rows.
- **A view or trigger must come after the tables it names.** It is checked when it is created, so a view over a table that does not exist yet fails, where SQLite alone would accept it.
- **A trigger `UPDATE OF` only generated columns is refused.** It could never fire, and the check cannot see its body.
- **A slow write, or a slow read with `TEMP` objects, holds back every writer.** SQLite has one writer, and a `TEMP` read runs on its connection.
- **Four slow reads at once hold back every other read.** The reader pool has four threads for all extensions.
- **System-initiated quits (Dock Quit, logout, shutdown)** do not go through the application's quit path and still wait at most 200 ms inside GPUI's `on_app_quit`. A write queued behind another process's lock can be cut off there. `TODO(data-store-quit-timeout)`, [YARD#17](https://github.com/Riso-platform-factory/YARD/issues/17).

## With extension-toggle

An extension turned off in the settings ([extension-toggle](./extension-toggle.md)) does not run `init`, so it declares no migrations and makes no requests: its tables, rows, and recorded steps stay as they are, and when it is turned on again its migrations continue from the last recorded step. YARD does not drop the tables of an extension that is no longer in the application's list.

## Logging

- `data-open{file}`: opening the file at the first request or migration, on the database thread: `debug` for WAL mode and the SQLite version.
- `data-migrate{extension, from, to}`: running an extension's new steps, `debug` per step. No group when there is nothing to run.
- `data-request{extension, kind}` (`kind` is `read` or `write`) at `trace`, since an application may make many: how long it waited and ran. The SQL text and the values are never logged, since they are the user's data.
- The `ERROR` and `WARN` lines of the table above, in the diagnostic log. They name the file `data.sqlite`, never its folder or full path.

## Parts

- `yard_data/database`, in the engine crate `crates/yard_data` (`src/database.rs`): the database thread, opening the file, the migration runner, the authorizer, and `DataError`. It depends on `rusqlite` (features `bundled` and `hooks`) and on nothing of GPUI; it hands results back through channels.
- `yard_shell/data`, in `crates/yard_shell/src/data.rs`: `set_data_file`, and `Extension::migrate_data`, `read_data`, `write_data`, which bind the extension's name to its requests and return GPUI tasks; the flush on quit. It adds the methods to `Extension` without changing the production part `yard_shell/shell`, as `yard_shell/file_dialog` did.
- `yard_paths/directories`, in `crates/yard_paths/src/directories.rs`: `Paths::data_file()`, `<data>/data.sqlite`.
- `yard_app/startup` calls `set_data_file` in `app-init`, beside the state and store paths, before any extension's `init`.
- **Acceptance tests**, written before the code by a worker that does not write it, against a temporary file:
  - in `crates/yard_data/tests/`: migrations run once and in order across two opens; a second extension's steps are recorded apart; a newer file refuses only that extension and leaves its rows; an edited step refuses; a failing step rolls back and is not recorded; a write closure that returns `Err` or panics leaves nothing; the authorizer refuses another extension's table, a table without a prefix, and `"yard.migrations"`, and allows the extension's own; a file of random bytes gives `Unavailable` and is byte for byte the same afterwards; a second connection holding a write lock gives `Busy`;
  - foreign keys in migrations: a step that rebuilds a parent table keeps every child row and link with `ON DELETE CASCADE`, `SET NULL`, `RESTRICT`, and `NO ACTION` children; a step that leaves an orphan row is rolled back, not recorded, and gives `Migration`, with every row kept; after a step that succeeds, fails, or panics, a write that breaks a foreign key is refused (foreign keys are on again);
  - an edited step: CRLF, other indentation, and other comments are the same step; another literal, a space inside a literal, another quoted name, or another keyword is an edit; the error names the step and never holds the SQL;
  - a file that cannot be opened for the moment (made unreadable, then readable again) gives `Unavailable`, then works on a later request, for reads and writes, without a restart; a file that is not a database stays `Unavailable` for the run and is byte for byte the same;
  - in `crates/yard_shell/tests/`, with GPUI's test platform: requests run in order after the migrations, off the main thread; quitting waits for queued writes; an extension never reads another one's rows through the handle;
  - in their own files, the groups, fields, and levels above, and that no SQL text or value appears in either log.
- **Test extension** `examples/data_tour`, named in `review.rs` while the parts are under review. In `cargo run -p yard dev` it is the **Data store** tab, opened from the Tours list or with **Tours: Open Data store**; it does nothing until the tab is first selected, and `DATA_TOUR=<case>` opens the tab on that case at startup. With `DATA_TOUR=on` it places a card listing its notes, with **Add note** (adds "Note <n>") and **Mark done** buttons, from two migration steps. The README walks through: add notes, quit, start again (the notes are back); `DATA_TOUR=old`, which declares only the first step (`WARN` newer, the card says the data is from a newer version, the file unchanged); `DATA_TOUR=peek`, which also reads the table of a second extension of the crate (refused, `WARN`); turning `data_tour` off and on in the settings (its notes come back); a file replaced by hand with random bytes (`ERROR`, the card says unavailable, the bytes unchanged); and a second copy started with the same `YARD_HOME` (on Linux and Windows it hands over to the running copy and exits; where it cannot, it says the app is already running and exits; either way it never opens the database).
- **Run by the lead on macOS** with `cargo run dev` and every case. The Linux and Windows runners run the same cases from YARD-testing's `features/data-store/`, since they need only the trace, the file, and the screen.

## Not in this slice

- Moving the key-value store, the node state, or the session into the database.
- Sharing tables between extensions, or declaring that one extension's tables depend on another's.
- Down migrations, backups, export, and encryption of the file (`secrets` keeps credentials, not data).
- A typed query builder or an ORM over the SQL.
