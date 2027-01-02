//! #5: read concurrency must retain extension isolation and request ordering.
mod common;

use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use yard_data::{DataError, Database, Db, Reply, rusqlite};

type MigrationSteps = &'static [&'static str];
type ReplyResult<T> = Result<Result<T, DataError>, mpsc::RecvTimeoutError>;
type ReadCheck = (usize, Vec<i64>, Reply<Vec<i64>>);
type RoundResult = (
    Result<Vec<i64>, DataError>,
    Vec<(usize, Result<(), DataError>)>,
    Vec<(usize, Vec<i64>, Result<Vec<i64>, DataError>)>,
);

const A: MigrationSteps = &[r#"CREATE TABLE "a.t" (value INTEGER)"#];
const B: &[&str] = &[r#"CREATE TABLE "b.t" (value INTEGER)"#];
const FAILED: &[&str] = &[r#"CREATE TABLE "a.t" (value INTEGER)"#, "INVALID SQL"];
const WAIT: Duration = Duration::from_secs(3);
const HOLD_TIMEOUT: Duration = Duration::from_secs(10);

struct ReleaseGuard(Option<mpsc::Sender<()>>);

impl ReleaseGuard {
    fn release(&mut self) {
        if let Some(tx) = self.0.take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for ReleaseGuard {
    fn drop(&mut self) {
        self.release();
    }
}

fn hold_read<T: Send + 'static>(
    db: &Database,
    extension: &str,
    query: impl FnOnce(&Db<'_>) -> rusqlite::Result<T> + Send + 'static,
) -> (Reply<T>, ReleaseGuard) {
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let guard = ReleaseGuard(Some(release_tx));
    let reply = db.read(extension, move |conn| {
        let _ = entered_tx.send(());
        release_rx
            .recv_timeout(HOLD_TIMEOUT)
            .expect("held read barrier was not released before timeout");
        query(conn)
    });
    entered_rx
        .recv_timeout(WAIT)
        .expect("held read did not enter its closure before timeout");
    (reply, guard)
}

fn spawn_reply<T: Send + 'static>(
    reply: Reply<T>,
) -> (mpsc::Receiver<Result<T, DataError>>, thread::JoinHandle<()>) {
    let (done_tx, done_rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let _ = done_tx.send(reply.wait());
    });
    (done_rx, handle)
}

fn wait_reply<T: Send + 'static>(reply: Reply<T>, timeout: Duration) -> ReplyResult<T> {
    let (done_rx, handle) = spawn_reply(reply);
    let result = done_rx.recv_timeout(timeout);
    if result.is_ok() {
        let _ = handle.join();
    }
    result
}

fn read_values_read_only(path: &Path) -> rusqlite::Result<Vec<i64>> {
    let conn =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::from_millis(50))?;
    let mut stmt = conn.prepare(r#"SELECT value FROM "a.t" ORDER BY rowid"#)?;
    let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
    rows.collect()
}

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
        let steps: MigrationSteps = match kind {
            "newer" => &[],
            "edited" => &[r#"CREATE TABLE "a.t" (changed TEXT)"#],
            _ => FAILED,
        };
        let (db, mig) = common::reopen(path, |db| db.migrate("a", steps).wait());
        assert!(mig.is_err());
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

fn mixed_pattern(round: usize) -> [bool; 12] {
    let mut state = (round as u32).wrapping_add(1).wrapping_mul(0x9E37_79B9);
    let mut writes = [false; 12];
    for (step, is_write) in writes.iter_mut().enumerate() {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        *is_write = match round % 4 {
            0 => step % 2 == 0,
            1 => step % 2 == 1,
            _ => state & 1 == 0,
        };
    }
    if !writes.iter().any(|&w| w) {
        writes[0] = true;
    }
    if writes.iter().all(|&w| w) {
        writes[11] = false;
    }
    writes
}

#[test]
fn another_extensions_write_finishes_while_a_read_is_held() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::new(dir.path().join("other_write.sqlite"));
    db.migrate("a", A).wait().unwrap();
    db.migrate("b", B).wait().unwrap();

    let (a_read, mut release) = hold_read(&db, "a", |conn| {
        conn.query_row(r#"SELECT COUNT(*) FROM "a.t""#, [], |r| r.get::<_, i64>(0))
    });
    let a_write = db.write("a", |tx| tx.execute(r#"INSERT INTO "a.t" VALUES (1)"#, []));
    let b_write = db.write("b", |tx| tx.execute(r#"INSERT INTO "b.t" VALUES (2)"#, []));

    let (b_rx, b_waiter) = spawn_reply(b_write);
    let b_result = b_rx.recv_timeout(WAIT);

    // Release before asserting so a timeout on today's code never hangs the test.
    release.release();
    let a_read_result = wait_reply(a_read, WAIT);
    let a_write_result = wait_reply(a_write, WAIT);
    if b_result.is_ok() || b_rx.recv_timeout(WAIT).is_ok() {
        let _ = b_waiter.join();
    }

    assert_eq!(
        b_result
            .expect("extension b's write timed out behind extension a's held read")
            .expect("extension b's write failed"),
        1
    );
    assert_eq!(
        a_read_result
            .expect("extension a's held read timed out after release")
            .expect("extension a's held read failed"),
        0
    );
    assert_eq!(
        a_write_result
            .expect("extension a's queued write timed out after release")
            .expect("extension a's queued write failed"),
        1
    );
    assert_eq!(
        wait_reply(
            db.read("b", |conn| conn.query_row(
                r#"SELECT value FROM "b.t""#,
                [],
                |r| r.get::<_, i64>(0)
            )),
            WAIT
        )
        .expect("verification read on extension b timed out")
        .expect("verification read on extension b failed"),
        2
    );
}

#[test]
fn another_extensions_migration_and_first_read_finish_while_a_read_is_held() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::new(dir.path().join("other_migrate_and_read.sqlite"));
    db.migrate("a", A).wait().unwrap();

    let (a_read, mut release) = hold_read(&db, "a", |conn| {
        conn.query_row(r#"SELECT COUNT(*) FROM "a.t""#, [], |r| r.get::<_, i64>(0))
    });
    let a_write = db.write("a", |tx| tx.execute(r#"INSERT INTO "a.t" VALUES (1)"#, []));

    let b_migrate = db.migrate("b", B);
    let b_first_read = db.read("b", |conn| {
        conn.query_row(r#"SELECT COUNT(*) FROM "b.t""#, [], |r| r.get::<_, i64>(0))
    });

    let deadline = Instant::now() + WAIT;
    let (b_migrate_rx, b_migrate_waiter) = spawn_reply(b_migrate);
    let (b_read_rx, b_read_waiter) = spawn_reply(b_first_read);
    let b_migrate_result = b_migrate_rx.recv_timeout(WAIT);
    let b_read_result = if b_migrate_result.is_ok() {
        b_read_rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
    } else {
        Err(mpsc::RecvTimeoutError::Timeout)
    };

    // Release before asserting so a timeout on today's code never hangs the test.
    release.release();
    let a_read_result = wait_reply(a_read, WAIT);
    let a_write_result = wait_reply(a_write, WAIT);
    if b_migrate_result.is_ok() || b_migrate_rx.recv_timeout(WAIT).is_ok() {
        let _ = b_migrate_waiter.join();
    }
    if b_read_result.is_ok() || b_read_rx.recv_timeout(WAIT).is_ok() {
        let _ = b_read_waiter.join();
    }

    b_migrate_result
        .expect("extension b's migration timed out behind extension a's held read")
        .expect("extension b's migration failed");
    assert_eq!(
        b_read_result
            .expect("extension b's first read timed out behind extension a's held read")
            .expect("extension b's first read failed"),
        0
    );
    assert_eq!(
        a_read_result
            .expect("extension a's held read timed out after release")
            .expect("extension a's held read failed"),
        0
    );
    assert_eq!(
        a_write_result
            .expect("extension a's queued write timed out after release")
            .expect("extension a's queued write failed"),
        1
    );
}

#[test]
fn a_write_still_waits_for_its_own_earlier_read() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::new(dir.path().join("write_waits_for_read.sqlite"));
    db.migrate("a", A).wait().unwrap();

    let (held_read, mut release) = hold_read(&db, "a", |conn| {
        conn.query_row(r#"SELECT COUNT(*) FROM "a.t""#, [], |r| r.get::<_, i64>(0))
    });
    let (write_ran_tx, write_ran_rx) = mpsc::channel();
    let write = db.write("a", move |tx| {
        let _ = write_ran_tx.send(());
        tx.execute(r#"INSERT INTO "a.t" VALUES (1)"#, [])
    });
    let after_read = db.read("a", |conn| {
        conn.query_row(r#"SELECT COUNT(*) FROM "a.t""#, [], |r| r.get::<_, i64>(0))
    });

    let write_early = write_ran_rx.recv_timeout(Duration::from_millis(100));
    release.release();

    let held_result = wait_reply(held_read, WAIT);
    let write_result = wait_reply(write, WAIT);
    let after_result = wait_reply(after_read, WAIT);

    assert!(
        matches!(write_early, Err(mpsc::RecvTimeoutError::Timeout)),
        "write ran while its extension's earlier read was still held: {write_early:?}"
    );
    assert_eq!(
        held_result
            .expect("held read timed out after release")
            .expect("held read failed"),
        0
    );
    assert_eq!(
        write_result
            .expect("queued write timed out after release")
            .expect("queued write failed"),
        1
    );
    assert_eq!(
        after_result
            .expect("read queued after write timed out")
            .expect("read queued after write failed"),
        1
    );
}

#[test]
fn mixed_requests_of_one_extension_run_in_the_order_they_were_sent() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::new(dir.path().join("mixed_order.sqlite"));
    db.migrate("a", A).wait().unwrap();

    for round in 0..50 {
        wait_reply(
            db.write("a", |tx| tx.execute(r#"DELETE FROM "a.t""#, [])),
            WAIT,
        )
        .unwrap_or_else(|_| panic!("round {round}: clearing table timed out"))
        .unwrap_or_else(|e| panic!("round {round}: clearing table failed: {e}"));

        let (held_read, mut release) = hold_read(&db, "a", |conn| {
            let mut stmt = conn.prepare(r#"SELECT value FROM "a.t" ORDER BY rowid"#)?;
            let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        });

        let mut expected = Vec::new();
        let mut writes = Vec::new();
        let mut reads: Vec<ReadCheck> = Vec::new();
        for (step, is_write) in mixed_pattern(round).into_iter().enumerate() {
            if is_write {
                let value = (round * 100 + step) as i64;
                expected.push(value);
                let reply = db.write("a", move |tx| {
                    tx.execute(r#"INSERT INTO "a.t" VALUES (?1)"#, [value])?;
                    Ok(())
                });
                writes.push((step, reply));
            } else {
                let want = expected.clone();
                let reply = db.read("a", |conn| {
                    let mut stmt = conn.prepare(r#"SELECT value FROM "a.t" ORDER BY rowid"#)?;
                    let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
                    rows.collect::<rusqlite::Result<Vec<_>>>()
                });
                reads.push((step, want, reply));
            }
        }

        let (done_tx, done_rx) = mpsc::channel::<RoundResult>();
        let waiter = thread::spawn(move || {
            let held = held_read.wait();
            let write_results = writes
                .into_iter()
                .map(|(step, reply)| (step, reply.wait()))
                .collect();
            let read_results = reads
                .into_iter()
                .map(|(step, want, reply)| (step, want, reply.wait()))
                .collect();
            let _ = done_tx.send((held, write_results, read_results));
        });

        release.release();
        let result = done_rx.recv_timeout(WAIT);
        if result.is_ok() {
            let _ = waiter.join();
        }
        let (held, write_results, read_results) =
            result.unwrap_or_else(|_| panic!("round {round}: queued requests timed out"));

        assert_eq!(
            held.unwrap_or_else(|e| panic!("round {round}: held read failed: {e}")),
            Vec::<i64>::new(),
            "round {round}: held read observed a later write"
        );
        for (step, outcome) in write_results {
            outcome.unwrap_or_else(|e| panic!("round {round}, write step {step} failed: {e}"));
        }
        for (step, want, outcome) in read_results {
            let got =
                outcome.unwrap_or_else(|e| panic!("round {round}, read step {step} failed: {e}"));
            assert_eq!(
                got, want,
                "round {round}, read step {step} saw rows out of order"
            );
        }
        let final_rows = wait_reply(
            db.read("a", |conn| {
                let mut stmt = conn.prepare(r#"SELECT value FROM "a.t" ORDER BY rowid"#)?;
                let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
            }),
            WAIT,
        )
        .unwrap_or_else(|_| panic!("round {round}: final read timed out"))
        .unwrap_or_else(|e| panic!("round {round}: final read failed: {e}"));
        assert_eq!(
            final_rows, expected,
            "round {round}: final table rows did not match write order"
        );
    }
}

#[test]
fn flush_waits_for_a_write_that_waits_for_a_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("flush_waits.sqlite");
    let db = Database::new(path.clone());
    db.migrate("a", A).wait().unwrap();

    let (held_read, mut release) = hold_read(&db, "a", |conn| {
        conn.query_row(r#"SELECT COUNT(*) FROM "a.t""#, [], |r| r.get::<_, i64>(0))
    });
    let write_ran = Arc::new(AtomicBool::new(false));
    let write_ran_in_closure = write_ran.clone();
    let write = db.write("a", move |tx| {
        tx.execute(r#"INSERT INTO "a.t" VALUES (7)"#, [])?;
        write_ran_in_closure.store(true, Ordering::SeqCst);
        Ok(())
    });

    let flush_db = db.clone();
    let write_ran_after_flush = write_ran.clone();
    let (flushed_tx, flushed_rx) = mpsc::channel();
    let flusher = thread::spawn(move || {
        flush_db.flush();
        let _ = flushed_tx.send(write_ran_after_flush.load(Ordering::SeqCst));
    });

    let early = flushed_rx.recv_timeout(Duration::from_millis(150));
    release.release();
    let flushed = flushed_rx.recv_timeout(WAIT);
    let committed_after_flush = if flushed.is_ok() {
        let _ = flusher.join();
        Some(read_values_read_only(&path))
    } else {
        None
    };
    let held_result = wait_reply(held_read, WAIT);
    let write_result = wait_reply(write, WAIT);

    assert!(
        matches!(early, Err(mpsc::RecvTimeoutError::Timeout)),
        "flush returned before the held read and waiting write finished: {early:?}"
    );
    assert!(
        flushed.expect("flush timed out after releasing the held read"),
        "flush returned before the waiting write ran"
    );
    assert_eq!(
        committed_after_flush
            .unwrap()
            .expect("read-only check after flush failed"),
        vec![7]
    );
    assert_eq!(
        held_result
            .expect("held read timed out after release")
            .expect("held read failed"),
        0
    );
    write_result
        .expect("waiting write timed out after release")
        .expect("waiting write failed");
}

#[test]
fn a_waiting_write_commits_after_the_handle_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dropped_handle.sqlite");
    let db = Database::new(path.clone());
    db.migrate("a", A).wait().unwrap();

    let (held_read, mut release) = hold_read(&db, "a", |conn| {
        conn.query_row(r#"SELECT COUNT(*) FROM "a.t""#, [], |r| r.get::<_, i64>(0))
    });
    let write = db.write("a", |tx| tx.execute(r#"INSERT INTO "a.t" VALUES (99)"#, []));

    drop(write);
    drop(db);
    release.release();

    assert_eq!(
        wait_reply(held_read, WAIT)
            .expect("held read timed out after release")
            .expect("held read failed"),
        0
    );

    let deadline = Instant::now() + WAIT;
    loop {
        match read_values_read_only(&path) {
            Ok(values) if values == vec![99] => return,
            other if Instant::now() >= deadline => {
                panic!(
                    "waiting write did not commit after handle was dropped; last read: {other:?}"
                );
            }
            _ => thread::sleep(Duration::from_millis(10)),
        }
    }
}
