use futures::channel::oneshot;
use rusqlite::config::DbConfig;
use rusqlite::fallible_iterator::FallibleIterator;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::{Connection, ErrorCode, Params, Row, Statement, TransactionBehavior};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex, Once};
use std::task::{Context, Poll};
use std::thread;
use std::time::{Duration, Instant};

pub use rusqlite;

const BUSY_TIMEOUT: Duration = Duration::from_secs(1);

type Request = Box<dyn FnOnce(&mut DatabaseThread) + Send>;
type Readiness = Arc<Mutex<HashMap<String, ExtensionOrder>>>;
type SchemaCache = Arc<Mutex<Option<SchemaSnapshot>>>;
type MigrationSteps = &'static [&'static str];

/// SQL access for one extension's request.
pub struct Db<'a> {
    connection: &'a Connection,
    extension: &'a str,
    access: &'a Mutex<Access>,
    schema: RefCell<Vec<SchemaObject>>,
}

impl Db<'_> {
    pub fn execute<P: Params>(&self, sql: &str, params: P) -> rusqlite::Result<usize> {
        let changed = self.prepare(sql)?.execute(params)?;
        self.validate_schema()?;
        Ok(changed)
    }

    pub fn execute_batch(&self, sql: &str) -> rusqlite::Result<()> {
        let mut batch = rusqlite::Batch::new(self.connection, sql);
        loop {
            self.start_preparation();
            let Some(mut statement) = self.check_preparation(batch.next())? else {
                return Ok(());
            };
            statement.raw_query().next()?;
            self.validate_schema()?;
        }
    }

    pub fn prepare(&self, sql: &str) -> rusqlite::Result<Statement<'_>> {
        self.start_preparation();
        self.check_preparation(self.connection.prepare(sql))
    }

    pub fn query_row<T, P: Params, F>(&self, sql: &str, params: P, f: F) -> rusqlite::Result<T>
    where
        F: FnOnce(&Row<'_>) -> rusqlite::Result<T>,
    {
        let value = self.prepare(sql)?.query_row(params, f)?;
        self.validate_schema()?;
        Ok(value)
    }

    pub fn last_insert_rowid(&self) -> i64 {
        self.connection.last_insert_rowid()
    }

    fn start_preparation(&self) {
        let mut access = self.access.lock().unwrap();
        access.system_ddl = false;
        access.statistics_delete = false;
        access.function_refused = false;
    }

    fn check_preparation<T>(&self, result: rusqlite::Result<T>) -> rusqlite::Result<T> {
        let access = self.access.lock().unwrap();
        let direct_statistics_delete = access.statistics_delete && !access.system_ddl;
        let function_refused = access.function_refused;
        drop(access);
        match result {
            Ok(_) if direct_statistics_delete => Err(refuse(self.extension, "database")),
            // SQLite reports a function denial as SQLITE_ERROR during preparation.
            Err(_) if function_refused => Err(authorization_error()),
            // Defensive mode can reject a shadow-table write before the authorizer runs.
            Err(error) => match denied_write_owner(self.extension, &error) {
                Some(owner) => Err(refuse(self.extension, owner)),
                None => Err(error),
            },
            result => result,
        }
    }

    fn validate_schema(&self) -> rusqlite::Result<()> {
        let mut access = self.access.lock().unwrap();
        if access.schema_refused {
            return Err(authorization_error());
        }
        if !access.schema_may_change {
            return Ok(());
        }
        let active = access.active;
        access.active = false;
        drop(access);

        let result = self.check_schema();

        let mut access = self.access.lock().unwrap();
        access.active = active;
        access.schema_refused = result.is_err();
        result
    }

    fn check_schema(&self) -> rusqlite::Result<()> {
        let before = self.schema.borrow();
        let after = schema_objects(self.connection)?;
        if let Some(owner) = schema_violation(self.connection, self.extension, &before, &after)? {
            return Err(refuse(self.extension, &owner));
        }
        for object in after.iter().filter(|object| !before.contains(object)) {
            match object.kind.as_str() {
                "view" => {
                    let view = qualified_name(&object.database, &object.name);
                    self.prepare_schema_probe(&format!("SELECT * FROM {view}"))?;
                }
                "trigger" => self.check_trigger(object, &after)?,
                _ => {}
            }
        }
        drop(before);
        self.schema.replace(after);
        Ok(())
    }

    fn prepare_schema_probe(&self, sql: &str) -> rusqlite::Result<()> {
        self.access.lock().unwrap().active = true;
        let result = self.prepare(sql).map(drop);
        self.access.lock().unwrap().active = false;
        result
    }

    fn check_trigger(
        &self,
        trigger: &SchemaObject,
        schema: &[SchemaObject],
    ) -> rusqlite::Result<()> {
        self.access.lock().unwrap().trigger_probe = Some((trigger.name.clone(), false));
        let result = self.prepare_trigger_probes(trigger, schema);
        let (_, seen) = self.access.lock().unwrap().trigger_probe.take().unwrap();
        result?;
        if !seen {
            return Err(refuse(self.extension, "database"));
        }
        Ok(())
    }

    fn prepare_trigger_probes(
        &self,
        trigger: &SchemaObject,
        schema: &[SchemaObject],
    ) -> rusqlite::Result<()> {
        // SQLite resolves trigger bodies when it prepares DML for the target.
        // TEMP triggers can be attached to a table or view in either schema.
        for target in schema.iter().filter(|object| {
            object.name.eq_ignore_ascii_case(&trigger.table)
                && matches!(object.kind.as_str(), "table" | "view")
                && (trigger.database == "temp" || object.database == trigger.database)
        }) {
            let name = qualified_name(&target.database, &target.name);
            let assignments = trigger_update_assignments(self.connection, target)?;
            for sql in [
                format!("EXPLAIN INSERT INTO {name} DEFAULT VALUES"),
                format!("EXPLAIN UPDATE {name} SET {assignments}"),
                format!("EXPLAIN DELETE FROM {name}"),
            ] {
                if let Err(error) = self.prepare_schema_probe(&sql)
                    && !is_view_without_trigger(target, &error)
                {
                    return Err(error);
                }
            }
        }
        Ok(())
    }
}

/// A handle to the application's database thread. Clone, Send, Sync.
#[derive(Clone)]
pub struct Database {
    requests: Sender<Request>,
    reads: Sender<Request>,
    readiness: Readiness,
    outstanding: Arc<(Mutex<usize>, Condvar)>,
}

#[derive(Default)]
struct ExtensionOrder {
    /// Writes and migrations, including those already sent to the writer.
    pending: usize,
    ready: bool,
    /// Admitted reads, including those still waiting for a reader thread.
    readers: usize,
    waiting: VecDeque<Waiting>,
}

enum Waiting {
    Read(Request),
    Write(Request),
}

impl ExtensionOrder {
    /// Send under the readiness lock so later requests cannot overtake these.
    /// Drop unsent requests after unlocking, since a read's drop takes the lock.
    fn admit(&mut self, writer: &Sender<Request>) -> Vec<Request> {
        let mut failed = Vec::new();
        while let Some(next) = self
            .waiting
            .pop_front_if(|next| self.readers == 0 || matches!(next, Waiting::Read(_)))
        {
            let request = match next {
                Waiting::Read(request) => {
                    self.readers += 1;
                    request
                }
                Waiting::Write(request) => request,
            };
            if let Err(error) = writer.send(request) {
                failed.push(error.0);
            }
        }
        failed
    }
}

/// Keep a request visible to `flush` until it finishes or is dropped.
struct Outstanding(Arc<(Mutex<usize>, Condvar)>);

impl Outstanding {
    fn new(outstanding: &Arc<(Mutex<usize>, Condvar)>) -> Self {
        *outstanding.0.lock().unwrap() += 1;
        Self(outstanding.clone())
    }
}

impl Drop for Outstanding {
    fn drop(&mut self) {
        let (count, done) = &*self.0;
        let mut count = count.lock().unwrap();
        *count -= 1;
        if *count == 0 {
            done.notify_all();
        }
    }
}

struct ReadCompletion {
    extension: String,
    readiness: Readiness,
    requests: Sender<Request>,
    _outstanding: Outstanding,
}

impl Drop for ReadCompletion {
    fn drop(&mut self) {
        let mut state = self.readiness.lock().unwrap();
        let order = state.get_mut(&self.extension).unwrap();
        order.readers -= 1;
        let failed = order.admit(&self.requests);
        drop(state);
        drop(failed);
    }
}

impl Database {
    /// Starts the database thread. The file is opened at the first request.
    pub fn new(file: PathBuf) -> Self {
        Self::with_open_failure(file, || {})
    }

    /// Like [`Self::new`], but reports once from a database thread if the writer
    /// cannot open the file (except when busy) or any connection detects corruption.
    pub fn with_open_failure(file: PathBuf, report: impl Fn() + Send + Sync + 'static) -> Self {
        install_panic_hook();
        let once = Once::new();
        let report_open_failure = Arc::new(move || once.call_once(&report));
        let (requests, queue) = mpsc::channel::<Request>();
        let readiness = Arc::new(Mutex::new(HashMap::new()));
        let outstanding = Arc::new((Mutex::new(0), Condvar::new()));
        let schema_cache = Arc::new(Mutex::new(None));
        let (reads, read_queue) = mpsc::channel::<Request>();
        let read_queue = Arc::new(Mutex::new(read_queue));
        for index in 0..4 {
            let queue = read_queue.clone();
            let file = file.clone();
            let schema_cache = schema_cache.clone();
            let report_open_failure = report_open_failure.clone();
            if let Err(error) = thread::Builder::new()
                .name(format!("yard-data-read-{index}"))
                .spawn(move || {
                    let mut database = DatabaseThread {
                        file,
                        connection: None,
                        next_open: None,
                        open_logged: false,
                        report_open_failure,
                        schema_cache,
                        pending_migrations: HashMap::new(),
                        refusals: HashMap::new(),
                        read_only: true,
                    };
                    loop {
                        let request = queue.lock().unwrap().recv();
                        let Ok(request) = request else { break };
                        request(&mut database);
                    }
                })
            {
                log::error!("could not start database reader: {error}");
                tracing::error!("could not start database reader: {error}");
            }
        }
        if let Err(error) = thread::Builder::new()
            .name("yard-data".into())
            .spawn(move || {
                let mut database = DatabaseThread {
                    file,
                    connection: None,
                    next_open: None,
                    open_logged: false,
                    report_open_failure,
                    schema_cache,
                    pending_migrations: HashMap::new(),
                    refusals: HashMap::new(),
                    read_only: false,
                };
                for request in queue {
                    request(&mut database);
                }
            })
        {
            log::error!("could not start the database thread: {error}");
            tracing::error!("could not start the database thread: {error}");
        }
        Self {
            requests,
            reads,
            readiness,
            outstanding,
        }
    }

    /// Runs the extension's steps not yet recorded, in order.
    pub fn migrate(&self, extension: &str, steps: MigrationSteps) -> Reply<()> {
        self.request(extension, "migrate", Some(steps), |_, _, _| Ok(()))
    }

    pub fn read<T: Send + 'static>(
        &self,
        extension: &str,
        f: impl FnOnce(&Db) -> rusqlite::Result<T> + Send + 'static,
    ) -> Reply<T> {
        let queued = Instant::now();
        let extension = extension.to_owned();
        let (answer, receiver) = oneshot::channel();
        let answer = Arc::new(Mutex::new(Some(answer)));
        let reply_answer = answer.clone();
        let name = extension.clone();
        let completion = ReadCompletion {
            extension: name.clone(),
            readiness: self.readiness.clone(),
            requests: self.requests.clone(),
            _outstanding: Outstanding::new(&self.outstanding),
        };
        let job: Request = Box::new(move |database| {
            let _completion = completion;
            let started = Instant::now();
            let _span = tracing::trace_span!(
                "data-request",
                extension,
                kind = "read",
                wait_us = started.duration_since(queued).as_micros() as u64
            )
            .entered();
            let result = database.run(&extension, None, |connection, extension, cache| {
                with_authorizer(connection, extension, |connection, access| {
                    connection
                        .pragma_update(None, "query_only", true)
                        .map_err(sql_error)?;
                    let result = (|| {
                        let transaction = connection.transaction().map_err(sql_error)?;
                        let value = run_extension(&transaction, extension, access, cache, f)?;
                        transaction.commit().map_err(sql_error)?;
                        Ok(value)
                    })();
                    connection
                        .pragma_update(None, "query_only", false)
                        .map_err(sql_error)?;
                    result
                })
            });
            tracing::trace!(
                run_us = started.elapsed().as_micros() as u64,
                "request finished"
            );
            // Fails only when the caller dropped the Reply future.
            reply_answer
                .lock()
                .unwrap()
                .take()
                .unwrap()
                .send(result)
                .ok();
        });
        let mut state = self.readiness.lock().unwrap();
        let order = state.entry(name.clone()).or_default();
        if order.ready && order.pending == 0 && order.waiting.is_empty() {
            order.readers += 1;
            drop(state);
            // Reader startup reports failure; dropping the job returns Unavailable.
            self.reads.send(job).ok();
        } else {
            let reads = self.reads.clone();
            let readiness = self.readiness.clone();
            let prepare: Request = Box::new(move |database| {
                // Retry pending migrations on the writer before admitting a reader.
                match database.run(&name, None, |_, _, _| Ok(())) {
                    Ok(()) => {
                        let mut state = readiness.lock().unwrap();
                        let order = state.get_mut(&name).unwrap();
                        order.ready = order.pending == 0 && !database.has_temp_schema();
                        drop(state);
                        // TEMP objects belong to the writer's SQLite session. Preserve
                        // that session for reads, enforcing query_only for the closure.
                        if database.has_temp_schema() {
                            job(database);
                        } else {
                            // Reader startup reports failure; dropping the job returns Unavailable.
                            reads.send(job).ok();
                        }
                    }
                    Err(error) => {
                        // Fails only when the caller dropped the Reply future.
                        answer.lock().unwrap().take().unwrap().send(Err(error)).ok();
                        drop(job);
                    }
                }
            });
            order.waiting.push_back(Waiting::Read(prepare));
            let failed = order.admit(&self.requests);
            drop(state);
            drop(failed);
        }
        Reply { receiver }
    }

    /// Runs the closure in a transaction, committing on success and rolling back on error or panic.
    pub fn write<T: Send + 'static>(
        &self,
        extension: &str,
        f: impl FnOnce(&Db) -> rusqlite::Result<T> + Send + 'static,
    ) -> Reply<T> {
        self.sql_request(extension, "write", TransactionBehavior::Immediate, f)
    }

    fn sql_request<T: Send + 'static>(
        &self,
        extension: &str,
        kind: &'static str,
        behavior: TransactionBehavior,
        f: impl FnOnce(&Db) -> rusqlite::Result<T> + Send + 'static,
    ) -> Reply<T> {
        self.request(
            extension,
            kind,
            None,
            move |connection, extension, cache| {
                with_authorizer(connection, extension, |connection, access| {
                    let transaction = connection
                        .transaction_with_behavior(behavior)
                        .map_err(sql_error)?;
                    let value = run_extension(&transaction, extension, access, cache, f)?;
                    transaction.commit().map_err(sql_error)?;
                    Ok(value)
                })
            },
        )
    }

    /// Blocks until every request sent before it has run.
    pub fn flush(&self) {
        let (count, done) = &*self.outstanding;
        let mut count = count.lock().unwrap();
        while *count != 0 {
            count = done.wait(count).unwrap();
        }
    }

    /// Returns whether all requests have run. Their results belong to their replies.
    pub fn is_idle(&self) -> bool {
        *self.outstanding.0.lock().unwrap() == 0
    }

    /// Waits up to `timeout` for the outstanding requests, including failed ones.
    /// A timeout leaves them running and never resubmits a request.
    pub fn flush_timeout(&self, timeout: Duration) -> bool {
        let started = Instant::now();
        let (count, done) = &*self.outstanding;
        let mut count = count.lock().unwrap();
        while *count != 0 {
            let remaining = timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return false;
            }
            (count, _) = done.wait_timeout(count, remaining).unwrap();
        }
        true
    }

    fn request<T: Send + 'static>(
        &self,
        extension: &str,
        kind: &'static str,
        steps: Option<MigrationSteps>,
        run: impl FnOnce(&mut Connection, &str, &mut SchemaCache) -> Result<T, DataError>
        + Send
        + 'static,
    ) -> Reply<T> {
        let queued = Instant::now();
        let extension = extension.to_owned();
        let readiness = self.readiness.clone();
        let outstanding = Outstanding::new(&self.outstanding);
        let (answer, receiver) = oneshot::channel();
        let mut state = self.readiness.lock().unwrap();
        let order = state.entry(extension.clone()).or_default();
        order.pending += 1;
        let job: Request = Box::new(move |database| {
            let _outstanding = outstanding;
            let started = Instant::now();
            let _span = tracing::trace_span!(
                "data-request",
                extension,
                kind,
                wait_us = started.duration_since(queued).as_micros() as u64
            )
            .entered();
            let result = database.run(&extension, steps, run);
            tracing::trace!(
                run_us = started.elapsed().as_micros() as u64,
                "request finished"
            );
            let mut state = readiness.lock().unwrap();
            let order = state.get_mut(&extension).unwrap();
            order.pending -= 1;
            order.ready = result.is_ok() && !database.has_temp_schema();
            drop(state);
            drop(_span);
            // Fails only when the caller dropped the Reply future.
            answer.send(result).ok();
        });
        order.waiting.push_back(Waiting::Write(job));
        let failed = order.admit(&self.requests);
        drop(state);
        drop(failed);
        Reply { receiver }
    }
}

/// The answer to one request.
pub struct Reply<T> {
    receiver: oneshot::Receiver<Result<T, DataError>>,
}

impl<T> Reply<T> {
    /// Blocks the calling thread until the answer comes.
    pub fn wait(self) -> Result<T, DataError> {
        #[allow(
            clippy::disallowed_methods,
            reason = "UI callers must await replies instead"
        )]
        futures::executor::block_on(self)
    }
}

impl<T> Future for Reply<T> {
    type Output = Result<T, DataError>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.receiver)
            .poll(cx)
            .map(|answer| answer.unwrap_or(Err(DataError::Unavailable)))
    }
}

#[derive(Debug)]
pub enum DataError {
    /// The file cannot be opened or is not an SQLite database, or no file was set.
    Unavailable,
    /// The file records more steps for this extension than it declares.
    Newer { declared: usize, recorded: usize },
    /// A recorded step differs from the declared one, or a step failed.
    Migration,
    /// Another process held the lock beyond the busy timeout.
    Busy,
    /// The closure panicked; its transaction was rolled back.
    Panicked,
    /// Any other SQLite error, including the authorizer's refusal.
    Sql(rusqlite::Error),
}

impl fmt::Display for DataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => f.write_str("the database is unavailable"),
            Self::Newer { declared, recorded } => {
                write!(
                    f,
                    "the database has {recorded} migration steps, but only {declared} are declared"
                )
            }
            Self::Migration => f.write_str("a database migration failed"),
            Self::Busy => f.write_str("the database is busy"),
            Self::Panicked => f.write_str("the database request panicked"),
            Self::Sql(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for DataError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sql(error) => Some(error),
            _ => None,
        }
    }
}

struct DatabaseThread {
    file: PathBuf,
    read_only: bool,
    connection: Option<Result<Connection, ()>>,
    next_open: Option<Instant>,
    open_logged: bool,
    report_open_failure: Arc<dyn Fn() + Send + Sync>,
    schema_cache: SchemaCache,
    pending_migrations: HashMap<String, MigrationSteps>,
    refusals: HashMap<String, MigrationRefusal>,
}

#[derive(Clone, Copy)]
enum MigrationRefusal {
    Newer { declared: usize, recorded: usize },
    Invalid,
}

impl From<MigrationRefusal> for DataError {
    fn from(refusal: MigrationRefusal) -> Self {
        match refusal {
            MigrationRefusal::Newer { declared, recorded } => Self::Newer { declared, recorded },
            MigrationRefusal::Invalid => Self::Migration,
        }
    }
}

impl DatabaseThread {
    fn has_temp_schema(&self) -> bool {
        self.connection
            .as_ref()
            .and_then(|connection| connection.as_ref().ok())
            .is_some_and(|connection| {
                connection
                    .query_row("PRAGMA temp.schema_version", [], |row| row.get::<_, i64>(0))
                    .unwrap_or(0)
                    != 0
            })
    }

    fn fail_connection(&mut self, permanent: bool) {
        if !self.open_logged {
            log::error!("could not use database {}", database_file_name(&self.file));
            tracing::error!("could not use database");
            self.open_logged = true;
        }
        if !self.read_only || permanent {
            (self.report_open_failure)();
        }
        if permanent {
            self.connection = Some(Err(()));
            self.next_open = None;
        } else {
            self.connection = None;
            self.next_open = Some(Instant::now() + Duration::from_secs(1));
        }
    }

    fn run<T>(
        &mut self,
        extension: &str,
        steps: Option<MigrationSteps>,
        run: impl FnOnce(&mut Connection, &str, &mut SchemaCache) -> Result<T, DataError>,
    ) -> Result<T, DataError> {
        let result = self.run_connection(extension, steps, run);
        if result.as_ref().is_err_and(permanent_connection_error) {
            self.fail_connection(true);
            tracing::info!("request refused because the database is unavailable");
            return Err(DataError::Unavailable);
        }
        result
    }

    fn run_connection<T>(
        &mut self,
        extension: &str,
        steps: Option<MigrationSteps>,
        run: impl FnOnce(&mut Connection, &str, &mut SchemaCache) -> Result<T, DataError>,
    ) -> Result<T, DataError> {
        if matches!(self.connection, Some(Err(()))) {
            tracing::info!("request refused because the database is unavailable");
            return Err(DataError::Unavailable);
        }
        if let Some(&refusal) = self.refusals.get(extension) {
            tracing::info!(reason = %DataError::from(refusal), "extension's migration was refused");
            return Err(refusal.into());
        }

        if let Some(steps) = steps {
            self.pending_migrations.insert(extension.to_owned(), steps);
        }
        if self.connection.is_none() {
            if self.next_open.is_some_and(|next| Instant::now() < next) {
                tracing::info!("request refused because the database is unavailable");
                return Err(DataError::Unavailable);
            }
            match open(&self.file, self.read_only) {
                Ok(connection) => {
                    self.connection = Some(Ok(connection));
                    self.next_open = None;
                }
                Err(DataError::Busy) => return Err(DataError::Busy),
                Err(error) => {
                    self.fail_connection(permanent_connection_error(&error));
                }
            }
        }
        let Some(Ok(connection)) = &mut self.connection else {
            tracing::info!("request refused because the database is unavailable");
            return Err(DataError::Unavailable);
        };

        if let Some(&steps) = self.pending_migrations.get(extension) {
            let result = migrate(connection, extension, steps, &mut self.schema_cache);
            match &result {
                Ok(()) => {
                    self.pending_migrations.remove(extension);
                }
                Err(DataError::Newer { declared, recorded }) => {
                    self.refusals.insert(
                        extension.to_owned(),
                        MigrationRefusal::Newer {
                            declared: *declared,
                            recorded: *recorded,
                        },
                    );
                }
                Err(DataError::Migration) => {
                    self.refusals
                        .insert(extension.to_owned(), MigrationRefusal::Invalid);
                }
                Err(_) => {}
            }
            result?;
        }
        run(connection, extension, &mut self.schema_cache)
    }
}

fn database_file_name(file: &Path) -> String {
    file.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn permanent_connection_error(error: &DataError) -> bool {
    matches!(error, DataError::Sql(error) if matches!(error.sqlite_error_code(), Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)))
}

fn open(file: &Path, read_only: bool) -> Result<Connection, DataError> {
    let _span = (!read_only)
        .then(|| tracing::info_span!("data-open", file = %database_file_name(file)).entered());
    #[allow(clippy::disallowed_methods, reason = "yard-data writer thread")]
    if !read_only
        && let Some(parent) = file
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        && std::fs::create_dir_all(parent).is_err()
    {
        return Err(DataError::Unavailable);
    }
    let setup = || {
        let connection = if read_only {
            Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?
        } else {
            Connection::open(file)?
        };
        connection.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
        connection.busy_timeout(BUSY_TIMEOUT)?;
        connection.query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(()))?;
        if read_only {
            return Ok(connection);
        }
        let journal_mode: String =
            connection.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
        if journal_mode != "wal" {
            return Err(rusqlite::Error::InvalidQuery);
        }
        connection.execute_batch("PRAGMA foreign_keys = ON; PRAGMA synchronous = NORMAL")?;
        connection.execute_batch(
            r#"CREATE TABLE IF NOT EXISTS "yard.migrations" (
                extension TEXT NOT NULL,
                step INTEGER NOT NULL,
                sql TEXT NOT NULL,
                PRIMARY KEY (extension, step)
            )"#,
        )?;
        tracing::debug!(
            journal_mode,
            sqlite = rusqlite::version(),
            "opened database"
        );
        Ok(connection)
    };
    match setup() {
        Ok(connection) => Ok(connection),
        Err(error) if is_busy(&error) => Err(sql_error(error)),
        Err(error) => Err(DataError::Sql(error)),
    }
}

fn migrate(
    connection: &mut Connection,
    extension: &str,
    steps: &[&str],
    cache: &mut SchemaCache,
) -> Result<(), DataError> {
    with_authorizer(connection, extension, |connection, access| {
        let mut group = None;
        loop {
            // Hold the writer lock from the ledger check to recording each step so
            // two processes cannot both apply the same migration.
            let keys = ForeignKeysOff::new(connection).map_err(sql_error)?;
            let transaction = keys
                .connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(sql_error)?;
            let recorded = recorded_steps(&transaction, extension).map_err(sql_error)?;
            let from = recorded.len();
            let to = steps.len();
            if from > to {
                log::warn!("{extension} declares {to} migration steps, but {from} are recorded");
                tracing::warn!(
                    declared = to,
                    recorded = from,
                    "database migrations are newer"
                );
                return Err(DataError::Newer {
                    declared: to,
                    recorded: from,
                });
            }
            for (index, ((recorded_index, sql), declared)) in recorded.iter().zip(steps).enumerate()
            {
                let old = sql_tokens(sql);
                let new = sql_tokens(declared);
                let difference = old
                    .iter()
                    .zip(&new)
                    .position(|(a, b)| a != b)
                    .or_else(|| (old.len() != new.len()).then_some(old.len().min(new.len())));
                if *recorded_index != index as i64 || difference.is_some() {
                    let step = index + 1;
                    let token = difference.unwrap_or(0);
                    log::error!("{extension} migration step {step} differs at token {token}");
                    tracing::error!(
                        extension,
                        step,
                        token,
                        "migration differs from the recorded step"
                    );
                    return Err(DataError::Migration);
                }
            }
            let Some(sql) = steps.get(from) else {
                return Ok(());
            };

            group.get_or_insert_with(|| {
                tracing::info_span!("data-migrate", extension, from, to).entered()
            });
            let step = from + 1;
            tracing::debug!(step, "running migration step");
            let result = run_extension(&transaction, extension, access, cache, |db| db.execute_batch(sql))
                .and_then(|()| {
                    if has_foreign_key_violation(&transaction, extension).map_err(DataError::Sql)? {
                        log::error!("{extension} migration step {step} leaves an orphan");
                        tracing::error!(extension, step, "migration leaves an orphan");
                        return Err(DataError::Migration);
                    }
                    transaction
                        .execute(
                            r#"INSERT INTO "yard.migrations" (extension, step, sql) VALUES (?1, ?2, ?3)"#,
                            (extension, from as i64, sql),
                        )
                        .map_err(DataError::Sql)?;
                    transaction.commit().map_err(DataError::Sql)
                });
            if let Err(error) = result {
                if permanent_connection_error(&error)
                    || matches!(error, DataError::Migration | DataError::Busy)
                {
                    return Err(error);
                }
                if let DataError::Sql(error) = &error
                    && is_busy(error)
                {
                    return Err(sql_error_from_busy());
                }
                let reason = match &error {
                    DataError::Sql(error) => sqlite_message(error),
                    _ => "migration did not complete",
                };
                log::error!("{extension} migration step {step} failed: {reason}");
                tracing::error!(step, reason, "migration step failed");
                return Err(DataError::Migration);
            }
        }
    })
}

struct ForeignKeysOff<'a> {
    connection: &'a mut Connection,
}

impl<'a> ForeignKeysOff<'a> {
    fn new(connection: &'a mut Connection) -> rusqlite::Result<Self> {
        connection.execute_batch("PRAGMA foreign_keys = OFF")?;
        Ok(Self { connection })
    }
}

impl Drop for ForeignKeysOff<'_> {
    fn drop(&mut self) {
        // The transaction was declared after this guard, so rollback (including
        // unwinding) finishes before this connection-wide setting is restored.
        if self
            .connection
            .execute_batch("PRAGMA foreign_keys = ON")
            .is_err()
        {
            log::error!("could not restore database foreign keys");
            tracing::error!("could not restore database foreign keys");
        }
    }
}

fn has_foreign_key_violation(connection: &Connection, extension: &str) -> rusqlite::Result<bool> {
    for table in schema_objects(connection)?
        .iter()
        .filter(|object| object.kind == "table" && !object.unowned_by(extension))
    {
        let sql = format!(
            "PRAGMA {}.foreign_key_check({})",
            quote_identifier(&table.database),
            quote_identifier(&table.name)
        );
        if connection.prepare(&sql)?.query([])?.next()?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Preserve lexical boundaries and spelling; skip only trivia outside quotes.
fn sql_tokens(sql: &str) -> Vec<&str> {
    let bytes = sql.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"--") {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i..].starts_with(b"/*") {
            i += 2;
            while i < bytes.len() && !bytes[i..].starts_with(b"*/") {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        let start = i;
        let mut ch = bytes[i];
        i += 1;
        // A blob prefix is part of its literal, not an identifier followed by
        // a string (which inserting whitespace could turn into an alias).
        if matches!(ch, b'x' | b'X') && bytes.get(i) == Some(&b'\'') {
            ch = b'\'';
            i += 1;
        }
        if ch == b'?' {
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
        } else if matches!(ch, b':' | b'@' | b'$' | b'#') {
            let mut has_name = false;
            while i < bytes.len() {
                let byte = bytes[i];
                if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$') || byte >= 128 {
                    has_name = true;
                    i += 1;
                } else if bytes[i..].starts_with(b"::") {
                    i += 2;
                } else if byte == b'(' && has_name {
                    i += 1;
                    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b')' {
                        i += 1;
                    }
                    if bytes.get(i) == Some(&b')') {
                        i += 1;
                    }
                    break;
                } else {
                    break;
                }
            }
        } else if matches!(ch, b'\'' | b'"' | b'`' | b'[') {
            let end = if ch == b'[' { b']' } else { ch };
            while i < bytes.len() {
                if bytes[i] == end {
                    i += 1;
                    if ch != b'[' && bytes.get(i) == Some(&end) {
                        i += 1;
                    } else {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
        } else if ch.is_ascii_digit()
            || (ch == b'.' && bytes.get(i).is_some_and(u8::is_ascii_digit))
        {
            if ch == b'0' && matches!(bytes.get(i), Some(b'x' | b'X')) {
                i += 1;
                while i < bytes.len() && (bytes[i].is_ascii_hexdigit() || bytes[i] == b'_') {
                    i += 1;
                }
            } else {
                while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                    i += 1;
                }
                if ch != b'.' && bytes.get(i) == Some(&b'.') {
                    i += 1;
                    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                        i += 1;
                    }
                }
                if matches!(bytes.get(i), Some(b'e' | b'E')) {
                    i += 1;
                    if matches!(bytes.get(i), Some(b'+' | b'-')) {
                        i += 1;
                    }
                    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                        i += 1;
                    }
                }
            }
        } else if ch.is_ascii_alphabetic() || ch == b'_' || ch >= 128 {
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric()
                    || matches!(bytes[i], b'_' | b'$')
                    || bytes[i] >= 128)
            {
                i += 1;
            }
        } else if i < bytes.len()
            && matches!(
                &bytes[start..=i],
                b"<=" | b">=" | b"!=" | b"==" | b"<>" | b"||" | b"<<" | b">>" | b"->"
            )
        {
            i += 1;
            if &bytes[start..i] == b"->" && bytes.get(i) == Some(&b'>') {
                i += 1;
            }
        }
        tokens.push(&sql[start..i]);
    }
    tokens
}

#[cfg(test)]
mod migration_guard_tests {
    use super::*;

    #[test]
    fn literal_boundaries_are_not_formatting() {
        assert_ne!(sql_tokens("SELECT X'1234'"), sql_tokens("SELECT X '1234'"));
        assert_ne!(sql_tokens("SELECT 0xAA_BB"), sql_tokens("SELECT 0xAA _BB"));
        assert_eq!(
            sql_tokens("SELECT /* trivia */ X'1234', 0xAA_BB"),
            sql_tokens("SELECT X'1234',0xAA_BB")
        );
    }

    #[test]
    fn unwinding_rolls_back_before_restoring_foreign_keys() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("PRAGMA foreign_keys = ON")
            .unwrap();
        let panic = catch_unwind(AssertUnwindSafe(|| {
            let guard = ForeignKeysOff::new(&mut connection).unwrap();
            let transaction = guard.connection.transaction().unwrap();
            transaction
                .execute_batch("CREATE TABLE rolled_back (id)")
                .unwrap();
            panic!("exercise migration guard unwinding");
        }));
        assert!(panic.is_err());
        assert!(connection.is_autocommit());
        assert_eq!(
            connection
                .query_row("PRAGMA foreign_keys", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            connection
                .query_row(
                    "SELECT count(*) FROM sqlite_schema WHERE name = 'rolled_back'",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
    }
}

fn recorded_steps(
    connection: &Connection,
    extension: &str,
) -> rusqlite::Result<Vec<(i64, String)>> {
    let mut query = connection
        .prepare(r#"SELECT step, sql FROM "yard.migrations" WHERE extension = ?1 ORDER BY step"#)?;
    query
        .query_map([extension], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

#[derive(Default)]
struct Access {
    active: bool,
    schema_may_change: bool,
    schema_refused: bool,
    system_ddl: bool,
    statistics_delete: bool,
    function_refused: bool,
    blocked_tables: HashSet<(String, String)>,
    trigger_probe: Option<(String, bool)>,
}

fn with_authorizer<T>(
    connection: &mut Connection,
    extension: &str,
    run: impl FnOnce(&mut Connection, &Mutex<Access>) -> Result<T, DataError>,
) -> Result<T, DataError> {
    let access = Arc::new(Mutex::new(Access::default()));
    let scope = Arc::clone(&access);
    let extension = extension.to_owned();
    connection
        .authorizer(Some(move |context: AuthContext<'_>| {
            let mut access = scope.lock().unwrap();
            if let Some((name, seen)) = &mut access.trigger_probe
                && context.accessor == Some(name)
            {
                *seen = true;
            }
            if access.active
                && let Some(owner) = denied_owner(&extension, context, &mut access)
            {
                drop(access);
                refuse(&extension, owner);
                return Authorization::Deny;
            }
            Authorization::Allow
        }))
        .map_err(sql_error)?;
    // ON CONFLICT ROLLBACK can end the engine's transaction. If a closure
    // handles that error, its later statements still cannot commit on their own.
    let scope = Arc::clone(&access);
    connection
        .commit_hook(Some(move || scope.lock().unwrap().active))
        .map_err(sql_error)?;
    let result = run(connection, &access);
    connection
        .commit_hook(None::<fn() -> bool>)
        .map_err(sql_error)?;
    connection
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
        .map_err(sql_error)?;
    result
}

thread_local! {
    static IN_DATABASE_REQUEST: Cell<bool> = const { Cell::new(false) };
}

/// Whether the current request catches panics on this thread.
pub fn in_database_request() -> bool {
    IN_DATABASE_REQUEST.get()
}

fn install_panic_hook() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |panic| {
            if in_database_request() {
                if let Some(location) = panic.location() {
                    log::error!("database request panicked at {location}");
                    tracing::error!(%location, "database request panicked");
                } else {
                    log::error!("database request panicked");
                    tracing::error!("database request panicked");
                }
            } else {
                previous(panic);
            }
        }));
    });
}

#[derive(Clone)]
struct SchemaSnapshot {
    versions: (i64, i64),
    objects: Vec<SchemaObject>,
    blocked: HashSet<(String, String)>,
}

fn run_extension<T>(
    connection: &Connection,
    extension: &str,
    access: &Mutex<Access>,
    cache: &mut SchemaCache,
    run: impl FnOnce(&Db) -> rusqlite::Result<T>,
) -> Result<T, DataError> {
    let versions = (
        connection
            .query_row("PRAGMA main.schema_version", [], |row| row.get(0))
            .map_err(sql_error)?,
        connection
            .query_row("PRAGMA temp.schema_version", [], |row| row.get(0))
            .map_err(sql_error)?,
    );
    let snapshot = {
        let mut cache = cache.lock().unwrap();
        if cache
            .as_ref()
            .is_none_or(|snapshot| snapshot.versions != versions)
        {
            let objects = schema_objects(connection).map_err(sql_error)?;
            *cache = Some(SchemaSnapshot {
                versions,
                blocked: blocked_tables(connection, &objects).map_err(sql_error)?,
                objects,
            });
            tracing::debug!("schema snapshot rebuilt");
        }
        cache.as_ref().expect("schema snapshot initialized").clone()
    };
    let db = Db {
        connection,
        extension,
        access,
        schema: RefCell::new(snapshot.objects.clone()),
    };
    let blocked_tables = snapshot.blocked.clone();
    *access.lock().unwrap() = Access {
        active: true,
        blocked_tables,
        ..Access::default()
    };
    // SAFETY: This thread exclusively owns the open connection for the request.
    // Resetting the SQLite register covers both SQL and the Db accessor, including
    // inserts executed through a returned Statement.
    unsafe { rusqlite::ffi::sqlite3_set_last_insert_rowid(connection.handle(), 0) };
    IN_DATABASE_REQUEST.set(true);
    let result = catch_unwind(AssertUnwindSafe(|| run(&db))).map_err(|payload| {
        if let Err(payload) = catch_unwind(AssertUnwindSafe(|| drop(payload))) {
            // A panic payload can itself have a panicking destructor.
            std::mem::forget(payload);
        }
    });
    IN_DATABASE_REQUEST.set(false);
    access.lock().unwrap().active = false;
    match result {
        Ok(result) => {
            let value = result.map_err(sql_error)?;
            db.validate_schema().map_err(sql_error)?;
            Ok(value)
        }
        Err(_) => Err(DataError::Panicked),
    }
}

fn denied_owner<'a>(
    extension: &str,
    context: AuthContext<'a>,
    access: &mut Access,
) -> Option<&'a str> {
    use AuthAction::*;
    match context.action {
        AlterTable { .. }
        | Analyze { .. }
        | DropTable { .. }
        | DropVtable { .. }
        | DropTempTable { .. }
        | DropIndex { .. }
        | DropTempIndex { .. } => {
            access.system_ddl = context.accessor.is_none();
        }
        _ => {}
    }
    match context.action {
        Select | Recursive => None,
        Function { function_name } if function_name.eq_ignore_ascii_case("load_extension") => {
            Some("database")
        }
        Function { function_name }
            if function_name.eq_ignore_ascii_case("changes")
                || function_name.eq_ignore_ascii_case("total_changes") =>
        {
            access.function_refused = true;
            Some("database")
        }
        Function { .. } => None,
        // FTS5 reads this internally, and it exposes only a change counter.
        Pragma {
            pragma_name,
            pragma_value: None,
        } if pragma_name.eq_ignore_ascii_case("data_version")
            && matches!(context.database_name, None | Some("main")) =>
        {
            None
        }
        CreateVtable {
            table_name,
            module_name,
        }
        | DropVtable {
            table_name,
            module_name,
        } if context.database_name == Some("main") && module_name.eq_ignore_ascii_case("fts5") => {
            unowned_object(extension, table_name)
        }
        CreateIndex {
            index_name,
            table_name,
        }
        | CreateTempIndex {
            index_name,
            table_name,
        }
        | DropIndex {
            index_name,
            table_name,
        }
        | DropTempIndex {
            index_name,
            table_name,
        } => unowned_object(extension, table_name).or_else(|| {
            if index_name.starts_with("sqlite_autoindex_") {
                None
            } else {
                unowned_object(extension, index_name)
            }
        }),
        CreateTrigger {
            trigger_name,
            table_name,
        }
        | CreateTempTrigger {
            trigger_name,
            table_name,
        }
        | DropTrigger {
            trigger_name,
            table_name,
        }
        | DropTempTrigger {
            trigger_name,
            table_name,
        } => unowned_object(extension, table_name)
            .or_else(|| unowned_object(extension, trigger_name)),
        CreateView { view_name }
        | CreateTempView { view_name }
        | DropView { view_name }
        | DropTempView { view_name } => unowned_object(extension, view_name),
        Insert { table_name } | Delete { table_name } | Update { table_name, .. }
            if is_schema_table(table_name) =>
        {
            // Defensive mode rejects direct edits to these tables. SQLite
            // uses the same authorizer actions for its own catalog updates.
            access.schema_may_change = true;
            None
        }
        Read { table_name, .. } if is_schema_table(table_name) => None,
        CreateTable { table_name } | CreateTempTable { table_name }
            if is_internal_table(table_name) =>
        {
            None
        }
        Delete { table_name } if is_statistics_table(table_name) && context.accessor.is_none() => {
            // ANALYZE can clear old statistics before SQLite reports its
            // target table. Check the completed preparation before stepping.
            access.statistics_delete = true;
            None
        }
        Read { table_name, .. } | Update { table_name, .. } | Delete { table_name }
            if is_internal_table(table_name)
                && context.accessor.is_none()
                && (access.system_ddl || access.statistics_delete) =>
        {
            None
        }
        Read { table_name, .. }
            if matches!(table_name, "json_each" | "json_tree")
                && !is_blocked_table(access, context.database_name, table_name) =>
        {
            None
        }
        AlterTable {
            database_name,
            table_name,
        } if is_blocked_table(access, Some(database_name), table_name) => Some("database"),
        Read { table_name, .. }
        | Insert { table_name }
        | Delete { table_name }
        | Update { table_name, .. }
            if is_blocked_table(access, context.database_name, table_name) =>
        {
            Some("database")
        }
        CreateTable { table_name }
        | CreateTempTable { table_name }
        | DropTable { table_name }
        | DropTempTable { table_name }
        | Insert { table_name }
        | Delete { table_name }
        | Update { table_name, .. }
        | Read { table_name, .. }
        | AlterTable { table_name, .. }
        | Analyze { table_name } => unowned_object(extension, table_name),
        Reindex { index_name } => unowned_object(extension, index_name),
        // The engine controls transaction boundaries. Connection-wide operations
        // and virtual-table modules can act on data outside the extension's tables.
        _ => Some("database"),
    }
}

fn is_blocked_table(access: &Access, database: Option<&str>, table: &str) -> bool {
    !access.blocked_tables.is_empty()
        && access
            .blocked_tables
            .contains(&(database.unwrap_or("main").to_owned(), table.to_owned()))
}

fn blocked_tables(
    connection: &Connection,
    objects: &[SchemaObject],
) -> rusqlite::Result<HashSet<(String, String)>> {
    let fts5: HashSet<_> = objects
        .iter()
        .filter(|object| {
            object.database == "main"
                && object.kind == "table"
                && object.name.contains('.')
                && object.fts5_content().is_some()
        })
        .map(|object| object.name.as_str())
        .collect();
    connection
        .prepare(
            "SELECT schema, name, type FROM pragma_table_list
             WHERE type IN ('virtual', 'shadow') OR lower(name) IN ('json_each', 'json_tree')",
        )?
        .query_map([], |row| {
            let database: String = row.get(0)?;
            let name: String = row.get(1)?;
            let kind: String = row.get(2)?;
            // SQLite marks shadow tables by their module-specific suffix.
            let parent = match kind.as_str() {
                "virtual" => Some(name.as_str()),
                "shadow" => name.rsplit_once('_').map(|(parent, _)| parent),
                _ => None,
            };
            let allowed = database == "main" && parent.is_some_and(|table| fts5.contains(table));
            Ok((!allowed).then_some((database, name)))
        })?
        .filter_map(Result::transpose)
        .collect()
}

fn is_schema_table(name: &str) -> bool {
    matches!(
        name,
        "sqlite_master" | "sqlite_schema" | "sqlite_temp_master" | "sqlite_temp_schema"
    )
}

fn is_statistics_table(name: &str) -> bool {
    matches!(name, "sqlite_stat1" | "sqlite_stat4")
}

fn is_internal_table(name: &str) -> bool {
    name == "sqlite_sequence" || is_statistics_table(name)
}

#[derive(Clone, PartialEq)]
struct SchemaObject {
    database: String,
    kind: String,
    name: String,
    table: String,
    sql: Option<String>,
}

impl SchemaObject {
    // sqlite_schema normalizes the prefix and omits the schema qualifier and
    // IF NOT EXISTS. FTS5 has already validated the arguments at this point.
    fn fts5_content(&self) -> Option<String> {
        let sql = self.sql.as_ref()?.strip_prefix("CREATE VIRTUAL TABLE ")?;
        let tokens = sql_tokens(sql);
        let [_, _, module, "(", args @ .., ")"] = tokens.as_slice() else {
            return None;
        };
        if !unquote_sql_word(module).eq_ignore_ascii_case("fts5") {
            return None;
        }
        for arg in args.split(|token| *token == ",") {
            // FTS5 accepts any nonempty prefix of the option name.
            if let [key, "=", value, ..] = arg
                && "content".starts_with(&key.to_ascii_lowercase())
            {
                return Some(unquote_sql_word(value));
            }
        }
        Some(String::new())
    }

    fn unowned_by(&self, extension: &str) -> bool {
        let name = if self.kind == "index" && self.name.starts_with("sqlite_autoindex_") {
            &self.table
        } else {
            &self.name
        };
        unowned_object(extension, name).is_some()
    }
}

fn unquote_sql_word(word: &str) -> String {
    if let Some(inner) = word.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return inner.to_owned();
    }
    for quote in ["'", "\"", "`"] {
        if let Some(inner) = word.strip_prefix(quote).and_then(|s| s.strip_suffix(quote)) {
            return inner.replace(&quote.repeat(2), quote);
        }
    }
    word.to_owned()
}

fn schema_objects(connection: &Connection) -> rusqlite::Result<Vec<SchemaObject>> {
    connection
        .prepare(
            "SELECT 'main', type, name, tbl_name, sql FROM main.sqlite_schema
             UNION ALL
             SELECT 'temp', type, name, tbl_name, sql FROM temp.sqlite_schema
             ORDER BY 1, 2, 3",
        )?
        .query_map([], |row| {
            Ok(SchemaObject {
                database: row.get(0)?,
                kind: row.get(1)?,
                name: row.get(2)?,
                table: row.get(3)?,
                sql: row.get(4)?,
            })
        })?
        .filter(|row| {
            !row.as_ref()
                .is_ok_and(|object| is_internal_table(&object.name))
        })
        .collect()
}

fn schema_violation(
    connection: &Connection,
    extension: &str,
    before: &[SchemaObject],
    after: &[SchemaObject],
) -> rusqlite::Result<Option<String>> {
    // This also catches another extension's view or trigger definition being
    // rewritten as a side effect of a rename.
    if !before
        .iter()
        .filter(|object| object.unowned_by(extension))
        .eq(after.iter().filter(|object| object.unowned_by(extension)))
    {
        return Ok(Some("database".to_owned()));
    }

    // The authorizer does not report the parent named in REFERENCES. Ask
    // SQLite for the parsed definitions of new or altered tables.
    let mut foreign_keys =
        connection.prepare(r#"SELECT "table" FROM pragma_foreign_key_list(?1, ?2)"#)?;
    for table in after.iter().filter(|object| {
        object.kind == "table" && !object.unowned_by(extension) && !before.contains(object)
    }) {
        let parents = foreign_keys.query_map((&table.name, &table.database), |row| {
            row.get::<_, String>(0)
        })?;
        let content = table.fts5_content().filter(|name| !name.is_empty());
        for parent in parents.chain(content.map(Ok)) {
            let parent = parent?;
            let resolved = after.iter().find(|object| {
                object.database == table.database
                    && object.kind == "table"
                    && object.name.eq_ignore_ascii_case(&parent)
            });
            if let Some(owner) = unowned_object(extension, &parent)
                .or_else(|| resolved.and_then(|object| unowned_object(extension, &object.name)))
            {
                return Ok(Some(owner.to_owned()));
            }
        }
    }
    Ok(None)
}

fn quote_identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn qualified_name(database: &str, name: &str) -> String {
    format!("{}.{}", quote_identifier(database), quote_identifier(name))
}

fn trigger_update_assignments(
    connection: &Connection,
    target: &SchemaObject,
) -> rusqlite::Result<String> {
    let mut columns =
        connection.prepare("SELECT name FROM pragma_table_xinfo(?1, ?2) WHERE hidden = 0")?;
    let mut columns: Vec<String> = columns
        .query_map((&target.name, &target.database), |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let has_rowid: bool = connection.query_row(
        "SELECT type = 'table' AND wr = 0 FROM pragma_table_list WHERE schema = ?1 AND name = ?2",
        (&target.database, &target.name),
        |row| row.get(0),
    )?;
    if has_rowid {
        for alias in ["rowid", "oid", "_rowid_"] {
            if !columns
                .iter()
                .any(|column| column.eq_ignore_ascii_case(alias))
            {
                columns.push(alias.to_owned());
            }
        }
    }
    Ok(columns
        .iter()
        .map(|column| format!("{} = NULL", quote_identifier(column)))
        .collect::<Vec<_>>()
        .join(", "))
}

fn sql_error_message(error: &rusqlite::Error) -> Option<&str> {
    match error {
        rusqlite::Error::SqlInputError { msg, .. }
        | rusqlite::Error::SqliteFailure(_, Some(msg)) => Some(msg),
        _ => None,
    }
}

fn is_view_without_trigger(target: &SchemaObject, error: &rusqlite::Error) -> bool {
    target.kind == "view"
        && sql_error_message(error).is_some_and(|message| {
            message == format!("cannot modify {} because it is a view", target.name)
        })
}

fn denied_write_owner<'a>(extension: &str, error: &'a rusqlite::Error) -> Option<&'a str> {
    let table = sql_error_message(error)?.strip_prefix("table ")?;
    let name = table
        .strip_suffix(" may not be modified")
        .or_else(|| table.strip_suffix(" may not be altered"))?;
    if is_schema_table(name) {
        Some("database")
    } else {
        unowned_object(extension, name)
    }
}

fn authorization_error() -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_AUTH), None)
}

fn refuse(extension: &str, owner: &str) -> rusqlite::Error {
    log::warn!("database access refused for {extension}, owner {owner}");
    tracing::warn!(extension, owner, "database access refused");
    authorization_error()
}

fn unowned_object<'a>(extension: &str, name: &'a str) -> Option<&'a str> {
    match name.split_once('.') {
        Some((owner, _)) if owner == extension && !name.eq_ignore_ascii_case("yard.migrations") => {
            None
        }
        Some((owner, _)) => Some(owner),
        None => Some("unowned"),
    }
}

fn is_busy(error: &rusqlite::Error) -> bool {
    error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy)
}

fn sql_error(error: rusqlite::Error) -> DataError {
    if is_busy(&error) {
        return sql_error_from_busy();
    }
    if error.sqlite_error_code() != Some(ErrorCode::AuthorizationForStatementDenied) {
        tracing::debug!(reason = sqlite_message(&error), "SQLite request failed");
    }
    DataError::Sql(error)
}

fn sql_error_from_busy() -> DataError {
    log::warn!("the database is busy");
    tracing::warn!("the database is busy");
    DataError::Busy
}

fn sqlite_message(error: &rusqlite::Error) -> &'static str {
    // SQLite's detailed messages can contain values, identifiers, or SQL text.
    match error {
        rusqlite::Error::SqlInputError { error, .. } | rusqlite::Error::SqliteFailure(error, _) => {
            rusqlite::ffi::code_to_str(error.extended_code)
        }
        _ => "SQLite operation failed",
    }
}
