mod common;

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use yard_data::rusqlite::config::DbConfig;
use yard_data::rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use yard_data::{DataError, Database, rusqlite};

const SHADOW_SUFFIXES: &[&str] = &["_data", "_idx", "_content", "_docsize", "_config"];

fn is_auth_error(error: &DataError) -> bool {
    matches!(
        error,
        DataError::Sql(rusqlite::Error::SqliteFailure(ffi, _))
            if ffi.code == rusqlite::ErrorCode::AuthorizationForStatementDenied
    )
}

fn schema_names(file: &std::path::Path) -> Vec<String> {
    let raw = rusqlite::Connection::open(file).unwrap();
    let mut stmt = raw
        .prepare("SELECT name FROM sqlite_schema WHERE name NOT LIKE 'yard.%' ORDER BY name")
        .unwrap();
    stmt.query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

fn first_column(file: &std::path::Path, table: &str) -> String {
    let raw = rusqlite::Connection::open(file).unwrap();
    raw.query_row(
        "SELECT name FROM pragma_table_info(?1) ORDER BY cid LIMIT 1",
        [table],
        |row| row.get(0),
    )
    .unwrap()
}

fn recorded_step_count(file: &std::path::Path, extension: &str) -> i64 {
    let raw = rusqlite::Connection::open(file).unwrap();
    raw.query_row(
        r#"SELECT COUNT(*) FROM "yard.migrations" WHERE extension = ?1"#,
        [extension],
        |row| row.get(0),
    )
    .unwrap()
}

#[test]
fn owned_fts5_lifecycle_and_reopen() {
    const MIGRATIONS: &[&str] = &[r#"CREATE VIRTUAL TABLE "a.docs" USING fts5(title, body)"#];

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.sqlite");

    {
        let db = Database::new(file.clone());
        db.migrate("a", MIGRATIONS).wait().unwrap();
        db.write("a", |tx| {
            tx.execute(
                r#"INSERT INTO "a.docs" (rowid, title, body) VALUES (?1, ?2, ?3)"#,
                (
                    1,
                    "rust guide",
                    "rust search engine with fast rust indexing",
                ),
            )?;
            tx.execute(
                r#"INSERT INTO "a.docs" (rowid, title, body) VALUES (?1, ?2, ?3)"#,
                (2, "notes", "a short note mentioning rust once"),
            )?;
            tx.execute(
                r#"INSERT INTO "a.docs" (rowid, title, body) VALUES (?1, ?2, ?3)"#,
                (3, "cooking", "tomato soup recipe"),
            )?;
            Ok(())
        })
        .wait()
        .unwrap();

        let results: Vec<(i64, f64, String, String)> = db
            .read("a", |conn| {
                let mut stmt = conn.prepare(
                    r#"SELECT rowid,
                              bm25("a.docs"),
                              highlight("a.docs", 1, '[', ']'),
                              snippet("a.docs", 1, '[', ']', '...', 8)
                       FROM "a.docs"
                       WHERE "a.docs" MATCH 'rust'
                       ORDER BY bm25("a.docs")"#,
                )?;
                let mapped = stmt.query_map([], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, f64>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                })?;
                mapped.collect::<rusqlite::Result<Vec<_>>>()
            })
            .wait()
            .unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].0, 1, "higher-relevance row should rank first");
        assert_eq!(results[1].0, 2);
        assert!(results[0].1.is_finite() && results[0].1 < results[1].1);
        assert!(
            results[0].2.contains("[rust]"),
            "highlight: {}",
            results[0].2
        );
        assert!(results[0].3.contains("[rust]"), "snippet: {}", results[0].3);

        db.write("a", |tx| {
            tx.execute(r#"DELETE FROM "a.docs" WHERE rowid = 2"#, [])?;
            Ok(())
        })
        .wait()
        .unwrap();
        db.flush();
    }

    let (db, mig) = common::reopen(file, |db| db.migrate("a", MIGRATIONS).wait());
    mig.unwrap();
    let rowids: Vec<i64> = db
        .read("a", |conn| {
            let mut stmt = conn.prepare(
                r#"SELECT rowid FROM "a.docs" WHERE "a.docs" MATCH 'rust' ORDER BY bm25("a.docs")"#,
            )?;
            let mapped = stmt.query_map([], |row| row.get(0))?;
            mapped.collect::<rusqlite::Result<Vec<_>>>()
        })
        .wait()
        .unwrap();
    assert_eq!(rowids, vec![1]);
}

#[test]
fn external_content_fts5_with_triggers_and_reopen() {
    const MIGRATIONS: &[&str] = &[
        r#"CREATE TABLE "a.notes" (id INTEGER PRIMARY KEY, title TEXT NOT NULL, body TEXT NOT NULL)"#,
        r#"CREATE VIRTUAL TABLE "a.notes_fts" USING fts5(title, body, content='a.notes', content_rowid='id')"#,
        r#"CREATE TRIGGER "a.notes_ai" AFTER INSERT ON "a.notes" BEGIN
               INSERT INTO "a.notes_fts"(rowid, title, body) VALUES (new.id, new.title, new.body);
           END"#,
        r#"CREATE TRIGGER "a.notes_ad" AFTER DELETE ON "a.notes" BEGIN
               INSERT INTO "a.notes_fts"("a.notes_fts", rowid, title, body) VALUES('delete', old.id, old.title, old.body);
           END"#,
        r#"CREATE TRIGGER "a.notes_au" AFTER UPDATE ON "a.notes" BEGIN
               INSERT INTO "a.notes_fts"("a.notes_fts", rowid, title, body) VALUES('delete', old.id, old.title, old.body);
               INSERT INTO "a.notes_fts"(rowid, title, body) VALUES (new.id, new.title, new.body);
           END"#,
    ];

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.sqlite");

    {
        let db = Database::new(file.clone());
        db.migrate("a", MIGRATIONS).wait().unwrap();
        db.write("a", |tx| {
            tx.execute(
                r#"INSERT INTO "a.notes" (id, title, body) VALUES (1, 'alpha', 'first searchable body')"#,
                [],
            )?;
            tx.execute(
                r#"INSERT INTO "a.notes" (id, title, body) VALUES (2, 'beta', 'second searchable entry')"#,
                [],
            )?;
            Ok(())
        })
        .wait()
        .unwrap();

        let hits: Vec<String> = db
            .read("a", |conn| {
                let mut stmt = conn.prepare(
                    r#"SELECT title FROM "a.notes_fts" WHERE "a.notes_fts" MATCH 'searchable' ORDER BY rowid"#,
                )?;
                let mapped = stmt.query_map([], |row| row.get(0))?;
                mapped.collect::<rusqlite::Result<Vec<_>>>()
            })
            .wait()
            .unwrap();
        assert_eq!(hits, vec!["alpha", "beta"]);

        db.write("a", |tx| {
            tx.execute(
                r#"UPDATE "a.notes" SET body = 'updated orchid text' WHERE id = 1"#,
                [],
            )?;
            tx.execute(r#"DELETE FROM "a.notes" WHERE id = 2"#, [])?;
            Ok(())
        })
        .wait()
        .unwrap();
        db.flush();
    }

    let (db, mig) = common::reopen(file, |db| db.migrate("a", MIGRATIONS).wait());
    mig.unwrap();
    let old_hits: i64 = db
        .read("a", |conn| {
            conn.query_row(
                r#"SELECT COUNT(*) FROM "a.notes_fts" WHERE "a.notes_fts" MATCH 'searchable'"#,
                [],
                |row| row.get(0),
            )
        })
        .wait()
        .unwrap();
    assert_eq!(old_hits, 0);

    let new_hits: Vec<i64> = db
        .read("a", |conn| {
            let mut stmt = conn
                .prepare(r#"SELECT rowid FROM "a.notes_fts" WHERE "a.notes_fts" MATCH 'orchid'"#)?;
            let mapped = stmt.query_map([], |row| row.get(0))?;
            mapped.collect::<rusqlite::Result<Vec<_>>>()
        })
        .wait()
        .unwrap();
    assert_eq!(new_hits, vec![1]);
}

#[test]
fn contentless_fts5_allowed_and_persists() {
    const MIGRATIONS: &[&str] = &[r#"CREATE VIRTUAL TABLE "a.cl" USING fts5(body, content='')"#];

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.sqlite");

    {
        let db = Database::new(file.clone());
        db.migrate("a", MIGRATIONS).wait().unwrap();
        db.write("a", |tx| {
            tx.execute(
                r#"INSERT INTO "a.cl" (rowid, body) VALUES (42, 'ephemeral index token')"#,
                [],
            )?;
            Ok(())
        })
        .wait()
        .unwrap();
        db.flush();
    }

    let (db, mig) = common::reopen(file, |db| db.migrate("a", MIGRATIONS).wait());
    mig.unwrap();
    let ids: Vec<i64> = db
        .read("a", |conn| {
            let mut stmt =
                conn.prepare(r#"SELECT rowid FROM "a.cl" WHERE "a.cl" MATCH 'token'"#)?;
            let mapped = stmt.query_map([], |row| row.get(0))?;
            mapped.collect::<rusqlite::Result<Vec<_>>>()
        })
        .wait()
        .unwrap();
    assert_eq!(ids, vec![42]);
}

#[test]
fn refused_fts5_names_temp_and_other_modules() {
    const B_KEEP: &[&str] = &[r#"CREATE TABLE "b.keep" (id INTEGER PRIMARY KEY)"#];
    const CASES: &[(&str, &[&str])] = &[
        (
            "other extension prefix",
            &[r#"CREATE VIRTUAL TABLE "b.f" USING fts5(x)"#],
        ),
        (
            "unprefixed quoted",
            &[r#"CREATE VIRTUAL TABLE "plain" USING fts5(x)"#],
        ),
        (
            "unprefixed bare",
            &[r#"CREATE VIRTUAL TABLE plain USING fts5(x)"#],
        ),
        (
            "temp schema",
            &[r#"CREATE VIRTUAL TABLE temp."a.tf" USING fts5(x)"#],
        ),
        (
            "fts3 module",
            &[r#"CREATE VIRTUAL TABLE "a.v3" USING fts3(x)"#],
        ),
        (
            "fts4 module",
            &[r#"CREATE VIRTUAL TABLE "a.v4" USING fts4(x)"#],
        ),
        (
            "rtree module",
            &[r#"CREATE VIRTUAL TABLE "a.rt" USING rtree(id, minx, maxx)"#],
        ),
        (
            "dbstat module",
            &[r#"CREATE VIRTUAL TABLE "a.ds" USING dbstat"#],
        ),
    ];

    for &(label, steps) in CASES {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data.sqlite");
        let db = Database::new(file.clone());
        db.migrate("b", B_KEEP).wait().unwrap();
        db.flush();
        let before = schema_names(&file);

        let mig = db.migrate("a", steps).wait();
        assert!(
            matches!(mig, Err(DataError::Migration)),
            "{label} in migrate must fail with DataError::Migration, got {mig:?}"
        );
        db.flush();
        assert_eq!(
            recorded_step_count(&file, "a"),
            0,
            "{label}: failed step must not be recorded"
        );
        assert_eq!(
            schema_names(&file),
            before,
            "{label}: failed migration must create nothing"
        );

        let dir_w = tempfile::tempdir().unwrap();
        let file_w = dir_w.path().join("data.sqlite");
        let db_w = Database::new(file_w.clone());
        db_w.migrate("b", B_KEEP).wait().unwrap();
        db_w.flush();
        let before_w = schema_names(&file_w);

        let sql = steps[0];
        let write_err = db_w
            .write("a", move |tx| {
                tx.execute(sql, [])?;
                Ok(())
            })
            .wait();
        assert!(
            write_err.as_ref().is_err_and(is_auth_error),
            "{label} in write must fail with auth error, got {write_err:?}"
        );
        if label == "temp schema" {
            let temp_count: i64 = db_w
                .read("a", |conn| {
                    conn.query_row(
                        "SELECT COUNT(*) FROM temp.sqlite_schema WHERE name LIKE 'a.tf%'",
                        [],
                        |row| row.get(0),
                    )
                })
                .wait()
                .unwrap();
            assert_eq!(temp_count, 0, "temp fts5 table must not be created");
        }
        db_w.flush();
        assert_eq!(
            schema_names(&file_w),
            before_w,
            "{label}: refused write must create nothing"
        );
    }

    // Seed an owned FTS5 table first so fts5vocab is refused by module policy, not missing table.
    const VOCAB_STEPS: &[&str] = &[
        r#"CREATE VIRTUAL TABLE "a.docs" USING fts5(x)"#,
        r#"CREATE VIRTUAL TABLE "a.vocab" USING fts5vocab('a.docs', row)"#,
    ];
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.sqlite");
    let db = Database::new(file.clone());
    let mig = db.migrate("a", VOCAB_STEPS).wait();
    assert!(
        matches!(mig, Err(DataError::Migration)),
        "fts5vocab in migrate must fail with DataError::Migration, got {mig:?}"
    );
    db.flush();
    assert_eq!(recorded_step_count(&file, "a"), 1);
    assert!(
        !schema_names(&file)
            .iter()
            .any(|name| name.starts_with("a.vocab"))
    );

    let dir_w = tempfile::tempdir().unwrap();
    let file_w = dir_w.path().join("data.sqlite");
    let db_w = Database::new(file_w.clone());
    db_w.migrate("a", &VOCAB_STEPS[..1]).wait().unwrap();
    db_w.flush();
    let before_w = schema_names(&file_w);
    let write_err = db_w
        .write("a", |tx| {
            tx.execute(VOCAB_STEPS[1], [])?;
            Ok(())
        })
        .wait();
    assert!(
        write_err.as_ref().is_err_and(is_auth_error),
        "fts5vocab in write must fail with auth error, got {write_err:?}"
    );
    db_w.flush();
    assert_eq!(schema_names(&file_w), before_w);
}

#[test]
fn refused_fts5_external_content_targets_all_quoting_styles() {
    const B_SETUP: &[&str] = &[
        r#"CREATE TABLE "b.secret" (id INTEGER PRIMARY KEY, body TEXT NOT NULL)"#,
        r#"CREATE VIRTUAL TABLE "b.fts" USING fts5(body)"#,
    ];

    // (label, steps, expects_auth_error_in_write)
    // SQLite itself fails to parse unquoted dotted values in `content=` (e.g. `content=b.secret`),
    // so those fail with `DataError::Sql` rather than reaching the authorizer.
    const CASES: &[(&str, &[&str], bool)] = &[
        (
            "other single quotes",
            &[r#"CREATE VIRTUAL TABLE "a.f" USING fts5(body, content='b.secret')"#],
            true,
        ),
        (
            "other double quotes",
            &[r#"CREATE VIRTUAL TABLE "a.f" USING fts5(body, content="b.secret")"#],
            true,
        ),
        (
            "other backticks",
            &["CREATE VIRTUAL TABLE \"a.f\" USING fts5(body, content=`b.secret`)"],
            true,
        ),
        (
            "other brackets",
            &[r#"CREATE VIRTUAL TABLE "a.f" USING fts5(body, content=[b.secret])"#],
            true,
        ),
        (
            "other bare",
            &[r#"CREATE VIRTUAL TABLE "a.f" USING fts5(body, content=b.secret)"#],
            false,
        ),
        (
            "unprefixed bare",
            &[r#"CREATE VIRTUAL TABLE "a.f" USING fts5(body, content=plain)"#],
            true,
        ),
        (
            "other shadow table",
            &[r#"CREATE VIRTUAL TABLE "a.f" USING fts5(body, content='b.fts_data')"#],
            true,
        ),
        (
            "other uppercase option",
            &[r#"CREATE VIRTUAL TABLE "a.f" USING fts5(body, CONTENT = 'b.secret')"#],
            true,
        ),
        (
            "yard migrations single quotes",
            &[r#"CREATE VIRTUAL TABLE "a.f" USING fts5(sql, content='yard.migrations')"#],
            true,
        ),
        (
            "yard migrations double quotes",
            &[r#"CREATE VIRTUAL TABLE "a.f" USING fts5(sql, content="yard.migrations")"#],
            true,
        ),
        (
            "yard migrations backticks",
            &["CREATE VIRTUAL TABLE \"a.f\" USING fts5(sql, content=`yard.migrations`)"],
            true,
        ),
        (
            "yard migrations brackets",
            &[r#"CREATE VIRTUAL TABLE "a.f" USING fts5(sql, content=[yard.migrations])"#],
            true,
        ),
        (
            "yard migrations bare",
            &[r#"CREATE VIRTUAL TABLE "a.f" USING fts5(sql, content=yard.migrations)"#],
            false,
        ),
        (
            "yard migrations mixed case",
            &[r#"CREATE VIRTUAL TABLE "a.f" USING fts5(sql, content='YARD.MIGRATIONS')"#],
            true,
        ),
    ];

    for &(label, steps, expect_auth) in CASES {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data.sqlite");
        let db = Database::new(file.clone());
        db.migrate("b", B_SETUP).wait().unwrap();
        db.write("b", |tx| {
            tx.execute(
                r#"INSERT INTO "b.secret" (body) VALUES ('private-value')"#,
                [],
            )?;
            Ok(())
        })
        .wait()
        .unwrap();
        db.flush();
        let before = schema_names(&file);

        let mig = db.migrate("a", steps).wait();
        assert!(
            matches!(mig, Err(DataError::Migration)),
            "{label} in migrate must fail with DataError::Migration, got {mig:?}"
        );
        let secret: String = db
            .read("b", |conn| {
                conn.query_row(r#"SELECT body FROM "b.secret""#, [], |row| row.get(0))
            })
            .wait()
            .unwrap();
        assert_eq!(secret, "private-value");
        db.flush();
        assert_eq!(
            recorded_step_count(&file, "a"),
            0,
            "{label}: step must not be recorded"
        );
        assert_eq!(
            schema_names(&file),
            before,
            "{label}: migration must create nothing"
        );

        let dir_w = tempfile::tempdir().unwrap();
        let file_w = dir_w.path().join("data.sqlite");
        let db_w = Database::new(file_w.clone());
        db_w.migrate("b", B_SETUP).wait().unwrap();
        db_w.flush();
        let before_w = schema_names(&file_w);

        let sql = steps[0];
        let write_err = db_w
            .write("a", move |tx| {
                tx.execute(sql, [])?;
                Ok(())
            })
            .wait();
        if expect_auth {
            assert!(
                write_err.as_ref().is_err_and(is_auth_error),
                "{label} in write must fail with auth error, got {write_err:?}"
            );
        } else {
            assert!(
                matches!(write_err, Err(DataError::Sql(_))),
                "{label} in write must fail with Sql error, got {write_err:?}"
            );
        }
        db_w.flush();
        assert_eq!(
            schema_names(&file_w),
            before_w,
            "{label}: write must create nothing"
        );
    }
}

#[test]
fn other_extension_cannot_read_write_or_drop_fts5_or_shadow_tables() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.sqlite");
    let db = Database::new(file.clone());
    db.migrate(
        "a",
        &[r#"CREATE VIRTUAL TABLE "a.docs" USING fts5(title, body)"#],
    )
    .wait()
    .unwrap();
    db.write("a", |tx| {
        tx.execute(
            r#"INSERT INTO "a.docs" (title, body) VALUES ('secret', 'confidential payload')"#,
            [],
        )?;
        Ok(())
    })
    .wait()
    .unwrap();
    db.flush();

    let names = schema_names(&file);
    for suffix in SHADOW_SUFFIXES {
        let shadow = format!("a.docs{suffix}");
        assert!(
            names.contains(&shadow),
            "expected shadow table {shadow} in {names:?}"
        );
    }

    let read_vtab = db
        .read("b", |conn| {
            conn.query_row(
                r#"SELECT body FROM "a.docs" WHERE "a.docs" MATCH 'confidential'"#,
                [],
                |row| row.get::<_, String>(0),
            )
        })
        .wait();
    assert!(
        read_vtab.as_ref().is_err_and(is_auth_error),
        "read vtab: {read_vtab:?}"
    );

    let insert_vtab = db
        .write("b", |tx| {
            tx.execute(
                r#"INSERT INTO "a.docs" (title, body) VALUES ('x', 'y')"#,
                [],
            )?;
            Ok(())
        })
        .wait();
    assert!(
        insert_vtab.as_ref().is_err_and(is_auth_error),
        "insert vtab: {insert_vtab:?}"
    );

    let update_vtab = db
        .write("b", |tx| {
            tx.execute(r#"UPDATE "a.docs" SET body = 'tampered'"#, [])?;
            Ok(())
        })
        .wait();
    assert!(
        update_vtab.as_ref().is_err_and(is_auth_error),
        "update vtab: {update_vtab:?}"
    );

    let delete_vtab = db
        .write("b", |tx| {
            tx.execute(r#"DELETE FROM "a.docs""#, [])?;
            Ok(())
        })
        .wait();
    assert!(
        delete_vtab.as_ref().is_err_and(is_auth_error),
        "delete vtab: {delete_vtab:?}"
    );

    let drop_vtab = db
        .write("b", |tx| {
            tx.execute(r#"DROP TABLE "a.docs""#, [])?;
            Ok(())
        })
        .wait();
    assert!(
        drop_vtab.as_ref().is_err_and(is_auth_error),
        "drop vtab: {drop_vtab:?}"
    );

    for suffix in SHADOW_SUFFIXES {
        let shadow = format!("a.docs{suffix}");
        let col = first_column(&file, &shadow);

        let read_s = db
            .read("b", move |conn| {
                conn.query_row(&format!(r#"SELECT COUNT(*) FROM "{shadow}""#), [], |row| {
                    row.get::<_, i64>(0)
                })
            })
            .wait();
        assert!(
            read_s.as_ref().is_err_and(is_auth_error),
            "read {suffix}: {read_s:?}"
        );

        let shadow = format!("a.docs{suffix}");
        let insert_s = db
            .write("b", move |tx| {
                tx.execute(&format!(r#"INSERT INTO "{shadow}" DEFAULT VALUES"#), [])?;
                Ok(())
            })
            .wait();
        assert!(
            insert_s.as_ref().is_err_and(is_auth_error),
            "insert {suffix}: {insert_s:?}"
        );

        let shadow = format!("a.docs{suffix}");
        let update_s = db
            .write("b", move |tx| {
                tx.execute(&format!(r#"UPDATE "{shadow}" SET "{col}" = NULL"#), [])?;
                Ok(())
            })
            .wait();
        assert!(
            update_s.as_ref().is_err_and(is_auth_error),
            "update {suffix}: {update_s:?}"
        );

        let shadow = format!("a.docs{suffix}");
        let delete_s = db
            .write("b", move |tx| {
                tx.execute(&format!(r#"DELETE FROM "{shadow}""#), [])?;
                Ok(())
            })
            .wait();
        assert!(
            delete_s.as_ref().is_err_and(is_auth_error),
            "delete {suffix}: {delete_s:?}"
        );

        let shadow = format!("a.docs{suffix}");
        let drop_s = db
            .write("b", move |tx| {
                tx.execute(&format!(r#"DROP TABLE "{shadow}""#), [])?;
                Ok(())
            })
            .wait();
        assert!(
            drop_s.as_ref().is_err_and(is_auth_error),
            "drop {suffix}: {drop_s:?}"
        );
    }

    let body: String = db
        .read("a", |conn| {
            conn.query_row(
                r#"SELECT body FROM "a.docs" WHERE "a.docs" MATCH 'confidential'"#,
                [],
                |row| row.get(0),
            )
        })
        .wait()
        .unwrap();
    assert_eq!(body, "confidential payload");
}

#[test]
fn owner_cannot_modify_or_drop_shadow_tables_and_drop_vtab_removes_them() {
    const STEP_1: &str = r#"CREATE VIRTUAL TABLE "a.docs" USING fts5(title, body)"#;
    const STEP_2: &str = r#"DROP TABLE "a.docs""#;

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.sqlite");

    {
        let db = Database::new(file.clone());
        db.migrate("a", &[STEP_1]).wait().unwrap();
        db.write("a", |tx| {
            tx.execute(
                r#"INSERT INTO "a.docs" (title, body) VALUES ('keep', 'intact content')"#,
                [],
            )?;
            Ok(())
        })
        .wait()
        .unwrap();
        db.flush();

        for suffix in SHADOW_SUFFIXES {
            let shadow = format!("a.docs{suffix}");
            let col = first_column(&file, &shadow);

            let insert_s = db
                .write("a", move |tx| {
                    tx.execute(&format!(r#"INSERT INTO "{shadow}" DEFAULT VALUES"#), [])?;
                    Ok(())
                })
                .wait();
            assert!(
                matches!(insert_s, Err(DataError::Sql(_))),
                "owner INSERT into {suffix} must be refused, got {insert_s:?}"
            );

            let shadow = format!("a.docs{suffix}");
            let update_s = db
                .write("a", move |tx| {
                    tx.execute(&format!(r#"UPDATE "{shadow}" SET "{col}" = NULL"#), [])?;
                    Ok(())
                })
                .wait();
            assert!(
                matches!(update_s, Err(DataError::Sql(_))),
                "owner UPDATE on {suffix} must be refused, got {update_s:?}"
            );

            let shadow = format!("a.docs{suffix}");
            let delete_s = db
                .write("a", move |tx| {
                    tx.execute(&format!(r#"DELETE FROM "{shadow}""#), [])?;
                    Ok(())
                })
                .wait();
            assert!(
                matches!(delete_s, Err(DataError::Sql(_))),
                "owner DELETE on {suffix} must be refused, got {delete_s:?}"
            );

            let shadow = format!("a.docs{suffix}");
            let drop_s = db
                .write("a", move |tx| {
                    tx.execute(&format!(r#"DROP TABLE "{shadow}""#), [])?;
                    Ok(())
                })
                .wait();
            assert!(
                matches!(drop_s, Err(DataError::Sql(_))),
                "owner DROP TABLE on {suffix} must be refused, got {drop_s:?}"
            );
        }

        let body: String = db
            .read("a", |conn| {
                conn.query_row(
                    r#"SELECT body FROM "a.docs" WHERE "a.docs" MATCH 'intact'"#,
                    [],
                    |row| row.get(0),
                )
            })
            .wait()
            .unwrap();
        assert_eq!(body, "intact content");
        db.flush();
    }

    let (db, mig) = common::reopen(file.clone(), |db| db.migrate("a", &[STEP_1, STEP_2]).wait());
    mig.unwrap();
    db.flush();

    let remaining = schema_names(&file);
    assert!(
        !remaining.iter().any(|name| name.starts_with("a.docs")),
        "dropping virtual table must remove it and all shadow tables, remaining: {remaining:?}"
    );
}

#[test]
fn foreign_key_check_passes_with_fts5_tables_present() {
    const WITH_FTS: &[&str] = &[
        r#"CREATE TABLE "a.parent" (id INTEGER PRIMARY KEY, body TEXT NOT NULL)"#,
        r#"CREATE TABLE "a.child" (id INTEGER PRIMARY KEY, parent_id INTEGER REFERENCES "a.parent"(id))"#,
        r#"CREATE VIRTUAL TABLE "a.docs" USING fts5(body)"#,
        r#"CREATE VIRTUAL TABLE "a.ext_fts" USING fts5(body, content='a.parent', content_rowid='id')"#,
        r#"CREATE VIRTUAL TABLE "a.cl_fts" USING fts5(body, content='')"#,
        // Runs `foreign_key_check` across all existing `a.*` tables including FTS5 and shadow tables.
        r#"ALTER TABLE "a.parent" ADD COLUMN note TEXT NOT NULL DEFAULT ''"#,
    ];

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.sqlite");
    let db = Database::new(file.clone());
    db.migrate("a", WITH_FTS).wait().unwrap();
    db.write("a", |tx| {
        tx.execute(
            r#"INSERT INTO "a.parent" (id, body) VALUES (1, 'hello')"#,
            [],
        )?;
        tx.execute(
            r#"INSERT INTO "a.child" (id, parent_id) VALUES (10, 1)"#,
            [],
        )?;
        tx.execute(r#"INSERT INTO "a.docs" (body) VALUES ('hello')"#, [])?;
        tx.execute(
            r#"INSERT INTO "a.cl_fts" (rowid, body) VALUES (1, 'hello')"#,
            [],
        )?;
        Ok(())
    })
    .wait()
    .unwrap();

    const ORPHAN_STEPS: &[&str] = &[
        r#"CREATE TABLE "b.parent" (id INTEGER PRIMARY KEY)"#,
        r#"CREATE TABLE "b.child" (id INTEGER PRIMARY KEY, parent_id INTEGER REFERENCES "b.parent"(id))"#,
        r#"CREATE VIRTUAL TABLE "b.docs" USING fts5(body)"#,
        r#"INSERT INTO "b.child" (id, parent_id) VALUES (1, 999)"#,
    ];
    let orphan = db.migrate("b", ORPHAN_STEPS).wait();
    assert!(
        matches!(orphan, Err(DataError::Migration)),
        "orphan row must still fail migration with FTS5 tables present, got {orphan:?}"
    );
    db.flush();
    assert_eq!(recorded_step_count(&file, "b"), 3);
}

#[test]
fn bundled_sqlite_fts5_authorizer_and_fk_check_facts() {
    #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
    struct AuthEvent {
        phase: &'static str,
        kind: &'static str,
        target: String,
        db: Option<String>,
        accessor: Option<String>,
    }

    let events: Arc<Mutex<Vec<AuthEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let phase: Arc<Mutex<&'static str>> = Arc::new(Mutex::new("init"));

    let mut conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)
        .unwrap();
    let rec = Arc::clone(&events);
    let ph = Arc::clone(&phase);
    conn.authorizer(Some(move |context: AuthContext<'_>| {
        let (kind, target) = match context.action {
            AuthAction::CreateVtable {
                table_name,
                module_name,
            } => ("CreateVtable", format!("{table_name}:{module_name}")),
            AuthAction::DropVtable {
                table_name,
                module_name,
            } => ("DropVtable", format!("{table_name}:{module_name}")),
            AuthAction::CreateTable { table_name } => ("CreateTable", table_name.to_owned()),
            AuthAction::DropTable { table_name } => ("DropTable", table_name.to_owned()),
            AuthAction::Read {
                table_name,
                column_name,
            } => ("Read", format!("{table_name}.{column_name}")),
            AuthAction::Insert { table_name } => ("Insert", table_name.to_owned()),
            AuthAction::Update {
                table_name,
                column_name,
            } => ("Update", format!("{table_name}.{column_name}")),
            AuthAction::Delete { table_name } => ("Delete", table_name.to_owned()),
            _ => return Authorization::Allow,
        };
        rec.lock().unwrap().push(AuthEvent {
            phase: *ph.lock().unwrap(),
            kind,
            target,
            db: context.database_name.map(str::to_owned),
            accessor: context.accessor.map(str::to_owned),
        });
        Authorization::Allow
    }))
    .unwrap();

    *phase.lock().unwrap() = "create";
    conn.execute_batch(r#"CREATE VIRTUAL TABLE "a.docs" USING fts5(title, body)"#)
        .unwrap();
    conn.execute_batch(r#"CREATE VIRTUAL TABLE "a.cl" USING fts5(body, content='')"#)
        .unwrap();
    conn.execute_batch(r#"CREATE TABLE "a.src" (id INTEGER PRIMARY KEY, body TEXT NOT NULL)"#)
        .unwrap();
    conn.execute_batch(
        r#"CREATE VIRTUAL TABLE "a.ext" USING fts5(body, content='a.src', content_rowid='id')"#,
    )
    .unwrap();

    // Bundled FTS5 accepts single, double, backtick, and bracket quoting for dotted
    // `content=` names, and fails with a parse error on unquoted dotted names.
    for sql in [
        r#"CREATE VIRTUAL TABLE "t.q1" USING fts5(b, content='a.src')"#,
        r#"CREATE VIRTUAL TABLE "t.q2" USING fts5(b, content="a.src")"#,
        "CREATE VIRTUAL TABLE \"t.q3\" USING fts5(b, content=`a.src`)",
        r#"CREATE VIRTUAL TABLE "t.q4" USING fts5(b, content=[a.src])"#,
    ] {
        conn.execute_batch(sql).unwrap();
    }
    assert!(
        conn.execute_batch(r#"CREATE VIRTUAL TABLE "t.q5" USING fts5(b, content=a.src)"#)
            .is_err(),
        "bundled SQLite rejects unquoted dotted content= name"
    );

    // Defensive mode blocks direct writes and drops on shadow tables with SQLITE_ERROR.
    for sql in [
        r#"INSERT INTO "a.docs_data" DEFAULT VALUES"#,
        r#"UPDATE "a.docs_data" SET id = 0"#,
        r#"DELETE FROM "a.docs_data""#,
        r#"DROP TABLE "a.docs_data""#,
    ] {
        assert!(
            conn.execute(sql, []).is_err(),
            "defensive mode must reject: {sql}"
        );
    }

    *phase.lock().unwrap() = "insert";
    conn.execute(
        r#"INSERT INTO "a.docs" (title, body) VALUES ('hello', 'world')"#,
        [],
    )
    .unwrap();

    *phase.lock().unwrap() = "query";
    let matched: String = conn
        .query_row(
            r#"SELECT title FROM "a.docs" WHERE "a.docs" MATCH 'world'"#,
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(matched, "hello");

    *phase.lock().unwrap() = "delete";
    conn.execute(r#"DELETE FROM "a.docs""#, []).unwrap();

    *phase.lock().unwrap() = "fk_check";
    let fk_docs = conn
        .prepare(r#"PRAGMA main.foreign_key_check("a.docs")"#)
        .and_then(|mut s| s.query([])?.next().map(|r| r.is_some()));
    let fk_cl = conn
        .prepare(r#"PRAGMA main.foreign_key_check("a.cl")"#)
        .and_then(|mut s| s.query([])?.next().map(|r| r.is_some()));
    let fk_ext = conn
        .prepare(r#"PRAGMA main.foreign_key_check("a.ext")"#)
        .and_then(|mut s| s.query([])?.next().map(|r| r.is_some()));

    *phase.lock().unwrap() = "drop";
    conn.execute_batch(r#"DROP TABLE "a.docs""#).unwrap();

    conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
        .unwrap();

    let snapshot = events.lock().unwrap().clone();
    let unique: BTreeSet<_> = snapshot.iter().collect();

    assert!(
        unique.iter().any(|e| e.phase == "create"
            && e.kind == "CreateVtable"
            && e.target == "a.docs:fts5"
            && e.db.as_deref() == Some("main")),
        "expected CreateVtable for a.docs:fts5 in create events: {unique:#?}"
    );
    assert!(
        unique.iter().any(|e| e.phase == "drop"
            && e.kind == "DropVtable"
            && e.target == "a.docs:fts5"
            && e.db.as_deref() == Some("main")),
        "expected DropVtable for a.docs:fts5 in drop events: {unique:#?}"
    );

    // Every internal FTS5 shadow-table access during create, insert, query, delete, and drop
    // reports `accessor: None` in bundled SQLite.
    let shadow_events: BTreeSet<_> = unique
        .iter()
        .filter(|e| e.target.starts_with("a.docs_"))
        .collect();
    assert!(
        !shadow_events.is_empty(),
        "expected SQLite authorizer to report shadow table accesses: {unique:#?}"
    );
    assert!(
        shadow_events.iter().all(|e| e.accessor.is_none()),
        "expected all shadow table events to report accessor: None, got: {shadow_events:#?}"
    );
    for suffix in SHADOW_SUFFIXES {
        let name = format!("a.docs{suffix}");
        assert!(
            shadow_events
                .iter()
                .any(|e| e.phase == "create" && e.kind == "CreateTable" && e.target == name),
            "expected CreateTable for {name}"
        );
        assert!(
            shadow_events
                .iter()
                .any(|e| e.phase == "drop" && e.kind == "DropTable" && e.target == name),
            "expected DropTable for {name}"
        );
    }

    assert_eq!(fk_docs, Ok(false), "PRAGMA foreign_key_check on a.docs");
    assert_eq!(fk_cl, Ok(false), "PRAGMA foreign_key_check on a.cl");
    assert_eq!(fk_ext, Ok(false), "PRAGMA foreign_key_check on a.ext");
}

#[test]
fn other_extension_cannot_alter_shadow_table_and_owner_gets_sql_error() {
    const A_SETUP: &[&str] = &[r#"CREATE VIRTUAL TABLE "a.docs" USING fts5(title, body)"#];

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.sqlite");
    let db = Database::new(file.clone());
    db.migrate("a", A_SETUP).wait().unwrap();
    db.write("a", |tx| {
        tx.execute(
            r#"INSERT INTO "a.docs" (title, body) VALUES ('secret', 'confidential payload')"#,
            [],
        )?;
        Ok(())
    })
    .wait()
    .unwrap();
    db.flush();

    let before = schema_names(&file);
    let col = first_column(&file, "a.docs_data");
    assert_eq!(col, "id", "expected FTS5 _data first column to be id");
    const CASES: &[(&str, &str, &str)] = &[
        (
            "rename table",
            r#"ALTER TABLE "a.docs_data" RENAME TO "b.stolen""#,
            r#"ALTER TABLE "a.docs_data" RENAME TO "a.stolen""#,
        ),
        (
            "add column",
            r#"ALTER TABLE "a.docs_data" ADD COLUMN extra TEXT"#,
            r#"ALTER TABLE "a.docs_data" ADD COLUMN extra TEXT"#,
        ),
        (
            "rename column",
            r#"ALTER TABLE "a.docs_data" RENAME COLUMN "id" TO renamed_col"#,
            r#"ALTER TABLE "a.docs_data" RENAME COLUMN "id" TO renamed_col"#,
        ),
        (
            "drop column",
            r#"ALTER TABLE "a.docs_data" DROP COLUMN "id""#,
            r#"ALTER TABLE "a.docs_data" DROP COLUMN "id""#,
        ),
    ];

    let mut failures = Vec::new();
    for &(label, b_sql, a_sql) in CASES {
        let b_write = db
            .write("b", move |tx| {
                tx.execute(b_sql, [])?;
                Ok(())
            })
            .wait();
        if !b_write.as_ref().is_err_and(is_auth_error) {
            failures.push(format!(
                "b write {label}: expected auth error, got {b_write:?}"
            ));
        }

        let a_write = db
            .write("a", move |tx| {
                tx.execute(a_sql, [])?;
                Ok(())
            })
            .wait();
        if !matches!(a_write, Err(DataError::Sql(_))) || a_write.as_ref().is_err_and(is_auth_error)
        {
            failures.push(format!(
                "a write {label}: expected plain DataError::Sql, got {a_write:?}"
            ));
        }

        // Check migration refusal on a fresh database so each failed step is isolated.
        let mig_dir = tempfile::tempdir().unwrap();
        let mig_file = mig_dir.path().join("data.sqlite");
        let mig_db = Database::new(mig_file.clone());
        mig_db.migrate("a", A_SETUP).wait().unwrap();
        mig_db.flush();
        let mig_before = schema_names(&mig_file);

        let b_steps: &'static [&'static str] = match label {
            "rename table" => &[r#"ALTER TABLE "a.docs_data" RENAME TO "b.stolen""#],
            "add column" => &[r#"ALTER TABLE "a.docs_data" ADD COLUMN extra TEXT"#],
            "rename column" => &[r#"ALTER TABLE "a.docs_data" RENAME COLUMN "id" TO renamed_col"#],
            "drop column" => &[r#"ALTER TABLE "a.docs_data" DROP COLUMN "id""#],
            _ => unreachable!(),
        };
        let b_mig = mig_db.migrate("b", b_steps).wait();
        if !matches!(b_mig, Err(DataError::Migration)) {
            failures.push(format!(
                "b migrate {label}: expected DataError::Migration, got {b_mig:?}"
            ));
        }
        mig_db.flush();
        if recorded_step_count(&mig_file, "b") != 0 {
            failures.push(format!("b migrate {label}: step was recorded"));
        }
        if schema_names(&mig_file) != mig_before {
            failures.push(format!("b migrate {label}: schema changed"));
        }
    }

    db.flush();
    assert_eq!(
        schema_names(&file),
        before,
        "shadow tables and schema must remain unchanged"
    );
    let body: String = db
        .read("a", |conn| {
            conn.query_row(
                r#"SELECT body FROM "a.docs" WHERE "a.docs" MATCH 'confidential'"#,
                [],
                |row| row.get(0),
            )
        })
        .wait()
        .unwrap();
    assert_eq!(body, "confidential payload");
    assert!(failures.is_empty(), "failures:\n{}", failures.join("\n"));
}

#[test]
fn pragma_data_version_allowance_and_refusals() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.sqlite");
    let db = Database::new(file);
    db.migrate("a", &[r#"CREATE TABLE "a.items" (id INTEGER PRIMARY KEY)"#])
        .wait()
        .unwrap();

    for ext in ["a", "b"] {
        for sql in ["PRAGMA data_version", "PRAGMA main.data_version"] {
            let read_ver: i64 = db
                .read(ext, move |conn| conn.query_row(sql, [], |row| row.get(0)))
                .wait()
                .unwrap_or_else(|e| panic!("{ext} read {sql} failed: {e:?}"));
            let write_ver: i64 = db
                .write(ext, move |tx| tx.query_row(sql, [], |row| row.get(0)))
                .wait()
                .unwrap_or_else(|e| panic!("{ext} write {sql} failed: {e:?}"));
            assert!(read_ver >= 0, "{ext} read {sql} returned {read_ver}");
            assert!(write_ver >= 0, "{ext} write {sql} returned {write_ver}");
        }
    }

    const REFUSED: &[&str] = &[
        "PRAGMA data_version = 1",
        "PRAGMA main.data_version = 1",
        "PRAGMA temp.data_version",
        "SELECT * FROM pragma_data_version()",
        "SELECT * FROM pragma_data_version('temp')",
        "PRAGMA user_version",
        "PRAGMA schema_version",
        "PRAGMA foreign_keys = OFF",
    ];

    let mut failures = Vec::new();
    for &sql in REFUSED {
        let read_res = db
            .read("a", move |conn| {
                let mut stmt = conn.prepare(sql)?;
                let mut rows = stmt.query([])?;
                while rows.next()?.is_some() {}
                Ok(())
            })
            .wait();
        if !read_res.as_ref().is_err_and(is_auth_error) {
            failures.push(format!("read {sql}: expected auth error, got {read_res:?}"));
        }

        let write_res = db
            .write("a", move |tx| {
                let mut stmt = tx.prepare(sql)?;
                let mut rows = stmt.query([])?;
                while rows.next()?.is_some() {}
                Ok(())
            })
            .wait();
        if !write_res.as_ref().is_err_and(is_auth_error) {
            failures.push(format!(
                "write {sql}: expected auth error, got {write_res:?}"
            ));
        }
    }

    assert!(failures.is_empty(), "failures:\n{}", failures.join("\n"));
}
