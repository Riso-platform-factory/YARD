//! YARD#4: count actual snapshot rebuilds, never elapsed request time.
//! Alone in this binary: database work uses a process-wide subscriber.
//! Observable: `schema snapshot rebuilt`, once after scanning both schema
//! objects and blocked tables. Cache hits must emit no such event.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use yard_data::Database;

static REBUILDS: AtomicUsize = AtomicUsize::new(0);
static NEXT: AtomicU64 = AtomicU64::new(1);
struct Trace;
#[derive(Default)]
struct Message(String);
impl tracing::field::Visit for Message {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}
impl tracing::Subscriber for Trace {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(NEXT.fetch_add(1, Ordering::SeqCst))
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut message = Message::default();
        event.record(&mut message);
        if event.metadata().target().starts_with("yard_data")
            && message.0 == "schema snapshot rebuilt"
        {
            REBUILDS.fetch_add(1, Ordering::SeqCst);
        }
    }
}

const FIRST: &str = r#"CREATE TABLE "a.t" (id INTEGER PRIMARY KEY)"#;
const SECOND: &str = r#"ALTER TABLE "a.t" ADD COLUMN note TEXT"#;
fn count(db: &Database) -> i64 {
    db.read("a", |db| {
        db.query_row(r#"SELECT COUNT(*) FROM "a.t""#, [], |row| row.get(0))
    })
    .wait()
    .unwrap()
}
fn rebuilds() -> usize {
    REBUILDS.load(Ordering::SeqCst)
}

#[test]
fn unchanged_requests_reuse_snapshot_and_schema_changes_invalidate_it() {
    tracing::subscriber::set_global_default(Trace).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cache.sqlite");
    let db = Database::new(path.clone());
    db.migrate("a", &[FIRST]).wait().unwrap();
    assert_eq!(count(&db), 0);
    let warm = rebuilds();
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
        rebuilds(),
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
        rebuilds(),
        warm + 1,
        "one migration invalidates the snapshot once"
    );
    let raw = yard_data::rusqlite::Connection::open(path).unwrap();
    raw.execute_batch(r#"CREATE TABLE "b.external" (id INTEGER)"#)
        .unwrap();
    count(&db);
    assert_eq!(
        rebuilds(),
        warm + 2,
        "external main DDL invalidates the cache"
    );
    db.write("a", |db| {
        db.execute_batch(r#"CREATE TEMP VIEW "a.temp" AS SELECT id FROM "a.t""#)
    })
    .wait()
    .unwrap();
    count(&db);
    assert_eq!(rebuilds(), warm + 3, "temp DDL invalidates the cache");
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
    assert_eq!(rebuilds(), warm + 3);
}
