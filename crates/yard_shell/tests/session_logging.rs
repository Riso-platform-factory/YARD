#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell as shell;
use yard_shell::{SessionWindow, new_session_shell, saved_session, track_session};

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-session-logging-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn is_session_target(target: &str) -> bool {
    target.starts_with("yard_shell")
        || target.starts_with("yard_paths")
        || target.starts_with("yard_migrate")
}

fn group_label(group: &TraceGroup) -> String {
    trace_text::group_label(group, trace_text::GroupFormat::NAME_PATHS)
}

fn warnings(trace: &Trace) -> Vec<(String, String)> {
    trace
        .records()
        .into_iter()
        .filter(|record| is_session_target(&record.target) && record.level == log::Level::Warn)
        .map(|record| (record.target, record.message))
        .collect()
}

fn errors(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| is_session_target(&record.target) && record.level == log::Level::Error)
        .map(|record| record.message)
        .collect()
}

fn collect_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell", "yard_paths"],
            min_level: tracing::Level::DEBUG,
            group: trace_text::GroupFormat::NAME_PATHS,
            fields: trace_text::FieldFormat::KEEP_PATHS,
            message_quotes: trace_text::Quotes::Keep,
            records: Some(trace_text::RecordFilter {
                targets: &["yard_shell", "yard_paths", "yard_migrate"],
                min_level: log::Level::Debug,
                levels: trace_text::RecordLevels::Standard,
                message_quotes: trace_text::Quotes::Keep,
            }),
        },
    )
}

fn collect_stacks(trace: &Trace) -> Vec<Vec<String>> {
    let groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|group| (group.id, group)).collect();
    groups
        .iter()
        .filter(|group| {
            group.target.starts_with("yard_shell") || group.target.starts_with("yard_paths")
        })
        .map(|group| {
            let mut stack = vec![group_label(group)];
            let mut parent = group.parent;
            while let Some(id) = parent {
                let Some(ancestor) = by_id.get(&id) else {
                    break;
                };
                stack.push(group_label(ancestor));
                parent = ancestor.parent;
            }
            stack.reverse();
            stack
        })
        .collect()
}

// A card fills the zone its container gives it and is found as `CARD-<node>`.
struct Card {
    node: String,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
    }
}

// `host` registers `tour.card` and places the default `yard.row` of three
// cards.
fn extension(app: &mut TestAppContext) -> shell::Extension {
    app.update(|cx| {
        yard_ui::init(cx);
        let host = shell::Extension::new(cx, "tour").unwrap();
        host.register(cx, "tour.card", &[], |node, _, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
            })
            .into()
        });
        host.place_root(cx, "root", "yard.row");
        for node in ["a", "b", "c"] {
            host.place(cx, node, "tour.card", "root", "children");
        }
        host
    })
}

fn open(app: &mut TestAppContext) -> gpui::WindowHandle<shell::Shell> {
    {
        let __yard_open =
            app.update(|cx| cx.open_window(gpui::WindowOptions::default(), shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        app.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        app.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    }
}

// The window the startup opens for `saved`: a root built by
// `new_session_shell` on a window with the saved bounds and display.
fn reopen(app: &mut TestAppContext, saved: &SessionWindow) -> gpui::WindowHandle<shell::Shell> {
    {
        let __yard_open = app.update(|cx| {
            let saved = saved.clone();
            cx.open_window(
                gpui::WindowOptions {
                    window_bounds: saved.bounds,
                    display_id: saved.display,
                    ..Default::default()
                },
                move |window, cx| new_session_shell(window, cx, &saved),
            )
        });
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        app.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        app.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    }
}

fn activate(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) {
    window
        .update(app, |_, window, _| window.activate_window())
        .unwrap();
    app.run_until_parked();
}

// The changes made so far reach the file: deferred layout work runs, the
// 100 ms wait of a save passes, and the write itself finishes.
fn settle(app: &mut TestAppContext) {
    app.run_until_parked();
    app.executor().advance_clock(Duration::from_millis(200));
    app.run_until_parked();
}

#[gpui::test]
fn session_logging_covers_the_contract_rows(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let file = temp.path().join("session.json");
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();

        // No file: `session-restore` inside `app-startup` ends
        // `no saved session`.
        let mark = collect_lines(trace).len();
        let stacks_mark = collect_stacks(trace).len();
        {
            let _startup = tracing::info_span!("app-startup").entered();
            assert!(app.update(|cx| saved_session(cx, &file)).is_none());
        }
        let lines = collect_lines(trace)[mark..].to_vec();
        assert!(
            lines.contains(
                &"session-restore file=session.json: DEBUG message=no saved session".to_string()
            ),
            "missing `no saved session` in {lines:#?}"
        );
        let stacks = collect_stacks(trace)[stacks_mark..].to_vec();
        assert!(
            stacks.contains(&vec![
                "app-startup".to_string(),
                "session-restore file=session.json".to_string(),
            ]),
            "session-restore was not inside app-startup: {stacks:#?}"
        );

        // A file that cannot be read ends the same group with the `WARN`.
        fs::write(&file, "this is not json").unwrap();
        let mark = collect_lines(trace).len();
        let before = warnings(trace).len();
        {
            let _startup = tracing::info_span!("app-startup").entered();
            assert!(app.update(|cx| saved_session(cx, &file)).is_none());
        }
        let warns = warnings(trace);
        let new_warns = &warns[before..];
        assert_eq!(
            new_warns.len(),
            1,
            "expected exactly one WARN from yard_migrate and zero from yard_shell: {new_warns:?}"
        );
        assert!(
            new_warns[0].0.starts_with("yard_migrate"),
            "expected WARN from yard_migrate, got: {new_warns:?}"
        );
        assert!(
            !new_warns
                .iter()
                .any(|(target, _)| target.starts_with("yard_shell")),
            "unexpected duplicate WARN from yard_shell: {new_warns:?}"
        );
        let lines = collect_lines(trace)[mark..].to_vec();
        let restore_warns: Vec<_> = lines
            .iter()
            .filter(|line| {
                line.starts_with("session-restore file=session.json") && line.contains(": WARN")
            })
            .collect();
        assert_eq!(
            restore_warns.len(),
            1,
            "expected exactly one WARN inside session-restore (from yard_migrate, no duplicate from yard_shell): {lines:#?}"
        );

        // A run of two windows: a save is `session-save{windows}` holding
        // `file-write{path}`.
        assert!(!file.exists());
        assert_eq!(
            fs::read_to_string(file.with_file_name("session.json.corrupt.bak")).unwrap(),
            "this is not json"
        );
        let host = extension(&mut app);
        app.update(|cx| track_session(cx, file.clone()));
        let first = open(&mut app);
        activate(first, &mut app);
        gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        let second = open(&mut app);
        activate(second, &mut app);
        gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "b", true)
            })
            .unwrap();

        let stacks_mark = collect_stacks(trace).len();
        settle(&mut app);
        let stacks = collect_stacks(trace)[stacks_mark..].to_vec();
        assert!(
            stacks.iter().any(|stack| {
                stack.ends_with(&[
                    "session-save windows=2".to_string(),
                    "file-write path=session.json".to_string(),
                ])
            }),
            "missing `session-save windows=2` holding `file-write`: {stacks:#?}"
        );

        // The next start: `session-restore` inside `app-startup` ends
        // `restored {windows}`.
        let mut restart = cx.new_app();
        extension(&mut restart);
        let mark = collect_lines(trace).len();
        let stacks_mark = collect_stacks(trace).len();
        let saved = {
            let _startup = tracing::info_span!("app-startup").entered();
            restart
                .update(|cx| saved_session(cx, &file))
                .expect("a saved session")
        };
        let lines = collect_lines(trace)[mark..].to_vec();
        assert!(
            lines.contains(
                &"session-restore file=session.json: DEBUG message=restored windows=2".to_string()
            ),
            "missing `restored windows=2` in {lines:#?}"
        );
        let stacks = collect_stacks(trace)[stacks_mark..].to_vec();
        assert!(
            stacks.contains(&vec![
                "app-startup".to_string(),
                "session-restore file=session.json".to_string(),
            ]),
            "session-restore was not inside app-startup: {stacks:#?}"
        );

        // Each window opened from the session: its `window-open`, with
        // `window{id}` and `layout-restore` inside it, as for the main
        // window.
        let stacks_mark = collect_stacks(trace).len();
        {
            let _open = tracing::info_span!("window-open").entered();
            for window in &saved {
                reopen(&mut restart, window);
            }
        }
        let stacks = collect_stacks(trace)[stacks_mark..].to_vec();
        let reopened = stacks
            .iter()
            .filter(|stack| {
                let open = stack
                    .iter()
                    .position(|label| label.starts_with("window-open"));
                let id = stack
                    .iter()
                    .position(|label| label.starts_with("window id="));
                let restore = stack
                    .iter()
                    .position(|label| label.starts_with("layout-restore"));
                matches!(
                    (open, id, restore),
                    (Some(open), Some(id), Some(restore)) if open < id && id < restore
                )
            })
            .count();
        assert_eq!(
            reopened,
            saved.len(),
            "a session window's layout-restore was not inside window{{id}} in window-open: {stacks:#?}"
        );

        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}
