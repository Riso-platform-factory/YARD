//! Acceptance tests for `Database::with_open_failure` (YARD#169, item 4):
//!
//! - called at most once per run across the writer and all four readers;
//! - called for the writer connection's first failed open, of any kind;
//! - called for a permanent error (not a database, corrupt) on any connection;
//! - not called for a transient reader open failure, `Busy`, `Newer`, or `Migration`;
//! - the database file is left byte for byte unchanged.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use yard_data::{DataError, Database, rusqlite};

type MigrationSteps = &'static [&'static str];

const A_STEP_1: &str = r#"CREATE TABLE "a.t" (id INTEGER PRIMARY KEY, text TEXT NOT NULL)"#;
const A_STEP_2: &str = r#"ALTER TABLE "a.t" ADD COLUMN done INTEGER NOT NULL DEFAULT 0"#;
const A_ONE_STEP: MigrationSteps = &[A_STEP_1];
const A_TWO_STEPS: MigrationSteps = &[A_STEP_1, A_STEP_2];
const A_EDITED_STEP_2: MigrationSteps = &[
    A_STEP_1,
    r#"ALTER TABLE "a.t" ADD COLUMN done INTEGER NOT NULL DEFAULT 1"#,
];
const A_FAILING_STEP_2: MigrationSteps = &[A_STEP_1, "NOT VALID SQL AT ALL"];
const B_STEPS: MigrationSteps =
    &[r#"CREATE TABLE "b.t" (id INTEGER PRIMARY KEY, text TEXT NOT NULL)"#];

/// Requests enough for every connection of the read pool to take some.
const READS: usize = 8;

fn new_reporting_database(file: PathBuf) -> (Database, Arc<AtomicUsize>) {
    let reports = Arc::new(AtomicUsize::new(0));
    let counter = reports.clone();
    let db = Database::with_open_failure(file, move || {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    (db, reports)
}

fn non_database_bytes(len: usize) -> Vec<u8> {
    (0u32..len as u32)
        .map(|index| (index.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect()
}

fn insert_text(db: &Database, text: &'static str) -> Result<usize, DataError> {
    db.write("a", move |db| {
        db.execute(r#"INSERT INTO "a.t" (text) VALUES (?1)"#, [text])
    })
    .wait()
}

fn texts(db: &Database) -> Result<Vec<String>, DataError> {
    db.read("a", |db| {
        db.prepare(r#"SELECT text FROM "a.t" ORDER BY id"#)?
            .query_map([], |row| row.get(0))?
            .collect()
    })
    .wait()
}

fn count_b(db: &Database) -> Result<i64, DataError> {
    db.read("b", |db| {
        db.query_row(r#"SELECT COUNT(*) FROM "b.t""#, [], |row| row.get(0))
    })
    .wait()
}

/// Moves the WAL into the main file, then overwrites the main file in place from `from`
/// to its end with bytes that are no database page. Returns the file's bytes afterwards.
fn overwrite_database(file: &Path, from: usize) -> Vec<u8> {
    {
        let raw = rusqlite::Connection::open(file).unwrap();
        let busy: i64 = raw
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
            .unwrap();
        assert_eq!(busy, 0, "the checkpoint must move the whole WAL");
    }
    let mut bytes = fs::read(file).unwrap();
    assert!(bytes.len() > from, "the file must reach beyond {from}");
    for (index, byte) in bytes.iter_mut().enumerate().skip(from) {
        *byte = 0xF0 | (index as u8 & 0x0F);
    }
    let mut open = fs::OpenOptions::new().write(true).open(file).unwrap();
    open.write_all(&bytes).unwrap();
    open.sync_all().unwrap();
    bytes
}

#[test]
fn a_file_that_is_not_a_database_reports_once() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.sqlite");
    let original = non_database_bytes(4096);
    fs::write(&file, &original).unwrap();

    let (db, reports) = new_reporting_database(file.clone());
    assert!(matches!(
        db.migrate("a", A_ONE_STEP).wait(),
        Err(DataError::Unavailable)
    ));
    assert!(matches!(
        insert_text(&db, "never"),
        Err(DataError::Unavailable)
    ));
    for index in 0..6 {
        let read = texts(&db);
        assert!(
            matches!(read, Err(DataError::Unavailable)),
            "read {index} must return Unavailable, got {read:?}"
        );
    }
    db.flush();

    assert_eq!(
        reports.load(Ordering::SeqCst),
        1,
        "a file that is not a database must report exactly once across eight requests"
    );
    assert_eq!(
        fs::read(&file).unwrap(),
        original,
        "a file that is not a database must stay byte for byte unchanged"
    );
    drop(db);
    let beside: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(
        beside,
        ["data.sqlite"],
        "nothing may be written beside the file"
    );
}

#[test]
fn corrupt_pages_on_a_reader_report_once() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.sqlite");
    let (db, reports) = new_reporting_database(file.clone());
    db.migrate("a", A_ONE_STEP).wait().unwrap();
    db.migrate("b", B_STEPS).wait().unwrap();
    insert_text(&db, "kept").unwrap();
    db.write("b", |db| {
        db.execute(r#"INSERT INTO "b.t" (text) VALUES ('kept')"#, [])
    })
    .wait()
    .unwrap();
    // Open the writer and all four pooled reader connections before corrupting the file.
    for _ in 0..READS {
        assert_eq!(texts(&db).unwrap(), ["kept"]);
        assert_eq!(count_b(&db).unwrap(), 1);
    }
    db.flush();
    assert_eq!(reports.load(Ordering::SeqCst), 0);

    let header = fs::read(&file).unwrap();
    let page = usize::from(u16::from_be_bytes([header[16], header[17]]));
    let corrupt = overwrite_database(&file, page);

    // `b` has no pending write, so its reads go straight to the read pool.
    assert!(matches!(count_b(&db), Err(DataError::Unavailable)));
    assert_eq!(
        reports.load(Ordering::SeqCst),
        1,
        "a permanent corruption error on a reader must report once"
    );
    for index in 1..READS {
        let read = count_b(&db);
        assert!(
            matches!(read, Err(DataError::Unavailable)),
            "read {index} must return Unavailable, got {read:?}"
        );
    }
    assert!(matches!(
        insert_text(&db, "never"),
        Err(DataError::Unavailable)
    ));
    assert!(matches!(texts(&db), Err(DataError::Unavailable)));
    db.flush();

    assert_eq!(
        reports.load(Ordering::SeqCst),
        1,
        "later failures on readers or writer must not report a second time"
    );
    assert_eq!(
        fs::read(&file).unwrap(),
        corrupt,
        "a corrupt database file must stay byte for byte unchanged"
    );
}

#[test]
fn busy_newer_and_a_failed_migration_do_not_report() {
    // Busy on an already open writer connection and on a fresh initial open.
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data.sqlite");
        let (db, reports) = new_reporting_database(file.clone());
        db.migrate("a", A_ONE_STEP).wait().unwrap();
        insert_text(&db, "before").unwrap();
        db.flush();

        let locker = rusqlite::Connection::open(&file).unwrap();
        locker.execute_batch("BEGIN EXCLUSIVE").unwrap();

        let busy_open = insert_text(&db, "blocked-open");
        assert!(
            matches!(busy_open, Err(DataError::Busy)),
            "expected Busy on open writer, got {busy_open:?}"
        );

        let (fresh_db, fresh_reports) = new_reporting_database(file.clone());
        let busy_initial = fresh_db.migrate("a", A_ONE_STEP).wait();
        assert!(
            matches!(busy_initial, Err(DataError::Busy)),
            "expected Busy on initial open, got {busy_initial:?}"
        );
        fresh_db.flush();

        locker.execute_batch("ROLLBACK").unwrap();
        drop(locker);

        assert_eq!(
            reports.load(Ordering::SeqCst),
            0,
            "Busy on an open connection must not report"
        );
        assert_eq!(
            fresh_reports.load(Ordering::SeqCst),
            0,
            "Busy on initial open must not report"
        );
    }

    // Newer schema and edited migration step (same fixtures as `migrate_fixes.rs`).
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data.sqlite");
        {
            let db = Database::new(file.clone());
            db.migrate("a", A_TWO_STEPS).wait().unwrap();
            db.migrate("b", B_STEPS).wait().unwrap();
            db.flush();
        }

        let (newer_db, newer_reports) = new_reporting_database(file.clone());
        assert!(matches!(
            newer_db.migrate("a", A_ONE_STEP).wait(),
            Err(DataError::Newer {
                declared: 1,
                recorded: 2
            })
        ));
        assert!(matches!(
            newer_db.read("a", |_| Ok(())).wait(),
            Err(DataError::Newer {
                declared: 1,
                recorded: 2
            })
        ));
        newer_db.flush();
        assert_eq!(
            newer_reports.load(Ordering::SeqCst),
            0,
            "Newer must not report"
        );

        let (edited_db, edited_reports) = new_reporting_database(file.clone());
        assert!(matches!(
            edited_db.migrate("a", A_EDITED_STEP_2).wait(),
            Err(DataError::Migration)
        ));
        assert!(matches!(
            edited_db.write("a", |_| Ok(())).wait(),
            Err(DataError::Migration)
        ));
        edited_db.flush();
        assert_eq!(
            edited_reports.load(Ordering::SeqCst),
            0,
            "an edited migration step must not report"
        );
    }

    // Failing SQL migration step (same fixture as `migrate_fixes.rs`).
    {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data.sqlite");
        let (db, reports) = new_reporting_database(file);
        assert!(matches!(
            db.migrate("a", A_FAILING_STEP_2).wait(),
            Err(DataError::Migration)
        ));
        assert!(matches!(
            db.read("a", |_| Ok(())).wait(),
            Err(DataError::Migration)
        ));
        db.flush();
        assert_eq!(
            reports.load(Ordering::SeqCst),
            0,
            "a failing migration step must not report"
        );
    }
}

#[cfg(unix)]
mod unix_open_failure {
    use super::*;
    use std::{os::unix::fs::PermissionsExt, thread, time::Duration};

    /// Longer than `DatabaseThread`'s one-second pause between two attempts to reopen a file
    /// that failed transiently. Used only to wait out that backoff, never to wait for requests.
    const REOPEN_PAUSE: Duration = Duration::from_millis(1500);

    /// A path with every permission taken away, restored on drop.
    struct Unreadable {
        path: PathBuf,
        mode: u32,
    }

    impl Unreadable {
        /// `None` when permissions do not stop this process (for example, root).
        fn new(path: &Path) -> Option<Self> {
            let mode = fs::metadata(path).unwrap().permissions().mode();
            fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
            let guard = Self {
                path: path.to_owned(),
                mode,
            };
            let still_open = if path.is_dir() {
                fs::read_dir(path).is_ok()
            } else {
                fs::File::open(path).is_ok()
            };
            if still_open {
                eprintln!(
                    "skipped: permissions do not stop this process (it runs as root), so {} \
                     cannot be made unreadable",
                    path.display()
                );
                return None;
            }
            Some(guard)
        }
    }

    impl Drop for Unreadable {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(self.mode));
        }
    }

    fn migrated_file() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data.sqlite");
        let db = Database::new(file.clone());
        db.migrate("a", A_ONE_STEP).wait().unwrap();
        insert_text(&db, "kept").unwrap();
        db.flush();
        (dir, file)
    }

    #[test]
    fn an_unreadable_file_reports_the_writers_first_failure_once() {
        let (_dir, file) = migrated_file();
        let Some(unreadable) = Unreadable::new(&file) else {
            return;
        };

        let (db, reports) = new_reporting_database(file.clone());
        let migrated = db.migrate("a", A_ONE_STEP).wait();
        assert!(
            matches!(migrated, Err(DataError::Unavailable)),
            "while the file is unreadable, migrate must return Unavailable, got {migrated:?}"
        );
        assert_eq!(
            reports.load(Ordering::SeqCst),
            1,
            "the writer's first failed open must report once"
        );

        drop(unreadable);
        thread::sleep(REOPEN_PAUSE);

        let write = insert_text(&db, "after");
        assert!(
            matches!(write, Ok(1)),
            "once readable, the next write must succeed, got {write:?}"
        );
        let read = texts(&db);
        assert!(
            matches!(&read, Ok(rows) if rows == &["kept", "after"]),
            "once readable, the next read must return every row, got {read:?}"
        );
        db.flush();
        assert_eq!(
            reports.load(Ordering::SeqCst),
            1,
            "recovering after the writer's first failed open must not report again"
        );
    }

    /// Seam: migrating and writing opens only the writer connection and marks `a` ready,
    /// so subsequent reads go straight to the read pool without reopening the writer.
    #[test]
    fn a_reader_that_fails_for_a_moment_does_not_report() {
        let (_dir, file) = migrated_file();
        let (db, reports) = new_reporting_database(file.clone());
        db.migrate("a", A_ONE_STEP).wait().unwrap();
        insert_text(&db, "second").unwrap();
        db.flush();
        assert_eq!(reports.load(Ordering::SeqCst), 0);

        let Some(unreadable) = Unreadable::new(&file) else {
            return;
        };
        for index in 0..READS {
            let read = texts(&db);
            assert!(
                matches!(read, Err(DataError::Unavailable)),
                "while unreadable, reader read {index} must return Unavailable, got {read:?}"
            );
        }
        db.flush();
        assert_eq!(
            reports.load(Ordering::SeqCst),
            0,
            "transient reader open failures must not report"
        );

        drop(unreadable);
        thread::sleep(REOPEN_PAUSE);

        for index in 0..READS * 2 {
            let read = texts(&db);
            assert!(
                matches!(&read, Ok(rows) if rows == &["kept", "second"]),
                "once readable, reader read {index} must succeed, got {read:?}"
            );
        }
        db.flush();
        assert_eq!(
            reports.load(Ordering::SeqCst),
            0,
            "a reader that failed transiently and recovered must never report"
        );
    }
}
