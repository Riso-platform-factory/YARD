//! Request ordering, concurrency, failure propagation, TEMP session routing,
//! shutdown draining, and load guarantees for `yard_data::Database`.

mod common;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};
use yard_data::{DataError, Database, Db, Reply, rusqlite};

type MigrationSteps = &'static [&'static str];
type ReplyResult<T> = Result<Result<T, DataError>, mpsc::RecvTimeoutError>;

const A: MigrationSteps = &[r#"CREATE TABLE "a.t" (value INTEGER)"#];
const A_TWO: MigrationSteps = &[
    r#"CREATE TABLE "a.t" (value INTEGER)"#,
    r#"ALTER TABLE "a.t" ADD COLUMN note TEXT NOT NULL DEFAULT ''"#,
];
const A_EDITED: MigrationSteps = &[
    r#"CREATE TABLE "a.t" (value INTEGER)"#,
    r#"ALTER TABLE "a.t" ADD COLUMN note TEXT NOT NULL DEFAULT 'edited'"#,
];
const A_FAILED: MigrationSteps = &[r#"CREATE TABLE "a.t" (value INTEGER)"#, "INVALID SQL"];
const B: MigrationSteps = &[r#"CREATE TABLE "b.t" (value INTEGER)"#];
const C: MigrationSteps = &[r#"CREATE TABLE "c.t" (value INTEGER)"#];
const D: MigrationSteps = &[r#"CREATE TABLE "d.t" (value INTEGER)"#];
const D_TWO: MigrationSteps = &[
    r#"CREATE TABLE "d.t" (value INTEGER)"#,
    r#"ALTER TABLE "d.t" ADD COLUMN extra TEXT NOT NULL DEFAULT ''"#,
];

const TIMEOUT: Duration = Duration::from_secs(30);

struct ReleaseGuard(Option<mpsc::Sender<()>>);

impl ReleaseGuard {
    fn release(&mut self) {
        if let Some(tx) = self.0.take() {
            tx.send(()).ok();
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
        entered_tx.send(()).ok();
        release_rx
            .recv_timeout(TIMEOUT)
            .expect("held read barrier was not released before timeout");
        query(conn)
    });
    entered_rx
        .recv_timeout(TIMEOUT)
        .expect("held read did not enter its closure before timeout");
    (reply, guard)
}

fn hold_write<T: Send + 'static>(
    db: &Database,
    extension: &str,
    work: impl FnOnce(&Db<'_>) -> rusqlite::Result<T> + Send + 'static,
) -> (Reply<T>, ReleaseGuard) {
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let guard = ReleaseGuard(Some(release_tx));
    let reply = db.write(extension, move |tx| {
        entered_tx.send(()).ok();
        release_rx
            .recv_timeout(TIMEOUT)
            .expect("held write barrier was not released before timeout");
        work(tx)
    });
    entered_rx
        .recv_timeout(TIMEOUT)
        .expect("held write did not enter its closure before timeout");
    (reply, guard)
}

fn spawn_reply<T: Send + 'static>(
    reply: Reply<T>,
) -> (mpsc::Receiver<Result<T, DataError>>, thread::JoinHandle<()>) {
    let (done_tx, done_rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        done_tx.send(reply.wait()).ok();
    });
    (done_rx, handle)
}

fn wait_reply<T: Send + 'static>(reply: Reply<T>, timeout: Duration) -> ReplyResult<T> {
    let (done_rx, handle) = spawn_reply(reply);
    let result = done_rx.recv_timeout(timeout);
    if result.is_ok() {
        handle.join().expect("reply waiter thread panicked");
    }
    result
}

fn read_all_values(db: &Database, extension: &str) -> Reply<Vec<i64>> {
    let sql = format!(r#"SELECT value FROM "{extension}.t" ORDER BY rowid"#);
    db.read(extension, move |conn| {
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
        rows.collect()
    })
}

fn read_values_read_only(path: &Path, table: &str) -> rusqlite::Result<Vec<i64>> {
    let conn =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    let sql = format!(r#"SELECT value FROM "{table}" ORDER BY rowid"#);
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
    rows.collect()
}

#[test]
fn ready_extension_reads_run_concurrently_and_bypass_migrating_or_refused_extensions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bypass.sqlite");

    // Seed extension `d` with two steps so reopening with one step refuses it as `Newer`.
    {
        let db = Database::new(path.clone());
        db.migrate("a", A).wait().unwrap();
        db.migrate("c", C).wait().unwrap();
        db.migrate("d", D_TWO).wait().unwrap();
        db.write("c", |tx| {
            tx.execute(r#"INSERT INTO "c.t" VALUES (11)"#, [])?;
            Ok(())
        })
        .wait()
        .unwrap();
        db.flush();
    }

    let (db, mig) = common::reopen(path.clone(), |db| db.migrate("a", A).wait());
    mig.unwrap();
    db.migrate("c", C).wait().unwrap();
    // Warm `c` into the ready state so its reads go directly to the reader pool.
    assert_eq!(read_all_values(&db, "c").wait().unwrap(), vec![11]);

    // 1. Two reads of the same ready extension run at the same time.
    let (c_held, mut c_release) = hold_read(&db, "c", |conn| {
        conn.query_row(r#"SELECT value FROM "c.t""#, [], |r| r.get::<_, i64>(0))
    });
    let c_concurrent = wait_reply(read_all_values(&db, "c"), TIMEOUT);
    c_release.release();
    assert_eq!(
        c_concurrent
            .expect("concurrent read on ready extension timed out")
            .expect("concurrent read on ready extension failed"),
        vec![11]
    );
    assert_eq!(
        wait_reply(c_held, TIMEOUT)
            .expect("held read on ready extension timed out")
            .expect("held read on ready extension failed"),
        11
    );

    // 2. While `b`'s migration waits behind `a`'s held write, ready `c`'s reads finish.
    let (a_held, mut a_release) = hold_write(&db, "a", |tx| {
        tx.execute(r#"INSERT INTO "a.t" VALUES (1)"#, [])
    });
    let b_migrate = db.migrate("b", B);
    let c_while_waiting = wait_reply(read_all_values(&db, "c"), TIMEOUT);
    a_release.release();
    assert_eq!(
        c_while_waiting
            .expect("ready read waited for another extension's queued migration")
            .expect("ready read failed"),
        vec![11]
    );
    wait_reply(a_held, TIMEOUT)
        .expect("held write timed out")
        .expect("held write failed");
    wait_reply(b_migrate, TIMEOUT)
        .expect("migration timed out after writer release")
        .expect("migration failed");

    // 3. While another extension's migration is blocked on a SQLite lock held by another
    //    connection, ready `c`'s reads finish.
    let locker = rusqlite::Connection::open(&path).unwrap();
    locker.execute_batch("BEGIN IMMEDIATE").unwrap();
    let e_migrate = db.migrate("e", &[r#"CREATE TABLE "e.t" (value INTEGER)"#]);
    let c_while_running = wait_reply(read_all_values(&db, "c"), TIMEOUT);
    locker.execute_batch("ROLLBACK").unwrap();
    drop(locker);
    assert_eq!(
        c_while_running
            .expect("ready read waited for another extension's running migration")
            .expect("ready read failed"),
        vec![11]
    );
    let e_outcome = wait_reply(e_migrate, TIMEOUT).expect("migration timed out");
    assert!(
        matches!(e_outcome, Ok(()) | Err(DataError::Busy)),
        "expected migration to succeed or report Busy, got {e_outcome:?}"
    );

    // 4. While extension `d` is refused (`Newer`), ready `c`'s reads still finish.
    assert!(matches!(
        db.migrate("d", D).wait(),
        Err(DataError::Newer {
            declared: 1,
            recorded: 2
        })
    ));
    assert!(matches!(
        db.read("d", |_| -> rusqlite::Result<()> {
            panic!("refused read ran")
        })
        .wait(),
        Err(DataError::Newer {
            declared: 1,
            recorded: 2
        })
    ));
    assert_eq!(
        wait_reply(read_all_values(&db, "c"), TIMEOUT)
            .expect("ready read waited behind refused extension")
            .expect("ready read failed"),
        vec![11]
    );
}

#[test]
fn waiting_and_later_requests_for_a_refused_migration_all_fail_without_running() {
    for kind in ["newer", "edited", "failed"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("refused_queue.sqlite");
        {
            let db = Database::new(path.clone());
            db.migrate("a", A_TWO).wait().unwrap();
            db.migrate("b", B).wait().unwrap();
            db.flush();
        }

        let (db, mig) = common::reopen(path, |db| db.migrate("b", B).wait());
        mig.unwrap();
        let steps: MigrationSteps = match kind {
            "newer" => A,
            "edited" => A_EDITED,
            _ => A_FAILED,
        };
        let check_err = |err: &DataError| match kind {
            "newer" => matches!(
                err,
                DataError::Newer {
                    declared: 1,
                    recorded: 2
                }
            ),
            _ => matches!(err, DataError::Migration),
        };

        // Hold the writer so `a`'s migration and follow-up reads/writes all queue behind it.
        let (b_held, mut b_release) = hold_write(&db, "b", |tx| {
            tx.execute(r#"INSERT INTO "b.t" VALUES (1)"#, [])
        });
        let mig = db.migrate("a", steps);
        let ran = Arc::new(AtomicBool::new(false));
        let mut waiting_reads = Vec::new();
        let mut waiting_writes = Vec::new();
        for _ in 0..3 {
            let ran_r = ran.clone();
            waiting_reads.push(db.read("a", move |_| -> rusqlite::Result<()> {
                ran_r.store(true, Ordering::SeqCst);
                Ok(())
            }));
            let ran_w = ran.clone();
            waiting_writes.push(db.write("a", move |_| -> rusqlite::Result<()> {
                ran_w.store(true, Ordering::SeqCst);
                Ok(())
            }));
        }

        let (flushed_tx, flushed_rx) = mpsc::channel();
        let flush_db = db.clone();
        let flusher = thread::spawn(move || {
            flush_db.flush();
            flushed_tx.send(()).ok();
        });

        b_release.release();
        flushed_rx
            .recv_timeout(TIMEOUT)
            .unwrap_or_else(|_| panic!("{kind}: flush did not return after refused migration"));
        flusher.join().expect("flusher thread panicked");
        wait_reply(b_held, TIMEOUT)
            .expect("held write timed out")
            .expect("held write failed");

        let mig_err = wait_reply(mig, TIMEOUT)
            .expect("migration reply timed out")
            .expect_err("expected migration refusal");
        assert!(
            check_err(&mig_err),
            "{kind}: wrong migration error: {mig_err:?}"
        );
        for (i, read) in waiting_reads.into_iter().enumerate() {
            let err = wait_reply(read, TIMEOUT)
                .expect("waiting read timed out")
                .expect_err("waiting read must be refused");
            assert!(check_err(&err), "{kind}: waiting read {i} got {err:?}");
        }
        for (i, write) in waiting_writes.into_iter().enumerate() {
            let err = wait_reply(write, TIMEOUT)
                .expect("waiting write timed out")
                .expect_err("waiting write must be refused");
            assert!(check_err(&err), "{kind}: waiting write {i} got {err:?}");
        }
        assert!(
            !ran.load(Ordering::SeqCst),
            "{kind}: a waiting closure ran despite refused migration"
        );
        assert!(db.is_idle(), "{kind}: database should be idle after flush");

        // Requests sent after the refusal also fail with the same error without running.
        for i in 0..2 {
            let ran_r = ran.clone();
            let err = wait_reply(
                db.read("a", move |_| -> rusqlite::Result<()> {
                    ran_r.store(true, Ordering::SeqCst);
                    Ok(())
                }),
                TIMEOUT,
            )
            .expect("later read timed out")
            .expect_err("later read must be refused");
            assert!(check_err(&err), "{kind}: later read {i} got {err:?}");

            let ran_w = ran.clone();
            let err = wait_reply(
                db.write("a", move |_| -> rusqlite::Result<()> {
                    ran_w.store(true, Ordering::SeqCst);
                    Ok(())
                }),
                TIMEOUT,
            )
            .expect("later write timed out")
            .expect_err("later write must be refused");
            assert!(check_err(&err), "{kind}: later write {i} got {err:?}");
        }
        assert!(
            !ran.load(Ordering::SeqCst),
            "{kind}: a later closure ran despite refused migration"
        );
        assert!(db.flush_timeout(TIMEOUT));
        assert!(db.is_idle());
    }
}

#[test]
fn reads_waiting_behind_a_busy_migration_get_busy_and_next_request_migrates() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("busy_migrate.sqlite");
    let db = Database::new(path.clone());
    db.migrate("b", B).wait().unwrap();
    db.flush();

    let locker = rusqlite::Connection::open(&path).unwrap();
    locker.execute_batch("BEGIN IMMEDIATE").unwrap();

    let mig = db.migrate("a", A);
    let ran = Arc::new(AtomicBool::new(false));
    let ran_1 = ran.clone();
    let read_1 = db.read("a", move |conn| {
        ran_1.store(true, Ordering::SeqCst);
        conn.query_row(r#"SELECT COUNT(*) FROM "a.t""#, [], |r| r.get::<_, i64>(0))
    });
    let ran_2 = ran.clone();
    let read_2 = db.read("a", move |conn| {
        ran_2.store(true, Ordering::SeqCst);
        conn.query_row(r#"SELECT COUNT(*) FROM "a.t""#, [], |r| r.get::<_, i64>(0))
    });

    assert!(matches!(
        wait_reply(mig, TIMEOUT).expect("migration timed out"),
        Err(DataError::Busy)
    ));
    assert!(matches!(
        wait_reply(read_1, TIMEOUT).expect("first waiting read timed out"),
        Err(DataError::Busy)
    ));
    assert!(matches!(
        wait_reply(read_2, TIMEOUT).expect("second waiting read timed out"),
        Err(DataError::Busy)
    ));
    assert!(
        !ran.load(Ordering::SeqCst),
        "read closure must not run while migration is Busy"
    );

    locker.execute_batch("ROLLBACK").unwrap();
    drop(locker);

    // Next request on `a` must run the pending migration and succeed.
    assert_eq!(
        wait_reply(read_all_values(&db, "a"), TIMEOUT)
            .expect("recovery read timed out")
            .expect("recovery read failed"),
        Vec::<i64>::new()
    );
    assert!(db.flush_timeout(TIMEOUT));
    assert!(db.is_idle());
}

#[test]
fn panicking_erroring_and_dropped_reads_let_waiting_writes_run_and_become_idle() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("read_failures.sqlite");
    let db = Database::new(path.clone());
    db.migrate("a", A).wait().unwrap();

    // 1. A read closure that panics.
    let panic_read = db.read::<()>("a", |_| panic!("boom inside read closure"));
    let write_after_panic = db.write("a", |tx| tx.execute(r#"INSERT INTO "a.t" VALUES (1)"#, []));
    assert!(matches!(
        wait_reply(panic_read, TIMEOUT).expect("panicking read timed out"),
        Err(DataError::Panicked)
    ));
    assert_eq!(
        wait_reply(write_after_panic, TIMEOUT)
            .expect("write after panicking read timed out")
            .expect("write after panicking read failed"),
        1
    );
    assert!(db.flush_timeout(TIMEOUT));
    assert!(db.is_idle(), "database must be idle after panicking read");

    // 2. A read closure that returns an SQL error.
    let sql_err_read = db.read("a", |conn| {
        conn.query_row(r#"SELECT missing_column FROM "a.t""#, [], |r| {
            r.get::<_, i64>(0)
        })
    });
    let write_after_err = db.write("a", |tx| tx.execute(r#"INSERT INTO "a.t" VALUES (2)"#, []));
    assert!(matches!(
        wait_reply(sql_err_read, TIMEOUT).expect("erroring read timed out"),
        Err(DataError::Sql(_))
    ));
    assert_eq!(
        wait_reply(write_after_err, TIMEOUT)
            .expect("write after erroring read timed out")
            .expect("write after erroring read failed"),
        1
    );
    assert!(db.flush_timeout(TIMEOUT));
    assert!(db.is_idle(), "database must be idle after erroring read");

    // 3. A Reply dropped before its request ran (held behind an earlier write of `a`).
    let (held_write, mut release) = hold_write(&db, "a", |tx| {
        tx.execute(r#"INSERT INTO "a.t" VALUES (3)"#, [])
    });
    assert!(!db.is_idle());
    let dropped_read = db.read("a", |conn| {
        conn.query_row(r#"SELECT COUNT(*) FROM "a.t""#, [], |r| r.get::<_, i64>(0))
    });
    drop(dropped_read);
    let write_after_drop = db.write("a", |tx| tx.execute(r#"INSERT INTO "a.t" VALUES (4)"#, []));
    release.release();

    assert_eq!(
        wait_reply(held_write, TIMEOUT)
            .expect("held write timed out")
            .expect("held write failed"),
        1
    );
    assert_eq!(
        wait_reply(write_after_drop, TIMEOUT)
            .expect("write after dropped read timed out")
            .expect("write after dropped read failed"),
        1
    );
    assert!(db.flush_timeout(TIMEOUT));
    assert!(db.is_idle(), "database must be idle after dropped read");
    assert_eq!(read_all_values(&db, "a").wait().unwrap(), vec![1, 2, 3, 4]);
}

#[test]
fn temp_objects_keep_read_on_writer_read_only_in_order_and_other_extensions_work() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::new(dir.path().join("temp_order.sqlite"));
    db.migrate("a", A).wait().unwrap();
    db.migrate("b", B).wait().unwrap();
    db.write("b", |tx| {
        tx.execute(r#"INSERT INTO "b.t" VALUES (10)"#, [])?;
        Ok(())
    })
    .wait()
    .unwrap();
    // Ensure `b` is ready on the reader pool before `a` creates a TEMP table.
    assert_eq!(read_all_values(&db, "b").wait().unwrap(), vec![10]);

    let events = Arc::new(Mutex::new(Vec::<&'static str>::new()));

    let ev = events.clone();
    let write_1 = db.write("a", move |tx| {
        tx.execute_batch(r#"CREATE TEMP TABLE "a.tmp" (value INTEGER)"#)?;
        tx.execute(r#"INSERT INTO "a.tmp" VALUES (1)"#, [])?;
        ev.lock().unwrap().push("write1");
        Ok(())
    });

    let ev = events.clone();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let mut guard = ReleaseGuard(Some(release_tx));
    let read_1 = db.read("a", move |conn| {
        let mut stmt = conn.prepare(r#"SELECT value FROM "a.tmp" ORDER BY rowid"#)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let write_temp = conn.execute(r#"INSERT INTO "a.tmp" VALUES (99)"#, []);
        let write_main = conn.execute(r#"INSERT INTO "a.t" VALUES (99)"#, []);
        entered_tx.send(()).ok();
        release_rx
            .recv_timeout(TIMEOUT)
            .expect("held temp read was not released");
        ev.lock().unwrap().push("read1-end");
        Ok((rows, write_temp.is_err(), write_main.is_err()))
    });
    entered_rx
        .recv_timeout(TIMEOUT)
        .expect("temp read did not enter its closure");

    let ev = events.clone();
    let write_2 = db.write("a", move |tx| {
        tx.execute(r#"INSERT INTO "a.tmp" VALUES (2)"#, [])?;
        ev.lock().unwrap().push("write2");
        Ok(())
    });
    let ev = events.clone();
    let read_2 = db.read("a", move |conn| {
        let mut stmt = conn.prepare(r#"SELECT value FROM "a.tmp" ORDER BY rowid"#)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        ev.lock().unwrap().push("read2");
        Ok(rows)
    });
    let ev = events.clone();
    let write_3 = db.write("a", move |tx| {
        tx.execute(r#"INSERT INTO "a.tmp" VALUES (3)"#, [])?;
        ev.lock().unwrap().push("write3");
        Ok(())
    });

    // While `a`'s read runs on the writer, ready extension `b`'s read still completes.
    let b_during_temp_read = wait_reply(read_all_values(&db, "b"), TIMEOUT);

    guard.release();

    assert_eq!(
        b_during_temp_read
            .expect("ready read timed out during another extension's temp read")
            .expect("ready read failed"),
        vec![10]
    );
    wait_reply(write_1, TIMEOUT)
        .expect("write1 timed out")
        .expect("write1 failed");
    let (r1_rows, temp_refused, main_refused) = wait_reply(read_1, TIMEOUT)
        .expect("read1 timed out")
        .expect("read1 failed");
    assert_eq!(r1_rows, vec![1]);
    assert!(temp_refused, "temp read must refuse writes to TEMP tables");
    assert!(main_refused, "temp read must refuse writes to main tables");
    wait_reply(write_2, TIMEOUT)
        .expect("write2 timed out")
        .expect("write2 failed");
    assert_eq!(
        wait_reply(read_2, TIMEOUT)
            .expect("read2 timed out")
            .expect("read2 failed"),
        vec![1, 2]
    );
    wait_reply(write_3, TIMEOUT)
        .expect("write3 timed out")
        .expect("write3 failed");

    assert_eq!(
        *events.lock().unwrap(),
        vec!["write1", "read1-end", "write2", "read2", "write3"]
    );
    assert_eq!(
        db.read("a", |conn| {
            let mut stmt = conn.prepare(r#"SELECT value FROM "a.tmp" ORDER BY rowid"#)?;
            stmt.query_map([], |r| r.get::<_, i64>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .wait()
        .unwrap(),
        vec![1, 2, 3]
    );
    assert_eq!(
        read_all_values(&db, "a").wait().unwrap(),
        Vec::<i64>::new(),
        "refused writes during temp read must not change main table"
    );

    // Extension `b` and a new extension `c` keep working after `TEMP` exists.
    db.write("b", |tx| {
        tx.execute(r#"INSERT INTO "b.t" VALUES (20)"#, [])?;
        Ok(())
    })
    .wait()
    .unwrap();
    assert_eq!(read_all_values(&db, "b").wait().unwrap(), vec![10, 20]);
    db.migrate("c", C).wait().unwrap();
    db.write("c", |tx| {
        tx.execute(r#"INSERT INTO "c.t" VALUES (30)"#, [])?;
        Ok(())
    })
    .wait()
    .unwrap();
    assert_eq!(read_all_values(&db, "c").wait().unwrap(), vec![30]);
}

struct DropSignal {
    tx: Option<mpsc::Sender<()>>,
}

impl Drop for DropSignal {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            tx.send(()).ok();
        }
    }
}

#[test]
fn dropping_last_handle_finishes_running_and_waiting_requests_then_stops_threads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shutdown.sqlite");
    let (gone_tx, gone_rx) = mpsc::channel();
    let signal = Arc::new(DropSignal { tx: Some(gone_tx) });
    let weak = Arc::downgrade(&signal);
    let db = Database::with_open_failure(path.clone(), move || {
        let _keep = &signal;
    });

    db.migrate("a", A).wait().unwrap();
    db.flush();

    let held_done = Arc::new(AtomicBool::new(false));
    let write_done = Arc::new(AtomicBool::new(false));
    let read_done = Arc::new(AtomicBool::new(false));

    let hd = held_done.clone();
    let (held_read, mut release) = hold_read(&db, "a", move |conn| {
        let count: i64 = conn.query_row(r#"SELECT COUNT(*) FROM "a.t""#, [], |r| r.get(0))?;
        hd.store(true, Ordering::SeqCst);
        Ok(count)
    });

    let wd = write_done.clone();
    let waiting_write = db.write("a", move |tx| {
        tx.execute(r#"INSERT INTO "a.t" VALUES (42)"#, [])?;
        wd.store(true, Ordering::SeqCst);
        Ok(())
    });

    let rd = read_done.clone();
    let waiting_read = db.read("a", move |conn| {
        let mut stmt = conn.prepare(r#"SELECT value FROM "a.t" ORDER BY rowid"#)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rd.store(true, Ordering::SeqCst);
        Ok(rows)
    });

    drop(db);
    assert!(
        weak.upgrade().is_some(),
        "database threads must stay alive while a read is held and requests wait"
    );

    release.release();

    assert_eq!(
        wait_reply(held_read, TIMEOUT)
            .expect("held read timed out")
            .expect("held read failed"),
        0
    );
    wait_reply(waiting_write, TIMEOUT)
        .expect("waiting write timed out")
        .expect("waiting write failed");
    assert_eq!(
        wait_reply(waiting_read, TIMEOUT)
            .expect("waiting read timed out")
            .expect("waiting read failed"),
        vec![42]
    );
    gone_rx
        .recv_timeout(TIMEOUT)
        .expect("database threads did not exit after all requests finished");
    assert!(held_done.load(Ordering::SeqCst));
    assert!(write_done.load(Ordering::SeqCst));
    assert!(read_done.load(Ordering::SeqCst));
    assert_eq!(read_values_read_only(&path, "a.t").unwrap(), vec![42]);
}

struct XorShift64(u64);

impl XorShift64 {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn gen_usize(&mut self, upper: usize) -> usize {
        (self.next_u64() as usize) % upper
    }
}

const LOAD_EXTS: [&str; 3] = ["a", "b", "c"];
const LOAD_A_1: MigrationSteps = &[
    r#"CREATE TABLE "a.items" (writer INTEGER NOT NULL, seq INTEGER NOT NULL, part INTEGER NOT NULL, PRIMARY KEY (writer, seq, part))"#,
];
const LOAD_A_2: MigrationSteps = &[
    LOAD_A_1[0],
    r#"ALTER TABLE "a.items" ADD COLUMN tag TEXT NOT NULL DEFAULT 'v2'"#,
];
const LOAD_B_1: MigrationSteps = &[
    r#"CREATE TABLE "b.items" (writer INTEGER NOT NULL, seq INTEGER NOT NULL, part INTEGER NOT NULL, PRIMARY KEY (writer, seq, part))"#,
];
const LOAD_B_2: MigrationSteps = &[
    LOAD_B_1[0],
    r#"ALTER TABLE "b.items" ADD COLUMN tag TEXT NOT NULL DEFAULT 'v2'"#,
];
const LOAD_C_1: MigrationSteps = &[
    r#"CREATE TABLE "c.items" (writer INTEGER NOT NULL, seq INTEGER NOT NULL, part INTEGER NOT NULL, PRIMARY KEY (writer, seq, part))"#,
];
const LOAD_C_2: MigrationSteps = &[
    LOAD_C_1[0],
    r#"ALTER TABLE "c.items" ADD COLUMN tag TEXT NOT NULL DEFAULT 'v2'"#,
];

fn load_steps(ext_idx: usize, phase: usize) -> MigrationSteps {
    match (ext_idx, phase) {
        (0, 0) => LOAD_A_1,
        (0, _) => LOAD_A_2,
        (1, 0) => LOAD_B_1,
        (1, _) => LOAD_B_2,
        (_, 0) => LOAD_C_1,
        _ => LOAD_C_2,
    }
}

fn check_snapshot(
    thread_idx: usize,
    ext: &str,
    step: usize,
    expected_own_seq: i64,
    rows: Vec<(i64, i64, i64)>,
) {
    let mut by_write: BTreeMap<(i64, i64), BTreeSet<i64>> = BTreeMap::new();
    for (writer, seq, part) in rows {
        by_write.entry((writer, seq)).or_default().insert(part);
    }

    let mut per_writer: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
    for ((writer, seq), parts) in by_write {
        assert_eq!(
            parts,
            BTreeSet::from([1, 2]),
            "thread {thread_idx}, ext {ext}, step {step}: partial write observed for ({writer}, {seq}): {parts:?}"
        );
        per_writer.entry(writer).or_default().insert(seq);
    }

    let own = per_writer.remove(&(thread_idx as i64)).unwrap_or_default();
    let expected: BTreeSet<i64> = (1..=expected_own_seq).collect();
    assert_eq!(
        own, expected,
        "thread {thread_idx}, ext {ext}, step {step}: own write visibility mismatch"
    );

    for (writer, seqs) in per_writer {
        let max_seq = *seqs.iter().next_back().unwrap_or(&0);
        let contiguous: BTreeSet<i64> = (1..=max_seq).collect();
        assert_eq!(
            seqs, contiguous,
            "thread {thread_idx}, ext {ext}, step {step}: gap in writes observed from thread {writer}"
        );
    }
}

#[test]
fn mixed_load_across_extensions_and_threads_keeps_order_and_atomicity() {
    const THREADS: usize = 4;
    const OPS_PER_PHASE: usize = 75;

    let dir = tempfile::tempdir().unwrap();
    let db = Database::new(dir.path().join("load.sqlite"));

    let mut prev_seq = [[0i64; 3]; THREADS];
    for phase in 0..2 {
        let mut workers = Vec::new();
        let (done_tx, done_rx) = mpsc::channel();
        for (thread_idx, &start_seq) in prev_seq.iter().enumerate() {
            let db = db.clone();
            let done_tx = done_tx.clone();
            workers.push(thread::spawn(move || {
                let mut rng = XorShift64(
                    0x9E37_79B9_7F4A_7C15 ^ ((phase as u64) << 32) ^ (thread_idx as u64 + 1),
                );
                let mut own_seq = start_seq;
                let mut migrates = Vec::new();
                let mut writes = Vec::new();
                let mut reads = Vec::new();

                // Ensure each thread submits step migrations before its first write/read.
                for (ext_idx, ext) in LOAD_EXTS.iter().enumerate() {
                    migrates.push((ext_idx, db.migrate(ext, load_steps(ext_idx, phase))));
                }

                for step in 0..OPS_PER_PHASE {
                    let ext_idx = rng.gen_usize(3);
                    let ext = LOAD_EXTS[ext_idx];
                    match rng.gen_usize(10) {
                        0 => {
                            migrates.push((ext_idx, db.migrate(ext, load_steps(ext_idx, phase))));
                        }
                        1..=5 => {
                            own_seq[ext_idx] += 1;
                            let seq = own_seq[ext_idx];
                            let sql = format!(
                                r#"INSERT INTO "{ext}.items" (writer, seq, part) VALUES (?1, ?2, ?3)"#
                            );
                            writes.push((
                                ext,
                                step,
                                db.write(ext, move |tx| {
                                    tx.execute(&sql, (thread_idx as i64, seq, 1i64))?;
                                    tx.execute(&sql, (thread_idx as i64, seq, 2i64))?;
                                    Ok(())
                                }),
                            ));
                        }
                        _ => {
                            let expected = own_seq[ext_idx];
                            let sql = if phase == 0 {
                                format!(
                                    r#"SELECT writer, seq, part FROM "{ext}.items" ORDER BY writer, seq, part"#
                                )
                            } else {
                                format!(
                                    r#"SELECT writer, seq, part FROM "{ext}.items" WHERE tag = 'v2' ORDER BY writer, seq, part"#
                                )
                            };
                            reads.push((
                                ext,
                                step,
                                expected,
                                db.read(ext, move |conn| {
                                    let mut stmt = conn.prepare(&sql)?;
                                    stmt.query_map([], |r| {
                                        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                                    })?
                                    .collect::<rusqlite::Result<Vec<_>>>()
                                }),
                            ));
                        }
                    }
                }

                for (ext_idx, reply) in migrates {
                    reply
                        .wait()
                        .unwrap_or_else(|e| panic!("phase {phase}, thread {thread_idx}, ext {ext_idx}: migrate failed: {e}"));
                }
                for (ext, step, reply) in writes {
                    reply
                        .wait()
                        .unwrap_or_else(|e| panic!("phase {phase}, thread {thread_idx}, ext {ext}, step {step}: write failed: {e}"));
                }
                for (ext, step, expected, reply) in reads {
                    let rows = reply
                        .wait()
                        .unwrap_or_else(|e| panic!("phase {phase}, thread {thread_idx}, ext {ext}, step {step}: read failed: {e}"));
                    check_snapshot(thread_idx, ext, step, expected, rows);
                }
                done_tx.send((thread_idx, own_seq)).ok();
            }));
        }
        drop(done_tx);
        for _ in 0..THREADS {
            let (thread_idx, own_seq) = done_rx
                .recv_timeout(TIMEOUT)
                .unwrap_or_else(|_| panic!("phase {phase}: load worker did not finish in time"));
            prev_seq[thread_idx] = own_seq;
        }
        for worker in workers {
            worker.join().expect("load worker panicked");
        }
        assert!(db.flush_timeout(TIMEOUT));
    }
}
