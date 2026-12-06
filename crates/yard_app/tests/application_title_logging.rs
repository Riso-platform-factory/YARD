#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "support/keyboard_layout_trace.rs"]
mod capture;
#[allow(dead_code)]
#[path = "support/window_sizes.rs"]
mod support;

use futures::FutureExt as _;
use gpui::{TestAppContext, VisualTestContext};
use std::{
    fs,
    sync::{Mutex, Once},
};
use support::{Fixture, application};

const STARTUP_TITLE: &str = "Private startup title J7K2XF";
const CHANGED_TITLE: &str = "Private changed title M4R8WD";
const OPENED_TITLE: &str = "Private opened title V9D3GW";
const RENAMED_TITLE: &str = "Private extension title S8N2QZ";
const NUL_OPEN_TOKEN: &str = "nul-open-K5P1";
const NUL_OPEN_TITLE: &str = "Private\0nul-open-K5P1";
const NUL_RENAMED_TOKEN: &str = "nul-rename-Q8T4";
const NUL_RENAMED_TITLE: &str = "Private\0nul-rename-Q8T4";
const NUL_APP_TOKEN: &str = "nul-app-W2H6";
const NUL_APP_TITLE: &str = "Private\0nul-app-W2H6";
static DIAGNOSTICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Logger;

impl log::Log for Logger {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        DIAGNOSTICS.lock().unwrap().push(format!("{record:?}"));
    }

    fn flush(&self) {}
}

#[gpui::test(iterations = 20)]
fn window_titles_stay_out_of_both_logs_and_the_saved_session(root: &mut TestAppContext) {
    static LOG_INIT: Once = Once::new();
    LOG_INIT.call_once(|| {
        log::set_logger(&Logger).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
    });
    DIAGNOSTICS.lock().unwrap().clear();
    let fixture = Fixture::new();
    let cx = root.new_app();
    let app = application();
    let session_file = fixture.paths.session_file();
    let trace = capture::Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        let (extension, window) = cx.update(|cx| {
            let extension = fixture.init(cx, app);
            yard_app::dev::install_options_opener(cx, app, &fixture.paths);
            yard_shell::set_window_title(cx, STARTUP_TITLE);
            yard_app::open_initial_windows(cx, app, &fixture.paths);
            (extension, cx.windows()[0])
        });
        cx.run_until_parked();
        let mut visual = VisualTestContext::from_window(window, &cx);
        assert_eq!(visual.window_title().as_deref(), Some(STARTUP_TITLE));
        cx.update(|cx| yard_shell::set_window_title(cx, CHANGED_TITLE));
        cx.run_until_parked();
        assert_eq!(visual.window_title().as_deref(), Some(CHANGED_TITLE));

        let pending = cx.update(|cx| {
            extension
                .open_window(
                    cx,
                    yard_shell::WindowOptions {
                        title: Some(OPENED_TITLE.into()),
                        ..Default::default()
                    },
                )
                .unwrap()
        });
        cx.run_until_parked();
        let opened = pending.now_or_never().expect("opening completed").unwrap();
        let mut opened = VisualTestContext::from_window(opened, &cx);
        assert_eq!(opened.window_title().as_deref(), Some(OPENED_TITLE));
        opened.update(|window, cx| {
            extension.set_window_title(window, RENAMED_TITLE, cx);
            extension.set_window_title(window, NUL_RENAMED_TITLE, cx);
        });
        assert_eq!(opened.window_title().as_deref(), Some(RENAMED_TITLE));
        let invalid = cx.update(|cx| {
            yard_shell::set_window_title(cx, NUL_APP_TITLE);
            extension.open_window(
                cx,
                yard_shell::WindowOptions {
                    title: Some(NUL_OPEN_TITLE.into()),
                    ..Default::default()
                },
            )
        });
        assert_eq!(
            invalid.err(),
            Some(yard_shell::WindowOpenError::InvalidTitle)
        );
        cx.quit();
        cx.run_until_parked();
    });

    let trace = trace.0.lock().unwrap();
    assert!(trace.groups.iter().any(|group| group.name == "app-init"));
    assert!(
        trace
            .groups
            .iter()
            .any(|group| group.name == "window-title-set")
    );
    let (save, _) = trace.group_since(0, "session-save");
    assert!(
        trace.lines.iter().any(|line| {
            line.group.as_ref() == Some(&save)
                && line
                    .fields
                    .get("message")
                    .is_some_and(|value| value == "saved")
        }),
        "missing the completed session save"
    );
    let lifecycle = format!("{:?}\n{:?}", trace.groups, trace.lines);
    let diagnostics = DIAGNOSTICS.lock().unwrap().join("\n");
    let session = fs::read_to_string(session_file).expect("completed save wrote the session");
    let saved: serde_json::Value = serde_json::from_str(&session).unwrap();
    assert_eq!(saved["windows"].as_array().unwrap().len(), 2);
    let mut leaks = Vec::new();
    for (log, captured) in [
        ("lifecycle trace", lifecycle),
        ("diagnostic log", diagnostics),
        ("session file", session),
    ] {
        for title in [
            STARTUP_TITLE,
            CHANGED_TITLE,
            OPENED_TITLE,
            RENAMED_TITLE,
            NUL_OPEN_TITLE,
            NUL_OPEN_TOKEN,
            NUL_RENAMED_TITLE,
            NUL_RENAMED_TOKEN,
            NUL_APP_TITLE,
            NUL_APP_TOKEN,
        ] {
            if captured.contains(title) {
                leaks.push((log, title));
            }
        }
    }
    assert!(leaks.is_empty(), "private titles leaked: {leaks:?}");
}
