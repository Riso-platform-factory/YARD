//! Neither the lifecycle trace nor the diagnostic log may record SQL text or bound values.

use yard_data::{DataError, Database};

const SECRET_TABLE_TOKEN: &str = "secret_notes_9c4e";
const SECRET_VALUE: &str = "secret-value-7f3a";
const SECRET_REJECTED: &str = "secret-rejected-8b2c";
const SECRET_DENIED: &str = "secret-denied-5e1d";

const ALPHA_STEPS: &[&str] = &[
    r#"CREATE TABLE "alpha.secret_notes_9c4e" (id INTEGER PRIMARY KEY, body TEXT NOT NULL CHECK (length(body) > 5))"#,
];
const BETA_STEPS: &[&str] = &[r#"CREATE TABLE "beta.other" (id INTEGER PRIMARY KEY, body TEXT)"#];

#[test]
fn neither_log_contains_sql_text_or_bound_values() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data.sqlite");
        let db = Database::new(file);

        db.migrate("alpha", ALPHA_STEPS).wait().unwrap();
        db.migrate("beta", BETA_STEPS).wait().unwrap();

        db.write("alpha", |tx| {
            tx.execute(
                r#"INSERT INTO "alpha.secret_notes_9c4e" (body) VALUES (?1)"#,
                [SECRET_VALUE],
            )?;
            Ok(())
        })
        .wait()
        .unwrap();

        let found: String = db
            .read("alpha", |conn| {
                conn.query_row(
                    r#"SELECT body FROM "alpha.secret_notes_9c4e" WHERE body = ?1"#,
                    [SECRET_VALUE],
                    |row| row.get(0),
                )
            })
            .wait()
            .unwrap();
        assert_eq!(found, SECRET_VALUE);

        // A failing write with a bound value (CHECK constraint violation).
        let failed = db
            .write("alpha", |tx| {
                tx.execute(
                    r#"INSERT INTO "alpha.secret_notes_9c4e" (body) VALUES (substr(?1, 1, 2))"#,
                    [SECRET_REJECTED],
                )?;
                Ok(())
            })
            .wait();
        assert!(matches!(failed, Err(DataError::Sql(_))));

        // An authorizer refusal with a bound value.
        let denied = db
            .write("alpha", |tx| {
                tx.execute(
                    r#"INSERT INTO "beta.other" (body) VALUES (?1)"#,
                    [SECRET_DENIED],
                )?;
                Ok(())
            })
            .wait();
        assert!(matches!(denied, Err(DataError::Sql(_))));

        db.flush();

        trace.assert_absent(
            &[
                SECRET_TABLE_TOKEN,
                SECRET_VALUE,
                SECRET_REJECTED,
                SECRET_DENIED,
                "CREATE TABLE",
                "INSERT INTO",
                "SELECT body",
            ],
            "log leaked sensitive SQL or bound value",
        );
    });
}
