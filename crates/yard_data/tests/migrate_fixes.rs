//! Acceptance tests for three fixes of `yard_data/database`, from the Migrations bullet, the
//! failure table, and the Tests list of `docs/src/development/data-store.md`:
//!
//! - foreign keys are off while a migration step runs and checked before it commits (YARD#126);
//! - a declared step is compared with the recorded one as SQL tokens (YARD#169, third item);
//! - a file that cannot be opened for the moment is opened again (YARD#169, first item).
//!
//! A migration step is SQL text, so the public API gives no way to make a step panic. The
//! "foreign keys are on again" tests cover every way a migration can end through that API.

mod common;

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};
use yard_data::{DataError, Database, rusqlite};

type MigrationSteps = &'static [&'static str];
type ParentRow = (i64, String);
type ChildRow = (i64, Option<i64>, String);
type Rows = (Vec<ParentRow>, Vec<ChildRow>);
type Failures = Vec<String>;

/// Longer than the contract's pause between two attempts to open the file ("at most once a
/// second for each connection").
const REOPEN_PAUSE: Duration = Duration::from_millis(1500);

const OTHER_STEPS: MigrationSteps =
    &[r#"CREATE TABLE "other.t" (id INTEGER PRIMARY KEY, label TEXT NOT NULL)"#];

/// Migration steps built at run time, for `Database::migrate`'s `'static` list.
fn steps(list: &[&str]) -> MigrationSteps {
    list.iter()
        .map(|sql| &*sql.to_string().leak())
        .collect::<Vec<&'static str>>()
        .leak()
}

// ---------------------------------------------------------------------------------------------
// Foreign keys in migrations (YARD#126)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
enum OnDelete {
    Cascade,
    SetNull,
    Restrict,
    NoAction,
}

impl OnDelete {
    const ALL: [Self; 4] = [Self::Cascade, Self::SetNull, Self::Restrict, Self::NoAction];

    /// Each kind is its own extension, so a failure names the kind.
    fn extension(self) -> &'static str {
        match self {
            Self::Cascade => "cascade",
            Self::SetNull => "setnull",
            Self::Restrict => "restrict",
            Self::NoAction => "noaction",
        }
    }

    /// `NO ACTION` is SQLite's default, written as no clause at all.
    fn clause(self) -> &'static str {
        match self {
            Self::Cascade => " ON DELETE CASCADE",
            Self::SetNull => " ON DELETE SET NULL",
            Self::Restrict => " ON DELETE RESTRICT",
            Self::NoAction => "",
        }
    }
}

/// Step 1: a parent and a child that references it.
fn create_tables(ext: &str, on_delete: &str) -> String {
    format!(
        r#"CREATE TABLE "{ext}.parent" (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
CREATE TABLE "{ext}.child" (
    id INTEGER PRIMARY KEY,
    parent_id INTEGER REFERENCES "{ext}.parent"(id){on_delete},
    label TEXT NOT NULL
)"#
    )
}

/// Step 2: SQLite's usual way to change a table. `filter` limits the rows that are copied.
fn rebuild_parent(ext: &str, filter: &str) -> String {
    format!(
        r#"CREATE TABLE "{ext}.parent_new" (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    note TEXT NOT NULL DEFAULT ''
);
INSERT INTO "{ext}.parent_new" (id, name) SELECT id, name FROM "{ext}.parent"{filter};
DROP TABLE "{ext}.parent";
ALTER TABLE "{ext}.parent_new" RENAME TO "{ext}.parent""#
    )
}

fn seed_rows(ext: &str) -> String {
    format!(
        r#"INSERT INTO "{ext}.parent" (id, name) VALUES (1, 'p1'), (2, 'p2');
INSERT INTO "{ext}.child" (id, parent_id, label) VALUES (10, 1, 'c10'), (11, 1, 'c11'), (12, 2, 'c12')"#
    )
}

fn seeded_parents() -> Vec<ParentRow> {
    vec![(1, "p1".to_owned()), (2, "p2".to_owned())]
}

fn seeded_children() -> Vec<ChildRow> {
    vec![
        (10, Some(1), "c10".to_owned()),
        (11, Some(1), "c11".to_owned()),
        (12, Some(2), "c12".to_owned()),
    ]
}

fn other_labels() -> Vec<String> {
    vec!["o1".to_owned(), "o2".to_owned()]
}

/// A file where `ext` ran step 1 and holds 2 parents and 3 children, and the extension
/// `other` holds 2 rows. No `Database` is open on it.
struct Seeded {
    _dir: tempfile::TempDir,
    file: PathBuf,
    create: String,
}

fn seeded(ext: &'static str, on_delete: &str) -> Seeded {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.sqlite");
    let create = create_tables(ext, on_delete);

    let db = Database::new(file.clone());
    db.migrate(ext, steps(&[&create])).wait().unwrap();
    db.migrate("other", OTHER_STEPS).wait().unwrap();
    let seed = seed_rows(ext);
    db.write(ext, move |db| db.execute_batch(&seed))
        .wait()
        .unwrap();
    db.write("other", |db| {
        db.execute_batch(r#"INSERT INTO "other.t" (label) VALUES ('o1'), ('o2')"#)
    })
    .wait()
    .unwrap();
    db.flush();

    Seeded {
        _dir: dir,
        file,
        create,
    }
}

fn select_rows(
    ext: &str,
    mut prepare: impl FnMut(&str) -> rusqlite::Result<Vec<ChildRow>>,
) -> rusqlite::Result<Rows> {
    let parents = prepare(&format!(
        r#"SELECT id, id, name FROM "{ext}.parent" ORDER BY id"#
    ))?
    .into_iter()
    .map(|(id, _, name)| (id, name))
    .collect();
    let children = prepare(&format!(
        r#"SELECT id, parent_id, label FROM "{ext}.child" ORDER BY id"#
    ))?;
    Ok((parents, children))
}

fn child_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ChildRow> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
}

/// The extension's rows, through its own handle.
fn rows(db: &Database, ext: &'static str) -> Result<Rows, DataError> {
    db.read(ext, move |db| {
        select_rows(ext, |sql| {
            db.prepare(sql)?.query_map([], child_row)?.collect()
        })
    })
    .wait()
}

/// The extension's rows, read beside YARD with a plain connection.
fn raw_rows(file: &Path, ext: &str) -> Rows {
    let raw = rusqlite::Connection::open(file).unwrap();
    select_rows(ext, |sql| {
        raw.prepare(sql)?.query_map([], child_row)?.collect()
    })
    .unwrap()
}

fn raw_count(file: &Path, sql: &str) -> i64 {
    rusqlite::Connection::open(file)
        .unwrap()
        .query_row(sql, [], |row| row.get(0))
        .unwrap()
}

fn recorded_steps(file: &Path, ext: &str) -> i64 {
    raw_count(
        file,
        &format!(r#"SELECT COUNT(*) FROM "yard.migrations" WHERE extension = '{ext}'"#),
    )
}

fn labels_of_other(db: &Database) -> Vec<String> {
    db.read("other", |db| {
        db.prepare(r#"SELECT label FROM "other.t" ORDER BY id"#)?
            .query_map([], |row| row.get(0))?
            .collect()
    })
    .wait()
    .unwrap()
}

fn is_foreign_key_error(error: &DataError) -> bool {
    matches!(
        error,
        DataError::Sql(rusqlite::Error::SqliteFailure(ffi, _))
            if ffi.code == rusqlite::ErrorCode::ConstraintViolation
                && ffi.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY
    )
}

/// SQLite's refusal to delete a parent of an `ON DELETE RESTRICT` child. SQLite enforces
/// `RESTRICT` with its internal triggers, so it reports `SQLITE_CONSTRAINT_TRIGGER` with the
/// foreign key message, where a broken link reports `SQLITE_CONSTRAINT_FOREIGNKEY`.
fn is_restrict_refusal(error: &DataError) -> bool {
    is_foreign_key_error(error)
        || matches!(
            error,
            DataError::Sql(rusqlite::Error::SqliteFailure(ffi, Some(message)))
                if ffi.code == rusqlite::ErrorCode::ConstraintViolation
                    && ffi.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_TRIGGER
                    && message == "FOREIGN KEY constraint failed"
        )
}

/// A write that adds a child whose parent does not exist.
fn insert_orphan(db: &Database, ext: &'static str) -> Result<usize, DataError> {
    db.write(ext, move |db| {
        db.execute(
            &format!(
                r#"INSERT INTO "{ext}.child" (id, parent_id, label) VALUES (99, 999, 'orphan')"#
            ),
            [],
        )
    })
    .wait()
}

fn assert_orphan_refused(db: &Database, ext: &'static str, when: &str) {
    let orphan = insert_orphan(db, ext);
    assert!(
        orphan.as_ref().is_err_and(is_foreign_key_error),
        "{when}, foreign keys must be on again: a write that adds a child without a parent \
         must be refused by SQLite, got {orphan:?}"
    );
}

/// After step 2 rebuilt the parent: every row and link is kept, and the child's foreign key
/// works against the new parent table.
fn rebuilding_a_parent_keeps_children(kind: OnDelete) {
    let ext = kind.extension();
    let seeded = seeded(ext, kind.clause());
    let (db, migrated) = common::reopen(seeded.file.clone(), |db| {
        db.migrate(ext, steps(&[&seeded.create, &rebuild_parent(ext, "")]))
            .wait()
    });
    assert!(
        migrated.is_ok(),
        "{kind:?}: a step that rebuilds the parent table (create, copy, DROP, RENAME) must \
         succeed, got {migrated:?}"
    );

    let (parents, children) = rows(&db, ext).unwrap();
    assert_eq!(
        parents,
        seeded_parents(),
        "{kind:?}: the rebuild must keep every parent row"
    );
    assert_eq!(
        children,
        seeded_children(),
        "{kind:?}: the rebuild must keep every child row and every child's link"
    );
    let rebuilt: i64 = db
        .read(ext, move |db| {
            db.query_row(
                &format!(r#"SELECT COUNT(*) FROM "{ext}.parent" WHERE note = ''"#),
                [],
                |row| row.get(0),
            )
        })
        .wait()
        .unwrap();
    assert_eq!(rebuilt, 2, "{kind:?}: the parent must be the rebuilt table");
    db.flush();
    assert_eq!(
        recorded_steps(&seeded.file, ext),
        2,
        "{kind:?}: both steps must be recorded"
    );
    assert_eq!(
        raw_count(
            &seeded.file,
            &format!(r#"SELECT COUNT(*) FROM pragma_foreign_key_check('{ext}.child')"#)
        ),
        0,
        "{kind:?}: no child may point at a missing parent after the rebuild"
    );

    assert_orphan_refused(&db, ext, &format!("{kind:?}: after a step that succeeded"));

    // The child's foreign key now acts on the rebuilt parent.
    let deleted = db
        .write(ext, move |db| {
            db.execute(&format!(r#"DELETE FROM "{ext}.parent" WHERE id = 2"#), [])
        })
        .wait();
    let (parents, children) = rows(&db, ext).unwrap();
    match kind {
        OnDelete::Cascade => {
            assert!(matches!(deleted, Ok(1)), "{kind:?}: got {deleted:?}");
            assert_eq!(parents, seeded_parents()[..1]);
            assert_eq!(children, seeded_children()[..2]);
        }
        OnDelete::SetNull => {
            assert!(matches!(deleted, Ok(1)), "{kind:?}: got {deleted:?}");
            assert_eq!(parents, seeded_parents()[..1]);
            let mut expected = seeded_children();
            expected[2].1 = None;
            assert_eq!(children, expected);
        }
        OnDelete::Restrict | OnDelete::NoAction => {
            let refused = match kind {
                OnDelete::Restrict => deleted.as_ref().is_err_and(is_restrict_refusal),
                _ => deleted.as_ref().is_err_and(is_foreign_key_error),
            };
            assert!(
                refused,
                "{kind:?}: deleting a parent that has a child must be refused, got {deleted:?}"
            );
            assert_eq!(parents, seeded_parents());
            assert_eq!(children, seeded_children());
        }
    }

    assert_eq!(
        labels_of_other(&db),
        other_labels(),
        "{kind:?}: another extension's rows must be untouched"
    );
}

#[test]
fn rebuilding_a_parent_keeps_cascade_children() {
    rebuilding_a_parent_keeps_children(OnDelete::Cascade);
}

#[test]
fn rebuilding_a_parent_keeps_set_null_children() {
    rebuilding_a_parent_keeps_children(OnDelete::SetNull);
}

#[test]
fn rebuilding_a_parent_keeps_restrict_children() {
    rebuilding_a_parent_keeps_children(OnDelete::Restrict);
}

#[test]
fn rebuilding_a_parent_keeps_no_action_children() {
    rebuilding_a_parent_keeps_children(OnDelete::NoAction);
}

/// The file after a step was refused: step 2 left nothing, and no row is gone.
fn assert_step_2_left_nothing(file: &Path, ext: &str, what: &str) {
    assert_eq!(
        recorded_steps(file, ext),
        1,
        "{what}: the refused step must not be recorded"
    );
    let (parents, children) = raw_rows(file, ext);
    assert_eq!(
        parents,
        seeded_parents(),
        "{what}: every parent row must be kept"
    );
    assert_eq!(
        children,
        seeded_children(),
        "{what}: every child row and link must be kept; no row is deleted to make a step pass"
    );
    assert_eq!(
        raw_count(
            file,
            &format!(
                r#"SELECT (SELECT COUNT(*) FROM sqlite_schema WHERE name = '{ext}.parent_new')
                        + (SELECT COUNT(*) FROM pragma_table_info('{ext}.parent') WHERE name = 'note')"#
            )
        ),
        0,
        "{what}: the refused step's schema changes must be rolled back"
    );
}

fn assert_extension_refused(db: &Database, ext: &'static str, what: &str) {
    let read = db.read(ext, |_| Ok(())).wait();
    assert!(
        matches!(read, Err(DataError::Migration)),
        "{what}: a read of the extension must return Migration, got {read:?}"
    );
    let write = db.write(ext, |_| Ok(())).wait();
    assert!(
        matches!(write, Err(DataError::Migration)),
        "{what}: a write of the extension must return Migration, got {write:?}"
    );
}

/// Step 2 rebuilds the parent but copies only parent 1, so child 12 would point at nothing.
fn step_that_loses_a_parent_is_rolled_back(kind: OnDelete) {
    let ext = kind.extension();
    let seeded = seeded(ext, kind.clause());
    let what = format!("{kind:?}, a step that leaves a child without its parent");

    {
        let (db, migrated) = common::reopen(seeded.file.clone(), |db| {
            db.migrate(
                ext,
                steps(&[&seeded.create, &rebuild_parent(ext, " WHERE id <> 2")]),
            )
            .wait()
        });
        assert!(
            matches!(migrated, Err(DataError::Migration)),
            "{what}: migrate must return Migration, got {migrated:?}"
        );
        assert_extension_refused(&db, ext, &what);

        // The other extension works, on the same connections.
        db.migrate("other", OTHER_STEPS).wait().unwrap();
        assert_eq!(
            labels_of_other(&db),
            other_labels(),
            "{what}: another extension's rows must be untouched"
        );
        db.flush();
        assert_step_2_left_nothing(&seeded.file, ext, &what);
    }

    // The next start, with the step corrected, runs it and keeps every row.
    let (db, migrated) = common::reopen(seeded.file.clone(), |db| {
        db.migrate(ext, steps(&[&seeded.create, &rebuild_parent(ext, "")]))
            .wait()
    });
    migrated.unwrap();
    assert_eq!(
        rows(&db, ext).unwrap(),
        (seeded_parents(), seeded_children()),
        "{what}: the corrected step must find every earlier row"
    );
}

#[test]
fn step_that_loses_a_parent_of_cascade_children_is_rolled_back() {
    step_that_loses_a_parent_is_rolled_back(OnDelete::Cascade);
}

#[test]
fn step_that_loses_a_parent_of_set_null_children_is_rolled_back() {
    step_that_loses_a_parent_is_rolled_back(OnDelete::SetNull);
}

#[test]
fn step_that_loses_a_parent_of_restrict_children_is_rolled_back() {
    step_that_loses_a_parent_is_rolled_back(OnDelete::Restrict);
}

#[test]
fn step_that_loses_a_parent_of_no_action_children_is_rolled_back() {
    step_that_loses_a_parent_is_rolled_back(OnDelete::NoAction);
}

/// With foreign keys off in a step, SQLite accepts the orphan row itself; the check before
/// the commit must refuse the step.
#[test]
fn step_that_inserts_an_orphan_row_is_rolled_back() {
    for kind in OnDelete::ALL {
        let ext = kind.extension();
        let seeded = seeded(ext, kind.clause());
        let what = format!("{kind:?}, a step that inserts a child without a parent");
        let orphan_step = format!(
            r#"ALTER TABLE "{ext}.parent" ADD COLUMN note TEXT NOT NULL DEFAULT '';
INSERT INTO "{ext}.child" (id, parent_id, label) VALUES (13, 999, 'orphan')"#
        );

        let (db, migrated) = common::reopen(seeded.file.clone(), |db| {
            db.migrate(ext, steps(&[&seeded.create, &orphan_step]))
                .wait()
        });
        assert!(
            matches!(migrated, Err(DataError::Migration)),
            "{what}: migrate must return Migration, got {migrated:?}"
        );
        assert_extension_refused(&db, ext, &what);
        assert_eq!(labels_of_other(&db), other_labels());
        db.flush();
        assert_step_2_left_nothing(&seeded.file, ext, &what);
    }
}

/// With foreign keys off, a `DELETE` of a parent row in a step does not act on its children:
/// child 12 is left pointing at nothing, so the step is an orphan step.
fn step_that_deletes_a_parent_is_rolled_back(kind: OnDelete) {
    let ext = kind.extension();
    let seeded = seeded(ext, kind.clause());
    let what = format!("{kind:?}, a step that deletes a parent and not its child");
    let delete_parent = format!(r#"DELETE FROM "{ext}.parent" WHERE id = 2"#);

    let (db, migrated) = common::reopen(seeded.file.clone(), |db| {
        db.migrate(ext, steps(&[&seeded.create, &delete_parent]))
            .wait()
    });
    assert!(
        matches!(migrated, Err(DataError::Migration)),
        "{what}: the DELETE must not cascade in a step, so the step leaves an orphan row and \
         migrate must return Migration, got {migrated:?}"
    );
    assert_extension_refused(&db, ext, &what);
    assert_eq!(
        labels_of_other(&db),
        other_labels(),
        "{what}: another extension's rows must be untouched"
    );
    db.flush();
    assert_step_2_left_nothing(&seeded.file, ext, &what);
}

#[test]
fn step_that_deletes_a_parent_of_cascade_children_is_rolled_back() {
    step_that_deletes_a_parent_is_rolled_back(OnDelete::Cascade);
}

#[test]
fn step_that_deletes_a_parent_of_set_null_children_is_rolled_back() {
    step_that_deletes_a_parent_is_rolled_back(OnDelete::SetNull);
}

/// A step that deletes parents deletes their children itself.
#[test]
fn step_that_deletes_the_children_then_the_parent_succeeds() {
    for kind in OnDelete::ALL {
        let ext = kind.extension();
        let seeded = seeded(ext, kind.clause());
        let delete_both = format!(
            r#"DELETE FROM "{ext}.child" WHERE parent_id = 2;
DELETE FROM "{ext}.parent" WHERE id = 2"#
        );

        let (db, migrated) = common::reopen(seeded.file.clone(), |db| {
            db.migrate(ext, steps(&[&seeded.create, &delete_both]))
                .wait()
        });
        assert!(
            migrated.is_ok(),
            "{kind:?}: a step that deletes a parent's children and then the parent leaves no \
             orphan row and must succeed, got {migrated:?}"
        );
        assert_eq!(
            rows(&db, ext).unwrap(),
            (
                seeded_parents()[..1].to_vec(),
                seeded_children()[..2].to_vec()
            ),
            "{kind:?}: the step deletes parent 2 and child 12, and nothing else"
        );
        assert_orphan_refused(
            &db,
            ext,
            &format!("{kind:?}: after a step that deleted rows"),
        );
        assert_eq!(labels_of_other(&db), other_labels());
        db.flush();
        assert_eq!(recorded_steps(&seeded.file, ext), 2);
    }
}

/// YARD checks the foreign keys of the migrating extension's tables only, and never deletes
/// a row: an orphan row that another extension already had is not this step's.
#[test]
fn another_extensions_orphan_row_does_not_stop_a_migration() {
    let seeded = seeded("old", OnDelete::NoAction.clause());
    {
        // With foreign keys off, a plain connection can add the orphan row that a write
        // through YARD is refused.
        let raw = rusqlite::Connection::open(&seeded.file).unwrap();
        raw.pragma_update(None, "foreign_keys", false).unwrap();
        raw.execute(
            r#"INSERT INTO "old.child" (id, parent_id, label) VALUES (13, 999, 'orphan')"#,
            [],
        )
        .unwrap();
    }
    let mut expected = seeded_children();
    expected.push((13, Some(999), "orphan".to_owned()));

    let create = format!("{};\n{}", create_tables("fresh", ""), seed_rows("fresh"));
    let (db, migrated) = common::reopen(seeded.file.clone(), |db| {
        db.migrate(
            "fresh",
            steps(&[
                &create,
                r#"ALTER TABLE "fresh.parent" ADD COLUMN note TEXT NOT NULL DEFAULT ''"#,
            ]),
        )
        .wait()
    });
    assert!(
        migrated.is_ok(),
        "an orphan row in another extension's table must not stop this extension's steps, \
         got {migrated:?}"
    );
    assert_eq!(
        rows(&db, "fresh").unwrap(),
        (seeded_parents(), seeded_children())
    );
    db.flush();
    assert_eq!(
        raw_rows(&seeded.file, "old"),
        (seeded_parents(), expected),
        "the other extension's rows, its orphan row among them, must be untouched"
    );
}

/// The foreign keys setting belongs to the writer's connection, which every extension
/// shares. Whatever way a migration ends, the next write must have foreign keys on.
#[test]
fn foreign_keys_are_on_after_every_way_a_migration_ends() {
    const KEPT: &str = "kept";
    let seeded = seeded(KEPT, OnDelete::Restrict.clause());
    let kept_steps = steps(&[&seeded.create]);
    let (db, migrated) = common::reopen(seeded.file.clone(), |db| {
        db.migrate(KEPT, kept_steps).wait()
    });
    migrated.unwrap();
    assert_orphan_refused(&db, KEPT, "after a migration with nothing to run");

    // A step that succeeds.
    let create = create_tables("fine", "");
    let with_rows = format!("{create};\n{}", seed_rows("fine"));
    db.migrate("fine", steps(&[&with_rows])).wait().unwrap();
    assert_orphan_refused(&db, KEPT, "after a step that succeeded");
    assert_orphan_refused(&db, "fine", "after a step that succeeded");

    // A step that fails in SQLite, after its first statement ran.
    let failing = db
        .migrate(
            "failing",
            steps(&[
                r#"CREATE TABLE "failing.t" (id INTEGER PRIMARY KEY)"#,
                r#"INSERT INTO "failing.t" (id) VALUES (1); NOT VALID SQL AT ALL"#,
            ]),
        )
        .wait();
    assert!(
        matches!(failing, Err(DataError::Migration)),
        "got {failing:?}"
    );
    assert_orphan_refused(&db, KEPT, "after a step that failed");

    // A step that leaves an orphan row.
    let create = create_tables("orphaning", "");
    let with_rows = format!("{create};\n{}", seed_rows("orphaning"));
    let orphaning = db
        .migrate(
            "orphaning",
            steps(&[
                &with_rows,
                r#"INSERT INTO "orphaning.child" (id, parent_id, label) VALUES (13, 999, 'orphan')"#,
            ]),
        )
        .wait();
    assert!(
        matches!(orphaning, Err(DataError::Migration)),
        "got {orphaning:?}"
    );
    assert_orphan_refused(&db, KEPT, "after a step that left an orphan row");

    // A file with more steps than declared.
    const NEWER_1: &str = r#"CREATE TABLE "newer.t" (id INTEGER PRIMARY KEY)"#;
    const NEWER_2: &str = r#"ALTER TABLE "newer.t" ADD COLUMN done INTEGER NOT NULL DEFAULT 0"#;
    db.migrate("newer", &[NEWER_1, NEWER_2]).wait().unwrap();
    let newer = db.migrate("newer", &[NEWER_1]).wait();
    assert!(
        matches!(newer, Err(DataError::Newer { .. })),
        "got {newer:?}"
    );
    assert_orphan_refused(&db, KEPT, "after a migration refused as newer");

    // An edited step.
    db.migrate(
        "edited",
        &[r#"CREATE TABLE "edited.t" (id INTEGER PRIMARY KEY)"#],
    )
    .wait()
    .unwrap();
    let edited = db
        .migrate(
            "edited",
            &[r#"CREATE TABLE "edited.t" (id INTEGER PRIMARY KEY, more TEXT)"#],
        )
        .wait();
    assert!(
        matches!(edited, Err(DataError::Migration)),
        "got {edited:?}"
    );
    assert_orphan_refused(&db, KEPT, "after a migration refused for an edited step");

    // A migration stopped by another process's lock, and its second run.
    db.flush();
    let locker = rusqlite::Connection::open(&seeded.file).unwrap();
    locker.execute_batch("BEGIN IMMEDIATE").unwrap();
    const LATE: MigrationSteps = &[r#"CREATE TABLE "late.t" (id INTEGER PRIMARY KEY)"#];
    let busy = db.migrate("late", LATE).wait();
    assert!(matches!(busy, Err(DataError::Busy)), "got {busy:?}");
    locker.execute_batch("ROLLBACK").unwrap();
    drop(locker);
    assert_orphan_refused(&db, KEPT, "after a migration stopped by Busy");
    db.write("late", |db| {
        db.execute(r#"INSERT INTO "late.t" (id) VALUES (1)"#, [])
    })
    .wait()
    .unwrap();
    assert_orphan_refused(&db, KEPT, "after a migration that ran again after Busy");

    assert_eq!(
        rows(&db, KEPT).unwrap(),
        (seeded_parents(), seeded_children()),
        "no refused write may leave a row"
    );
    assert_eq!(labels_of_other(&db), other_labels());
}

// ---------------------------------------------------------------------------------------------
// An edited step (YARD#169, third item)
// ---------------------------------------------------------------------------------------------

/// Two steps as they shipped. The literals and the quoted name hold comment markers, runs of
/// spaces, and a doubled quote, which are all part of them.
const NOTES_1: &str = r#"CREATE TABLE "fmt.notes" (
    id INTEGER PRIMARY KEY, -- the key
    text TEXT NOT NULL DEFAULT 'a  b',
    mark TEXT NOT NULL DEFAULT '--x', open TEXT NOT NULL DEFAULT '/*',
    "c--1" TEXT,
    n INTEGER NOT NULL DEFAULT 10
)"#;
const NOTES_2: &str = r#"/* first rows */
INSERT INTO "fmt.notes" (text, n) VALUES ('seed -- kept', 1);
INSERT INTO "fmt.notes" (text, n) VALUES ('it''s /* kept */', 2)"#;
const NOTES_3: &str = r#"ALTER TABLE "fmt.notes" ADD COLUMN done INTEGER NOT NULL DEFAULT 0"#;

/// Other indentation: tabs, other line breaks, and blank lines around the step.
const INDENTED_1: &str = "\n\tCREATE TABLE \"fmt.notes\" (\n\t\tid INTEGER PRIMARY KEY, -- the key\n\t\ttext TEXT NOT NULL DEFAULT 'a  b',\n\t\tmark TEXT NOT NULL DEFAULT '--x',\n\t\topen TEXT NOT NULL DEFAULT '/*',\n\t\t\"c--1\" TEXT,\n\t\tn INTEGER NOT NULL DEFAULT 10\n\t)\n\n";
const INDENTED_2: &str = "\n\t/* first rows */\n\tINSERT INTO \"fmt.notes\" (text, n)\n\t\tVALUES ('seed -- kept', 1);\n\tINSERT INTO \"fmt.notes\" (text, n)\n\t\tVALUES ('it''s /* kept */', 2)\n";

/// Other spaces between tokens: more of them, and none where SQL needs none.
const SPACED_1: &str = r#"CREATE   TABLE "fmt.notes"(id INTEGER   PRIMARY KEY , -- the key
text  TEXT NOT NULL DEFAULT 'a  b' ,mark TEXT NOT NULL DEFAULT '--x',open TEXT NOT NULL DEFAULT '/*',"c--1" TEXT,n INTEGER NOT NULL DEFAULT 10 )"#;
const SPACED_2: &str = r#"/* first rows */ INSERT  INTO "fmt.notes"(text,n) VALUES('seed -- kept',1) ;
INSERT INTO "fmt.notes" ( text , n ) VALUES ( 'it''s /* kept */' , 2 )"#;

/// Other comments: other text, more of them, fewer of them, with quotes inside them.
const COMMENTED_1: &str = r#"-- The notes table; don't edit it after a release.
CREATE TABLE "fmt.notes" ( /* one row per note */
    id INTEGER PRIMARY KEY,
    text TEXT NOT NULL DEFAULT 'a  b', -- the user's text
    mark TEXT NOT NULL DEFAULT '--x', open TEXT NOT NULL DEFAULT '/*', /* "quoted" and 'single' */
    "c--1" TEXT,
    n INTEGER NOT NULL DEFAULT 10 -- ten
)
-- end"#;
const COMMENTED_2: &str = r#"INSERT INTO "fmt.notes" (text, n) VALUES ('seed -- kept', 1); -- isn't run twice
/* the second
   row */ INSERT INTO "fmt.notes" (text, n) VALUES ('it''s /* kept */', 2) -- last"#;

/// A file where `fmt` ran `NOTES_1` and `NOTES_2` as they shipped. No `Database` is open.
fn migrated_notes() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.sqlite");
    let db = Database::new(file.clone());
    db.migrate("fmt", &[NOTES_1, NOTES_2]).wait().unwrap();
    db.flush();
    (dir, file)
}

fn count_notes(db: &Database) -> Result<i64, DataError> {
    db.read("fmt", |db| {
        db.query_row(r#"SELECT COUNT(*) FROM "fmt.notes""#, [], |row| row.get(0))
    })
    .wait()
}

/// Opens a file migrated with the shipped steps again with `declared`, which must be the
/// same steps: no error, nothing run again, and the extension works.
fn check_same_steps(name: &str, declared: MigrationSteps, failures: &mut Failures) {
    let (_dir, file) = migrated_notes();
    let (db, migrated) = common::reopen(file.clone(), |db| db.migrate("fmt", declared).wait());
    if let Err(error) = &migrated {
        failures.push(format!(
            "{name}: must be the same step as the recorded one, but migrate returned {error:?}"
        ));
        return;
    }
    match count_notes(&db) {
        Ok(2) => {}
        other => failures.push(format!(
            "{name}: step 2 adds 2 rows and must not run again, but the count is {other:?}"
        )),
    }
    let written = db
        .write("fmt", |db| {
            db.execute(
                r#"INSERT INTO "fmt.notes" (text, n) VALUES ('later', 3)"#,
                [],
            )
        })
        .wait();
    if !matches!(written, Ok(1)) {
        failures.push(format!("{name}: the extension must work, got {written:?}"));
    }
    match count_notes(&db) {
        Ok(3) => {}
        other => failures.push(format!(
            "{name}: the extension must read its 3 rows, got {other:?}"
        )),
    }
    db.flush();
    let recorded = recorded_steps(&file, "fmt");
    if recorded != 2 {
        failures.push(format!(
            "{name}: 2 steps must stay recorded, found {recorded}"
        ));
    }
}

#[test]
fn step_with_other_spaces_line_endings_and_comments_is_the_same_step() {
    let crlf_1 = NOTES_1.replace('\n', "\r\n");
    let crlf_2 = NOTES_2.replace('\n', "\r\n");
    let all_1 = COMMENTED_1.replace("    ", "\t").replace('\n', "\r\n");
    let all_2 = format!("\r\n{}\r\n", SPACED_2.replace('\n', "\r\n"));
    let mut failures = Failures::new();

    check_same_steps("unchanged", &[NOTES_1, NOTES_2], &mut failures);
    check_same_steps(
        "CRLF line endings",
        steps(&[&crlf_1, &crlf_2]),
        &mut failures,
    );
    check_same_steps(
        "other indentation",
        &[INDENTED_1, INDENTED_2],
        &mut failures,
    );
    check_same_steps(
        "other spaces between tokens",
        &[SPACED_1, SPACED_2],
        &mut failures,
    );
    check_same_steps("other comments", &[COMMENTED_1, COMMENTED_2], &mut failures);
    check_same_steps(
        "CRLF, tabs, other spaces, and other comments together",
        steps(&[&all_1, &all_2]),
        &mut failures,
    );

    assert!(
        failures.is_empty(),
        "spaces, line endings, and comments outside literals and quoted names are not a \
         change:\n{}",
        failures.join("\n")
    );
}

#[test]
fn new_step_after_reformatted_steps_runs_alone() {
    let (_dir, file) = migrated_notes();
    let crlf_1 = COMMENTED_1.replace('\n', "\r\n");
    let (db, migrated) = common::reopen(file.clone(), |db| {
        db.migrate("fmt", steps(&[&crlf_1, INDENTED_2, NOTES_3]))
            .wait()
    });
    assert!(
        migrated.is_ok(),
        "reformatted steps 1 and 2 are the recorded ones, so only the new step 3 runs, \
         got {migrated:?}"
    );
    let rows: Vec<(String, i64, i64)> = db
        .read("fmt", |db| {
            db.prepare(r#"SELECT text, n, done FROM "fmt.notes" ORDER BY id"#)?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect()
        })
        .wait()
        .unwrap();
    assert_eq!(
        rows,
        vec![
            ("seed -- kept".to_owned(), 1, 0),
            ("it's /* kept */".to_owned(), 2, 0)
        ],
        "steps 1 and 2 must not run again, and step 3 must add its column"
    );
    db.flush();
    assert_eq!(recorded_steps(&file, "fmt"), 3);
}

/// One step as it shipped. Each edit below changes one thing in it.
const EDITED_BASE: &str = r#"CREATE TABLE "ed.a" (
    id INTEGER PRIMARY KEY ASC,
    text TEXT NOT NULL DEFAULT 'a b',
    mark TEXT NOT NULL DEFAULT '--x', open TEXT NOT NULL DEFAULT '/*', n INTEGER NOT NULL DEFAULT 10,
    note TEXT NOT NULL DEFAULT 'l1
l2',
    "c--1" TEXT
)"#;

/// What the edit is, the text it replaces, and the text it puts there.
type Edit = (&'static str, &'static str, &'static str);

const EDITS: &[Edit] = &[
    ("another string literal", "'a b'", "'a c'"),
    ("a space added inside a literal", "'a b'", "'a  b'"),
    ("a space added at the end of a literal", "'a b'", "'a b '"),
    (
        "a line ending changed inside a literal",
        "'l1\nl2'",
        "'l1\r\nl2'",
    ),
    ("a literal made a quoted name", "'a b'", "\"a b\""),
    ("another quoted name", "\"ed.a\"", "\"ed.b\""),
    (
        "a space added inside a quoted name",
        "\"ed.a\"",
        "\"ed. a\"",
    ),
    ("another keyword", "ASC", "DESC"),
    ("a keyword added", "\"c--1\" TEXT", "\"c--1\" TEXT UNIQUE"),
    ("another type name", "\"c--1\" TEXT", "\"c--1\" BLOB"),
    // On the line of `'--x'` and `'/*'`: text after a marker inside a literal is still SQL.
    (
        "another number, after literals that hold comment markers",
        "DEFAULT 10",
        "DEFAULT 11",
    ),
    (
        "a space that splits a number in two",
        "DEFAULT 10",
        "DEFAULT 1 0",
    ),
    (
        "a removed space that joins two keywords",
        "NOT NULL DEFAULT 10",
        "NOTNULL DEFAULT 10",
    ),
    (
        "another literal that starts with a line comment marker",
        "'--x'",
        "'--y'",
    ),
    (
        "another literal that starts with a block comment marker",
        "'/*'",
        "'/**'",
    ),
    (
        "another quoted name that holds a comment marker",
        "\"c--1\"",
        "\"c--2\"",
    ),
];

/// Keywords in another case. SQLite reads them as the same keywords; the contract compares
/// the tokens as they are written, so this is an edit like any other.
const CASE_EDITS: &[Edit] = &[
    ("keywords in lower case", "CREATE TABLE", "create table"),
    (
        "one keyword in another case",
        "PRIMARY KEY ASC",
        "PRIMARY KEY Asc",
    ),
];

/// Migrates a file with `EDITED_BASE`, opens it again with each edit, and returns what did
/// not hold: every request refused with `Migration`, and the file as it was.
fn edits_that_are_not_refused(edits: &[Edit]) -> Failures {
    let mut failures = Failures::new();
    for &(name, from, to) in edits {
        assert_eq!(
            EDITED_BASE.matches(from).count(),
            1,
            "{name}: the test's edit must change one place"
        );
        let edited = EDITED_BASE.replacen(from, to, 1);

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data.sqlite");
        {
            let db = Database::new(file.clone());
            db.migrate("ed", &[EDITED_BASE]).wait().unwrap();
            db.write("ed", |db| {
                db.execute(r#"INSERT INTO "ed.a" (id) VALUES (7)"#, [])
            })
            .wait()
            .unwrap();
            db.flush();
        }

        let (db, migrated) = common::reopen(file.clone(), |db| {
            db.migrate("ed", steps(&[&edited])).wait()
        });
        if !matches!(migrated, Err(DataError::Migration)) {
            failures.push(format!(
                "{name}: migrate must return Migration, got {migrated:?}"
            ));
        }
        let read = db.read("ed", |_| Ok(())).wait();
        if !matches!(read, Err(DataError::Migration)) {
            failures.push(format!(
                "{name}: a read must return Migration, got {read:?}"
            ));
        }
        let write = db.write("ed", |_| Ok(())).wait();
        if !matches!(write, Err(DataError::Migration)) {
            failures.push(format!(
                "{name}: a write must return Migration, got {write:?}"
            ));
        }
        db.flush();
        let kept = raw_count(
            &file,
            r#"SELECT (SELECT COUNT(*) FROM "ed.a" WHERE id = 7 AND text = 'a b')
                    + (SELECT COUNT(*) FROM sqlite_schema WHERE name LIKE 'ed.%')
                    + (SELECT COUNT(*) FROM "yard.migrations" WHERE extension = 'ed')"#,
        );
        if kept != 3 {
            failures.push(format!(
                "{name}: the row, the table, and the recorded step must stay as they were"
            ));
        }
    }
    failures
}

#[test]
fn edited_literal_name_keyword_or_number_is_an_edit() {
    let failures = edits_that_are_not_refused(EDITS);
    assert!(
        failures.is_empty(),
        "anything but spaces, line endings, and comments outside literals and quoted names \
         is an edit:\n{}",
        failures.join("\n")
    );
}

#[test]
fn keyword_in_another_case_is_an_edit() {
    let failures = edits_that_are_not_refused(CASE_EDITS);
    assert!(
        failures.is_empty(),
        "a keyword written in another case is an edit:\n{}",
        failures.join("\n")
    );
}

/// What a second open did to a file whose extension has one recorded step: migrate's answer,
/// and the number of rows of `"<ext>.t"` before and after it.
type Reopened = (Result<(), DataError>, i64, i64);

/// Migrates a new file with `recorded` as the one step of `ext`, then opens it again with
/// `declared` as that step.
fn reopen_with(ext: &'static str, recorded: &str, declared: &str) -> Reopened {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.sqlite");
    let count = format!(r#"SELECT COUNT(*) FROM "{ext}.t""#);
    {
        let db = Database::new(file.clone());
        db.migrate(ext, steps(&[recorded])).wait().unwrap();
        db.flush();
    }
    let before = raw_count(&file, &count);
    let (db, migrated) = common::reopen(file.clone(), |db| {
        db.migrate(ext, steps(&[declared])).wait()
    });
    db.flush();
    (migrated, before, raw_count(&file, &count))
}

fn expect_same_step(name: &str, reopened: Reopened, failures: &mut Failures) {
    let (migrated, before, after) = reopened;
    if migrated.is_err() || before != after {
        failures.push(format!(
            "{name}: must be the same step and must not run again, but migrate returned \
             {migrated:?} and the table went from {before} to {after} rows"
        ));
    }
}

fn expect_edit(name: &str, reopened: Reopened, failures: &mut Failures) {
    let (migrated, before, after) = reopened;
    if !matches!(migrated, Err(DataError::Migration)) || before != after {
        failures.push(format!(
            "{name}: must be an edit (Migration) that runs nothing, but migrate returned \
             {migrated:?} and the table went from {before} to {after} rows"
        ));
    }
}

/// SQLite ends a `--` comment at a line feed or at the end of the step, and nowhere else. So
/// the INSERT after a lone carriage return is comment text, and after a line feed it is SQL.
#[test]
fn lone_carriage_return_does_not_end_a_line_comment() {
    const COMMENTED_OUT: &str =
        "CREATE TABLE \"cr.t\" (x); -- comment\rINSERT INTO \"cr.t\" VALUES (1);";
    const EXECUTED: &str =
        "CREATE TABLE \"cr.t\" (x); -- comment\nINSERT INTO \"cr.t\" VALUES (1);";
    const BLOCK: &str =
        "CREATE TABLE \"cr.t\" (x); /* one\ntwo */ INSERT INTO \"cr.t\" VALUES (1);";
    let mut failures = Failures::new();

    let reopened = reopen_with("cr", COMMENTED_OUT, EXECUTED);
    assert_eq!(
        reopened.1, 0,
        "the test's premise: SQLite reads the INSERT after a lone CR as comment text"
    );
    expect_edit(
        "the lone CR of a comment replaced by LF, which makes the commented INSERT run",
        reopened,
        &mut failures,
    );
    let reopened = reopen_with("cr", EXECUTED, COMMENTED_OUT);
    assert_eq!(reopened.1, 1, "the test's premise: the INSERT after LF ran");
    expect_edit(
        "the LF after a comment replaced by a lone CR, which comments the INSERT out",
        reopened,
        &mut failures,
    );

    // The lone CR and the text after it are comment text, and comments are not a change.
    expect_same_step(
        "a comment with a lone CR inside replaced by another comment",
        reopen_with(
            "cr",
            COMMENTED_OUT,
            "CREATE TABLE \"cr.t\" (x); -- another comment",
        ),
        &mut failures,
    );
    expect_same_step(
        "a comment with a lone CR inside removed",
        reopen_with("cr", COMMENTED_OUT, "CREATE TABLE \"cr.t\" (x);"),
        &mut failures,
    );
    // CRLF and LF end a comment alike, and are alike inside one.
    let executed_crlf = EXECUTED.replace('\n', "\r\n");
    expect_same_step(
        "LF after a comment replaced by CRLF",
        reopen_with("cr", EXECUTED, &executed_crlf),
        &mut failures,
    );
    expect_same_step(
        "CRLF after a comment replaced by LF",
        reopen_with("cr", &executed_crlf, EXECUTED),
        &mut failures,
    );
    expect_same_step(
        "LF inside a block comment replaced by CRLF",
        reopen_with("cr", BLOCK, &BLOCK.replace('\n', "\r\n")),
        &mut failures,
    );
    expect_same_step(
        "LF inside a block comment replaced by a lone CR",
        reopen_with("cr", BLOCK, &BLOCK.replace('\n', "\r")),
        &mut failures,
    );
    expect_same_step(
        "a space between tokens replaced by a lone CR",
        reopen_with("cr", EXECUTED, &EXECUTED.replace(" (x)", "\r(x)")),
        &mut failures,
    );

    assert!(
        failures.is_empty(),
        "a -- comment ends only at a line feed or the end of the step:\n{}",
        failures.join("\n")
    );
}

/// One step with each form of SQLite parameter. A step binds nothing, so each is NULL.
const PARAMETERS: &str = r#"CREATE TABLE "par.t" (v);
INSERT INTO "par.t" VALUES ($a::b);
INSERT INTO "par.t" VALUES (:name);
INSERT INTO "par.t" VALUES (@name);
INSERT INTO "par.t" VALUES (?1);
INSERT INTO "par.t" VALUES ($c(x))"#;

/// A space put inside a parameter, which makes it other tokens.
const PARAMETER_EDITS: &[Edit] = &[
    ("a space inside a $ parameter with ::", "$a::b", "$a : :b"),
    ("a space after the :: of a $ parameter", "$a::b", "$a:: b"),
    ("a space inside a : parameter", ":name", ": name"),
    ("a space inside an @ parameter", "@name", "@ name"),
    ("a space inside a numbered parameter", "?1", "? 1"),
    (
        "a space before the suffix of a $ parameter",
        "$c(x)",
        "$c (x)",
    ),
];

/// Spaces, line endings, and comments put between a parameter and the tokens around it.
const PARAMETER_SPACES: &[Edit] = &[
    (
        "spaces around a $ parameter with ::",
        "($a::b)",
        "( $a::b )",
    ),
    (
        "line endings around a : parameter",
        "(:name)",
        "(\r\n\t:name\r\n)",
    ),
    (
        "a comment before an @ parameter",
        "(@name)",
        "(/* at */@name)",
    ),
    (
        "spaces and a comment around a numbered parameter",
        "(?1);",
        "( ?1 ) ; -- numbered",
    ),
    (
        "spaces around a $ parameter with a suffix",
        "($c(x))",
        "( $c(x) )",
    ),
];

#[test]
fn parameter_is_one_token() {
    let mut failures = Failures::new();
    for &(name, from, to) in PARAMETER_EDITS {
        assert_eq!(PARAMETERS.matches(from).count(), 1, "{name}");
        let reopened = reopen_with("par", PARAMETERS, &PARAMETERS.replacen(from, to, 1));
        assert_eq!(
            reopened.1, 5,
            "the test's premise: the step ran with its five parameters"
        );
        expect_edit(name, reopened, &mut failures);
    }
    for &(name, from, to) in PARAMETER_SPACES {
        assert_eq!(PARAMETERS.matches(from).count(), 1, "{name}");
        let reopened = reopen_with("par", PARAMETERS, &PARAMETERS.replacen(from, to, 1));
        expect_same_step(name, reopened, &mut failures);
    }
    assert!(
        failures.is_empty(),
        "a parameter is one token, and a space inside it is an edit:\n{}",
        failures.join("\n")
    );
}

// ---------------------------------------------------------------------------------------------
// Reopening (YARD#169, first item)
// ---------------------------------------------------------------------------------------------

const A_STEPS: MigrationSteps =
    &[r#"CREATE TABLE "a.t" (id INTEGER PRIMARY KEY, text TEXT NOT NULL)"#];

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

#[test]
fn file_that_is_not_a_database_stays_unavailable_and_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.sqlite");
    let original: Vec<u8> = (0u32..4096)
        .map(|index| (index.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    fs::write(&file, &original).unwrap();

    let db = Database::new(file.clone());
    // Longer than two pauses between attempts to open a file that cannot be opened for the
    // moment: this file is not opened again.
    for round in 0..3 {
        if round > 0 {
            thread::sleep(REOPEN_PAUSE);
        }
        let migrated = db.migrate("a", A_STEPS).wait();
        assert!(
            matches!(migrated, Err(DataError::Unavailable)),
            "round {round}: migrate must return Unavailable, got {migrated:?}"
        );
        let read = texts(&db);
        assert!(
            matches!(read, Err(DataError::Unavailable)),
            "round {round}: a read must return Unavailable, got {read:?}"
        );
        let write = insert_text(&db, "never");
        assert!(
            matches!(write, Err(DataError::Unavailable)),
            "round {round}: a write must return Unavailable, got {write:?}"
        );
        db.flush();
        assert_eq!(
            fs::read(&file).unwrap(),
            original,
            "round {round}: a file that is not a database must stay byte for byte the same"
        );
    }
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

const B_STEPS: MigrationSteps =
    &[r#"CREATE TABLE "b.t" (id INTEGER PRIMARY KEY, text TEXT NOT NULL)"#];
const LATE_STEPS: MigrationSteps = &[r#"CREATE TABLE "late.t" (id INTEGER PRIMARY KEY)"#];

/// Requests enough for every connection of the read pool to take some.
const READS: usize = 8;

fn count_b(db: &Database) -> Result<i64, DataError> {
    db.read("b", |db| {
        db.query_row(r#"SELECT COUNT(*) FROM "b.t""#, [], |row| row.get(0))
    })
    .wait()
}

/// A database with the extensions `a` and `b`, a row in each, and its connections open: the
/// writer, and the connections of the read pool that took a read.
fn open_database(file: &Path) -> Database {
    let db = Database::new(file.to_owned());
    db.migrate("a", A_STEPS).wait().unwrap();
    db.migrate("b", B_STEPS).wait().unwrap();
    insert_text(&db, "kept").unwrap();
    db.write("b", |db| {
        db.execute(r#"INSERT INTO "b.t" (text) VALUES ('kept')"#, [])
    })
    .wait()
    .unwrap();
    for _ in 0..READS {
        assert_eq!(texts(&db).unwrap(), ["kept"]);
        assert_eq!(count_b(&db).unwrap(), 1);
    }
    db.flush();
    db
}

/// Moves the WAL into the main file, then overwrites the main file in place, from `from`
/// to its end, with bytes that are no database page. Returns the file's bytes afterwards.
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
        // Never a b-tree page type, and never the header of a database.
        *byte = 0xF0 | (index as u8 & 0x0F);
    }
    let mut open = fs::OpenOptions::new().write(true).open(file).unwrap();
    open.write_all(&bytes).unwrap();
    open.sync_all().unwrap();
    bytes
}

/// After the file went bad under open connections: every request of the run is refused, by
/// the writer and by the read pool, also after the pause that a file which cannot be opened
/// for the moment gets, and the file stays as it is.
fn assert_unavailable_for_the_run(db: &Database, file: &Path, bytes: &[u8], what: &str) {
    for round in 0..3 {
        if round > 0 {
            thread::sleep(REOPEN_PAUSE);
        }
        // `b` makes no write here, so its reads go straight to the read pool.
        for index in 0..READS {
            let read = count_b(db);
            assert!(
                matches!(read, Err(DataError::Unavailable)),
                "{what}, round {round}: read {index} on the read pool must return \
                 Unavailable, got {read:?}"
            );
        }
        let write = insert_text(db, "never");
        assert!(
            matches!(write, Err(DataError::Unavailable)),
            "{what}, round {round}: a write on the open writer must return Unavailable, \
             got {write:?}"
        );
        let read = texts(db);
        assert!(
            matches!(read, Err(DataError::Unavailable)),
            "{what}, round {round}: a read after the refused write must return Unavailable, \
             got {read:?}"
        );
        let migrated = db.migrate("late", LATE_STEPS).wait();
        assert!(
            matches!(migrated, Err(DataError::Unavailable)),
            "{what}, round {round}: a migration must return Unavailable, got {migrated:?}"
        );
        db.flush();
        assert!(
            fs::read(file).unwrap() == bytes,
            "{what}, round {round}: the file must stay byte for byte as it was"
        );
    }
}

/// The file stops being a database while the writer and the read pool have it open.
#[test]
fn file_replaced_by_random_bytes_under_open_connections_is_unavailable_for_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.sqlite");
    let db = open_database(&file);
    let replaced = overwrite_database(&file, 0);
    assert_unavailable_for_the_run(&db, &file, &replaced, "a file that is no database any more");
}

/// The file keeps its first page, so it still opens, but every table is corrupt: SQLite
/// finds it when a request reads a table.
#[test]
fn corrupt_pages_under_open_connections_are_unavailable_for_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.sqlite");
    let db = open_database(&file);
    let header = fs::read(&file).unwrap();
    let page = usize::from(u16::from_be_bytes([header[16], header[17]]));
    let corrupt = overwrite_database(&file, page);
    assert_unavailable_for_the_run(&db, &file, &corrupt, "a file with corrupt pages");
}

/// What is not corruption leaves the connections as they are: `Busy` and SQL errors are
/// answered as before, and the next request works.
#[test]
fn busy_and_sql_errors_do_not_make_the_database_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.sqlite");
    let db = open_database(&file);

    for index in 0..READS {
        let read = db
            .read("b", |db| {
                db.query_row(r#"SELECT missing FROM "b.t""#, [], |row| {
                    row.get::<_, i64>(0)
                })
            })
            .wait();
        assert!(
            matches!(read, Err(DataError::Sql(_))),
            "read {index}: an SQL error must be returned as Sql, got {read:?}"
        );
        assert_eq!(
            count_b(&db).unwrap(),
            1,
            "read {index}: the next read works"
        );
    }
    let write = db
        .write("a", |db| {
            db.execute(r#"INSERT INTO "a.t" (id, text) VALUES (1, 'twice')"#, [])
        })
        .wait();
    assert!(
        matches!(write, Err(DataError::Sql(_))),
        "a constraint error must be returned as Sql, got {write:?}"
    );
    let refused = db
        .write("a", |db| db.execute(r#"DELETE FROM "b.t""#, []))
        .wait();
    assert!(
        matches!(refused, Err(DataError::Sql(_))),
        "the authorizer's refusal must be returned as Sql, got {refused:?}"
    );
    let failing = db.migrate("failing", &["NOT VALID SQL AT ALL"]).wait();
    assert!(
        matches!(failing, Err(DataError::Migration)),
        "got {failing:?}"
    );
    insert_text(&db, "after errors").unwrap();

    db.flush();
    let locker = rusqlite::Connection::open(&file).unwrap();
    locker.execute_batch("BEGIN IMMEDIATE").unwrap();
    let busy = insert_text(&db, "never");
    assert!(matches!(busy, Err(DataError::Busy)), "got {busy:?}");
    assert_eq!(count_b(&db).unwrap(), 1, "a read works beside the lock");
    locker.execute_batch("ROLLBACK").unwrap();
    drop(locker);

    insert_text(&db, "after busy").unwrap();
    assert_eq!(texts(&db).unwrap(), ["kept", "after errors", "after busy"]);
    db.migrate("late", LATE_STEPS).wait().unwrap();
}

#[cfg(not(unix))]
#[test]
#[ignore = "making a file unreadable for the moment needs Unix permissions; Windows has no \
            equivalent in std"]
fn unreadable_file_is_opened_again() {}

#[cfg(unix)]
mod reopening {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A path with every permission taken away, given back when this is dropped.
    struct Unreadable {
        path: PathBuf,
        mode: u32,
    }

    impl Unreadable {
        /// `None` when permissions do not stop this process, as when it runs as root.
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

    /// A file where `a` ran `A_STEPS` and holds the row `kept`. No `Database` is open.
    fn migrated_file() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data.sqlite");
        let db = Database::new(file.clone());
        db.migrate("a", A_STEPS).wait().unwrap();
        insert_text(&db, "kept").unwrap();
        db.flush();
        (dir, file)
    }

    /// The writer's connection: the application starts while the file is unreadable.
    #[test]
    fn unreadable_file_is_opened_again_by_the_writer() {
        let (_dir, file) = migrated_file();
        let Some(unreadable) = Unreadable::new(&file) else {
            return;
        };

        let db = Database::new(file.clone());
        let migrated = db.migrate("a", A_STEPS).wait();
        assert!(
            matches!(migrated, Err(DataError::Unavailable)),
            "while the file is unreadable, migrate must return Unavailable, got {migrated:?}"
        );
        let write = insert_text(&db, "refused");
        assert!(
            matches!(write, Err(DataError::Unavailable)),
            "while the file is unreadable, a write must return Unavailable, got {write:?}"
        );
        let read = texts(&db);
        assert!(
            matches!(read, Err(DataError::Unavailable)),
            "while the file is unreadable, a read must return Unavailable, got {read:?}"
        );

        drop(unreadable);
        thread::sleep(REOPEN_PAUSE);

        let write = insert_text(&db, "after");
        assert!(
            matches!(write, Ok(1)),
            "once the file can be opened, a later write must open it again and work, without \
             a new Database, got {write:?}"
        );
        let read = texts(&db);
        assert!(
            matches!(&read, Ok(rows) if rows == &["kept", "after"]),
            "once the file can be opened, a later read must work and find every row, \
             got {read:?}"
        );
    }

    /// The first start in a folder that is unreadable for the moment: the migration that
    /// could not run then runs before the extension's next request.
    #[test]
    fn unreadable_folder_is_opened_again_and_the_migration_runs() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("data");
        fs::create_dir(&folder).unwrap();
        let file = folder.join("data.sqlite");
        let Some(unreadable) = Unreadable::new(&folder) else {
            return;
        };

        let db = Database::new(file.clone());
        let migrated = db.migrate("a", A_STEPS).wait();
        assert!(
            matches!(migrated, Err(DataError::Unavailable)),
            "while the folder is unreadable, migrate must return Unavailable, got {migrated:?}"
        );
        let write = insert_text(&db, "refused");
        assert!(
            matches!(write, Err(DataError::Unavailable)),
            "while the folder is unreadable, a write must return Unavailable, got {write:?}"
        );

        drop(unreadable);
        assert!(
            !file.exists(),
            "nothing may be written while the folder is unreadable"
        );
        thread::sleep(REOPEN_PAUSE);

        let write = insert_text(&db, "first");
        assert!(
            matches!(write, Ok(1)),
            "once the folder can be read, a later write must open the file, run the \
             extension's migration, and work, got {write:?}"
        );
        let read = texts(&db);
        assert!(
            matches!(&read, Ok(rows) if rows == &["first"]),
            "once the folder can be read, a later read must work, got {read:?}"
        );
        db.flush();
        assert_eq!(recorded_steps(&file, "a"), 1);
    }

    /// The read pool's connections: the writer is open, and the file becomes unreadable
    /// before any read opened a connection of the pool.
    #[test]
    fn unreadable_file_is_opened_again_by_the_read_pool() {
        const READS: usize = 8;
        let (_dir, file) = migrated_file();
        let (db, migrated) = common::reopen(file.clone(), |db| db.migrate("a", A_STEPS).wait());
        migrated.unwrap();
        insert_text(&db, "second").unwrap();
        db.flush();

        let Some(unreadable) = Unreadable::new(&file) else {
            return;
        };
        for index in 0..READS {
            let read = texts(&db);
            assert!(
                matches!(read, Err(DataError::Unavailable)),
                "while the file is unreadable, read {index} must return Unavailable, \
                 got {read:?}"
            );
        }

        drop(unreadable);
        thread::sleep(REOPEN_PAUSE);

        // Every connection of the pool takes some of these.
        for index in 0..READS * 2 {
            let read = texts(&db);
            assert!(
                matches!(&read, Ok(rows) if rows == &["kept", "second"]),
                "once the file can be opened, read {index} must open it again and work, \
                 without a new Database, got {read:?}"
            );
        }
        let write = insert_text(&db, "third");
        assert!(matches!(write, Ok(1)), "got {write:?}");
        let read = texts(&db);
        assert!(
            matches!(&read, Ok(rows) if rows == &["kept", "second", "third"]),
            "got {read:?}"
        );
    }
}
