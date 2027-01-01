//! The diagnostic log, and the start of both logs: the application writes persistent,
//! rotating diagnostics to its product-named log and, when enabled, the current run's
//! lifecycle to stderr and lifecycle.jsonl.

use super::lifecycle_trace::{KNOWN_ERRORS, Lifecycle, LifecycleLayer, Message, Phase, writer};
use crate::ResultExt;
use gpui::App;
use log::LevelFilter;
use std::{
    backtrace::Backtrace,
    fs::{self, File},
    io::IsTerminal,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tracing_subscriber::{EnvFilter, prelude::*};
use yard_product::Product;
use zlog::filter::{EnabledStatus, ScopeMap};

mod hangs;
pub use hangs::{HANG_THRESHOLDS, HangKind, HangLog, short_source_location, start_hang_monitor};

static RUN: OnceLock<(Product, SystemTime)> = OnceLock::new();
static RUNNING_MARKER: Mutex<Option<PathBuf>> = Mutex::new(None);
static DIAGNOSTIC_PATH: OnceLock<PathBuf> = OnceLock::new();
static EMERGENCY_PATH: OnceLock<PathBuf> = OnceLock::new();
static ROTATED_PATH: OnceLock<PathBuf> = OnceLock::new();
pub(crate) static LIFECYCLE_PATH: OnceLock<PathBuf> = OnceLock::new();
static LIFECYCLE: OnceLock<Arc<Lifecycle>> = OnceLock::new();

// Append-only so the hook can check boundaries without waiting on a lock.
static PANIC_BOUNDARIES: OnceLock<Box<PanicBoundary>> = OnceLock::new();

struct PanicBoundary {
    predicate: fn() -> bool,
    next: OnceLock<Box<PanicBoundary>>,
}

/// Registers a check for a panic that YARD catches on the current thread.
/// Predicates run in the panic hook and must not panic or block.
pub fn register_panic_boundary(predicate: fn() -> bool) {
    let mut slot = &PANIC_BOUNDARIES;
    let mut boundary = Box::new(PanicBoundary {
        predicate,
        next: OnceLock::new(),
    });
    while let Err(unused) = slot.set(boundary) {
        slot = &slot.get().expect("slot already filled").next;
        boundary = unused;
    }
}

/// A line of the diagnostic log written before its file is open.
struct Early {
    level: log::Level,
    target: String,
    module_path: Option<String>,
    file: Option<String>,
    line: Option<u32>,
    message: String,
}

/// Lines kept until the diagnostic log's file is open. `None` once it is.
static EARLY: Mutex<Option<Vec<Early>>> = Mutex::new(Some(Vec::new()));
/// Whether [`open_files`] has run.
static OPENED: AtomicBool = AtomicBool::new(false);

struct Logger;

// zlog's env_config is private, and process_env gives ZED_LOG, RUST_LOG
// and CI precedence over the product. Use its scope matcher with our own
// global fallback. Keep these defaults in sync with zlog's DEFAULT_FILTERS.
const DEFAULT_FILTERS: &[(&str, LevelFilter)] = &[
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    ("zbus", LevelFilter::Warn),
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "windows"))]
    ("naga::back::spv::writer", LevelFilter::Warn),
    ("usvg::parser", LevelFilter::Error),
    ("simplecss::selector", LevelFilter::Error),
    ("pet", LevelFilter::Warn),
];

static DIAGNOSTIC_FILTER: OnceLock<DiagnosticFilter> = OnceLock::new();

struct DiagnosticFilter {
    global: LevelFilter,
    max_level: LevelFilter,
    scopes: ScopeMap,
}

type Directives<'a> = Vec<(&'a str, LevelFilter)>;

fn parse_diagnostic_filter(filter: &str) -> Result<(LevelFilter, Directives<'_>), String> {
    fn parse_level(level: &str) -> Option<LevelFilter> {
        if level.eq_ignore_ascii_case("none") {
            Some(LevelFilter::Off)
        } else {
            level.parse().ok()
        }
    }

    let mut global = None;
    let mut directives = Vec::new();
    for directive in filter.split(',') {
        let (name, level) = match directive.split_once('=') {
            Some((_, level)) if level.contains('=') => {
                return Err(format!("Invalid directive: {directive}"));
            }
            Some((name, level)) => {
                let level = level.trim();
                let level = parse_level(level).ok_or_else(|| format!("Invalid level: {level}"))?;
                (name, level)
            }
            None => {
                if let Some(level) = parse_level(directive.trim()) {
                    if global.replace(level).is_some() {
                        return Err("Cannot set multiple max levels".into());
                    }
                    continue;
                }
                (directive, LevelFilter::Trace)
            }
        };
        let name = name.trim().trim_end_matches(".rs");
        if !name.is_empty() {
            directives.push((name, level));
        }
    }
    Ok((global.unwrap_or(LevelFilter::Info), directives))
}

fn init_diagnostic_filter(prefix: &str) {
    let value = std::env::var(format!("{prefix}_LOG")).unwrap_or_default();
    let (global, directives) = parse_diagnostic_filter(&value).unwrap_or_else(|error| {
        eprintln!("Failed to parse log filter: {error}");
        (LevelFilter::Info, Vec::new())
    });
    let settings = directives
        .iter()
        .map(|(name, level)| (name.to_string(), level.to_string()))
        .collect();
    let max_level = directives
        .iter()
        .chain(DEFAULT_FILTERS)
        .fold(global, |max, (_, level)| max.max(*level));
    let scopes = ScopeMap::new_from_settings_and_env(&settings, None, DEFAULT_FILTERS);
    DIAGNOSTIC_FILTER
        .set(DiagnosticFilter {
            global,
            max_level,
            scopes,
        })
        .unwrap_or_else(|_| panic!("diagnostic filter initialized twice"));
    zlog::filter::refresh_from_settings(&settings);
}

/// Configures the pre-open panic destination without touching the filesystem.
pub fn set_emergency_log_path(path: &Path) {
    // The first emergency log path stays active.
    EMERGENCY_PATH.set(path.to_path_buf()).ok();
}

// HTTP callers handle TLS verification failures. Watcher errors are reported
// by YARD because notify diagnostics may contain document paths.
pub(crate) fn is_suppressed_dependency(target: &str) -> bool {
    let name = target.split_once("::").map_or(target, |(name, _)| name);
    matches!(
        name,
        "rustls_platform_verifier" | "rustls_native_certs" | "notify"
    )
}

pub(crate) fn is_http_stack(target: &str) -> bool {
    let name = target.split_once("::").map_or(target, |(name, _)| name);
    matches!(
        name,
        "reqwest"
            | "zed_reqwest"
            | "hyper"
            | "hyper_util"
            | "hyper_rustls"
            | "h2"
            | "rustls"
            | "tungstenite"
            | "tokio_tungstenite"
    )
}

/// Private upstream record shapes shared by both sinks. Match the crate exactly,
/// so unrelated dependency diagnostics retain their original text.
#[derive(Clone, Copy)]
pub(crate) enum PrivateRecord {
    Drop = 0,
    Clipboard = 1,
}

impl PrivateRecord {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Drop => "a dropped item was not a file (message withheld)",
            Self::Clipboard => "the clipboard held a format YARD cannot read (names withheld)",
        }
    }
}

pub(crate) fn private_record(target: &str, message: &str) -> Option<PrivateRecord> {
    let name = target.split_once("::").map_or(target, |(name, _)| name);
    match name {
        "gpui_platform_linux"
            if message.starts_with("Failed turn ") && message.ends_with(" into a file path") =>
        {
            Some(PrivateRecord::Drop)
        }
        "gpui_platform_windows"
            if message.starts_with("Try to paste with unsupported clipboard format: ") =>
        {
            Some(PrivateRecord::Clipboard)
        }
        _ => None,
    }
}

static PRIVATE_DIAGNOSTIC: [AtomicBool; 2] = [const { AtomicBool::new(false) }; 2];

pub(crate) fn http_stack_message(error: bool) -> &'static str {
    if error {
        "HTTP stack error"
    } else {
        "HTTP stack warning"
    }
}

pub(crate) fn write_diagnostic(record: &log::Record<'_>) {
    let target = record.target();
    let name = target.split_once("::").map_or(target, |(name, _)| name);
    if matches!(name, "gpui_platform_linux" | "gpui_platform_windows")
        && let Some(shape) = private_record(target, &record.args().to_string())
    {
        if !PRIVATE_DIAGNOSTIC[shape as usize].swap(true, Ordering::Relaxed) {
            write_diagnostic(
                &log::Record::builder()
                    .target(module_path!())
                    .module_path(Some(module_path!()))
                    .level(log::Level::Warn)
                    .args(format_args!("{}", shape.message()))
                    .build(),
            );
        }
        return;
    }
    if !keep(record) {
        submit_diagnostic(record);
    }
}

fn submit_diagnostic(record: &log::Record<'_>) {
    let filter = DIAGNOSTIC_FILTER
        .get()
        .expect("diagnostic filter installed");
    let level = record.level();
    if level > filter.max_level {
        return;
    }
    // Match zlog::Zlog's crate scope and target lookup, and retain the
    // original module path for the sink.
    let module_path = record.module_path().or(record.file());
    let mut scope = [""; zlog::SCOPE_DEPTH_MAX];
    if let Some(path) = module_path {
        scope[0] = path.split("::").next().unwrap_or_default();
    }
    match filter
        .scopes
        .is_enabled(&scope, Some(record.target()), level)
    {
        EnabledStatus::Disabled => return,
        EnabledStatus::NotConfigured if level > filter.global => return,
        _ => {}
    }
    scope[0] = module_path.unwrap_or("*unknown*");
    zlog::sink::submit(zlog::sink::Record {
        scope,
        level,
        message: record.args(),
        module_path,
        line: record.line(),
    });
}

impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        !is_suppressed_dependency(metadata.target())
            && !(metadata.level() > log::Level::Warn && is_http_stack(metadata.target()))
            && (LIFECYCLE.get().is_some()
                || DIAGNOSTIC_FILTER
                    .get()
                    .is_some_and(|filter| metadata.level() <= filter.max_level))
    }

    fn log(&self, record: &log::Record<'_>) {
        if is_suppressed_dependency(record.target()) {
            return;
        }
        if is_http_stack(record.target()) {
            if record.level() <= log::Level::Warn {
                let message = http_stack_message(record.level() == log::Level::Error);
                self.write(&record.to_builder().args(format_args!("{message}")).build());
            }
            return;
        }
        self.write(record);
    }

    fn flush(&self) {
        zlog::flush();
    }
}

impl Logger {
    fn write(&self, record: &log::Record<'_>) {
        write_diagnostic(record);
        if LIFECYCLE.get().is_some() {
            // format_trace always returns Ok.
            tracing_log::format_trace(record).ok();
        }
    }
}

/// Whether lines are still kept for the diagnostic log's file.
static EARLY_OPEN: AtomicBool = AtomicBool::new(true);

/// Keeps a line for the diagnostic log's file while it is not open, and
/// says whether it did. The line is formatted before the lock is taken, so
/// a message whose formatting logs, or panics, does not wait for itself.
fn keep(record: &log::Record<'_>) -> bool {
    if !EARLY_OPEN.load(Ordering::Acquire) {
        return false;
    }
    let line = Early {
        level: record.level(),
        target: record.target().to_owned(),
        module_path: record.module_path().map(str::to_owned),
        file: record.file().map(str::to_owned),
        line: record.line(),
        message: record.args().to_string(),
    };
    let mut early = EARLY.lock().unwrap_or_else(|poison| poison.into_inner());
    match early.as_mut() {
        Some(lines) => {
            lines.push(line);
            true
        }
        None => false,
    }
}

extern "C" fn at_exit() {
    finish();
}

/// Ends the lifecycle trace once (open groups end as interrupted, then `run-end`) and waits up to
/// two seconds for the writer to flush both files. The exit hook and [`exit`] call this.
pub fn finish() {
    #[allow(clippy::disallowed_methods, reason = "at exit, after the event loop")]
    if let Some(path) = RUNNING_MARKER.lock().unwrap().take()
        && let Err(error) = fs::remove_file(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("could not remove the running marker: {error}");
    }
    if let Some(lifecycle) = LIFECYCLE.get() {
        lifecycle.finish();
    }
    flush();
}

/// Starts both logs, before any other work of the app: the lifecycle trace
/// prints from here on, and what is logged is kept until [`open_files`]
/// knows where to write it, since the application's directories are worked out after
/// this.
pub fn start(product: Product) {
    start_with_setup(product, || {});
}

/// Runs early process setup with both logs active, before spawning the
/// lifecycle writer. Its channel queues the first records until then.
pub fn start_with_setup(product: Product, setup: impl FnOnce()) {
    RUN.set((product, SystemTime::now()))
        .unwrap_or_else(|_| panic!("{} logger initialized twice", product.name));
    let name = product.name;
    let app_version = product.version;
    let identifier = product.identifier;
    let prefix = product.environment_prefix();
    let lifecycle_variable = product.lifecycle_variable();
    // An empty filter is the same as none.
    let lifecycle_filter = std::env::var(&lifecycle_variable)
        .ok()
        .filter(|filter| !filter.trim().is_empty());
    let mut invalid_filter = None;
    let mut writer = None;
    if lifecycle_filter.is_some() || cfg!(debug_assertions) {
        let filter = lifecycle_filter.unwrap_or_else(|| "info".into());
        let filter = EnvFilter::try_new(&filter).unwrap_or_else(|error| {
            invalid_filter = Some(format!("{filter:?}: {error}"));
            EnvFilter::new("info")
        });
        let (tx, rx) = mpsc::channel();
        let color = std::io::stderr().is_terminal();
        writer = Some((rx, color));
        let lifecycle = Arc::new(Lifecycle::new(tx, KNOWN_ERRORS));
        LIFECYCLE
            .set(lifecycle.clone())
            .unwrap_or_else(|_| panic!("{name} logger initialized twice"));
        lifecycle.start_run(product.name, app_version, identifier);
        tracing::subscriber::set_global_default(tracing_subscriber::registry().with(filter).with(
            LifecycleLayer(lifecycle).with_filter(tracing_subscriber::filter::filter_fn(
                |metadata| {
                    !is_suppressed_dependency(metadata.target())
                        && (*metadata.level() <= tracing::Level::WARN
                            || !is_http_stack(metadata.target()))
                },
            )),
        ))
        .expect("could not install lifecycle subscriber");
        // SAFETY: `at_exit` only reads statics that live as long as the
        // process.
        if unsafe { libc::atexit(at_exit) } != 0 {
            eprintln!("could not register the end of the lifecycle trace");
        }
    } else {
        // With `tracing`'s `log` feature on (calloop turns it on for Linux),
        // events are sent to `log` until a dispatcher has been set, so
        // without one the lifecycle trace would end up in the diagnostic log.
        tracing::subscriber::set_global_default(tracing::subscriber::NoSubscriber::default())
            .expect("could not install the silent subscriber");
    }

    log::set_logger(&Logger)
        .unwrap_or_else(|error| panic!("could not install {name} logger: {error}"));
    log::set_max_level(log::LevelFilter::max());
    init_diagnostic_filter(&prefix);
    // The identification is the first line, before anything `setup` logs.
    log::info!("{name} {app_version} ({identifier}) starting");
    std::panic::set_hook(Box::new(|panic| {
        use std::io::Write;

        let mut boundary = PANIC_BOUNDARIES.get();
        while let Some(current) = boundary {
            if (current.predicate)() {
                return;
            }
            boundary = current.next.get();
        }
        let report = format!("{panic}\n{}", Backtrace::force_capture());
        let emergency = if !EARLY_OPEN.load(Ordering::Acquire) {
            // A fatal report must reach the file even with the log filter off.
            zlog::sink::submit(zlog::sink::Record {
                scope: zlog::default_logger!().scope,
                level: log::Level::Error,
                message: &format_args!("{report}"),
                module_path: Some(module_path!()),
                line: None,
            });
            None
        } else {
            let mut text = String::new();
            // A panic may occur while the logger already holds EARLY.
            let early = match EARLY.try_lock() {
                Ok(guard) => Some(guard),
                Err(std::sync::TryLockError::Poisoned(poison)) => Some(poison.into_inner()),
                Err(std::sync::TryLockError::WouldBlock) => None,
            };
            if let Some(early) = early {
                for line in early.iter().flatten() {
                    use std::fmt::Write;
                    // Writing to a String cannot fail.
                    writeln!(text, "{} [{}] {}", line.level, line.target, line.message).ok();
                }
            }
            text.push_str(&report);
            text.push('\n');
            if let Some(path) = EMERGENCY_PATH.get() {
                // The stderr fallback still reports the panic if the emergency copy fails.
                (|| -> std::io::Result<()> {
                    if let Some(parent) = path
                        .parent()
                        .filter(|parent| !parent.as_os_str().is_empty())
                    {
                        #[allow(
                            clippy::disallowed_methods,
                            reason = "panic hook, just before abort"
                        )]
                        fs::create_dir_all(parent)?;
                    }
                    #[allow(clippy::disallowed_methods, reason = "panic hook, just before abort")]
                    let mut file = fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(path)?;
                    file.write_all(text.as_bytes())
                })()
                .ok();
            }
            Some(text)
        };
        if let Some(lifecycle) = LIFECYCLE.get() {
            tracing::error!("{report}");
            lifecycle.finish_failed();
        }
        let printed = flush();
        // During setup the lifecycle writer has not started yet.
        if let Some(text) = emergency
            && (!printed || !tracing::enabled!(tracing::Level::ERROR))
        {
            // Stderr may be closed; the panic hook must still abort.
            std::io::stderr().write_all(text.as_bytes()).ok();
        }
        std::process::abort();
    }));
    setup();
    if let Some((rx, color)) = writer {
        std::thread::Builder::new()
            .name(format!("{name}-lifecycle-writer"))
            .spawn(move || writer::run(rx, color, name))
            .expect("could not spawn lifecycle writer");
    }
    if let Some(problem) = invalid_filter {
        log::warn!("invalid {lifecycle_variable} filter {problem}; using info");
    }
}

/// Opens the files of both logs in the application's logs directory, and writes there
/// what was logged since [`start`]. Only the first call opens them.
pub fn open_files(logs: &Path) {
    let _span = tracing::info_span!("log-open").entered();
    if OPENED.swap(true, Ordering::AcqRel) {
        log::warn!("the log files are already open; a second call changes nothing");
        return;
    }
    let (product, started) = RUN.get().expect("start called before open_files");
    let name = product.name;
    let mut problems = Vec::new();
    #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
    if let Err(error) = fs::create_dir_all(logs) {
        problems.push(format!("could not create {name}'s logs directory: {error}"));
    }
    let diagnostic = DIAGNOSTIC_PATH.get_or_init(|| logs.join(format!("{name}.log")));
    let rotated = ROTATED_PATH.get_or_init(|| logs.join(format!("{name}.log.old")));
    let lifecycle_path = LIFECYCLE_PATH.get_or_init(|| logs.join("lifecycle.jsonl"));
    #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
    if let Err(error) = fs::remove_file(logs.join(writer::OLD_FILE))
        && error.kind() != std::io::ErrorKind::NotFound
    {
        problems.push(format!(
            "could not remove the rotated lifecycle log: {error}"
        ));
    }
    match LIFECYCLE.get() {
        Some(lifecycle) => {
            #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
            let file = File::create(lifecycle_path)
                .map_err(|error| {
                    problems.push(format!("could not create the lifecycle log: {error}"))
                })
                .ok();
            lifecycle
                .tx
                .send(Message::File(file))
                .warn_on_err("open lifecycle log");
        }
        // With the trace off, a file from an earlier run would look like
        // this one's.
        #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
        None => match fs::remove_file(lifecycle_path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                problems.push(format!("could not remove an old lifecycle log: {error}"))
            }
            _ => {}
        },
    }
    #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
    let previous_size = fs::metadata(diagnostic).ok().map(|m| m.len());
    #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
    let rotated_before = fs::metadata(rotated)
        .ok()
        .map(|m| (m.len(), m.modified().ok()));
    if let Err(error) = zlog::init_output_file(diagnostic, Some(rotated)) {
        problems.push(format!("could not open the diagnostic log: {error}"));
        if LIFECYCLE.get().is_none() {
            zlog::init_output_stderr();
        }
    }
    // zlog copies then truncates, even when the copy fails. Confirm both
    // effects before reporting a rotation, rather than assuming its size threshold.
    if let (Some(previous_size), Ok(moved), Ok(current)) = (
        previous_size,
        #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
        fs::metadata(rotated),
        #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
        fs::metadata(diagnostic),
    ) && previous_size > 0
        && current.len() == 0
        && moved.len() == previous_size
        && rotated_before != Some((moved.len(), moved.modified().ok()))
    {
        tracing::debug!(
            path = %rotated.display(),
            bytes = moved.len(),
            "rotated previous diagnostic log"
        );
    }
    // The kept lines, in the order they were logged, also those other
    // threads log meanwhile.
    let mut kept = 0;
    loop {
        let lines = {
            let mut early = EARLY.lock().unwrap_or_else(|poison| poison.into_inner());
            let lines = std::mem::take(early.as_mut().expect("kept until now"));
            if lines.is_empty() {
                *early = None;
                EARLY_OPEN.store(false, Ordering::Release);
                break;
            }
            lines
        };
        kept += lines.len();
        for line in &lines {
            submit_diagnostic(
                &log::Record::builder()
                    .level(line.level)
                    .target(&line.target)
                    .module_path(line.module_path.as_deref())
                    .file(line.file.as_deref())
                    .line(line.line)
                    .args(format_args!("{}", line.message))
                    .build(),
            );
        }
    }
    for problem in &problems {
        log::error!("{problem}");
    }
    let marker = logs.join(format!("{name}.running"));
    #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
    let previous = fs::read_to_string(&marker);
    if let Ok(previous) = &previous {
        report_unclean_run(previous);
    }
    let started = started
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let contents = format!("version={} started={started}\n", product.version);
    #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
    match fs::write(&marker, contents) {
        Ok(()) => {
            *RUNNING_MARKER.lock().unwrap() = Some(marker);
            if let Err(error) = previous
                && error.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("could not read the running marker: {error}");
            }
        }
        Err(error) => log::warn!("could not create the running marker: {error}"),
    }
    tracing::debug!(
        diagnostic = %diagnostic.display(),
        lifecycle = %lifecycle_path.display(),
        kept,
        "opened"
    );
}

fn report_unclean_run(previous: &str) {
    // Never echo arbitrary file contents into either log.
    if let Some((version, time)) = previous
        .trim()
        .strip_prefix("version=")
        .and_then(|line| line.split_once(" started="))
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
        && let Ok(time) = time.parse::<u64>()
    {
        log::warn!("the previous run did not end cleanly (version={version} started={time})");
    } else {
        log::warn!("the previous run did not end cleanly");
    }
}

/// Starts the shutdown phase and keeps the run open for the other quit handlers.
pub fn init_app(cx: &mut App) {
    if let Some(lifecycle) = LIFECYCLE.get() {
        cx.on_app_quit(move |cx| {
            lifecycle.set_phase(Phase::Shutdown);
            let executor = cx.background_executor().clone();
            async move {
                executor.spawn(async { flush() }).await;
            }
        })
        .detach();
        tracing::debug!("quit handling registered");
    }
}

/// Ends startup and begins the running phase.
pub fn startup_finished() {
    if let Some(lifecycle) = LIFECYCLE.get() {
        lifecycle.set_phase(Phase::Running);
    }
}

/// Ends the run and exits the process with `code`, for a start that ends
/// before its app runs, such as one that hands its URLs to the running
/// instance: groups still open end as interrupted, then `run-end`, and both
/// logs are flushed. Windows runs no `atexit` handler when a process exits
/// this way, so without this the last lines of the trace are lost there.
pub fn exit(code: i32) -> ! {
    finish();
    std::process::exit(code)
}

/// Flushes diagnostics and reports whether the lifecycle writer acknowledged
/// its queued records within two seconds.
pub(crate) fn flush() -> bool {
    zlog::flush();
    LIFECYCLE.get().is_some_and(|lifecycle| {
        let (tx, rx) = mpsc::sync_channel(0);
        lifecycle.tx.send(Message::Flush(tx)).is_ok()
            && rx.recv_timeout(Duration::from_secs(2)).is_ok()
    })
}
