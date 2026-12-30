# Storing Data

An extension keeps its records in the application's SQLite database, `<data>/data.sqlite`, in tables only it can reach. YARD runs every request on one database thread, so the UI never waits on disk.

## Tables and Migrations

Declare the schema once, in `init`, as an ordered list of steps. A table is named `"<extension>.<name>"`:

```rust
use gpui::App;
use yard_shell::Extension;

fn init(cx: &mut App, ext: &Extension) { // registered as "notes"
    ext.migrate_data(cx, &[
        r#"CREATE TABLE "notes.items" (text TEXT NOT NULL)"#,
    ]);
}
```

- Steps run once each, in order, the first time the extension touches the database. Append new steps; never edit or remove one that has shipped.
- A database written by a newer version of the extension (more steps than it declares) refuses the extension's requests with `DataError::Newer`, and a failed step with `DataError::Migration`; other extensions keep working.

## Reading and Writing

```rust
use gpui::{App, Task};
use yard_shell::{DataError, Extension};

fn add(ext: &Extension, cx: &App, text: String) -> Task<Result<usize, DataError>> {
    ext.write_data(cx, move |db| {
        db.execute(r#"INSERT INTO "notes.items" (text) VALUES (?1)"#, [text])
    })
}
```

- `read_data` and `write_data` take a closure that receives a `Db` (`execute`, `execute_batch`, `prepare`, `query_row`, `last_insert_rowid`) and return a task with its result. A write is one transaction: it commits when the closure returns `Ok` and rolls back on an error or a panic.
- Get the task in your handler, then await it in a spawned task and update the view with the result.
- Errors: `Unavailable` (no data file), `Newer`, `Migration`, `Busy` (another process holds the file; retry later), `Panicked`, and `Sql(rusqlite::Error)`.

## What the Database Refuses

Each extension reaches only its own `"<extension>.*"` objects. Statements that would cross that line are refused: another extension's tables and rows, writes to the schema tables, `ATTACH`, `PRAGMA`, `VACUUM`, transaction statements, and virtual tables other than an `fts5` table of the extension's own, whose `content=` may name only the extension's own tables. The schema itself (`sqlite_master`) is readable, so other extensions' table definitions are visible, never their rows. A corrupt or unreadable file is never replaced. There is no shared table, encryption, backup, or down migration.

## Logging

| Group | When |
|---|---|
| `data-open{file}` | the database is opened |
| `data-migrate{extension, from, to}` | steps run |
| `data-request{extension, kind}` | a request runs (at `trace`) |

SQL text and values are never logged. The contract is [`data-store.md`](../development/data-store.md); `examples/data_tour` shows reads and writes from a view.
