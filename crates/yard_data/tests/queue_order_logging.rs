//! `data-request` trace spans across each read routing path.

use std::{sync::mpsc, time::Duration};
use yard_data::{DataError, Database, rusqlite};
use yard_log_capture::{Trace, TraceGroup};

yard_log_capture::install_before_main!();

const A: &[&str] = &[r#"CREATE TABLE "a.t" (value INTEGER)"#];
const B_FAILED: &[&str] = &[r#"CREATE TABLE "b.t" (value INTEGER)"#, "INVALID SQL"];
const C: &[&str] = &[r#"CREATE TABLE "c.t" (value INTEGER)"#];
const TIMEOUT: Duration = Duration::from_secs(30);

fn data_requests(trace: &Trace, extension: &str) -> Vec<(String, tracing::Level)> {
    trace
        .groups()
        .into_iter()
        .filter(|span| {
            span.target.starts_with("yard_data")
                && span.name == "data-request"
                && span.fields.get("extension").map(String::as_str) == Some(extension)
        })
        .map(|span| {
            (
                span.fields.get("kind").cloned().unwrap_or_default(),
                span.level,
            )
        })
        .collect()
}

fn data_groups(trace: &Trace, name: &str) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|span| span.target.starts_with("yard_data") && span.name == name)
        .collect()
}

#[test]
fn data_request_groups_match_each_read_path() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::new(dir.path().join("data.sqlite"));
    db.migrate("c", C).wait().unwrap();
    db.flush();

    // 1. A read that waited for its extension's migration.
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let held = db.write("c", move |tx| {
            tx.execute(r#"INSERT INTO "c.t" VALUES (1)"#, [])?;
            entered_tx.send(()).ok();
            release_rx
                .recv_timeout(TIMEOUT)
                .expect("held write was not released");
            Ok(())
        });
        entered_rx
            .recv_timeout(TIMEOUT)
            .expect("held write did not enter");

        let mig = db.migrate("a", A);
        let read = db.read("a", |conn| {
            conn.query_row(r#"SELECT COUNT(*) FROM "a.t""#, [], |r| r.get::<_, i64>(0))
        });

        release_tx.send(()).ok();
        held.wait().unwrap();
        mig.wait().unwrap();
        assert_eq!(read.wait().unwrap(), 0);
        db.flush();

        assert_eq!(
            data_requests(trace, "a"),
            vec![
                ("migrate".to_owned(), tracing::Level::TRACE),
                ("read".to_owned(), tracing::Level::TRACE),
            ],
            "expected one migrate and one read data-request span for `a`"
        );
        assert_eq!(data_groups(trace, "data-open").len(), 0);
        assert_eq!(data_groups(trace, "data-migrate").len(), 1);
    });

    // 2. A read on a ready extension.
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        assert_eq!(
            db.read("a", |conn| {
                conn.query_row(r#"SELECT COUNT(*) FROM "a.t""#, [], |r| r.get::<_, i64>(0))
            })
            .wait()
            .unwrap(),
            0
        );
        db.flush();

        assert_eq!(
            data_requests(trace, "a"),
            vec![("read".to_owned(), tracing::Level::TRACE)],
            "expected one read data-request span for ready extension `a`"
        );
        assert_eq!(data_groups(trace, "data-open").len(), 0);
        assert_eq!(data_groups(trace, "data-migrate").len(), 0);
    });

    // 3. A read after TEMP objects.
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        db.write("a", |tx| {
            tx.execute_batch(r#"CREATE TEMP TABLE "a.tmp" (value INTEGER)"#)?;
            tx.execute(r#"INSERT INTO "a.tmp" VALUES (7)"#, [])?;
            Ok(())
        })
        .wait()
        .unwrap();
        assert_eq!(
            db.read("a", |conn| {
                conn.query_row(r#"SELECT value FROM "a.tmp""#, [], |r| r.get::<_, i64>(0))
            })
            .wait()
            .unwrap(),
            7
        );
        db.flush();

        assert_eq!(
            data_requests(trace, "a"),
            vec![
                ("write".to_owned(), tracing::Level::TRACE),
                ("read".to_owned(), tracing::Level::TRACE),
            ],
            "expected one write and one read data-request span after TEMP objects"
        );
        assert_eq!(data_groups(trace, "data-open").len(), 0);
        assert_eq!(data_groups(trace, "data-migrate").len(), 0);
    });

    // 4. A refused read logs the refusal notice without entering `data-request`.
    assert!(matches!(
        db.migrate("b", B_FAILED).wait(),
        Err(DataError::Migration)
    ));
    db.flush();

    yard_log_capture::capture_logs_on_all_threads(|trace| {
        assert!(matches!(
            db.read("b", |_| -> rusqlite::Result<()> {
                panic!("refused read ran")
            })
            .wait(),
            Err(DataError::Migration)
        ));
        db.flush();

        assert_eq!(
            data_requests(trace, "b"),
            Vec::<(String, tracing::Level)>::new(),
            "refused read must not emit a data-request span"
        );
        assert!(
            trace.lines().iter().any(|line| {
                line.target.starts_with("yard_data")
                    && line.level == tracing::Level::INFO
                    && line.message == "extension's migration was refused"
            }),
            "expected refusal notice trace line for refused read"
        );
        assert_eq!(data_groups(trace, "data-open").len(), 0);
        assert_eq!(data_groups(trace, "data-migrate").len(), 0);
    });
}
