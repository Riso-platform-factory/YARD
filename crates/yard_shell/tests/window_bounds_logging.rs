#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, TestAppContext, px};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell::{saved_window_bounds, track_window_bounds};

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-window-bounds-logging-{}-{}-{nanos:x}",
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

fn collect_stacks(trace: &Trace) -> Vec<Vec<String>> {
    let groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|group| (group.id, group)).collect();
    groups
        .iter()
        .filter(|group| {
            group.target.starts_with("yard_shell") || group.target.starts_with("yard_paths")
        })
        .map(|group| {
            let mut stack = vec![trace_text::group_label(
                group,
                trace_text::GroupFormat::NAME_STRIP_ALL_PATHS,
            )];
            let mut parent = group.parent;
            while let Some(id) = parent {
                let Some(ancestor) = by_id.get(&id) else {
                    break;
                };
                stack.push(trace_text::group_label(
                    ancestor,
                    trace_text::GroupFormat::NAME_STRIP_ALL_PATHS,
                ));
                parent = ancestor.parent;
            }
            stack.reverse();
            stack
        })
        .collect()
}

fn write_saved(file: &Path, display: &str, state: &str, bounds: gpui::Bounds<gpui::Pixels>) {
    fs::write(
        file,
        json!({
            "version": 1,
            "display": display,
            "bounds": {
                "state": state,
                "x": f64::from(bounds.origin.x),
                "y": f64::from(bounds.origin.y),
                "width": f64::from(bounds.size.width),
                "height": f64::from(bounds.size.height),
            },
        })
        .to_string(),
    )
    .unwrap();
}

// A restore is `window-bounds-restore{file}` ending in `debug` `restored
// {state, display}`; a save is `window-bounds-save{state}` holding foundation
// 6's `file-write{path}`.
#[gpui::test]
fn window_bounds_log_their_groups(cx: &mut TestAppContext) {
    let (lines, stacks) = yard_log_capture::capture_logs(|trace| {
        let temp = TempDir::new();
        let file = temp.path().join("window.json");
        let mut app = cx.new_app();
        let display_uuid = app.update(|cx| {
            cx.displays()
                .into_iter()
                .next()
                .unwrap()
                .uuid()
                .unwrap()
                .to_string()
        });
        write_saved(
            &file,
            &display_uuid,
            "windowed",
            gpui::Bounds::new(
                gpui::point(px(120.), px(80.)),
                gpui::size(px(1024.), px(768.)),
            ),
        );
        let restored = app.update(|cx| saved_window_bounds(cx, &file));
        assert!(restored.is_some(), "a valid saved file was not restored");

        let window = {
            let __yard_open = app.update(|cx| {
                cx.open_window(
                    gpui::WindowOptions {
                        window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                            gpui::point(px(100.), px(60.)),
                            gpui::size(px(800.), px(600.)),
                        ))),
                        ..Default::default()
                    },
                    |_, cx| cx.new(|_| gpui::Empty),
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
        };
        let any_window = gpui::AnyWindowHandle::from(window);
        let track_file = file.clone();
        any_window
            .update(&mut app, move |_, window, cx| {
                track_window_bounds(window, cx, track_file)
            })
            .unwrap();
        any_window
            .update(&mut app, |_, window, _| window.activate_window())
            .unwrap();
        app.run_until_parked();
        app.simulate_window_resize(any_window, gpui::size(px(900.), px(650.)));
        app.executor().advance_clock(Duration::from_millis(150));

        let lines = trace_text::collect_lines(
            trace,
            &trace_text::LineOptions {
                targets: &["yard_shell", "yard_paths"],
                min_level: tracing::Level::DEBUG,
                group: trace_text::GroupFormat::NAME_STRIP_ALL_PATHS,
                fields: trace_text::FieldFormat::STRIP_ALL_PATHS,
                message_quotes: trace_text::Quotes::StripAll,
                records: Some(trace_text::RecordFilter {
                    targets: &["yard_shell", "yard_paths"],
                    min_level: log::Level::Debug,
                    levels: trace_text::RecordLevels::Standard,
                    message_quotes: trace_text::Quotes::StripAll,
                }),
            },
        );
        (lines, collect_stacks(trace))
    });

    assert!(
        stacks.iter().any(|stack| stack.last().is_some_and(|label| {
            label.starts_with("window-bounds-restore") && label.contains("file=window.json")
        })),
        "missing window-bounds-restore{{file=window.json}}: {stacks:#?}"
    );
    assert!(
        lines.iter().any(|line| {
            line.starts_with("window-bounds-restore")
                && line.contains("file=window.json")
                && line.contains(": DEBUG")
                && line.contains("restored")
                && line.contains("state=windowed")
                && line.contains("display=")
        }),
        "missing `restored {{state, display}}` inside window-bounds-restore: {lines:#?}"
    );
    assert!(
        stacks.iter().any(|stack| {
            stack.last().is_some_and(|label| {
                label.starts_with("file-write") && label.contains("path=window.json")
            }) && stack[..stack.len() - 1].iter().any(|label| {
                label.starts_with("window-bounds-save") && label.contains("state=windowed")
            })
        }),
        "missing file-write{{path=window.json}} inside window-bounds-save{{state=windowed}}: {stacks:#?}"
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.contains(": WARN") || line.contains(": ERROR")),
        "a clean restore and save logged a problem: {lines:#?}"
    );
}
