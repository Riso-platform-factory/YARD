#[path = "support/poll_trace.rs"]
mod poll_trace;

use gpui::{InteractiveElement, IntoElement, Styled, TestAppContext};
use poll_trace::{CheckedPoll, DispatcherGuard, PollTrace, path_matches};
use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_keymap::{
    BindingSource, BindingSpec, ChangeOutcome, ShortcutChange, change_shortcut, keymap_problems,
    layout_changed_with, load_user_keymap, rebuild_bindings, rebuild_bindings_with_mapper,
    register_bindings, watch_keyboard_layout, watch_user_keymap,
};

/// A default binding of the shell, kept by the keymap so that a reload builds
/// it again.
fn default_key(keys: &str, action: impl gpui::Action, context: Option<&str>) -> BindingSpec {
    BindingSpec::new(keys, Box::new(action), context, BindingSource::Shell)
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-keymap-reload-{}-{}-{nanos:x}",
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

gpui::actions!(keymap_test, [Ping, Pong]);

#[derive(Clone, PartialEq, Debug, serde::Deserialize, schemars::JsonSchema, gpui::Action)]
#[action(namespace = keymap_test)]
struct WithPayload {
    value: String,
}

#[gpui::test]
fn reload_distinguishes_foreign_and_user_bindings_by_action_payload(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context":"Shell","bindings":{"ctrl-k":["keymap_test::WithPayload",{"value":"user"}]}}]"#,
    )
    .unwrap();

    let payloads = |cx: &gpui::App| {
        cx.key_bindings()
            .borrow()
            .bindings()
            .filter_map(|binding| {
                let action = binding.action().as_any().downcast_ref::<WithPayload>()?;
                let expected = gpui::KeyBinding::new("ctrl-k", action.clone(), Some("Shell"));
                assert_eq!(binding.keystrokes(), expected.keystrokes());
                assert_eq!(binding.predicate(), expected.predicate());
                Some(action.value.clone())
            })
            .collect::<Vec<_>>()
    };
    cx.update(|cx| {
        cx.bind_keys([gpui::KeyBinding::new(
            "ctrl-k",
            WithPayload {
                value: "foreign".into(),
            },
            Some("Shell"),
        )]);
        assert_eq!(load_user_keymap(cx, &path), 1);
        watch_user_keymap(cx, path.clone());
        assert_eq!(payloads(cx), ["foreign", "user"]);
    });
    cx.run_until_parked();

    fs::write(&path, "[]").unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.update(|cx| assert_eq!(payloads(cx), ["foreign"]));
}

/// Counts of each test action's handler calls.
#[derive(Clone)]
struct Counts {
    pings: Rc<Cell<usize>>,
    pongs: Rc<Cell<usize>>,
}

impl Counts {
    fn new() -> Self {
        Self {
            pings: Rc::new(Cell::new(0)),
            pongs: Rc::new(Cell::new(0)),
        }
    }
}

/// A view whose focused element has the `Shell` key context and counts a call
/// to each test action.
struct TestView {
    focus_handle: gpui::FocusHandle,
    counts: Counts,
}

impl gpui::Render for TestView {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let pings = self.counts.pings.clone();
        let pongs = self.counts.pongs.clone();
        gpui::div()
            .key_context("Shell")
            .track_focus(&self.focus_handle)
            .size_full()
            .on_action(move |_: &Ping, _, _| pings.set(pings.get() + 1))
            .on_action(move |_: &Pong, _, _| pongs.set(pongs.get() + 1))
    }
}

/// Binds `defaults` as the shell's keys, loads `path` as the user keymap over
/// them, starts watching the file, and opens a window whose focused element
/// has the `Shell` context. Returns the window's context and how many bindings
/// the first load bound.
fn watch_user_keys<'a>(
    cx: &'a mut TestAppContext,
    counts: &Counts,
    defaults: Vec<BindingSpec>,
    path: &Path,
) -> (&'a mut gpui::VisualTestContext, usize) {
    let bound = cx.update(|cx| {
        register_bindings(cx, defaults);
        let bound = load_user_keymap(cx, path);
        watch_user_keymap(cx, path.to_path_buf());
        bound
    });
    let (view, visual) = cx.add_window_view({
        let counts = counts.clone();
        move |_, cx| TestView {
            focus_handle: cx.focus_handle(),
            counts,
        }
    });
    let focus_handle = visual.update(|_, cx| view.read(cx).focus_handle.clone());
    visual.update(|window, cx| {
        window.focus(&focus_handle, cx);
        window.activate_window();
    });
    (visual, bound)
}

/// Advances the test clock one second, lets the once-a-second check run, and
/// draws a frame.
fn a_second_passes(executor: &gpui::BackgroundExecutor, visual: &mut gpui::VisualTestContext) {
    executor.advance_clock(Duration::from_secs(1));
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

#[gpui::test]
fn a_binding_the_file_gains_runs_its_action_a_second_later(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    assert!(!path.exists());

    let counts = Counts::new();
    let executor = cx.executor();
    let (visual, bound) = watch_user_keys(
        cx,
        &counts,
        vec![default_key("ctrl-a", Ping, Some("Shell"))],
        &path,
    );
    assert_eq!(bound, 0);

    // The keystroke runs nothing until the file binds it.
    visual.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts.pings.get(), 0);

    // The file is created with the binding: a second later it works.
    fs::write(
        &path,
        r#"[{"context": "Shell", "bindings": {"cmd-shift-z": "keymap_test::Ping"}}]"#,
    )
    .unwrap();
    a_second_passes(&executor, visual);
    visual.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts.pings.get(), 1);

    // An edit adds a binding: a second later it works too.
    fs::write(
        &path,
        r#"[{"context": "Shell", "bindings": {"cmd-shift-z": "keymap_test::Ping", "cmd-alt-q": "keymap_test::Pong"}}]"#,
    )
    .unwrap();
    a_second_passes(&executor, visual);
    visual.simulate_keystrokes("cmd-alt-q");
    assert_eq!(counts.pongs.get(), 1);
    // The earlier binding and the default key are still bound.
    visual.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts.pings.get(), 2);
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 3);
}

#[gpui::test]
fn a_binding_the_file_loses_runs_nothing_and_the_default_keys_still_work(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context": "Shell", "bindings": {"cmd-shift-z": "keymap_test::Pong", "ctrl-a": "keymap_test::Pong"}}]"#,
    )
    .unwrap();

    let counts = Counts::new();
    let executor = cx.executor();
    let (visual, bound) = watch_user_keys(
        cx,
        &counts,
        vec![default_key("ctrl-a", Ping, Some("Shell"))],
        &path,
    );
    assert_eq!(bound, 2);
    visual.simulate_keystrokes("cmd-shift-z");
    visual.simulate_keystrokes("ctrl-a");
    // `ctrl-a` runs the user's action, not the default's.
    assert_eq!(counts.pongs.get(), 2);
    assert_eq!(counts.pings.get(), 0);

    // The file loses both bindings.
    fs::write(&path, "[]").unwrap();
    a_second_passes(&executor, visual);
    visual.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts.pongs.get(), 2);
    // `ctrl-a` is the default's again.
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 1);
}

#[gpui::test]
fn a_broken_edit_keeps_the_last_good_shortcuts_until_a_good_edit(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context": "Shell", "bindings": {"cmd-shift-z": "keymap_test::Pong"}}]"#,
    )
    .unwrap();

    let counts = Counts::new();
    let executor = cx.executor();
    let (visual, bound) = watch_user_keys(
        cx,
        &counts,
        vec![default_key("ctrl-a", Ping, Some("Shell"))],
        &path,
    );
    assert_eq!(bound, 1);
    visual.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts.pongs.get(), 1);

    // A broken edit keeps the last shortcuts loaded from the file.
    fs::write(&path, "not json").unwrap();
    a_second_passes(&executor, visual);
    visual.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts.pongs.get(), 2);
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 1);

    // A good edit replaces the kept shortcuts.
    fs::write(
        &path,
        r#"[{"context": "Shell", "bindings": {"cmd-shift-z": "keymap_test::Ping"}}]"#,
    )
    .unwrap();
    a_second_passes(&executor, visual);
    visual.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts.pings.get(), 2);
    assert_eq!(counts.pongs.get(), 2);
}

#[gpui::test]
fn a_file_that_becomes_a_json_object_keeps_the_last_good_shortcuts(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context": "Shell", "bindings": {"cmd-shift-z": "keymap_test::Pong", "ctrl-a": "keymap_test::Pong"}}]"#,
    )
    .unwrap();

    let counts = Counts::new();
    let executor = cx.executor();
    let (visual, bound) = watch_user_keys(
        cx,
        &counts,
        vec![default_key("ctrl-a", Ping, Some("Shell"))],
        &path,
    );
    assert_eq!(bound, 2);
    visual.simulate_keystrokes("cmd-shift-z");
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pongs.get(), 2);
    assert_eq!(counts.pings.get(), 0);

    // Valid JSON that is not an array keeps the last good shortcuts.
    fs::write(
        &path,
        r#"{"context": "Shell", "bindings": {"cmd-alt-q": "keymap_test::Ping"}}"#,
    )
    .unwrap();
    a_second_passes(&executor, visual);
    visual.simulate_keystrokes("cmd-shift-z");
    visual.simulate_keystrokes("ctrl-a");
    visual.simulate_keystrokes("cmd-alt-q");
    assert_eq!(counts.pongs.get(), 4);
    assert_eq!(counts.pings.get(), 0);

    // A valid empty array clears the user shortcuts and restores defaults.
    fs::write(&path, "[]").unwrap();
    a_second_passes(&executor, visual);
    visual.simulate_keystrokes("cmd-shift-z");
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pongs.get(), 4);
    assert_eq!(counts.pings.get(), 1);
}

#[cfg(unix)]
#[gpui::test]
fn a_file_that_cannot_be_read_keeps_the_last_good_shortcuts(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;

    let _guard = trace_lock();

    struct RestoreMode(PathBuf);
    impl Drop for RestoreMode {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o644));
        }
    }

    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context": "Shell", "bindings": {"cmd-shift-z": "keymap_test::Pong"}}]"#,
    )
    .unwrap();

    let counts = Counts::new();
    let executor = cx.executor();
    let (visual, bound) = watch_user_keys(
        cx,
        &counts,
        vec![default_key("ctrl-a", Ping, Some("Shell"))],
        &path,
    );
    assert_eq!(bound, 1);
    visual.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts.pongs.get(), 1);

    let _restore = RestoreMode(path.clone());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    // Root ignores mode 0o000; skip when the OS still allows reading.
    if fs::read(&path).is_ok() {
        return;
    }

    a_second_passes(&executor, visual);
    visual.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts.pongs.get(), 2);
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 1);
}

#[gpui::test]
fn a_layout_change_while_the_file_is_broken_keeps_the_last_good_shortcuts(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context": "Shell", "bindings": {"cmd-shift-z": "keymap_test::Pong"}}]"#,
    )
    .unwrap();

    let counts = Counts::new();
    let executor = cx.executor();
    let (visual, bound) = watch_user_keys(
        cx,
        &counts,
        vec![default_key("ctrl-a", Ping, Some("Shell"))],
        &path,
    );
    visual.update(|_, cx| watch_keyboard_layout(cx));
    assert_eq!(bound, 1);
    visual.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts.pongs.get(), 1);

    fs::write(&path, "not json").unwrap();
    a_second_passes(&executor, visual);
    visual.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts.pongs.get(), 2);

    visual.update(|_, cx| {
        layout_changed_with(cx, "test-layout-2", "Test Layout 2", Some(&[('a', 'q')]));
    });
    visual.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts.pongs.get(), 3);
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 1);
}

#[gpui::test]
fn deleting_the_file_leaves_the_defaults_alone(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context": "Shell", "bindings": {"cmd-shift-z": "keymap_test::Pong", "ctrl-a": "keymap_test::Pong"}}]"#,
    )
    .unwrap();

    let counts = Counts::new();
    let executor = cx.executor();
    let (visual, bound) = watch_user_keys(
        cx,
        &counts,
        vec![default_key("ctrl-a", Ping, Some("Shell"))],
        &path,
    );
    assert_eq!(bound, 2);
    visual.simulate_keystrokes("ctrl-a");
    // `ctrl-a` runs the user's action, not the default's.
    assert_eq!(counts.pongs.get(), 1);

    fs::remove_file(&path).unwrap();
    a_second_passes(&executor, visual);
    visual.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts.pongs.get(), 1);
    // `ctrl-a` is the default's again.
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 1);
}

#[gpui::test]
fn a_check_that_finds_nothing_new_binds_nothing_again(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context": "Shell", "bindings": {"ctrl-p": "keymap_test::Pong"}}]"#,
    )
    .unwrap();

    let counts = Counts::new();
    let executor = cx.executor();
    let (visual, bound) = watch_user_keys(
        cx,
        &counts,
        vec![
            default_key("ctrl-a", Ping, Some("Shell")),
            default_key("ctrl-b", Pong, Some("Shell")),
        ],
        &path,
    );
    assert_eq!(bound, 1);
    let count = visual.update(|_, cx| cx.key_bindings().borrow().bindings().count());
    for _ in 0..3 {
        a_second_passes(&executor, visual);
    }
    let after = visual.update(|_, cx| cx.key_bindings().borrow().bindings().count());
    assert_eq!(count, after);
    // The keys are as they were.
    visual.simulate_keystrokes("ctrl-p");
    assert_eq!(counts.pongs.get(), 1);
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 1);
}

// Serializes all tests in this binary so thread-local tracing capture never
// races with uncaptured callsites or interest-cache rebuilds.
static TRACE_LOCK: Mutex<()> = Mutex::new(());

fn trace_lock() -> MutexGuard<'static, ()> {
    TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn step_until_file_checked(
    executor: &gpui::BackgroundExecutor,
    trace: &PollTrace,
    path: &Path,
) -> CheckedPoll {
    let before = trace.checked_len();
    for _ in 0..64 {
        if !executor.tick() {
            break;
        }
        let events = trace.events.lock().unwrap();
        if let Some(found) = events.checked[before..]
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
fn a_shortcut_edit_racing_a_poll_is_applied_once(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(&path, "[]").unwrap();

    let counts = Counts::new();
    let executor = cx.executor();
    let _dispatcher = DispatcherGuard::install(&executor);
    let (visual, _) = watch_user_keys(
        cx,
        &counts,
        vec![default_key("ctrl-a", Ping, Some("Shell"))],
        &path,
    );
    visual.run_until_parked();

    let trace = PollTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();

        // An external change is on disk when the poll begins reading.
        fs::write(
            &path,
            r#"[{"context": "Shell", "bindings": {"cmd-shift-z": "keymap_test::Pong"}}]"#,
        )
        .unwrap();
        let reloads_before = trace.reloads();
        let checked_before = trace.checked_count(&path);

        assert!(
            executor
                .dispatcher()
                .as_test()
                .unwrap()
                .advance_clock_to_next_timer()
        );
        let checked = step_until_file_checked(&executor, &trace, &path);
        assert_eq!(
            checked.on_main_thread,
            Some(false),
            "keymap.json poll read must run off the UI thread"
        );

        // Before the stale poll commits, a shortcut edit writes over the file.
        let outcome = visual.update(|_, cx| {
            change_shortcut(
                cx,
                &path,
                ShortcutChange::Set {
                    action: "keymap_test::Ping".to_owned(),
                    context: Some("Shell".to_owned()),
                    keys: "ctrl-y".to_owned(),
                    replacing: None,
                },
            )
        });
        assert_eq!(outcome, Ok(ChangeOutcome::Written));

        // The stale poll finishes and must be discarded without reloading.
        visual.run_until_parked();
        assert_eq!(
            trace.reloads(),
            reloads_before,
            "the stale read must be discarded after change_shortcut"
        );
        assert_eq!(trace.checked_count(&path), checked_before + 1);
        visual.simulate_keystrokes("cmd-shift-z");
        visual.simulate_keystrokes("ctrl-y");
        assert_eq!(counts.pongs.get(), 0);
        assert_eq!(counts.pings.get(), 0);

        // The next tick applies both the external edit and the shortcut edit once.
        a_second_passes(&executor, visual);
        assert_eq!(
            trace.reloads(),
            reloads_before + 1,
            "the shortcut edit must be applied on the next tick without being marked already applied"
        );
        visual.simulate_keystrokes("cmd-shift-z");
        assert_eq!(counts.pongs.get(), 1);
        visual.simulate_keystrokes("ctrl-y");
        assert_eq!(counts.pings.get(), 1);
        visual.simulate_keystrokes("ctrl-a");
        assert_eq!(counts.pings.get(), 2);

        // An idle tick afterwards does not reload again.
        a_second_passes(&executor, visual);
        assert_eq!(trace.reloads(), reloads_before + 1);
    });
}

#[gpui::test]
fn a_broken_edit_then_a_valid_edit_applies_the_valid_one(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    let valid_a = r#"[{"context": "Shell", "bindings": {"cmd-shift-z": "keymap_test::Pong"}}]"#;
    let valid_b = r#"[{"context": "Shell", "bindings": {"cmd-shift-z": "keymap_test::Ping"}}]"#;
    fs::write(&path, valid_a).unwrap();

    let counts = Counts::new();
    let executor = cx.executor();
    cx.update(|cx| {
        cx.bind_keys([gpui::KeyBinding::new("ctrl-f", Pong, Some("Shell"))]);
    });
    let (visual, bound) = watch_user_keys(
        cx,
        &counts,
        vec![default_key("ctrl-a", Ping, Some("Shell"))],
        &path,
    );
    assert_eq!(bound, 1);
    visual.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts.pongs.get(), 1);
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 1);
    visual.simulate_keystrokes("ctrl-f");
    assert_eq!(counts.pongs.get(), 2);
    visual.read(|cx| assert!(keymap_problems(cx).file.is_none()));

    // A broken edit keeps the last good, default, and foreign bindings and reports the error.
    fs::write(&path, "not json").unwrap();
    a_second_passes(&executor, visual);
    visual.read(|cx| assert!(keymap_problems(cx).file.is_some()));
    visual.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts.pongs.get(), 3);
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 2);
    visual.simulate_keystrokes("ctrl-f");
    assert_eq!(counts.pongs.get(), 4);

    // A second idle tick with the same broken file keeps the same state.
    a_second_passes(&executor, visual);
    visual.read(|cx| assert!(keymap_problems(cx).file.is_some()));
    visual.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts.pongs.get(), 5);

    // A valid edit replaces the bindings, keeps default and foreign, and clears the error.
    fs::write(&path, valid_b).unwrap();
    a_second_passes(&executor, visual);
    visual.read(|cx| {
        let problems = keymap_problems(cx);
        assert!(problems.file.is_none(), "{problems:#?}");
        assert!(problems.entries.is_empty(), "{problems:#?}");
    });
    visual.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts.pings.get(), 3);
    assert_eq!(counts.pongs.get(), 5);
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 4);
    visual.simulate_keystrokes("ctrl-f");
    assert_eq!(counts.pongs.get(), 6);

    // Restoring the exact previous valid bytes after another broken edit clears the error too.
    fs::write(&path, "{").unwrap();
    a_second_passes(&executor, visual);
    visual.read(|cx| assert!(keymap_problems(cx).file.is_some()));

    fs::write(&path, valid_b).unwrap();
    a_second_passes(&executor, visual);
    visual.read(|cx| assert!(keymap_problems(cx).file.is_none()));
    visual.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts.pings.get(), 5);
    visual.simulate_keystrokes("ctrl-f");
    assert_eq!(counts.pongs.get(), 7);
}

#[gpui::test]
fn the_keymap_is_read_once_per_changed_tick(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(&path, "[]").unwrap();

    let counts = Counts::new();
    let executor = cx.executor();
    let _dispatcher = DispatcherGuard::install(&executor);
    let (visual, _) = watch_user_keys(
        cx,
        &counts,
        vec![default_key("ctrl-a", Ping, Some("Shell"))],
        &path,
    );
    visual.run_until_parked();

    let trace = PollTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();

        let bytes_b = r#"[{"context": "Shell", "bindings": {"cmd-shift-z": "keymap_test::Pong"}}]"#;
        let bytes_c = r#"[{"context": "Shell", "bindings": {"cmd-alt-q": "keymap_test::Ping"}}]"#;
        fs::write(&path, bytes_b).unwrap();
        let checked_before = trace.checked_count(&path);
        let reloads_before = trace.reloads();

        assert!(
            executor
                .dispatcher()
                .as_test()
                .unwrap()
                .advance_clock_to_next_timer()
        );
        let checked = step_until_file_checked(&executor, &trace, &path);
        assert_eq!(
            checked.on_main_thread,
            Some(false),
            "keymap.json poll read must run off the UI thread"
        );

        // Overwrite the file after the poll's read and before keymap-reload runs.
        // If reload reads the file a second time, it will bind C instead of B.
        fs::write(&path, bytes_c).unwrap();
        visual.run_until_parked();

        assert_eq!(
            trace.checked_count(&path),
            checked_before + 1,
            "expected exactly one read on a changed tick"
        );
        assert_eq!(trace.reloads(), reloads_before + 1);
        visual.simulate_keystrokes("cmd-shift-z");
        assert_eq!(
            counts.pongs.get(),
            1,
            "keymap-reload must bind the bytes captured by the background read, not re-read the file"
        );
        visual.simulate_keystrokes("cmd-alt-q");
        assert_eq!(
            counts.pings.get(),
            0,
            "bytes written after the poll read must wait for the next tick"
        );

        // The next tick reads and applies C.
        a_second_passes(&executor, visual);
        assert_eq!(trace.checked_count(&path), checked_before + 2);
        assert_eq!(trace.reloads(), reloads_before + 2);
        visual.simulate_keystrokes("cmd-alt-q");
        assert_eq!(counts.pings.get(), 1);
        visual.simulate_keystrokes("cmd-shift-z");
        assert_eq!(counts.pongs.get(), 1);
        visual.simulate_keystrokes("ctrl-a");
        assert_eq!(counts.pings.get(), 2);
    });
}

type BindingSummary = (Vec<String>, Option<String>, &'static str, Option<String>);

fn live_binding_summaries(cx: &gpui::App) -> Vec<BindingSummary> {
    cx.key_bindings()
        .borrow()
        .bindings()
        .map(|binding| {
            let keys = binding
                .keystrokes()
                .iter()
                .map(|key| key.key().to_owned())
                .collect();
            let context = binding.predicate().map(|predicate| predicate.to_string());
            let action = binding.action().name();
            let payload = binding
                .action()
                .as_any()
                .downcast_ref::<WithPayload>()
                .map(|with_payload| with_payload.value.clone());
            (keys, context, action, payload)
        })
        .collect()
}

fn map_bracket(keystroke: gpui::Keystroke, use_key_equivalents: bool) -> gpui::KeybindingKeystroke {
    let mut binding = gpui::KeybindingKeystroke::from_keystroke(keystroke);
    if use_key_equivalents && binding.key() == "[" {
        binding.set_key("ö".into());
    }
    binding
}

#[gpui::test]
fn direct_binding_survives_registration_reload_and_mapper_rebuild(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context":"Shell","bindings":{"ctrl-u":["keymap_test::WithPayload",{"value":"user"}]}}]"#,
    )
    .unwrap();

    let direct_entry = (
        vec!["[".to_owned()],
        Some("Shell".to_owned()),
        "keymap_test::WithPayload",
        Some("direct".to_owned()),
    );
    let shell_entry = |key: &str| {
        (
            vec![key.to_owned()],
            Some("Shell".to_owned()),
            "keymap_test::Ping",
            None,
        )
    };
    let ui_entry = (
        vec!["i".to_owned()],
        Some("Shell".to_owned()),
        "keymap_test::Pong",
        None,
    );
    let ext_entry = (
        vec!["e".to_owned()],
        Some("Shell".to_owned()),
        "keymap_test::Ping",
        None,
    );
    let user_entry = |key: &str, value: &str| {
        (
            vec![key.to_owned()],
            Some("Shell".to_owned()),
            "keymap_test::WithPayload",
            Some(value.to_owned()),
        )
    };

    cx.update(|cx| {
        cx.bind_keys([gpui::KeyBinding::new(
            "ctrl-[",
            WithPayload {
                value: "direct".into(),
            },
            Some("Shell"),
        )]);
        assert_eq!(load_user_keymap(cx, &path), 1);
        watch_user_keymap(cx, path.clone());
        assert_eq!(
            live_binding_summaries(cx),
            vec![direct_entry.clone(), user_entry("u", "user")]
        );

        register_bindings(
            cx,
            vec![BindingSpec::new(
                "ctrl-[",
                Box::new(Ping),
                Some("Shell"),
                BindingSource::Shell,
            )],
        );
        assert_eq!(
            live_binding_summaries(cx),
            vec![
                shell_entry("["),
                direct_entry.clone(),
                user_entry("u", "user"),
            ]
        );

        register_bindings(
            cx,
            vec![BindingSpec::new(
                "ctrl-i",
                Box::new(Pong),
                Some("Shell"),
                BindingSource::Ui,
            )],
        );
        assert_eq!(
            live_binding_summaries(cx),
            vec![
                shell_entry("["),
                ui_entry.clone(),
                direct_entry.clone(),
                user_entry("u", "user"),
            ]
        );

        register_bindings(
            cx,
            vec![BindingSpec::new(
                "ctrl-e",
                Box::new(Ping),
                Some("Shell"),
                BindingSource::Extension("ext".into()),
            )],
        );
        assert_eq!(
            live_binding_summaries(cx),
            vec![
                shell_entry("["),
                ui_entry.clone(),
                ext_entry.clone(),
                direct_entry.clone(),
                user_entry("u", "user"),
            ]
        );
    });
    cx.run_until_parked();

    fs::write(
        &path,
        r#"[{"context":"Shell","bindings":{"ctrl-v":["keymap_test::WithPayload",{"value":"user-reloaded"}]}}]"#,
    )
    .unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.update(|cx| {
        assert_eq!(
            live_binding_summaries(cx),
            vec![
                shell_entry("["),
                ui_entry.clone(),
                ext_entry.clone(),
                direct_entry.clone(),
                user_entry("v", "user-reloaded"),
            ]
        );

        rebuild_bindings_with_mapper(cx, &map_bracket);
        assert_eq!(
            live_binding_summaries(cx),
            vec![
                shell_entry("ö"),
                ui_entry,
                ext_entry,
                direct_entry,
                user_entry("v", "user-reloaded"),
            ]
        );
    });
}

#[gpui::test]
fn direct_copy_of_extension_registered_after_survives_in_place(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context":"Shell","bindings":{"ctrl-u":"keymap_test::Pong"}}]"#,
    )
    .unwrap();

    let copy = (
        vec!["k".to_owned()],
        Some("Shell".to_owned()),
        "keymap_test::WithPayload",
        Some("same".to_owned()),
    );
    let other_direct = (
        vec!["d".to_owned()],
        Some("Shell".to_owned()),
        "keymap_test::Ping",
        None,
    );
    let user_marker = (
        vec!["u".to_owned()],
        Some("Shell".to_owned()),
        "keymap_test::Pong",
        None,
    );

    cx.update(|cx| {
        register_bindings(
            cx,
            vec![BindingSpec::new(
                "ctrl-k",
                Box::new(WithPayload {
                    value: "same".into(),
                }),
                Some("Shell"),
                BindingSource::Extension("ext".into()),
            )],
        );
        assert_eq!(load_user_keymap(cx, &path), 1);
        cx.bind_keys([
            gpui::KeyBinding::new(
                "ctrl-k",
                WithPayload {
                    value: "same".into(),
                },
                Some("Shell"),
            ),
            gpui::KeyBinding::new("ctrl-d", Ping, Some("Shell")),
        ]);

        rebuild_bindings(cx);
        assert_eq!(
            live_binding_summaries(cx),
            vec![copy.clone(), copy, other_direct, user_marker]
        );
    });
}

#[gpui::test]
fn direct_copy_of_extension_registered_before_survives_in_place(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context":"Shell","bindings":{"ctrl-u":"keymap_test::Pong"}}]"#,
    )
    .unwrap();

    let copy = (
        vec!["k".to_owned()],
        Some("Shell".to_owned()),
        "keymap_test::WithPayload",
        Some("same".to_owned()),
    );
    let other_direct = (
        vec!["d".to_owned()],
        Some("Shell".to_owned()),
        "keymap_test::Ping",
        None,
    );
    let user_marker = (
        vec!["u".to_owned()],
        Some("Shell".to_owned()),
        "keymap_test::Pong",
        None,
    );

    cx.update(|cx| {
        cx.bind_keys([
            gpui::KeyBinding::new(
                "ctrl-k",
                WithPayload {
                    value: "same".into(),
                },
                Some("Shell"),
            ),
            gpui::KeyBinding::new("ctrl-d", Ping, Some("Shell")),
        ]);
        register_bindings(
            cx,
            vec![BindingSpec::new(
                "ctrl-k",
                Box::new(WithPayload {
                    value: "same".into(),
                }),
                Some("Shell"),
                BindingSource::Extension("ext".into()),
            )],
        );
        assert_eq!(load_user_keymap(cx, &path), 1);

        rebuild_bindings(cx);
        assert_eq!(
            live_binding_summaries(cx),
            vec![copy.clone(), copy, other_direct, user_marker]
        );
    });
}

#[gpui::test]
fn direct_copy_of_user_registered_after_survives_in_place(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context":"Shell","bindings":{"ctrl-k":["keymap_test::WithPayload",{"value":"same"}]}}]"#,
    )
    .unwrap();

    let ext_marker = (
        vec!["e".to_owned()],
        Some("Shell".to_owned()),
        "keymap_test::Pong",
        None,
    );
    let copy = (
        vec!["k".to_owned()],
        Some("Shell".to_owned()),
        "keymap_test::WithPayload",
        Some("same".to_owned()),
    );
    let other_direct = (
        vec!["d".to_owned()],
        Some("Shell".to_owned()),
        "keymap_test::Ping",
        None,
    );

    cx.update(|cx| {
        register_bindings(
            cx,
            vec![BindingSpec::new(
                "ctrl-e",
                Box::new(Pong),
                Some("Shell"),
                BindingSource::Extension("ext".into()),
            )],
        );
        assert_eq!(load_user_keymap(cx, &path), 1);
        cx.bind_keys([
            gpui::KeyBinding::new(
                "ctrl-k",
                WithPayload {
                    value: "same".into(),
                },
                Some("Shell"),
            ),
            gpui::KeyBinding::new("ctrl-d", Ping, Some("Shell")),
        ]);

        rebuild_bindings(cx);
        assert_eq!(
            live_binding_summaries(cx),
            vec![ext_marker, copy.clone(), other_direct, copy]
        );
    });
}

#[gpui::test]
fn direct_copy_of_user_registered_before_survives_in_place(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context":"Shell","bindings":{"ctrl-k":["keymap_test::WithPayload",{"value":"same"}]}}]"#,
    )
    .unwrap();

    let ext_marker = (
        vec!["e".to_owned()],
        Some("Shell".to_owned()),
        "keymap_test::Pong",
        None,
    );
    let copy = (
        vec!["k".to_owned()],
        Some("Shell".to_owned()),
        "keymap_test::WithPayload",
        Some("same".to_owned()),
    );
    let other_direct = (
        vec!["d".to_owned()],
        Some("Shell".to_owned()),
        "keymap_test::Ping",
        None,
    );

    cx.update(|cx| {
        register_bindings(
            cx,
            vec![BindingSpec::new(
                "ctrl-e",
                Box::new(Pong),
                Some("Shell"),
                BindingSource::Extension("ext".into()),
            )],
        );
        cx.bind_keys([
            gpui::KeyBinding::new(
                "ctrl-k",
                WithPayload {
                    value: "same".into(),
                },
                Some("Shell"),
            ),
            gpui::KeyBinding::new("ctrl-d", Ping, Some("Shell")),
        ]);
        assert_eq!(load_user_keymap(cx, &path), 1);

        rebuild_bindings(cx);
        assert_eq!(
            live_binding_summaries(cx),
            vec![ext_marker, copy.clone(), other_direct, copy]
        );
    });
}
