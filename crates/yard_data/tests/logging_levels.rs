//! Diagnostic and trace levels for every failure row in `docs/src/development/data-store.md`.

use std::fs;
use yard_data::{DataError, Database, rusqlite};
use yard_log_capture::Trace;

const A_STEP_1: &str = r#"CREATE TABLE "a.t" (id INTEGER PRIMARY KEY, text TEXT NOT NULL)"#;
const A_STEP_2: &str = r#"ALTER TABLE "a.t" ADD COLUMN done INTEGER NOT NULL DEFAULT 0"#;
const A_TWO_STEPS: &[&str] = &[A_STEP_1, A_STEP_2];
const A_ONE_STEP: &[&str] = &[A_STEP_1];
const A_EDITED_STEP_2: &[&str] = &[
    A_STEP_1,
    r#"ALTER TABLE "a.t" ADD COLUMN done INTEGER NOT NULL DEFAULT 1"#,
];
const A_FAILING_STEP_2: &[&str] = &[A_STEP_1, "NOT VALID SQL AT ALL"];
const ALPHA_STEP_1: &str = r#"CREATE TABLE "alpha.t" (id INTEGER PRIMARY KEY, text TEXT NOT NULL)"#;
const ALPHA_STEP_2: &str = r#"ALTER TABLE "alpha.t" ADD COLUMN done INTEGER NOT NULL DEFAULT 0"#;
const ALPHA_TWO_STEPS: &[&str] = &[ALPHA_STEP_1, ALPHA_STEP_2];
const ALPHA_ONE_STEP: &[&str] = &[ALPHA_STEP_1];
const B_ONE_STEP: &[&str] =
    &[r#"CREATE TABLE "b.t" (id INTEGER PRIMARY KEY, label TEXT NOT NULL)"#];

fn diagnostics(trace: &Trace) -> Vec<(log::Level, String)> {
    trace
        .records()
        .into_iter()
        .filter(|record| record.target.starts_with("yard_data"))
        .map(|record| (record.level, record.message))
        .collect()
}

fn diag_errors(trace: &Trace) -> Vec<String> {
    diagnostics(trace)
        .into_iter()
        .filter(|(level, _)| *level == log::Level::Error)
        .map(|(_, msg)| msg)
        .collect()
}

fn diag_warnings(trace: &Trace) -> Vec<String> {
    diagnostics(trace)
        .into_iter()
        .filter(|(level, _)| *level == log::Level::Warn)
        .map(|(_, msg)| msg)
        .collect()
}

#[test]
fn failure_levels_match_contract_table() {
    let dir = tempfile::tempdir().unwrap();

    // 1. Random-bytes file: ERROR once in diagnostic log even across multiple requests.
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let corrupt = dir.path().join("corrupt.sqlite");
        fs::write(&corrupt, b"random-non-sqlite-bytes-0123456789abcdef").unwrap();
        let db = Database::new(corrupt);
        assert!(matches!(
            db.migrate("a", A_ONE_STEP).wait(),
            Err(DataError::Unavailable)
        ));
        assert!(matches!(
            db.read("a", |_| Ok(())).wait(),
            Err(DataError::Unavailable)
        ));
        db.flush();
        assert_eq!(
            diag_errors(trace).len(),
            1,
            "corrupt file must log ERROR once: {:?}",
            diagnostics(trace)
        );
        assert!(
            diag_warnings(trace).is_empty(),
            "corrupt file must not log WARN: {:?}",
            diagnostics(trace)
        );
    });

    // 2. Newer file: WARN once naming the extension and both step counts (1 and 2).
    {
        let newer = dir.path().join("newer.sqlite");
        {
            let db = Database::new(newer.clone());
            db.migrate("alpha", ALPHA_TWO_STEPS).wait().unwrap();
            db.flush();
        }
        yard_log_capture::capture_logs_on_all_threads(|trace| {
            let db = Database::new(newer);
            assert!(matches!(
                db.migrate("alpha", ALPHA_ONE_STEP).wait(),
                Err(DataError::Newer {
                    declared: 1,
                    recorded: 2
                })
            ));
            assert!(matches!(
                db.read("alpha", |_| Ok(())).wait(),
                Err(DataError::Newer {
                    declared: 1,
                    recorded: 2
                })
            ));
            db.flush();
            let warns = diag_warnings(trace);
            assert_eq!(
                warns.len(),
                1,
                "newer file must log WARN once: {:?}",
                diagnostics(trace)
            );
            assert!(
                warns[0].contains("alpha") && warns[0].contains('1') && warns[0].contains('2'),
                "newer file WARN must name extension and both counts: {:?}",
                warns[0]
            );
            assert!(
                diag_errors(trace).is_empty(),
                "newer file must not log ERROR: {:?}",
                diagnostics(trace)
            );
        });
    }

    // 3. Edited step: ERROR once.
    {
        let edited = dir.path().join("edited.sqlite");
        {
            let db = Database::new(edited.clone());
            db.migrate("a", A_TWO_STEPS).wait().unwrap();
            db.flush();
        }
        yard_log_capture::capture_logs_on_all_threads(|trace| {
            let db = Database::new(edited);
            assert!(matches!(
                db.migrate("a", A_EDITED_STEP_2).wait(),
                Err(DataError::Migration)
            ));
            assert!(matches!(
                db.read("a", |_| Ok(())).wait(),
                Err(DataError::Migration)
            ));
            db.flush();
            assert_eq!(
                diag_errors(trace).len(),
                1,
                "edited step must log ERROR once: {:?}",
                diagnostics(trace)
            );
        });
    }

    // 4. Failing step: ERROR once.
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let failing = dir.path().join("failing.sqlite");
        let db = Database::new(failing);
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
            diag_errors(trace).len(),
            1,
            "failing step must log ERROR once: {:?}",
            diagnostics(trace)
        );
    });

    // 5. Busy, 6. Authorizer refusal, 7. Another SQL error.
    {
        let good = dir.path().join("good.sqlite");
        let db = Database::new(good.clone());
        db.migrate("a", A_ONE_STEP).wait().unwrap();
        db.migrate("b", B_ONE_STEP).wait().unwrap();
        db.flush();

        // 5. Busy: WARN, no ERROR.
        yard_log_capture::capture_logs_on_all_threads(|trace| {
            let locker = rusqlite::Connection::open(&good).unwrap();
            locker.execute_batch("BEGIN EXCLUSIVE").unwrap();
            assert!(matches!(
                db.write("a", |tx| {
                    tx.execute(r#"INSERT INTO "a.t" (text) VALUES (?1)"#, ["x"])?;
                    Ok(())
                })
                .wait(),
                Err(DataError::Busy)
            ));
            locker.execute_batch("ROLLBACK").unwrap();
            drop(locker);
            db.flush();
            assert_eq!(
                diag_warnings(trace).len(),
                1,
                "busy must log WARN: {:?}",
                diagnostics(trace)
            );
            assert!(
                diag_errors(trace).is_empty(),
                "busy must not log ERROR: {:?}",
                diagnostics(trace)
            );
        });

        // 6. Authorizer refusal: WARN, no ERROR.
        yard_log_capture::capture_logs_on_all_threads(|trace| {
            let refused = db
                .read("a", |conn| {
                    conn.query_row(r#"SELECT COUNT(*) FROM "b.t""#, [], |r| r.get::<_, i64>(0))
                })
                .wait();
            assert!(matches!(refused, Err(DataError::Sql(_))));
            db.flush();
            assert_eq!(
                diag_warnings(trace).len(),
                1,
                "authorizer refusal must log WARN: {:?}",
                diagnostics(trace)
            );
            assert!(
                diag_errors(trace).is_empty(),
                "authorizer refusal must not log ERROR: {:?}",
                diagnostics(trace)
            );
        });

        // 7. Another SQL error in a closure: only `debug`, no diagnostic WARN or ERROR.
        yard_log_capture::capture_logs_on_all_threads(|trace| {
            let other = db
                .read("a", |conn| {
                    conn.query_row(r#"SELECT missing_col FROM "a.t""#, [], |r| {
                        r.get::<_, i64>(0)
                    })
                })
                .wait();
            assert!(matches!(other, Err(DataError::Sql(_))));
            db.flush();
            assert!(
                diag_errors(trace).is_empty(),
                "ordinary SQL error must not log diagnostic ERROR: {:?}",
                diagnostics(trace)
            );
            assert!(
                diag_warnings(trace).is_empty(),
                "ordinary SQL error must not log diagnostic WARN: {:?}",
                diagnostics(trace)
            );
            let events: Vec<_> = trace
                .lines()
                .into_iter()
                .filter(|event| event.target.starts_with("yard_data"))
                .collect();
            assert!(
                events
                    .iter()
                    .any(|event| event.level == tracing::Level::DEBUG),
                "ordinary SQL error must log at debug in trace: {events:#?}"
            );
            assert!(
                events
                    .iter()
                    .all(|event| event.level != tracing::Level::ERROR
                        && event.level != tracing::Level::WARN),
                "ordinary SQL error must not log ERROR or WARN in trace: {events:#?}"
            );
        });
    }
}
