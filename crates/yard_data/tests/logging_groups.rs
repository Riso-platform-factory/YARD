//! Trace groups for `yard_data`: `data-open{file}`, `data-migrate{extension, from, to}`,
//! and `data-request{extension, kind}` at `trace`.

use yard_data::Database;
use yard_log_capture::{TraceGroup, TraceLine, group_and_descendants};

const A_STEP_1: &str = r#"CREATE TABLE "a.t" (id INTEGER PRIMARY KEY, text TEXT NOT NULL)"#;
const A_STEP_2: &str = r#"ALTER TABLE "a.t" ADD COLUMN done INTEGER NOT NULL DEFAULT 0"#;
const A_STEP_3: &str = r#"ALTER TABLE "a.t" ADD COLUMN note TEXT NOT NULL DEFAULT ''"#;
const A_TWO_STEPS: &[&str] = &[A_STEP_1, A_STEP_2];
const A_THREE_STEPS: &[&str] = &[A_STEP_1, A_STEP_2, A_STEP_3];

fn has_debug_in(groups: &[TraceGroup], lines: &[TraceLine], root_id: u64) -> bool {
    let ids = group_and_descendants(groups, root_id);
    lines.iter().any(|line| {
        line.level == tracing::Level::DEBUG && line.group.is_some_and(|id| ids.contains(&id))
    })
}

#[test]
fn data_open_migrate_and_request_groups() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.sqlite");

    // First open: opens the file once, runs 2 migrations (0 -> 2), then a write and a read.
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        {
            let db = Database::new(file.clone());
            db.migrate("a", A_TWO_STEPS).wait().unwrap();
            db.write("a", |tx| {
                tx.execute(
                    r#"INSERT INTO "a.t" (text, done) VALUES (?1, ?2)"#,
                    ("one", 1),
                )?;
                Ok(())
            })
            .wait()
            .unwrap();
            let _: i64 = db
                .read("a", |conn| {
                    conn.query_row(r#"SELECT COUNT(*) FROM "a.t""#, [], |r| r.get(0))
                })
                .wait()
                .unwrap();
            db.flush();
        }

        let spans: Vec<TraceGroup> = trace
            .groups()
            .into_iter()
            .filter(|s| s.target.starts_with("yard_data"))
            .collect();
        let events: Vec<TraceLine> = trace
            .lines()
            .into_iter()
            .filter(|e| e.target.starts_with("yard_data"))
            .collect();
        let opens: Vec<_> = spans.iter().filter(|s| s.name == "data-open").collect();
        assert_eq!(
            opens.len(),
            1,
            "expected `data-open` once per file open: {spans:#?}"
        );
        assert!(
            opens[0]
                .fields
                .get("file")
                .is_some_and(|f| f.contains("data.sqlite")),
            "`data-open` missing file field: {:?}",
            opens[0]
        );
        assert!(
            has_debug_in(&spans, &events, opens[0].id),
            "expected debug events inside `data-open`: {events:#?}"
        );

        let migrates: Vec<_> = spans.iter().filter(|s| s.name == "data-migrate").collect();
        assert_eq!(
            migrates.len(),
            1,
            "expected one `data-migrate` group when running 2 steps: {spans:#?}"
        );
        assert_eq!(
            migrates[0].fields.get("extension").map(String::as_str),
            Some("a")
        );
        assert_eq!(
            migrates[0].fields.get("from").map(String::as_str),
            Some("0")
        );
        assert_eq!(migrates[0].fields.get("to").map(String::as_str), Some("2"));
        assert!(
            has_debug_in(&spans, &events, migrates[0].id),
            "expected debug events inside `data-migrate`: {events:#?}"
        );

        assert!(
            spans.iter().any(|s| {
                s.name == "data-request"
                    && s.level == tracing::Level::TRACE
                    && s.fields.get("extension").map(String::as_str) == Some("a")
                    && s.fields.get("kind").map(String::as_str) == Some("write")
            }),
            "missing `data-request{{extension=a, kind=write}}` at trace: {spans:#?}"
        );
        assert!(
            spans.iter().any(|s| {
                s.name == "data-request"
                    && s.level == tracing::Level::TRACE
                    && s.fields.get("extension").map(String::as_str) == Some("a")
                    && s.fields.get("kind").map(String::as_str) == Some("read")
            }),
            "missing `data-request{{extension=a, kind=read}}` at trace: {spans:#?}"
        );
    });

    // Second open with the same steps: `data-open` once, NO `data-migrate`, `data-request` on read.
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        {
            let db = Database::new(file.clone());
            db.migrate("a", A_TWO_STEPS).wait().unwrap();
            let _: i64 = db
                .read("a", |conn| {
                    conn.query_row(r#"SELECT COUNT(*) FROM "a.t""#, [], |r| r.get(0))
                })
                .wait()
                .unwrap();
            db.flush();
        }

        let spans: Vec<TraceGroup> = trace
            .groups()
            .into_iter()
            .filter(|s| s.target.starts_with("yard_data"))
            .collect();
        assert_eq!(
            spans.iter().filter(|s| s.name == "data-open").count(),
            1,
            "expected `data-open` once on reopen: {spans:#?}"
        );
        assert_eq!(
            spans.iter().filter(|s| s.name == "data-migrate").count(),
            0,
            "expected no `data-migrate` group when there are no steps to run: {spans:#?}"
        );
        assert!(
            spans.iter().any(|s| {
                s.name == "data-request"
                    && s.level == tracing::Level::TRACE
                    && s.fields.get("extension").map(String::as_str) == Some("a")
                    && s.fields.get("kind").map(String::as_str) == Some("read")
            }),
            "missing `data-request{{extension=a, kind=read}}` at trace on reopen: {spans:#?}"
        );
    });

    // Third open with 1 new step: `data-migrate` with from=2, to=3.
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        {
            let db = Database::new(file);
            db.migrate("a", A_THREE_STEPS).wait().unwrap();
            db.flush();
        }

        let spans: Vec<TraceGroup> = trace
            .groups()
            .into_iter()
            .filter(|s| s.target.starts_with("yard_data"))
            .collect();
        let migrates: Vec<_> = spans.iter().filter(|s| s.name == "data-migrate").collect();
        assert_eq!(migrates.len(), 1, "expected one `data-migrate`: {spans:#?}");
        assert_eq!(
            migrates[0].fields.get("extension").map(String::as_str),
            Some("a")
        );
        assert_eq!(
            migrates[0].fields.get("from").map(String::as_str),
            Some("2")
        );
        assert_eq!(migrates[0].fields.get("to").map(String::as_str), Some("3"));
    });
}
