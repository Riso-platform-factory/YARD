//! #5: read concurrency must retain extension isolation and request ordering.
use std::{sync::mpsc, thread, time::Duration};
use yard_data::{DataError, Database, rusqlite};

type MigrationSteps = &'static [&'static str];

const A: MigrationSteps = &[r#"CREATE TABLE "a.t" (value INTEGER)"#];
const B: &[&str] = &[r#"CREATE TABLE "b.t" (value INTEGER)"#];
const FAILED: &[&str] = &[r#"CREATE TABLE "a.t" (value INTEGER)"#, "INVALID SQL"];
const WAIT: Duration = Duration::from_secs(3);

#[test]
fn another_extensions_read_finishes_while_writer_transaction_is_held() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::new(dir.path().join("wal.sqlite"));
    db.migrate("a", A).wait().unwrap();
    db.migrate("b", B).wait().unwrap();
    db.write("b", |tx| {
        tx.execute(r#"INSERT INTO "b.t" VALUES (7)"#, [])?;
        Ok(())
    })
    .wait()
    .unwrap();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let write = db.write("a", move |tx| {
        tx.execute(r#"INSERT INTO "a.t" VALUES (99)"#, [])?;
        entered_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        Ok(())
    });
    entered_rx.recv_timeout(WAIT).unwrap();
    let read = db.read("b", |conn| {
        conn.query_row(r#"SELECT value FROM "b.t""#, [], |r| r.get::<_, i64>(0))
    });
    let (done_tx, done_rx) = mpsc::channel();
    let waiter = thread::spawn(move || {
        let _ = done_tx.send(read.wait());
    });
    let result = done_rx.recv_timeout(WAIT);
    // Release before asserting, including on the old implementation's timeout.
    release_tx.send(()).unwrap();
    write.wait().unwrap();
    waiter.join().unwrap();
    assert_eq!(
        result
            .expect("read waited for another extension's held write")
            .unwrap(),
        7
    );
}

#[test]
fn pooled_reads_cannot_access_another_extensions_table() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::new(dir.path().join("isolation.sqlite"));
    db.migrate("a", A).wait().unwrap();
    db.migrate("b", B).wait().unwrap();
    for _ in 0..16 {
        let error = db
            .read("a", |conn| {
                conn.query_row(r#"SELECT COUNT(*) FROM "b.t""#, [], |r| r.get::<_, i64>(0))
            })
            .wait()
            .unwrap_err();
        assert!(
            matches!(error, DataError::Sql(rusqlite::Error::SqliteFailure(code, _)) if code.code == rusqlite::ErrorCode::AuthorizationForStatementDenied)
        );
        assert_eq!(
            db.read("b", |conn| conn.query_row(
                r#"SELECT COUNT(*) FROM "b.t""#,
                [],
                |r| r.get::<_, i64>(0)
            ))
            .wait()
            .unwrap(),
            0
        );
    }
}

#[test]
fn pooled_read_connections_are_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::new(dir.path().join("readonly.sqlite"));
    db.migrate("a", A).wait().unwrap();
    assert!(
        db.read("a", |conn| conn
            .execute(r#"INSERT INTO "a.t" VALUES (1)"#, []))
            .wait()
            .is_err()
    );
}

#[test]
fn read_waits_for_its_queued_migrations_and_sees_queued_committed_write() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::new(dir.path().join("ordering.sqlite"));
    db.migrate("b", B).wait().unwrap();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let held = db.write("b", move |_| {
        entered_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        Ok(())
    });
    entered_rx.recv_timeout(WAIT).unwrap();
    let migration = db.migrate("a", A);
    let (ran_tx, ran_rx) = mpsc::channel();
    let read = db.read("a", move |conn| {
        ran_tx.send(()).unwrap();
        conn.query_row(r#"SELECT COUNT(*) FROM "a.t""#, [], |r| r.get::<_, i64>(0))
    });
    let early = ran_rx.recv_timeout(Duration::from_millis(100));
    release_tx.send(()).unwrap();
    held.wait().unwrap();
    migration.wait().unwrap();
    assert_eq!(read.wait().unwrap(), 0);
    assert!(
        early.is_err(),
        "read closure ran before migration could complete"
    );
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let write = db.write("a", move |tx| {
        tx.execute(r#"INSERT INTO "a.t" VALUES (42)"#, [])?;
        entered_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        Ok(())
    });
    entered_rx.recv_timeout(WAIT).unwrap();
    // Queue without awaiting the write: read must observe its commit.
    let (ran_tx, ran_rx) = mpsc::channel();
    let read = db.read("a", move |conn| {
        ran_tx.send(()).unwrap();
        conn.query_row(r#"SELECT value FROM "a.t""#, [], |r| r.get::<_, i64>(0))
    });
    let early = ran_rx.recv_timeout(Duration::from_millis(100));
    release_tx.send(()).unwrap();
    assert_eq!(read.wait().unwrap(), 42);
    write.wait().unwrap();
    assert!(
        early.is_err(),
        "same-extension read ran before its write committed"
    );
}

#[test]
fn newer_edited_and_failed_migrations_refuse_every_read_without_running_its_closure() {
    for kind in ["newer", "edited", "failed"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("refused.sqlite");
        let db = Database::new(path.clone());
        db.migrate("a", A).wait().unwrap();
        db.flush();
        drop(db);
        let db = Database::new(path);
        let steps: MigrationSteps = match kind {
            "newer" => &[],
            "edited" => &[r#"CREATE TABLE "a.t" (changed TEXT)"#],
            _ => FAILED,
        };
        assert!(db.migrate("a", steps).wait().is_err());
        for _ in 0..8 {
            let error = db
                .read("a", |_| -> rusqlite::Result<()> {
                    panic!("refused read ran")
                })
                .wait()
                .unwrap_err();
            assert!(match kind {
                "newer" => matches!(error, DataError::Newer { .. }),
                _ => matches!(error, DataError::Migration),
            });
        }
        db.migrate("b", B).wait().unwrap();
        assert_eq!(
            db.read("b", |conn| conn
                .query_row("SELECT 1", [], |r| r.get::<_, i64>(0)))
                .wait()
                .unwrap(),
            1
        );
    }
}
