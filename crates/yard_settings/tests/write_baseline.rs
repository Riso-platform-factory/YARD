use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, LazyLock, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    thread::{self, ThreadId},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_settings::{
    Settings, WriteOutcome, describe, get, init, load, observe, register, reset_value, watch, write,
};

// Serializes all tests in this binary so thread-local tracing capture and the
// global diagnostic logger never race with uncaptured callsites.
static TEST_LOCK: Mutex<()> = Mutex::new(());
static TRACING_INIT: OnceLock<()> = OnceLock::new();
static CAPTURED: LazyLock<Mutex<Captured>> = LazyLock::new(|| Mutex::new(Captured::new()));

fn test_lock() -> MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn lock_captured() -> MutexGuard<'static, Captured> {
    CAPTURED.lock().unwrap_or_else(|e| e.into_inner())
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-write-baseline-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug)]
struct Group {
    id: u64,
    parent: Option<u64>,
    level: tracing::Level,
    name: &'static str,
    fields: BTreeMap<&'static str, String>,
}

#[derive(Debug)]
struct SpanRecord {
    name: &'static str,
    fields: BTreeMap<&'static str, String>,
}

#[derive(Debug)]
struct EventRecord {
    message: Option<String>,
    fields: BTreeMap<&'static str, String>,
}

#[derive(Debug)]
struct DiagnosticRecord {
    message: String,
}

#[derive(Clone, Debug)]
struct CheckedEvent {
    path: String,
    on_main_thread: Option<bool>,
}

type DispatcherSlot = RefCell<Option<Arc<dyn gpui::PlatformDispatcher>>>;

thread_local! {
    static ACTIVE_DISPATCHER: DispatcherSlot = const { RefCell::new(None) };
}

struct DispatcherGuard;

impl DispatcherGuard {
    fn install(executor: &gpui::BackgroundExecutor) -> Self {
        let dispatcher = executor.dispatcher().clone();
        ACTIVE_DISPATCHER.with(|slot| {
            *slot.borrow_mut() = Some(dispatcher);
        });
        Self
    }
}

impl Drop for DispatcherGuard {
    fn drop(&mut self) {
        ACTIVE_DISPATCHER.with(|slot| {
            *slot.borrow_mut() = None;
        });
    }
}

struct Captured {
    next_id: u64,
    span_targets: BTreeMap<u64, &'static str>,
    span_records: BTreeMap<u64, SpanRecord>,
    entered: HashMap<ThreadId, Vec<u64>>,
    entered_groups: BTreeSet<u64>,
    groups: Vec<Group>,
    events: Vec<EventRecord>,
    checked: Vec<CheckedEvent>,
    diagnostics: Vec<DiagnosticRecord>,
}

impl Captured {
    fn new() -> Self {
        Self {
            next_id: 1,
            span_targets: BTreeMap::new(),
            span_records: BTreeMap::new(),
            entered: HashMap::new(),
            entered_groups: BTreeSet::new(),
            groups: Vec::new(),
            events: Vec::new(),
            checked: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    fn current_settings_group(&self) -> Option<u64> {
        self.entered
            .get(&thread::current().id())?
            .iter()
            .rev()
            .copied()
            .find(|id| self.span_targets[id].starts_with("yard_settings"))
    }
}

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            lock_captured().diagnostics.push(DiagnosticRecord {
                message: record.args().to_string(),
            });
        }
    }

    fn flush(&self) {}
}

#[derive(Default)]
struct Fields {
    message: Option<String>,
    values: BTreeMap<&'static str, String>,
}

impl Fields {
    fn insert(&mut self, field: &tracing::field::Field, value: String) {
        if field.name() == "message" {
            self.message = Some(value);
        } else {
            self.values.insert(field.name(), value);
        }
    }
}

impl tracing::field::Visit for Fields {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.insert(field, value.to_owned());
    }

    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.insert(field, value.to_string());
    }

    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.insert(field, value.to_string());
    }

    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.insert(field, value.to_string());
    }

    fn record_error(
        &mut self,
        field: &tracing::field::Field,
        value: &(dyn std::error::Error + 'static),
    ) {
        self.insert(field, value.to_string());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.insert(field, format!("{value:?}"));
    }
}

struct Trace;

impl tracing::Subscriber for Trace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        let metadata = attributes.metadata();
        let target = metadata.target();
        let mut captured = lock_captured();
        let id = captured.next_id;
        captured.next_id += 1;
        if target.starts_with("yard_settings") {
            let parent = captured.current_settings_group();
            captured.groups.push(Group {
                id,
                parent,
                level: *metadata.level(),
                name: metadata.name(),
                fields: fields.values.clone(),
            });
        }
        if target.starts_with("yard") {
            captured.span_records.insert(
                id,
                SpanRecord {
                    name: metadata.name(),
                    fields: fields.values,
                },
            );
        }
        captured.span_targets.insert(id, target);
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, span: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        let id = span.into_u64();
        let mut captured = lock_captured();
        if let Some(record) = captured.span_records.get_mut(&id) {
            record.fields.extend(fields.values.clone());
        }
        if let Some(group) = captured.groups.iter_mut().find(|group| group.id == id) {
            group.fields.extend(fields.values);
        }
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let target = event.metadata().target();
        if !target.starts_with("yard") {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut captured = lock_captured();
        if target.starts_with("yard_paths")
            && fields.message.as_deref() == Some("checked")
            && let Some(path) = fields.values.get("path")
        {
            let on_main_thread =
                ACTIVE_DISPATCHER.with(|slot| slot.borrow().as_ref().map(|d| d.is_main_thread()));
            captured.checked.push(CheckedEvent {
                path: path.clone(),
                on_main_thread,
            });
        }
        captured.events.push(EventRecord {
            message: fields.message,
            fields: fields.values,
        });
    }

    fn enter(&self, id: &tracing::span::Id) {
        let id = id.into_u64();
        let mut captured = lock_captured();
        if captured
            .span_targets
            .get(&id)
            .is_some_and(|target| target.starts_with("yard_settings"))
        {
            captured.entered_groups.insert(id);
        }
        captured
            .entered
            .entry(thread::current().id())
            .or_default()
            .push(id);
    }

    fn exit(&self, id: &tracing::span::Id) {
        let popped = lock_captured()
            .entered
            .get_mut(&thread::current().id())
            .and_then(Vec::pop);
        if !thread::panicking() {
            assert_eq!(popped, Some(id.into_u64()));
        }
    }
}

fn capture_trace<R>(f: impl FnOnce() -> R) -> R {
    TRACING_INIT.get_or_init(|| {
        tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::default(), || {});
    });
    *lock_captured() = Captured::new();
    tracing::subscriber::with_default(Trace, || {
        tracing::callsite::rebuild_interest_cache();
        f()
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Sample {
    greeting: String,
    size: u32,
}

impl Default for Sample {
    fn default() -> Self {
        Self {
            greeting: "default".into(),
            size: 14,
        }
    }
}

impl Settings for Sample {
    const KEY: &'static str = "sample";
}

fn observe_counter<T: Settings>(cx: &mut gpui::App) -> (Rc<Cell<usize>>, gpui::Subscription) {
    let calls = Rc::new(Cell::new(0usize));
    let counted = calls.clone();
    let subscription = observe::<T>(cx, move |_| counted.set(counted.get() + 1));
    (calls, subscription)
}

fn settle<T: 'static>(cx: &TestAppContext, task: gpui::Task<T>) -> T {
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    slot.borrow_mut().take().expect("task did not complete")
}

fn tick(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
}

#[gpui::test]
fn external_restore_after_write_is_seen_on_next_period(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let bytes_a = br#"{"sample": {"greeting": "alpha", "size": 10}}"#;
    fs::write(&path, bytes_a).unwrap();

    let (calls, _subscription) = cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
        let observed = observe_counter::<Sample>(cx);
        watch(cx);
        observed
    });
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                greeting: "alpha".into(),
                size: 10,
            }
        );
    });
    assert_eq!(calls.get(), 0);

    // App writes B over A.
    let task = cx.update(|cx| write::<Sample>(cx, "greeting", json!("beta")));
    let _ = settle(cx, task);
    cx.read(|cx| {
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                greeting: "beta".into(),
                size: 10,
            }
        );
    });
    assert_eq!(calls.get(), 1);
    calls.set(0);

    // External process writes the exact original bytes A back.
    fs::write(&path, bytes_a).unwrap();
    tick(cx);

    cx.read(|cx| {
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                greeting: "alpha".into(),
                size: 10,
            }
        );
    });
    assert_eq!(
        calls.get(),
        1,
        "observers must be notified once for the external restore"
    );
}

#[gpui::test]
fn external_restore_after_reset_value_is_seen_on_next_period(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let bytes_a = br#"{"sample": {"greeting": "alpha", "size": 10}}"#;
    fs::write(&path, bytes_a).unwrap();

    let (calls, _subscription) = cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
        describe::<Sample>(cx);
        let observed = observe_counter::<Sample>(cx);
        watch(cx);
        observed
    });
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                greeting: "alpha".into(),
                size: 10,
            }
        );
    });
    assert_eq!(calls.get(), 0);

    // App resets `greeting` back to default through `reset_value`.
    let task = cx.update(|cx| reset_value(cx, "sample", "greeting"));
    let outcome = settle(cx, task);
    assert_eq!(outcome, WriteOutcome::Written);
    cx.read(|cx| {
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                greeting: "default".into(),
                size: 10,
            }
        );
    });
    assert_eq!(calls.get(), 1);
    calls.set(0);

    // External process writes the exact original bytes A back.
    fs::write(&path, bytes_a).unwrap();
    tick(cx);

    cx.read(|cx| {
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                greeting: "alpha".into(),
                size: 10,
            }
        );
    });
    assert_eq!(
        calls.get(),
        1,
        "observers must be notified once for the external restore after reset_value"
    );
}

#[gpui::test]
fn external_write_within_same_period_as_app_write_wins(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let bytes_a = br#"{"sample": {"greeting": "alpha", "size": 10}}"#;
    let bytes_c = br#"{"sample": {"greeting": "gamma", "size": 30}}"#;
    fs::write(&path, bytes_a).unwrap();

    let (calls, _subscription) = cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Sample>(cx);
        let observed = observe_counter::<Sample>(cx);
        watch(cx);
        observed
    });
    cx.run_until_parked();
    assert_eq!(calls.get(), 0);

    // App writes B.
    let task = cx.update(|cx| write::<Sample>(cx, "greeting", json!("beta")));
    let _ = settle(cx, task);
    cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, "beta"));
    assert_eq!(calls.get(), 1);
    calls.set(0);

    // Within the same watcher period, an external process writes different bytes C.
    fs::write(&path, bytes_c).unwrap();
    tick(cx);

    cx.read(|cx| {
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                greeting: "gamma".into(),
                size: 30,
            }
        );
    });
    assert_eq!(
        calls.get(),
        1,
        "observers must be notified once when external write C wins"
    );
}

#[gpui::test]
fn no_spurious_reload_or_observer_call_after_app_write(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let bytes_a = br#"{"sample": {"greeting": "alpha", "size": 10}}"#;
    fs::write(&path, bytes_a).unwrap();

    capture_trace(|| {
        let (calls, _subscription) = cx.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register::<Sample>(cx);
            let observed = observe_counter::<Sample>(cx);
            watch(cx);
            observed
        });
        cx.run_until_parked();

        // App writes B; immediate publish notifies once.
        let task = cx.update(|cx| write::<Sample>(cx, "greeting", json!("beta")));
        let _ = settle(cx, task);
        cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, "beta"));
        assert_eq!(calls.get(), 1);
        calls.set(0);

        let groups_cursor = lock_captured().groups.len();

        // Multiple periods pass with no external change.
        for _ in 0..3 {
            tick(cx);
        }

        cx.read(|cx| {
            assert_eq!(
                get::<Sample>(cx),
                &Sample {
                    greeting: "beta".into(),
                    size: 10,
                }
            );
        });
        assert_eq!(
            calls.get(),
            0,
            "no observer call should occur without an external change"
        );

        let captured = lock_captured();
        let spurious_reloads: Vec<_> = captured.groups[groups_cursor..]
            .iter()
            .filter(|group| group.name == "settings-reload")
            .collect();
        assert!(
            spurious_reloads.is_empty(),
            "expected no settings-reload after app write with no external change, got {spurious_reloads:#?}"
        );
    });
}

#[gpui::test]
fn external_restore_logs_one_reload_without_leaking_values(cx: &mut TestAppContext) {
    const SENTINEL_A: &str = "sentinel-baseline-a-7c31e9";
    const SENTINEL_B: &str = "sentinel-baseline-b-4a82f5";

    let _guard = test_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let bytes_a = serde_json::to_vec(&json!({
        "sample": {
            "greeting": SENTINEL_A,
            "size": 10
        }
    }))
    .unwrap();
    fs::write(&path, &bytes_a).unwrap();

    capture_trace(|| {
        cx.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register::<Sample>(cx);
            watch(cx);
        });
        cx.run_until_parked();

        let watch_id = lock_captured()
            .groups
            .iter()
            .find(|group| group.name == "settings-watch")
            .expect("watch must open a settings-watch group")
            .id;

        // App writes B over A.
        let task = cx.update(|cx| write::<Sample>(cx, "greeting", json!(SENTINEL_B)));
        let _ = settle(cx, task);
        cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, SENTINEL_B));

        let groups_cursor = lock_captured().groups.len();

        // External process restores exact bytes A.
        fs::write(&path, &bytes_a).unwrap();
        tick(cx);
        // A second idle period must not emit another reload.
        tick(cx);

        let captured = lock_captured();
        let reloads: Vec<_> = captured.groups[groups_cursor..]
            .iter()
            .filter(|group| group.name == "settings-reload")
            .collect();
        assert_eq!(
            reloads.len(),
            1,
            "expected exactly one settings-reload for the external restore, got {reloads:#?}"
        );
        let reload = reloads[0];
        assert!(
            captured.entered_groups.contains(&reload.id),
            "settings-reload group {} was opened but never entered",
            reload.id
        );
        assert_eq!(reload.level, tracing::Level::INFO);
        assert_eq!(
            reload.parent,
            Some(watch_id),
            "settings-reload from watcher must belong to settings-watch"
        );
        assert_eq!(
            reload.fields.keys().copied().collect::<Vec<_>>(),
            ["path"],
            "unexpected settings-reload fields: {:#?}",
            reload.fields
        );
        let actual_path = &reload.fields["path"];
        let display_path = path.display().to_string();
        let debug_path = format!("{path:?}");
        assert!(
            actual_path == &display_path || actual_path == &debug_path,
            "expected settings-reload path {display_path} (or {debug_path}), got {actual_path}"
        );
        assert!(
            !captured.events.is_empty(),
            "expected tracing events to be captured"
        );
        assert!(
            captured.entered.values().all(Vec::is_empty),
            "spans still entered: {:?}",
            captured.entered
        );

        let mut leaks = Vec::new();
        for sentinel in [SENTINEL_A, SENTINEL_B] {
            for span in captured.span_records.values() {
                if span.name.contains(sentinel) {
                    leaks.push(format!("span name leaked {sentinel}: {span:?}"));
                }
                for (name, value) in &span.fields {
                    if name.contains(sentinel) || value.contains(sentinel) {
                        leaks.push(format!("span field leaked {sentinel}: {span:?}"));
                    }
                }
            }
            for event in &captured.events {
                if let Some(message) = &event.message
                    && message.contains(sentinel)
                {
                    leaks.push(format!("event message leaked {sentinel}: {event:?}"));
                }
                for (name, value) in &event.fields {
                    if name.contains(sentinel) || value.contains(sentinel) {
                        leaks.push(format!("event field leaked {sentinel}: {event:?}"));
                    }
                }
            }
            for diagnostic in &captured.diagnostics {
                if diagnostic.message.contains(sentinel) {
                    leaks.push(format!("diagnostic leaked {sentinel}: {diagnostic:?}"));
                }
            }
        }
        assert!(
            leaks.is_empty(),
            "setting values leaked into logs:\n{}",
            leaks.join("\n")
        );
        drop(captured);

        cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, SENTINEL_A));
    });
}

fn path_matches(recorded: &str, path: &Path) -> bool {
    let display_path = path.display().to_string();
    let debug_path = format!("{path:?}");
    recorded == display_path || recorded == debug_path
}

fn step_until_file_checked(cx: &mut TestAppContext, path: &Path) -> CheckedEvent {
    let before = lock_captured().checked.len();
    for _ in 0..64 {
        if !cx.executor().tick() {
            break;
        }
        let captured = lock_captured();
        if let Some(found) = captured.checked[before..]
            .iter()
            .find(|event| path_matches(&event.path, path))
        {
            return found.clone();
        }
    }
    panic!(
        "expected a yard_paths `checked` event for {}",
        path.display()
    );
}

#[gpui::test]
fn an_old_read_finishing_after_a_write_does_not_reload_the_old_bytes(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let _dispatcher = DispatcherGuard::install(&cx.executor());
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let bytes_a = br#"{"sample": {"greeting": "alpha", "size": 10}}"#;
    let bytes_x = br#"{"sample": {"greeting": "external", "size": 10}}"#;
    fs::write(&path, bytes_a).unwrap();

    capture_trace(|| {
        let (calls, _subscription) = cx.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register::<Sample>(cx);
            let observed = observe_counter::<Sample>(cx);
            watch(cx);
            observed
        });
        cx.run_until_parked();
        assert_eq!(calls.get(), 0);

        // An external write puts X on disk before the poll starts.
        fs::write(&path, bytes_x).unwrap();
        assert!(
            cx.executor()
                .dispatcher()
                .as_test()
                .unwrap()
                .advance_clock_to_next_timer()
        );

        // Let the background read capture X, stopping before the foreground commit.
        let checked = step_until_file_checked(cx, &path);
        assert_eq!(
            checked.on_main_thread,
            Some(false),
            "settings.json read must run off the UI thread"
        );
        cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, "alpha"));

        // An in-app write lands before the stale read commits.
        let task = cx.update(|cx| write::<Sample>(cx, "greeting", json!("beta")));
        let _ = settle(cx, task);
        cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, "beta"));
        assert_eq!(calls.get(), 1);
        calls.set(0);
        let groups_after_write = lock_captured().groups.len();

        // Now let the stale read finish committing (already discarded if it ran during settle).
        cx.run_until_parked();

        cx.read(|cx| {
            assert_eq!(
                get::<Sample>(cx),
                &Sample {
                    greeting: "beta".into(),
                    size: 10,
                }
            );
        });
        assert_eq!(
            calls.get(),
            0,
            "the stale read must not notify observers after a write"
        );
        {
            let captured = lock_captured();
            let stale_reloads: Vec<_> = captured.groups[groups_after_write..]
                .iter()
                .filter(|group| group.name == "settings-reload")
                .collect();
            assert!(
                stale_reloads.is_empty(),
                "expected no settings-reload for the stale read, got {stale_reloads:#?}"
            );
        }

        // An idle period confirms the written value stays put with no reload.
        tick(cx);
        cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, "beta"));
        assert_eq!(calls.get(), 0);

        // Writing X again externally must still be seen, proving the baseline stayed at B.
        fs::write(&path, bytes_x).unwrap();
        tick(cx);
        cx.read(|cx| {
            assert_eq!(
                get::<Sample>(cx),
                &Sample {
                    greeting: "external".into(),
                    size: 10,
                }
            );
        });
        assert_eq!(
            calls.get(),
            1,
            "baseline must have stayed at the written bytes so X is seen as a change"
        );
    });
}

#[gpui::test]
fn an_external_change_right_after_a_write_is_still_seen(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let bytes_a = br#"{"sample": {"greeting": "alpha", "size": 10}}"#;
    let bytes_c = br#"{"sample": {"greeting": "gamma", "size": 30}}"#;
    fs::write(&path, bytes_a).unwrap();

    capture_trace(|| {
        let (calls, _subscription) = cx.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register::<Sample>(cx);
            let observed = observe_counter::<Sample>(cx);
            watch(cx);
            observed
        });
        cx.run_until_parked();
        assert_eq!(calls.get(), 0);

        // App writes B, and an external change writes C immediately before any tick.
        let task = cx.update(|cx| write::<Sample>(cx, "greeting", json!("beta")));
        let _ = settle(cx, task);
        assert_eq!(calls.get(), 1);
        calls.set(0);
        let groups_cursor = lock_captured().groups.len();

        fs::write(&path, bytes_c).unwrap();
        tick(cx);

        cx.read(|cx| {
            assert_eq!(
                get::<Sample>(cx),
                &Sample {
                    greeting: "gamma".into(),
                    size: 30,
                }
            );
        });
        assert_eq!(calls.get(), 1);
        {
            let captured = lock_captured();
            let reloads = captured.groups[groups_cursor..]
                .iter()
                .filter(|group| group.name == "settings-reload")
                .count();
            assert_eq!(reloads, 1);
        }
        calls.set(0);

        // App writes D, and an external process immediately puts back the exact bytes C.
        let task = cx.update(|cx| write::<Sample>(cx, "greeting", json!("delta")));
        let _ = settle(cx, task);
        cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, "delta"));
        assert_eq!(calls.get(), 1);
        calls.set(0);
        let groups_cursor = lock_captured().groups.len();

        fs::write(&path, bytes_c).unwrap();
        tick(cx);

        cx.read(|cx| {
            assert_eq!(
                get::<Sample>(cx),
                &Sample {
                    greeting: "gamma".into(),
                    size: 30,
                }
            );
        });
        assert_eq!(
            calls.get(),
            1,
            "putting back the old bytes right after a write must still be seen"
        );
        {
            let captured = lock_captured();
            let reloads = captured.groups[groups_cursor..]
                .iter()
                .filter(|group| group.name == "settings-reload")
                .count();
            assert_eq!(reloads, 1);
        }
        calls.set(0);

        // A following idle tick reloads nothing.
        let groups_cursor = lock_captured().groups.len();
        tick(cx);
        assert_eq!(calls.get(), 0);
        assert_eq!(
            lock_captured().groups[groups_cursor..]
                .iter()
                .filter(|group| group.name == "settings-reload")
                .count(),
            0
        );
    });
}

#[gpui::test]
fn the_read_runs_off_the_ui_thread(cx: &mut TestAppContext) {
    let _guard = test_lock();
    let _dispatcher = DispatcherGuard::install(&cx.executor());
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let bytes_a = br#"{"sample": {"greeting": "alpha", "size": 10}}"#;
    let bytes_b = br#"{"sample": {"greeting": "beta", "size": 20}}"#;
    fs::write(&path, bytes_a).unwrap();

    capture_trace(|| {
        cx.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register::<Sample>(cx);
            watch(cx);
        });
        cx.run_until_parked();

        let watch_id = lock_captured()
            .groups
            .iter()
            .find(|group| group.name == "settings-watch")
            .expect("watch must open a settings-watch group")
            .id;

        // Changed tick: the file read runs on the background executor before commit.
        fs::write(&path, bytes_b).unwrap();
        let checked_before = lock_captured().checked.len();
        let groups_before = lock_captured().groups.len();
        assert!(
            cx.executor()
                .dispatcher()
                .as_test()
                .unwrap()
                .advance_clock_to_next_timer()
        );

        let checked = step_until_file_checked(cx, &path);
        assert_eq!(
            checked.on_main_thread,
            Some(false),
            "settings.json poll read must run off the UI thread"
        );
        // The foreground reload has not run yet.
        cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, "alpha"));

        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(
                get::<Sample>(cx),
                &Sample {
                    greeting: "beta".into(),
                    size: 20,
                }
            );
        });
        {
            let captured = lock_captured();
            assert_eq!(
                captured.checked[checked_before..]
                    .iter()
                    .filter(|event| path_matches(&event.path, &path))
                    .count(),
                1,
                "expected one read per changed tick"
            );
            let reloads: Vec<_> = captured.groups[groups_before..]
                .iter()
                .filter(|group| group.name == "settings-reload")
                .collect();
            assert_eq!(reloads.len(), 1);
            assert_eq!(reloads[0].level, tracing::Level::INFO);
            assert_eq!(reloads[0].parent, Some(watch_id));
            assert!(captured.entered_groups.contains(&reloads[0].id));
        }

        // Unchanged tick: the read still runs off the UI thread and opens no reload.
        let checked_before = lock_captured().checked.len();
        let groups_before = lock_captured().groups.len();
        tick(cx);
        let captured = lock_captured();
        let checks: Vec<_> = captured.checked[checked_before..]
            .iter()
            .filter(|event| path_matches(&event.path, &path))
            .collect();
        assert_eq!(checks.len(), 1, "expected one read per unchanged tick");
        assert_eq!(
            checks[0].on_main_thread,
            Some(false),
            "unchanged poll read must also run off the UI thread"
        );
        assert!(
            captured.groups[groups_before..]
                .iter()
                .all(|group| group.name != "settings-reload")
        );
    });
}
