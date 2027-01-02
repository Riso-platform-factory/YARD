use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_settings::{
    Settings, WriteOutcome, describe, get, init, load, observe, register, reset_value, watch, write,
};
use yard_test::{Trace, TraceGroup, TraceLine, capture_logs, capture_trace};

yard_test::install_before_main!();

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

fn path_matches(recorded: &str, path: &Path) -> bool {
    let display_path = path.display().to_string();
    let debug_path = format!("{path:?}");
    recorded == display_path || recorded == debug_path
}

fn settings_groups_since(trace: &Trace, start: usize, name: &str) -> Vec<TraceGroup> {
    trace.groups()[start..]
        .iter()
        .filter(|group| group.target.starts_with("yard_settings") && group.name == name)
        .cloned()
        .collect()
}

fn checked_events_since(trace: &Trace, start: usize, path: &Path) -> Vec<TraceLine> {
    trace.lines()[start..]
        .iter()
        .filter(|line| {
            line.target.starts_with("yard_paths")
                && line.message == "checked"
                && line
                    .fields
                    .get("path")
                    .is_some_and(|recorded| path_matches(recorded, path))
        })
        .cloned()
        .collect()
}

fn step_until_file_checked_off_ui_thread(
    cx: &mut TestAppContext,
    trace: &Trace,
    path: &Path,
) -> TraceLine {
    let executor = cx.executor();
    let dispatcher = executor.dispatcher();
    let test_dispatcher = dispatcher.as_test().expect("test uses TestDispatcher");
    let before = trace.lines().len();
    for _ in 0..64 {
        // Drain every ready background task before stepping a foreground task so a
        // foreground `checked` event cannot hide behind random task ordering.
        while test_dispatcher.tick(true) {
            if let Some(found) = checked_events_since(trace, before, path).into_iter().next() {
                return found;
            }
        }
        assert!(
            test_dispatcher.tick(false),
            "expected a yard_paths `checked` event for {}",
            path.display()
        );
        assert!(
            checked_events_since(trace, before, path).is_empty(),
            "settings.json read ran on the UI thread"
        );
    }
    panic!(
        "expected a yard_paths `checked` event for {}",
        path.display()
    );
}

#[gpui::test]
fn external_restore_after_write_is_seen_on_next_period(cx: &mut TestAppContext) {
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
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let bytes_a = br#"{"sample": {"greeting": "alpha", "size": 10}}"#;
    fs::write(&path, bytes_a).unwrap();

    capture_trace(|trace| {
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

        let groups_cursor = trace.groups().len();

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

        let spurious_reloads = settings_groups_since(trace, groups_cursor, "settings-reload");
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

    capture_logs(|trace| {
        cx.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register::<Sample>(cx);
            watch(cx);
        });
        cx.run_until_parked();

        let watch_group = settings_groups_since(trace, 0, "settings-watch")
            .into_iter()
            .next()
            .expect("watch must open a settings-watch group");

        // App writes B over A.
        let task = cx.update(|cx| write::<Sample>(cx, "greeting", json!(SENTINEL_B)));
        let _ = settle(cx, task);
        cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, SENTINEL_B));

        let groups_cursor = trace.groups().len();

        // External process restores exact bytes A.
        fs::write(&path, &bytes_a).unwrap();
        tick(cx);
        // A second idle period must not emit another reload.
        tick(cx);

        let reloads = settings_groups_since(trace, groups_cursor, "settings-reload");
        assert_eq!(
            reloads.len(),
            1,
            "expected exactly one settings-reload for the external restore, got {reloads:#?}"
        );
        let reload = &reloads[0];
        assert!(
            reload.entered,
            "settings-reload group {} was opened but never entered",
            reload.id
        );
        assert!(
            reload.closed,
            "settings-reload group {} was not closed",
            reload.id
        );
        assert!(
            reload.order > watch_group.order,
            "expected settings-reload order {} after settings-watch order {}",
            reload.order,
            watch_group.order
        );
        assert_eq!(reload.level, tracing::Level::INFO);
        assert_eq!(
            reload.parent,
            Some(watch_group.id),
            "settings-reload from watcher must belong to settings-watch"
        );
        assert_eq!(
            reload.fields.keys().map(String::as_str).collect::<Vec<_>>(),
            ["path"],
            "unexpected settings-reload fields: {:#?}",
            reload.fields
        );
        let actual_path = &reload.fields["path"];
        let display_path = path.display().to_string();
        let debug_path = format!("{path:?}");
        assert!(
            path_matches(actual_path, &path),
            "expected settings-reload path {display_path} (or {debug_path}), got {actual_path}"
        );
        assert!(
            trace
                .lines()
                .iter()
                .any(|line| line.target.starts_with("yard")),
            "expected tracing events to be captured"
        );
        let groups_after_write = trace.groups();
        let unclosed_after_write: Vec<_> = groups_after_write[groups_cursor..]
            .iter()
            .filter(|group| group.target.starts_with("yard_settings") && !group.closed)
            .collect();
        assert!(
            unclosed_after_write.is_empty(),
            "yard_settings groups still open after restore: {unclosed_after_write:#?}"
        );

        trace.assert_absent(&[SENTINEL_A, SENTINEL_B], "setting values leaked into logs");

        cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, SENTINEL_A));
    });
}

#[gpui::test]
fn an_old_read_finishing_after_a_write_does_not_reload_the_old_bytes(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let bytes_a = br#"{"sample": {"greeting": "alpha", "size": 10}}"#;
    let bytes_x = br#"{"sample": {"greeting": "external", "size": 10}}"#;
    fs::write(&path, bytes_a).unwrap();

    capture_trace(|trace| {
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
        let _checked = step_until_file_checked_off_ui_thread(cx, trace, &path);
        cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, "alpha"));

        // An in-app write lands before the stale read commits.
        let task = cx.update(|cx| write::<Sample>(cx, "greeting", json!("beta")));
        let _ = settle(cx, task);
        cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, "beta"));
        assert_eq!(calls.get(), 1);
        calls.set(0);
        let groups_after_write = trace.groups().len();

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
        let stale_reloads = settings_groups_since(trace, groups_after_write, "settings-reload");
        assert!(
            stale_reloads.is_empty(),
            "expected no settings-reload for the stale read, got {stale_reloads:#?}"
        );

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
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let bytes_a = br#"{"sample": {"greeting": "alpha", "size": 10}}"#;
    let bytes_c = br#"{"sample": {"greeting": "gamma", "size": 30}}"#;
    fs::write(&path, bytes_a).unwrap();

    capture_trace(|trace| {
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
        let groups_cursor = trace.groups().len();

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
        assert_eq!(
            settings_groups_since(trace, groups_cursor, "settings-reload").len(),
            1
        );
        calls.set(0);

        // App writes D, and an external process immediately puts back the exact bytes C.
        let task = cx.update(|cx| write::<Sample>(cx, "greeting", json!("delta")));
        let _ = settle(cx, task);
        cx.read(|cx| assert_eq!(get::<Sample>(cx).greeting, "delta"));
        assert_eq!(calls.get(), 1);
        calls.set(0);
        let groups_cursor = trace.groups().len();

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
        assert_eq!(
            settings_groups_since(trace, groups_cursor, "settings-reload").len(),
            1
        );
        calls.set(0);

        // A following idle tick reloads nothing.
        let groups_cursor = trace.groups().len();
        tick(cx);
        assert_eq!(calls.get(), 0);
        assert_eq!(
            settings_groups_since(trace, groups_cursor, "settings-reload").len(),
            0
        );
    });
}

#[gpui::test]
fn the_read_runs_off_the_ui_thread(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let bytes_a = br#"{"sample": {"greeting": "alpha", "size": 10}}"#;
    let bytes_b = br#"{"sample": {"greeting": "beta", "size": 20}}"#;
    fs::write(&path, bytes_a).unwrap();

    capture_trace(|trace| {
        cx.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register::<Sample>(cx);
            watch(cx);
        });
        cx.run_until_parked();

        let watch_group = settings_groups_since(trace, 0, "settings-watch")
            .into_iter()
            .next()
            .expect("watch must open a settings-watch group");

        // Changed tick: the file read runs on the background executor before commit.
        fs::write(&path, bytes_b).unwrap();
        let checked_before = trace.lines().len();
        let groups_before = trace.groups().len();
        assert!(
            cx.executor()
                .dispatcher()
                .as_test()
                .unwrap()
                .advance_clock_to_next_timer()
        );

        let checked = step_until_file_checked_off_ui_thread(cx, trace, &path);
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
        assert_eq!(
            checked_events_since(trace, checked_before, &path).len(),
            1,
            "expected one read per changed tick"
        );
        let reloads = settings_groups_since(trace, groups_before, "settings-reload");
        assert_eq!(reloads.len(), 1);
        assert_eq!(reloads[0].level, tracing::Level::INFO);
        assert_eq!(reloads[0].parent, Some(watch_group.id));
        assert!(reloads[0].entered);
        assert!(reloads[0].closed);
        assert!(
            reloads[0].order > watch_group.order && reloads[0].order > checked.order,
            "expected settings-reload order {} after settings-watch {} and check {}",
            reloads[0].order,
            watch_group.order,
            checked.order
        );

        // Unchanged tick: the read still runs off the UI thread and opens no reload.
        let checked_before = trace.lines().len();
        let groups_before = trace.groups().len();
        assert!(
            cx.executor()
                .dispatcher()
                .as_test()
                .unwrap()
                .advance_clock_to_next_timer()
        );
        let _checked = step_until_file_checked_off_ui_thread(cx, trace, &path);
        cx.run_until_parked();
        assert_eq!(
            checked_events_since(trace, checked_before, &path).len(),
            1,
            "expected one read per unchanged tick"
        );
        assert!(settings_groups_since(trace, groups_before, "settings-reload").is_empty());
    });
}
