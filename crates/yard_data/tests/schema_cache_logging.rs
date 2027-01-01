//! Count actual snapshot rebuilds, never elapsed request time.
//! Observable: `schema snapshot rebuilt`, once after scanning both schema
//! objects and blocked tables. Cache hits must emit no such event.

use yard_data::Database;
use yard_log_capture::Trace;

const FIRST: &str = r#"CREATE TABLE "a.t" (id INTEGER PRIMARY KEY)"#;
const SECOND: &str = r#"ALTER TABLE "a.t" ADD COLUMN note TEXT"#;

fn count(db: &Database) -> i64 {
    db.read("a", |db| {
        db.query_row(r#"SELECT COUNT(*) FROM "a.t""#, [], |row| row.get(0))
    })
    .wait()
    .unwrap()
}

fn rebuilds(trace: &Trace) -> usize {
    trace
        .lines()
        .into_iter()
        .filter(|event| {
            event.target.starts_with("yard_data") && event.message == "schema snapshot rebuilt"
        })
        .count()
}

#[test]
fn unchanged_requests_reuse_snapshot_and_schema_changes_invalidate_it() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.sqlite");
        let db = Database::new(path.clone());
        db.migrate("a", &[FIRST]).wait().unwrap();
        assert_eq!(count(&db), 0);
        let warm = rebuilds(trace);
        assert!(warm > 0, "snapshot construction must be observable");
        for _ in 0..5 {
            db.write("a", |db| {
                db.execute(r#"INSERT INTO "a.t" DEFAULT VALUES"#, [])?;
                Ok(())
            })
            .wait()
            .unwrap();
            count(&db);
        }
        assert_eq!(
            rebuilds(trace),
            warm,
            "unchanged reads and writes must not scan the schema"
        );
        db.migrate("a", &[FIRST, SECOND]).wait().unwrap();
        db.read("a", |db| {
            db.query_row(r#"SELECT COUNT(note) FROM "a.t""#, [], |row| {
                row.get::<_, i64>(0)
            })
        })
        .wait()
        .unwrap();
        assert_eq!(
            rebuilds(trace),
            warm + 1,
            "one migration invalidates the snapshot once"
        );
        let raw = yard_data::rusqlite::Connection::open(path).unwrap();
        raw.execute_batch(r#"CREATE TABLE "b.external" (id INTEGER)"#)
            .unwrap();
        count(&db);
        assert_eq!(
            rebuilds(trace),
            warm + 2,
            "external main DDL invalidates the cache"
        );
        db.write("a", |db| {
            db.execute_batch(r#"CREATE TEMP VIEW "a.temp" AS SELECT id FROM "a.t""#)
        })
        .wait()
        .unwrap();
        count(&db);
        assert_eq!(rebuilds(trace), warm + 3, "temp DDL invalidates the cache");
        // A refreshed authorization snapshot must still protect other extensions.
        assert!(
            db.read("a", |db| db.query_row(
                r#"SELECT COUNT(*) FROM "b.external""#,
                [],
                |row| row.get::<_, i64>(0)
            ))
            .wait()
            .is_err()
        );
        count(&db);
        assert_eq!(rebuilds(trace), warm + 3);
    });
}
