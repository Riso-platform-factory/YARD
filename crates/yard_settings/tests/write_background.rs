use gpui::{App, Task, TestAppContext};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, LazyLock, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_settings::{
    Settings, WriteOutcome, WriteRefusal, debug_write_count, describe, get, hold_writes, init,
    load, observe, register, reset, watch, write, write_value,
};

type DispatcherSlot = RefCell<Option<Arc<dyn gpui::PlatformDispatcher>>>;
type OnFileWriteHook = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;
type TraceState = LazyLock<Mutex<Captured>>;

static TRACE_LOCK: Mutex<()> = Mutex::new(());
static TRACING_INIT: OnceLock<()> = OnceLock::new();
static CAPTURED: TraceState = LazyLock::new(|| Mutex::new(Captured::default()));

thread_local! {
    static ACTIVE_DISPATCHER: DispatcherSlot = const { RefCell::new(None) };
}

fn trace_lock() -> MutexGuard<'static, ()> {
    TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn lock_captured() -> MutexGuard<'static, Captured> {
    CAPTURED.lock().unwrap_or_else(|e| e.into_inner())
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

#[derive(Default)]
struct Captured {
    file_write_main_thread: Vec<Option<bool>>,
    reload_count: usize,
    on_file_write: Option<OnFileWriteHook>,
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
        let name = attributes.metadata().name();
        if name == "settings-reload" {
            lock_captured().reload_count += 1;
        }
        if name == "file-write" {
            let on_main =
                ACTIVE_DISPATCHER.with(|slot| slot.borrow().as_ref().map(|d| d.is_main_thread()));
            let hook = {
                let mut captured = lock_captured();
                captured.file_write_main_thread.push(on_main);
                captured
                    .on_file_write
                    .as_ref()
                    .and_then(|slot| slot.lock().unwrap_or_else(|e| e.into_inner()).take())
            };
            if let Some(hook) = hook {
                hook();
            }
        }
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, _: &tracing::Event<'_>) {}
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

fn capture_trace<R>(hook: Option<OnFileWriteHook>, f: impl FnOnce() -> R) -> R {
    TRACING_INIT.get_or_init(|| {
        tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::default(), || {});
    });
    *lock_captured() = Captured {
        on_file_write: hook,
        ..Captured::default()
    };
    tracing::subscriber::with_default(Trace, || {
        tracing::callsite::rebuild_interest_cache();
        f()
    })
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-write-bg-{}-{}-{nanos:x}",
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

fn setup(cx: &mut App, path: &Path) {
    init(cx);
    load(cx, path.to_path_buf());
    register::<Sample>(cx);
    describe::<Sample>(cx);
}

fn observe_counter<T: Settings>(cx: &mut App) -> (Rc<Cell<usize>>, gpui::Subscription) {
    let calls = Rc::new(Cell::new(0usize));
    let counted = calls.clone();
    let subscription = observe::<T>(cx, move |_| counted.set(counted.get() + 1));
    (calls, subscription)
}

fn read_json(path: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn settle<T: 'static>(cx: &mut TestAppContext, task: Task<T>) -> T {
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

#[gpui::test]
fn a_write_runs_off_the_ui_thread_and_the_ui_keeps_running(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let _dispatcher = DispatcherGuard::install(&cx.executor());
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(&path, r#"{"sample": {"greeting": "alpha", "size": 10}}"#).unwrap();

    capture_trace(None, || {
        cx.update(|cx| setup(cx, &path));
        let gate = cx
            .update(hold_writes)
            .expect("hold_writes must return a gate in tests");

        let outcome_slot = Rc::new(RefCell::new(None));
        let outcome_out = outcome_slot.clone();
        let task = cx.update(|cx| write::<Sample>(cx, "greeting", json!("beta")));
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *outcome_out.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        cx.run_until_parked();

        // While the background write is held before disk I/O:
        // neither the file nor the published setting reflects the unsaved value.
        assert_eq!(read_json(&path)["sample"]["greeting"], "alpha");
        cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, "alpha"));
        assert!(outcome_slot.borrow().is_none());

        // Foreground work still runs freely while the write waits.
        let fg_ran = Rc::new(Cell::new(false));
        let fg_flag = fg_ran.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                fg_flag.set(true);
            })
            .detach();
        });
        cx.run_until_parked();
        assert!(fg_ran.get(), "foreground tasks must run while write waits");
        assert!(outcome_slot.borrow().is_none());

        // Releasing the gate lets the worker finish on a background thread and publish once.
        cx.update(|cx| gate.release(cx));
        cx.run_until_parked();

        assert_eq!(*outcome_slot.borrow(), Some(WriteOutcome::Written));
        assert_eq!(read_json(&path)["sample"]["greeting"], "beta");
        cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, "beta"));

        let captured = lock_captured();
        assert_eq!(captured.file_write_main_thread.len(), 1);
        assert_eq!(
            captured.file_write_main_thread[0],
            Some(false),
            "file-write must run off the UI thread"
        );
    });
}

#[gpui::test]
fn two_writes_in_a_row_run_in_order_and_both_survive(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(&path, r#"{"sample": {"greeting": "initial", "size": 1}}"#).unwrap();

    cx.update(|cx| setup(cx, &path));
    let gate = cx
        .update(hold_writes)
        .expect("hold_writes must return a gate in tests");

    let order = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    let (first, second, third) = cx.update(|cx| {
        (
            write::<Sample>(cx, "greeting", json!("first")),
            write::<Sample>(cx, "size", json!(99)),
            write::<Sample>(cx, "greeting", json!("second")),
        )
    });
    let results = Rc::new(RefCell::new(Vec::<WriteOutcome>::new()));
    for (label, task) in [("first", first), ("size", second), ("second", third)] {
        let order = order.clone();
        let results = results.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                let outcome = task.await;
                order.borrow_mut().push(label);
                results.borrow_mut().push(outcome);
            })
            .detach();
        });
    }
    cx.run_until_parked();
    assert!(
        order.borrow().is_empty(),
        "queued writes must wait for the gate"
    );

    cx.update(|cx| gate.release(cx));
    cx.run_until_parked();

    assert_eq!(*order.borrow(), vec!["first", "size", "second"]);
    assert_eq!(
        *results.borrow(),
        vec![
            WriteOutcome::Written,
            WriteOutcome::Written,
            WriteOutcome::Written,
        ]
    );
    assert_eq!(
        read_json(&path),
        json!({"sample": {"greeting": "second", "size": 99}})
    );
    cx.read(|cx| {
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                greeting: "second".into(),
                size: 99,
            }
        );
    });
}

#[gpui::test]
fn a_failed_write_does_not_publish_the_unsaved_value(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(&path, r#"{"sample": {"greeting": "alpha", "size": 10}}"#).unwrap();

    let (calls, _sub) = cx.update(|cx| {
        setup(cx, &path);
        observe_counter::<Sample>(cx)
    });

    // Malformed JSON on disk refuses without publishing or overwriting.
    let broken = b"{ not json";
    fs::write(&path, broken).unwrap();
    let task = cx.update(|cx| write::<Sample>(cx, "greeting", json!("never-saved")));
    let outcome = settle(cx, task);
    assert_eq!(outcome, WriteOutcome::Refused(WriteRefusal::UnreadableFile));
    assert_eq!(fs::read(&path).unwrap(), broken);
    assert_eq!(calls.get(), 0);
    cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, "alpha"));

    // Restore valid JSON and refuse a bad field value without publishing.
    let valid = br#"{"sample": {"greeting": "alpha", "size": 10}}"#;
    fs::write(&path, valid).unwrap();
    let task = cx.update(|cx| write_value(cx, "sample", "size", json!("not-a-number")));
    let outcome = settle(cx, task);
    assert_eq!(outcome, WriteOutcome::Refused(WriteRefusal::InvalidValue));
    assert_eq!(fs::read(&path).unwrap(), valid);
    assert_eq!(calls.get(), 0);
    cx.read(|cx| {
        assert_eq!(
            get::<Sample>(cx),
            &Sample {
                greeting: "alpha".into(),
                size: 10,
            }
        );
    });
}

#[gpui::test]
fn a_written_value_is_recorded_once_and_published_once(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(&path, r#"{"sample": {"greeting": "alpha", "size": 10}}"#).unwrap();

    capture_trace(None, || {
        let (calls, _sub) = cx.update(|cx| {
            setup(cx, &path);
            let observed = observe_counter::<Sample>(cx);
            watch(cx);
            observed
        });
        cx.run_until_parked();
        let before_writes = cx.read(debug_write_count);
        let reloads_before = lock_captured().reload_count;

        let task = cx.update(|cx| write::<Sample>(cx, "greeting", json!("beta")));
        assert_eq!(settle(cx, task), WriteOutcome::Written);

        assert_eq!(cx.read(debug_write_count), before_writes + 1);
        assert_eq!(calls.get(), 1, "written value must publish once");
        assert_eq!(
            lock_captured().reload_count,
            reloads_before + 1,
            "written value must emit one settings-reload"
        );

        // Watcher ticks after the write must not self-reload or re-notify.
        let reloads_after_write = lock_captured().reload_count;
        for _ in 0..3 {
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
        }
        assert_eq!(
            calls.get(),
            1,
            "watcher must not re-publish the app's write"
        );
        assert_eq!(
            lock_captured().reload_count,
            reloads_after_write,
            "watcher must not reload the app's own write"
        );
        assert_eq!(cx.read(debug_write_count), before_writes + 1);

        // Repeating the same value reports Unchanged without recording a new write or publishing.
        let task = cx.update(|cx| write::<Sample>(cx, "greeting", json!("beta")));
        assert_eq!(settle(cx, task), WriteOutcome::Unchanged);
        assert_eq!(cx.read(debug_write_count), before_writes + 1);
        assert_eq!(calls.get(), 1);
    });
}

#[gpui::test]
fn restoring_the_published_value_updates_disk_without_reloading(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(&path, r#"{"sample":{"size":10}}"#).unwrap();
    cx.update(|cx| setup(cx, &path));

    // An external change has not yet been seen by the watcher.
    fs::write(&path, r#"{"sample":{"size":20}}"#).unwrap();
    capture_trace(None, || {
        let task = cx.update(|cx| write::<Sample>(cx, "size", json!(10)));
        assert_eq!(settle(cx, task), WriteOutcome::Written);
        assert_eq!(read_json(&path)["sample"]["size"], 10);
        assert_eq!(cx.read(debug_write_count), 1);
        assert_eq!(lock_captured().reload_count, 0);
    });
}

#[gpui::test]
fn reset_preserves_an_intervening_edit_and_removes_only_its_own_backup(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let previous = temp.path().join("settings.json.bak");
    let candidate = temp.path().join("settings.json.bak.2");
    fs::write(&path, b"{ broken").unwrap();
    fs::write(&previous, b"old backup").unwrap();

    let edited = path.clone();
    let pending = candidate.clone();
    let external = br#"{"other": 42}"#;
    let hook: OnFileWriteHook = Arc::new(Mutex::new(Some(Box::new(move || {
        assert_eq!(fs::read(pending).unwrap(), b"{ broken");
        fs::write(edited, external).unwrap();
    }))));
    capture_trace(Some(hook), || {
        cx.update(|cx| setup(cx, &path));
        let task = cx.update(yard_settings::reset_file);
        assert_eq!(
            settle(cx, task),
            yard_settings::FileResetOutcome::Refused(WriteRefusal::ConcurrentChange)
        );
    });
    assert_eq!(fs::read(path).unwrap(), external);
    assert_eq!(fs::read(previous).unwrap(), b"old backup");
    assert!(!candidate.exists());
}

#[cfg(unix)]
#[gpui::test]
fn cas_retry_and_symlink_rules_still_hold_off_the_ui_thread(cx: &mut TestAppContext) {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let _guard = trace_lock();
    let _dispatcher = DispatcherGuard::install(&cx.executor());
    let temp = TempDir::new();
    let target_dir = temp.path().join("real");
    fs::create_dir(&target_dir).unwrap();
    let target = target_dir.join("user.json");
    let settings = temp.path().join("settings.json");
    fs::write(&target, br#"{"sample": {"greeting": "before", "size": 1}}"#).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    symlink("real/user.json", &settings).unwrap();

    let concurrent_target = target.clone();
    let hook: OnFileWriteHook = Arc::new(Mutex::new(Some(Box::new(move || {
        fs::write(
            &concurrent_target,
            br#"{"sample": {"greeting": "before", "size": 1}, "other": 99}"#,
        )
        .unwrap();
    }))));

    capture_trace(Some(hook.clone()), || {
        cx.update(|cx| setup(cx, &settings));
        let task = cx.update(|cx| write_value(cx, "sample", "greeting", json!("after")));
        assert_eq!(settle(cx, task), WriteOutcome::Written);

        assert!(
            hook.lock().unwrap_or_else(|e| e.into_inner()).is_none(),
            "concurrent edit hook must run during the first write attempt"
        );
        let captured = lock_captured();
        assert_eq!(captured.file_write_main_thread.len(), 2);
        assert!(
            captured
                .file_write_main_thread
                .iter()
                .all(|on_main| *on_main == Some(false)),
            "all CAS attempts must run off the UI thread: {:?}",
            captured.file_write_main_thread
        );
    });

    assert!(settings.is_symlink());
    assert_eq!(
        fs::read_link(&settings).unwrap(),
        Path::new("real/user.json")
    );
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert_eq!(
        read_json(&target),
        json!({"sample": {"greeting": "after", "size": 1}, "other": 99})
    );
    cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, "after"));
}

#[cfg(not(unix))]
#[gpui::test]
fn cas_retry_and_symlink_rules_still_hold_off_the_ui_thread(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let _dispatcher = DispatcherGuard::install(&cx.executor());
    let temp = TempDir::new();
    let settings = temp.path().join("settings.json");
    fs::write(
        &settings,
        br#"{"sample": {"greeting": "before", "size": 1}}"#,
    )
    .unwrap();

    let concurrent_target = settings.clone();
    let hook: OnFileWriteHook = Arc::new(Mutex::new(Some(Box::new(move || {
        fs::write(
            &concurrent_target,
            br#"{"sample": {"greeting": "before", "size": 1}, "other": 99}"#,
        )
        .unwrap();
    }))));

    capture_trace(Some(hook.clone()), || {
        cx.update(|cx| setup(cx, &settings));
        let task = cx.update(|cx| write_value(cx, "sample", "greeting", json!("after")));
        assert_eq!(settle(cx, task), WriteOutcome::Written);

        assert!(hook.lock().unwrap_or_else(|e| e.into_inner()).is_none());
        let captured = lock_captured();
        assert_eq!(captured.file_write_main_thread.len(), 2);
        assert!(
            captured
                .file_write_main_thread
                .iter()
                .all(|on_main| *on_main == Some(false))
        );
    });

    assert_eq!(
        read_json(&settings),
        json!({"sample": {"greeting": "after", "size": 1}, "other": 99})
    );
}

#[gpui::test]
fn quitting_right_after_an_edit_waits_for_the_write(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let _dispatcher = DispatcherGuard::install(&cx.executor());
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(&path, r#"{"sample": {"greeting": "alpha", "size": 10}}"#).unwrap();

    capture_trace(None, || {
        cx.update(|cx| setup(cx, &path));

        // Simulate a page closing right after queuing an edit: drop the returned Task.
        let gate = cx
            .update(hold_writes)
            .expect("hold_writes must return a gate in tests");
        let abandoned = cx.update(|cx| write::<Sample>(cx, "greeting", json!("kept-after-drop")));
        drop(abandoned);
        cx.run_until_parked();
        assert_eq!(read_json(&path)["sample"]["greeting"], "alpha");
        cx.update(|cx| gate.release(cx));
        cx.run_until_parked();
        assert_eq!(read_json(&path)["sample"]["greeting"], "kept-after-drop");

        // Now queue a write and a reset, drop their Tasks, and quit immediately without settling.
        let dropped_write = cx.update(|cx| write::<Sample>(cx, "greeting", json!("saved-at-quit")));
        let dropped_reset = cx.update(|cx| reset::<Sample>(cx, "size"));
        drop(dropped_write);
        drop(dropped_reset);

        cx.quit();

        assert_eq!(
            read_json(&path),
            json!({"sample": {"greeting": "saved-at-quit"}})
        );
        let captured = lock_captured();
        assert!(
            !captured.file_write_main_thread.is_empty()
                && captured
                    .file_write_main_thread
                    .iter()
                    .all(|on_main| *on_main == Some(false)),
            "queued writes drained at quit must run off the UI thread: {:?}",
            captured.file_write_main_thread
        );
    });
}

#[gpui::test]
fn writes_after_shutdown_return_a_failure(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    cx.update(|cx| setup(cx, &path));
    cx.quit();
    let task = cx.update(|cx| write::<Sample>(cx, "size", json!(7)));
    assert_eq!(
        settle(cx, task),
        WriteOutcome::Refused(WriteRefusal::WriteFailed)
    );
    assert!(!path.exists());
}
