//! What the migration and reopening fixes log (YARD#126; YARD#169, first and third items),
//! from the failure table of `docs/src/development/data-store.md`:
//!
//! - an edited step: `ERROR` once, naming the extension, the step, and where the first
//!   difference is, never the SQL; a step that only changed its spaces and comments logs
//!   no problem;
//! - a step that leaves an orphan row: `ERROR` once, with the extension and the step, never a
//!   table name or a value;
//! - a file that cannot be opened for the moment: `ERROR` for the first failure of each
//!   connection, and each refused request in the trace every time;
//! - a file that is not a database: `ERROR` once for the run;
//! - a file that stops being a database under open connections: `ERROR` once for each
//!   connection, and each refused request in the trace every time;
//! - no line of either log holds the file's folder or its full path, only its own name.
//!
//! The database works on its own threads, so this binary installs a process-wide `log`
//! logger and a process-wide `tracing` subscriber and holds this single test. Each case
//! reports its failures on its own, so one run shows every case that does not hold.

use std::{fs, io::Write, path::Path, sync::Mutex, thread, time::Duration};
use yard_data::{DataError, Database};

type MigrationSteps = &'static [&'static str];
type Failures = Vec<String>;
type DiagnosticLine = (log::Level, String);
type TraceLine = (tracing::Level, String);

/// Longer than the contract's pause between two attempts to open the file.
const REOPEN_PAUSE: Duration = Duration::from_millis(1500);

static DIAGNOSTICS: Mutex<Vec<DiagnosticLine>> = Mutex::new(Vec::new());
static TRACE: Mutex<Vec<TraceLine>> = Mutex::new(Vec::new());

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        DIAGNOSTICS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((record.level(), record.args().to_string()));
    }

    fn flush(&self) {}
}

#[derive(Default)]
struct Fields(String);

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write;
        write!(self.0, " {}={value:?}", field.name()).unwrap();
    }
}

/// Keeps every span's fields and every event, as one line each.
struct Trace;

impl tracing::Subscriber for Trace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::always()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        TRACE.lock().unwrap_or_else(|e| e.into_inner()).push((
            tracing::Level::TRACE,
            format!("span {}{}", attributes.metadata().name(), fields.0),
        ));
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        TRACE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((*event.metadata().level(), fields.0));
    }

    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

fn clear() {
    DIAGNOSTICS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    TRACE.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

fn diagnostics() -> Vec<DiagnosticLine> {
    DIAGNOSTICS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

fn trace() -> Vec<TraceLine> {
    TRACE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn errors() -> Vec<String> {
    diagnostics()
        .into_iter()
        .filter(|(level, _)| *level == log::Level::Error)
        .map(|(_, message)| message)
        .collect()
}

/// Trace events at `INFO` or above: what a reader of the trace sees without asking for more.
fn trace_notices() -> usize {
    trace()
        .iter()
        .filter(|(level, line)| *level <= tracing::Level::INFO && !line.starts_with("span "))
        .count()
}

/// Every line of both logs that holds one of `needles`.
fn leaks(needles: &[&str]) -> Vec<String> {
    let diagnostic = diagnostics()
        .into_iter()
        .map(|(level, message)| format!("log {level}: {message}"));
    let traced = trace()
        .into_iter()
        .map(|(level, line)| format!("trace {level}:{line}"));
    diagnostic
        .chain(traced)
        .filter(|line| needles.iter().any(|needle| line.contains(needle)))
        .collect()
}

fn steps(list: &[&str]) -> MigrationSteps {
    list.iter()
        .map(|sql| &*sql.to_string().leak())
        .collect::<Vec<&'static str>>()
        .leak()
}

// ---------------------------------------------------------------------------------------------
// An edited step
// ---------------------------------------------------------------------------------------------

const EDITLOG_1: &str = r#"CREATE TABLE "editlog.notes_4b7e" (
    id INTEGER PRIMARY KEY,
    body_c81d TEXT NOT NULL DEFAULT 'secret-old-5f6a'
)"#;
const EDITLOG_2: &str = r#"CREATE INDEX "editlog.idx_9a7c" ON "editlog.notes_4b7e" (body_c81d)"#;
const EDITLOG_3: &str =
    r#"INSERT INTO "editlog.notes_4b7e" (id, body_c81d) VALUES (424242, 'secret-row-5d0e')"#;

/// Text of the recorded or the declared steps that no log may hold.
const EDITLOG_SECRETS: &[&str] = &[
    "notes_4b7e",
    "body_c81d",
    "idx_9a7c",
    "secret-old-5f6a",
    "secret-row-5d0e",
    "secret-new-7c1b",
    "notes_0d8e",
    "424242",
    "434343",
    "CREATE TABLE",
    "CREATE INDEX",
    "INSERT INTO",
    "INSERT OR",
    "VALUES",
    "DEFAULT",
];

/// Migrates a file with the three steps, opens it again with step 3 edited, and returns the
/// one `ERROR` of the diagnostic log.
fn edited_step_error(
    dir: &tempfile::TempDir,
    name: &str,
    from: &str,
    to: &str,
    failures: &mut Failures,
) -> Option<String> {
    assert_eq!(EDITLOG_3.matches(from).count(), 1);
    let edited = EDITLOG_3.replacen(from, to, 1);
    let file = dir.path().join(format!("{name}.sqlite"));
    {
        let db = Database::new(file.clone());
        db.migrate("editlog", &[EDITLOG_1, EDITLOG_2, EDITLOG_3])
            .wait()
            .unwrap();
        db.flush();
    }

    clear();
    let db = Database::new(file);
    let migrated = db
        .migrate("editlog", steps(&[EDITLOG_1, EDITLOG_2, &edited]))
        .wait();
    let read = db.read("editlog", |_| Ok(())).wait();
    let write = db.write("editlog", |_| Ok(())).wait();
    db.flush();
    drop(db);

    for (request, result) in [("migrate", migrated), ("read", read), ("write", write)] {
        if !matches!(result, Err(DataError::Migration)) {
            failures.push(format!(
                "edited step, {name}: {request} must return Migration, got {result:?}"
            ));
        }
    }
    let leaked = leaks(EDITLOG_SECRETS);
    if !leaked.is_empty() {
        failures.push(format!(
            "edited step, {name}: no log may hold the SQL of the recorded or the declared \
             step: {leaked:#?}"
        ));
    }
    let errors = errors();
    if errors.len() != 1 {
        failures.push(format!(
            "edited step, {name}: ERROR must be logged once for three refused requests: \
             {errors:#?}"
        ));
        return None;
    }
    let error = errors.into_iter().next().unwrap();
    if !error.contains("editlog") || !error.contains('3') {
        failures.push(format!(
            "edited step, {name}: the ERROR must name the extension (editlog) and the step \
             (3): {error:?}"
        ));
    }
    Some(error)
}

fn edited_step(dir: &tempfile::TempDir, failures: &mut Failures) {
    let at_the_start = edited_step_error(
        dir,
        "another keyword at the start",
        "INSERT INTO",
        "INSERT OR REPLACE INTO",
        failures,
    );
    let at_the_name = edited_step_error(
        dir,
        "another quoted name",
        "\"editlog.notes_4b7e\"",
        "\"editlog.notes_0d8e\"",
        failures,
    );
    let at_the_number = edited_step_error(dir, "another number", "424242", "434343", failures);
    let at_the_end = edited_step_error(
        dir,
        "another literal at the end",
        "'secret-row-5d0e'",
        "'secret-new-7c1b'",
        failures,
    );

    // The ERROR says where the first difference is, so an edit at the start of the step and
    // one at its end cannot log the same line.
    if let (Some(start), Some(end)) = (&at_the_start, &at_the_end)
        && start == end
    {
        failures.push(format!(
            "edited step: the ERROR must say where the first difference is, but an edit of \
             the first keyword and an edit of the last literal log the same line: {start:?}"
        ));
    }
    if let (Some(name), Some(number)) = (&at_the_name, &at_the_number)
        && name == number
    {
        failures.push(format!(
            "edited step: the ERROR must say where the first difference is, but an edit of \
             the table's name and an edit of a later number log the same line: {name:?}"
        ));
    }
}

/// The same three steps with CRLF line endings, other spaces, and other comments.
fn reformatted_step(dir: &tempfile::TempDir, failures: &mut Failures) {
    let file = dir.path().join("reformatted.sqlite");
    {
        let db = Database::new(file.clone());
        db.migrate("editlog", &[EDITLOG_1, EDITLOG_2, EDITLOG_3])
            .wait()
            .unwrap();
        db.flush();
    }
    let step_1 = format!(
        "-- The user's notes.\r\n{}\r\n",
        EDITLOG_1.replace("    ", "\t").replace('\n', "\r\n")
    );
    let step_2 = EDITLOG_2.replace(" ON ", "\n    ON /* the body */ ");
    let step_3 = EDITLOG_3.replace(" VALUES ", "\r\n  VALUES   ");
    assert!(step_2 != EDITLOG_2 && step_3 != EDITLOG_3);

    clear();
    let db = Database::new(file);
    let migrated = db
        .migrate("editlog", steps(&[&step_1, &step_2, &step_3]))
        .wait();
    let read = db.read("editlog", |_| Ok(())).wait();
    db.flush();
    drop(db);

    if migrated.is_err() || read.is_err() {
        failures.push(format!(
            "reformatted step: steps that differ only in spaces, line endings, and comments \
             must work, got migrate {migrated:?}, read {read:?}"
        ));
    }
    let problems: Vec<_> = diagnostics()
        .into_iter()
        .filter(|(level, _)| *level <= log::Level::Warn)
        .collect();
    if !problems.is_empty() {
        failures.push(format!(
            "reformatted step: no ERROR or WARN may be logged: {problems:#?}"
        ));
    }
    let traced: Vec<_> = trace()
        .into_iter()
        .filter(|(level, _)| *level <= tracing::Level::WARN)
        .collect();
    if !traced.is_empty() {
        failures.push(format!(
            "reformatted step: no ERROR or WARN may be in the trace: {traced:#?}"
        ));
    }
    let leaked = leaks(EDITLOG_SECRETS);
    if !leaked.is_empty() {
        failures.push(format!(
            "reformatted step: no log may hold the SQL: {leaked:#?}"
        ));
    }
}

// ---------------------------------------------------------------------------------------------
// A step that leaves an orphan row
// ---------------------------------------------------------------------------------------------

const ORPHLOG_1: &str = r#"CREATE TABLE "orphlog.parent_6e8b" (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
CREATE TABLE "orphlog.child_7d1c" (
    id INTEGER PRIMARY KEY,
    parent_id INTEGER REFERENCES "orphlog.parent_6e8b"(id) ON DELETE CASCADE,
    label TEXT NOT NULL
)"#;
/// Rebuilds the parent table but copies only one of its two rows.
const ORPHLOG_2: &str = r#"CREATE TABLE "orphlog.parent_new" (id INTEGER PRIMARY KEY, name TEXT NOT NULL, note TEXT);
INSERT INTO "orphlog.parent_new" (id, name) SELECT id, name FROM "orphlog.parent_6e8b" WHERE id <> 77;
DROP TABLE "orphlog.parent_6e8b";
ALTER TABLE "orphlog.parent_new" RENAME TO "orphlog.parent_6e8b""#;

fn orphan_row(dir: &tempfile::TempDir, failures: &mut Failures) {
    let file = dir.path().join("orphan.sqlite");
    {
        let db = Database::new(file.clone());
        db.migrate("orphlog", &[ORPHLOG_1]).wait().unwrap();
        db.write("orphlog", |db| {
            db.execute_batch(
                r#"INSERT INTO "orphlog.parent_6e8b" (id, name) VALUES (55, 'secret-name-1a9f'), (77, 'secret-name-8c0d');
INSERT INTO "orphlog.child_7d1c" (id, parent_id, label) VALUES (101, 55, 'secret-label-0b6e'), (103, 77, 'secret-label-9e4a')"#,
            )
        })
        .wait()
        .unwrap();
        db.flush();
    }

    clear();
    let db = Database::new(file);
    let migrated = db.migrate("orphlog", &[ORPHLOG_1, ORPHLOG_2]).wait();
    let read = db.read("orphlog", |_| Ok(())).wait();
    let write = db.write("orphlog", |_| Ok(())).wait();
    db.flush();
    drop(db);

    for (request, result) in [("migrate", migrated), ("read", read), ("write", write)] {
        if !matches!(result, Err(DataError::Migration)) {
            failures.push(format!(
                "orphan row: {request} must return Migration, got {result:?}"
            ));
        }
    }
    let errors = errors();
    if errors.len() != 1 {
        failures.push(format!(
            "orphan row: ERROR must be logged once for three refused requests: {errors:#?}"
        ));
    } else if !errors[0].contains("orphlog") || !errors[0].contains('2') {
        failures.push(format!(
            "orphan row: the ERROR must name the extension (orphlog) and the step (2): {:?}",
            errors[0]
        ));
    }
    // Neither the ERROR nor any other line of the two logs.
    let leaked = leaks(&[
        "parent_6e8b",
        "child_7d1c",
        "parent_new",
        "secret-name",
        "secret-label",
        "CREATE TABLE",
        "INSERT INTO",
        "DROP TABLE",
        "ALTER TABLE",
        "REFERENCES",
    ]);
    if !leaked.is_empty() {
        failures.push(format!(
            "orphan row: no log may hold a table name, a row's value, or the step's SQL: \
             {leaked:#?}"
        ));
    }
}

// ---------------------------------------------------------------------------------------------
// A file that cannot be opened
// ---------------------------------------------------------------------------------------------

const A_STEPS: MigrationSteps =
    &[r#"CREATE TABLE "a.t" (id INTEGER PRIMARY KEY, text TEXT NOT NULL)"#];

fn insert(db: &Database) -> Result<usize, DataError> {
    db.write("a", |db| {
        db.execute(r#"INSERT INTO "a.t" (text) VALUES ('x')"#, [])
    })
    .wait()
}

fn count(db: &Database) -> Result<i64, DataError> {
    db.read("a", |db| {
        db.query_row(r#"SELECT COUNT(*) FROM "a.t""#, [], |row| row.get(0))
    })
    .wait()
}

fn not_a_database(dir: &tempfile::TempDir, failures: &mut Failures) {
    let file = dir.path().join("random.sqlite");
    fs::write(&file, b"random-non-sqlite-bytes-0123456789abcdef").unwrap();

    clear();
    let db = Database::new(file);
    let mut refused = 0;
    for round in 0..2 {
        if round > 0 {
            thread::sleep(REOPEN_PAUSE);
        }
        let migrated = db.migrate("a", A_STEPS).wait();
        let read = count(&db);
        let write = insert(&db);
        refused += 3;
        if !matches!(
            (&migrated, &read, &write),
            (
                Err(DataError::Unavailable),
                Err(DataError::Unavailable),
                Err(DataError::Unavailable)
            )
        ) {
            failures.push(format!(
                "not a database, round {round}: every request must return Unavailable, got \
                 migrate {migrated:?}, read {read:?}, write {write:?}"
            ));
        }
    }
    db.flush();
    drop(db);

    let errors = errors();
    if errors.len() != 1 {
        failures.push(format!(
            "not a database: ERROR must be logged once for the run, also after the pause \
             between two attempts to open: {errors:#?}"
        ));
    }
    let notices = trace_notices();
    if notices < refused {
        failures.push(format!(
            "not a database: the trace must show each of the {refused} refused requests, but \
             holds {notices} lines at INFO or above: {:#?}",
            trace()
        ));
    }
}

const B_STEPS: MigrationSteps =
    &[r#"CREATE TABLE "b.t" (id INTEGER PRIMARY KEY, text TEXT NOT NULL)"#];

fn count_b(db: &Database) -> Result<i64, DataError> {
    db.read("b", |db| {
        db.query_row(r#"SELECT COUNT(*) FROM "b.t""#, [], |row| row.get(0))
    })
    .wait()
}

/// The file is replaced by bytes that are no database while the writer and the read pool
/// have it open: one `ERROR` for each connection that finds it, and none after that.
fn corrupted_under_open_connections(dir: &tempfile::TempDir, failures: &mut Failures) {
    const READS: usize = 8;
    const CONNECTIONS: usize = 5;
    let file = dir.path().join("corrupted-later.sqlite");
    let db = Database::new(file.clone());
    db.migrate("a", A_STEPS).wait().unwrap();
    db.migrate("b", B_STEPS).wait().unwrap();
    insert(&db).unwrap();
    for _ in 0..READS {
        count(&db).unwrap();
        count_b(&db).unwrap();
    }
    db.flush();
    {
        let raw = yard_data::rusqlite::Connection::open(&file).unwrap();
        let busy: i64 = raw
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
            .unwrap();
        assert_eq!(busy, 0, "the checkpoint must move the whole WAL");
    }
    let length = fs::metadata(&file).unwrap().len() as usize;
    let bytes: Vec<u8> = (0..length)
        .map(|index| 0xF0 | (index as u8 & 0x0F))
        .collect();
    let mut open = fs::OpenOptions::new().write(true).open(&file).unwrap();
    open.write_all(&bytes).unwrap();
    open.sync_all().unwrap();
    drop(open);

    clear();
    let mut refused = 0;
    for round in 0..2 {
        if round > 0 {
            thread::sleep(REOPEN_PAUSE);
        }
        // `b` makes no write here, so its reads go straight to the read pool.
        let mut answers: Vec<String> = (0..READS).map(|_| format!("{:?}", count_b(&db))).collect();
        answers.push(format!("{:?}", insert(&db)));
        answers.push(format!("{:?}", count(&db)));
        refused += answers.len();
        if answers.iter().any(|answer| answer != "Err(Unavailable)") {
            failures.push(format!(
                "corrupted under open connections, round {round}: {READS} reads on the read \
                 pool, a write, and a read after it must all return Unavailable, got \
                 {answers:?}"
            ));
        }
    }
    db.flush();
    drop(db);

    // The contract's table says ERROR once; the writer and each connection of the read pool
    // find the bad file on their own, so at most one ERROR for each of them.
    let errors = errors();
    if errors.is_empty() || errors.len() > CONNECTIONS {
        failures.push(format!(
            "corrupted under open connections: the bad file is an ERROR, logged at most once \
             by each connection that finds it, so the writer and the read pool of 4 log 1 to \
             {CONNECTIONS} for {refused} refused requests: {errors:#?}"
        ));
    }
    let notices = trace_notices();
    if notices < refused {
        failures.push(format!(
            "corrupted under open connections: the trace must show each of the {refused} \
             refused requests, but holds {notices} lines at INFO or above"
        ));
    }
    if fs::read(&file).unwrap() != bytes {
        failures.push(
            "corrupted under open connections: the file must stay byte for byte as it was"
                .to_owned(),
        );
    }
}

// ---------------------------------------------------------------------------------------------
// No path in either log
// ---------------------------------------------------------------------------------------------

/// Runs a migration, a read, and a write on `file`, and returns what the two logs must not
/// hold: the folders of the file's path. With `fails`, the one `ERROR` must name the file by
/// its own name.
fn check_no_path(name: &str, file: &Path, private: &[&str], fails: bool, failures: &mut Failures) {
    clear();
    let db = Database::new(file.to_owned());
    let migrated = db.migrate("a", A_STEPS).wait();
    let read = count(&db);
    let write = insert(&db);
    db.flush();
    drop(db);

    if fails != migrated.is_err() || fails != read.is_err() || fails != write.is_err() {
        failures.push(format!(
            "no path, {name}: the test's premise does not hold, got migrate {migrated:?}, \
             read {read:?}, write {write:?}"
        ));
    }
    let leaked = leaks(private);
    if !leaked.is_empty() {
        failures.push(format!(
            "no path, {name}: no line of either log may hold a folder of the file's path \
             ({private:?}): {leaked:#?}"
        ));
    }
    if fails {
        let errors = errors();
        let own_name = file.file_name().unwrap().to_str().unwrap();
        if errors.len() != 1 || !errors[0].contains(own_name) {
            failures.push(format!(
                "no path, {name}: the one ERROR must name the file by its own name \
                 ({own_name}): {errors:#?}"
            ));
        }
    }
}

fn no_path_in_either_log(dir: &tempfile::TempDir, failures: &mut Failures) {
    let random = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let sentinel = format!("private-parent-{random:08x}");
    // The temporary folder is a folder of the path as well.
    let temporary = dir.path().file_name().unwrap().to_str().unwrap();
    let private = [sentinel.as_str(), temporary];

    // The folder cannot be made: a regular file has its name.
    let taken = dir.path().join(format!("{sentinel}-taken"));
    fs::write(&taken, b"a file, where the folder would be").unwrap();
    check_no_path(
        "a folder that cannot be made",
        &taken.join("data.sqlite"),
        &private,
        true,
        failures,
    );

    // A file that is not a database, under another name than the application's.
    let folder = dir.path().join(format!("{sentinel}-random"));
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("other-name.sqlite"), b"random-non-sqlite-bytes").unwrap();
    check_no_path(
        "a file that is not a database",
        &folder.join("other-name.sqlite"),
        &private,
        true,
        failures,
    );

    // A file that opens: the `data-open` group names it too.
    let folder = dir.path().join(format!("{sentinel}-opens"));
    check_no_path(
        "a file that opens",
        &folder.join("data.sqlite"),
        &private,
        false,
        failures,
    );

    // A file that cannot be opened for the moment. No connection of this process has had it
    // open: SQLite would use such a connection's file descriptor again, whatever the file's
    // permissions are now.
    #[cfg(unix)]
    {
        let folder = dir.path().join(format!("{sentinel}-unreadable"));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("data.sqlite"), b"").unwrap();
        unreadable::no_path(&folder.join("data.sqlite"), &private, failures);
    }
}

#[cfg(unix)]
mod unreadable {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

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
            if fs::File::open(path).is_ok() {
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

    /// A file where `a` ran `A_STEPS`. No `Database` is open on it.
    fn migrated_file(dir: &tempfile::TempDir, name: &str) -> PathBuf {
        let file = dir.path().join(name);
        let db = Database::new(file.clone());
        db.migrate("a", A_STEPS).wait().unwrap();
        db.flush();
        file
    }

    /// The writer's connection fails to open: one `ERROR`, however many requests are refused
    /// and however many times the file is tried again.
    pub fn writer(dir: &tempfile::TempDir, failures: &mut Failures) {
        let file = migrated_file(dir, "unreadable-writer.sqlite");
        let Some(unreadable) = Unreadable::new(&file) else {
            return;
        };

        clear();
        let db = Database::new(file);
        let mut refused = 0;
        for round in 0..2 {
            if round > 0 {
                // The file is tried again after this pause, and fails again.
                thread::sleep(REOPEN_PAUSE);
            }
            for _ in 0..3 {
                let write = insert(&db);
                refused += 1;
                if !matches!(write, Err(DataError::Unavailable)) {
                    failures.push(format!(
                        "unreadable file, writer: a write must return Unavailable, got \
                         {write:?}"
                    ));
                }
            }
        }
        db.flush();
        let errors = errors();
        if errors.len() != 1 {
            failures.push(format!(
                "unreadable file, writer: the first failure of the connection logs one ERROR, \
                 and the {refused} refused requests add none: {errors:#?}"
            ));
        }
        let notices = trace_notices();
        if notices < refused {
            failures.push(format!(
                "unreadable file, writer: the trace must show each of the {refused} refused \
                 requests, but holds {notices} lines at INFO or above: {:#?}",
                trace()
            ));
        }

        drop(unreadable);
        thread::sleep(REOPEN_PAUSE);
        let write = insert(&db);
        let read = count(&db);
        db.flush();
        drop(db);
        if !matches!((&write, &read), (Ok(1), Ok(1))) {
            failures.push(format!(
                "unreadable file, writer: once the file can be opened, a later write and read \
                 must work, got write {write:?}, read {read:?}"
            ));
        }
        let after = super::errors();
        if after.len() != 1 {
            failures.push(format!(
                "unreadable file, writer: opening the file again must add no ERROR: \
                 {after:#?}"
            ));
        }
    }

    /// A file that cannot be opened for the moment, in a folder with a private name.
    pub fn no_path(file: &Path, private: &[&str], failures: &mut Failures) {
        let Some(_unreadable) = Unreadable::new(file) else {
            return;
        };
        check_no_path("an unreadable file", file, private, true, failures);
    }

    /// The read pool's connections fail to open while the writer is open: one `ERROR` for
    /// each connection of the pool that failed, and the pool has four.
    pub fn read_pool(dir: &tempfile::TempDir, failures: &mut Failures) {
        const READS: usize = 8;
        const POOL: usize = 4;
        let file = migrated_file(dir, "unreadable-readers.sqlite");
        let db = Database::new(file.clone());
        db.migrate("a", A_STEPS).wait().unwrap();
        insert(&db).unwrap();
        db.flush();
        let Some(unreadable) = Unreadable::new(&file) else {
            return;
        };

        clear();
        for _ in 0..READS {
            let read = count(&db);
            if !matches!(read, Err(DataError::Unavailable)) {
                failures.push(format!(
                    "unreadable file, read pool: a read must return Unavailable, got {read:?}"
                ));
            }
        }
        db.flush();
        let errors = errors();
        if errors.is_empty() || errors.len() > POOL {
            failures.push(format!(
                "unreadable file, read pool: the first failure of each connection logs one \
                 ERROR, so {READS} refused reads on a pool of {POOL} log 1 to {POOL}: \
                 {errors:#?}"
            ));
        }
        let notices = trace_notices();
        if notices < READS {
            failures.push(format!(
                "unreadable file, read pool: the trace must show each of the {READS} refused \
                 reads, but holds {notices} lines at INFO or above: {:#?}",
                trace()
            ));
        }
        let before = errors.len();

        drop(unreadable);
        thread::sleep(REOPEN_PAUSE);
        let reads: Vec<_> = (0..READS).map(|_| count(&db)).collect();
        db.flush();
        drop(db);
        if !reads.iter().all(|read| matches!(read, Ok(1))) {
            failures.push(format!(
                "unreadable file, read pool: once the file can be opened, later reads must \
                 work, got {reads:?}"
            ));
        }
        let after = super::errors().len();
        if after != before {
            failures.push(format!(
                "unreadable file, read pool: opening the file again must add no ERROR, but \
                 {before} became {after}"
            ));
        }
    }
}

#[test]
fn migration_and_reopening_fixes_log_what_the_contract_says() {
    log::set_logger(&Diagnostics).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    tracing::subscriber::set_global_default(Trace).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let mut failures = Failures::new();

    edited_step(&dir, &mut failures);
    reformatted_step(&dir, &mut failures);
    orphan_row(&dir, &mut failures);
    not_a_database(&dir, &mut failures);
    corrupted_under_open_connections(&dir, &mut failures);
    no_path_in_either_log(&dir, &mut failures);
    // Making a file unreadable for the moment needs Unix permissions; Windows has no
    // equivalent in std, so these two cases run on Unix only.
    #[cfg(unix)]
    {
        unreadable::writer(&dir, &mut failures);
        unreadable::read_pool(&dir, &mut failures);
    }

    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
