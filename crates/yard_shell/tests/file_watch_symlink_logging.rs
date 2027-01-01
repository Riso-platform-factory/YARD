//! Privacy logging test for symlink file watches.

#![cfg(unix)]

#[path = "support/file_watch.rs"]
#[allow(dead_code)]
mod support;

use gpui::TestAppContext;
use std::{cell::RefCell, fs, os::unix::fs::symlink, rc::Rc, time::Duration};
use support::wait_until;
use tracing::Level;
use yard_shell::{self as shell, Extension, FileWatchEvent};

yard_log_capture::install_before_main!();

const CANARY_LINK_DIR: &str = "canary-sym-link-dir-4e2a";
const CANARY_LINK_FILE: &str = "canary-sym-link-file-7b9c.note";
const CANARY_TARGET_DIR: &str = "canary-sym-target-dir-1f8d";
const CANARY_TARGET_FILE: &str = "canary-sym-target-file-3a6e.note";
const CANARY_RETARGET_DIR: &str = "canary-sym-retarget-dir-8c5b";
const CANARY_RETARGET_FILE: &str = "canary-sym-retarget-file-2d4f.note";

// Production yard_log::is_suppressed_dependency drops notify in both logs.
fn from_notify(target: &str) -> bool {
    target.split("::").next() == Some("notify")
}

#[gpui::test(iterations = 20)]
fn symlink_watch_leaks_no_link_or_target_paths_in_logs(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    let (spans, events, diagnostics, debug_sub, debug_events, link, target, retarget) =
        yard_log_capture::capture_logs_on_all_threads(|trace| {
            let temp = tempfile::tempdir().unwrap();
            let link_dir = temp.path().join(CANARY_LINK_DIR);
            let target_dir = temp.path().join(CANARY_TARGET_DIR);
            let retarget_dir = temp.path().join(CANARY_RETARGET_DIR);
            fs::create_dir(&link_dir).unwrap();
            fs::create_dir(&target_dir).unwrap();
            fs::create_dir(&retarget_dir).unwrap();

            let target = target_dir.join(CANARY_TARGET_FILE);
            let retarget = retarget_dir.join(CANARY_RETARGET_FILE);
            let link = link_dir.join(CANARY_LINK_FILE);
            fs::write(&target, b"initial").unwrap();
            fs::write(&retarget, b"retarget").unwrap();
            symlink(&target, &link).unwrap();

            let mut app = cx.new_app();
            let ext = app.update(|cx| {
                yard_settings::init(cx);
                yard_i18n::init(cx);
                yard_ui::init(cx);
                shell::init(cx);
                Extension::new(cx, "notes").unwrap()
            });

            let batches: Rc<RefCell<Vec<Vec<FileWatchEvent>>>> = Rc::new(RefCell::new(Vec::new()));
            let sink = batches.clone();
            let sub = app.update(|cx| {
                ext.watch_file(cx, link.clone(), move |events, _| {
                    sink.borrow_mut().push(events.to_vec());
                })
                .unwrap()
            });
            let deadline = std::time::Instant::now() + Duration::from_secs(12);
            while !app.read(|cx| shell::file_watch_ready_for_tests(cx, &sub)) {
                app.run_until_parked();
                assert!(
                    std::time::Instant::now() < deadline,
                    "watch did not become ready"
                );
                std::thread::sleep(Duration::from_millis(2));
            }
            let debug_sub = format!("{sub:?}");
            let baseline = batches.borrow().len();

            fs::write(&target, b"updated-target").unwrap();
            wait_until(&mut app, Duration::from_secs(2), || {
                batches.borrow()[baseline..]
                    .iter()
                    .any(|events| events.contains(&FileWatchEvent::Changed))
            });

            let tmp_link = link_dir.join(".tmp-link");
            symlink(&retarget, &tmp_link).unwrap();
            fs::rename(&tmp_link, &link).unwrap();
            let after_retarget = batches.borrow().len();
            wait_until(&mut app, Duration::from_secs(2), || {
                batches.borrow().len() > after_retarget
            });
            let settled = batches.borrow().len();

            fs::write(&retarget, b"updated-retarget").unwrap();
            wait_until(&mut app, Duration::from_secs(2), || {
                batches.borrow()[settled..]
                    .iter()
                    .any(|events| events.contains(&FileWatchEvent::Changed))
            });

            let debug_events = format!("{:?}", batches.borrow());
            drop(sub);
            let stop_deadline = std::time::Instant::now() + Duration::from_secs(5);
            while app.read(shell::file_watch_worker_running_for_tests) {
                app.run_until_parked();
                assert!(
                    std::time::Instant::now() < stop_deadline,
                    "file-watch worker did not stop"
                );
                std::thread::sleep(Duration::from_millis(2));
            }
            app.quit();
            app.run_until_parked();

            let spans: Vec<_> = trace
                .groups()
                .into_iter()
                .filter(|g| !from_notify(&g.target))
                .collect();
            let events: Vec<_> = trace
                .lines()
                .into_iter()
                .filter(|l| !from_notify(&l.target))
                .collect();
            let diagnostics: Vec<_> = trace
                .records()
                .into_iter()
                .filter(|r| !from_notify(&r.target))
                .collect();
            (
                spans,
                events,
                diagnostics,
                debug_sub,
                debug_events,
                link,
                target,
                retarget,
            )
        });

    let watch_span = spans
        .iter()
        .find(|span| span.name == "file-watch" && span.level == Level::INFO)
        .unwrap_or_else(|| panic!("expected INFO file-watch span: {spans:#?}"));
    assert!(watch_span.entered, "file-watch span must be entered");
    assert!(
        !events.iter().any(|event| event.level == Level::ERROR),
        "unexpected ERROR trace events: {events:#?}"
    );
    assert!(
        !diagnostics
            .iter()
            .any(|record| record.level == log::Level::Error),
        "unexpected ERROR diagnostic logs: {diagnostics:#?}"
    );

    let rendered = format!("{spans:?}\n{events:?}\n{diagnostics:?}\n{debug_sub}\n{debug_events}");
    let link_str = link.display().to_string();
    let target_str = target.display().to_string();
    let retarget_str = retarget.display().to_string();
    for secret in [
        CANARY_LINK_DIR,
        CANARY_LINK_FILE,
        CANARY_TARGET_DIR,
        CANARY_TARGET_FILE,
        CANARY_RETARGET_DIR,
        CANARY_RETARGET_FILE,
        link_str.as_str(),
        target_str.as_str(),
        retarget_str.as_str(),
    ] {
        assert!(
            !rendered.contains(secret),
            "logs or Debug output leaked planted symlink secret {secret:?}:\n{rendered}"
        );
    }
}
