//! Lifecycle trace, diagnostic log, and privacy tests for `documents` file watching:
//! - `file-watch{extension, polling}` (`Level::INFO`) per subscription (both `polling = false`
//!   and `polling = true`);
//! - delivered batches logged at `Level::TRACE` inside that subscription's `file-watch` span
//!   with counts by kind (`changed`, `removed`, `renamed`, `rescan`, `folder_removed`);
//! - refusals (`InvalidPath`, `ExtensionLimitReached`, `FolderLimitReached`) logged at
//!   `Level::INFO` inside `file-watch{extension, polling}` with a fixed `reason` field
//!   (`"invalid-path"`, `"extension-limit"`, `"folder-limit"`) and zero `ERROR` lines;
//! - no planted path, root folder, parent folder, or file name appears in ANY tracing span,
//!   tracing event, diagnostic `log` record, or `Debug` output of `FileWatchSubscription` and
//!   `FileWatchEvent`.

#[path = "support/file_watch.rs"]
#[allow(dead_code)]
mod support;

use gpui::{App, TestAppContext};
use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::Arc, time::Duration};
use support::{FakeWatchBackend, ManualWatchClock, WAIT, present, wait_until};
use tracing::Level;
use yard_log_capture::{DiagnosticRecord, Trace, TraceGroup, TraceLine};
use yard_shell::{
    self as shell, Extension, FileWatchEvent, FileWatchProbe, FileWatchRefusal,
    FileWatchSubscription, RawWatchEvent,
};

yard_log_capture::install_before_main!();

const CANARY_ROOT: &str = "canary-watch-root-4b8d";
const CANARY_FOLDER: &str = "canary-watch-folder-9e1a";
const CANARY_FILE: &str = "canary-watched-doc-2c6f.note";
const CANARY_RENAMED: &str = "canary-renamed-doc-7d3e.note";
const CANARY_POLL_FOLDER: &str = "canary-poll-folder-8a2c";
const CANARY_POLL_FILE: &str = "canary-polled-doc-8f1c.note";
const CANARY_REL_DIR: &str = "canary-rel-watch-3e9a";
const CANARY_REL_FILE: &str = "canary-rel-watch-6b4d.note";
const CANARY_LIMIT_DIR: &str = "canary-limit-folder-1c8e";
const CANARY_LIMIT_FILE: &str = "canary-limit-file-0d2f.note";
const CANARY_GONE_DIR: &str = "canary-gone-folder-6f3a";
const CANARY_GONE_FILE: &str = "canary-gone-file-9a7b.note";

struct Marks {
    groups: usize,
    lines: usize,
    records: usize,
}

impl Marks {
    fn now(trace: &Trace) -> Self {
        Self {
            groups: trace.groups().len(),
            lines: trace.lines().len(),
            records: trace.records().len(),
        }
    }

    fn take(&mut self, trace: &Trace) -> (Vec<TraceGroup>, Vec<TraceLine>, Vec<DiagnosticRecord>) {
        let all_groups = trace.groups();
        let all_lines = trace.lines();
        let all_records = trace.records();
        let groups = all_groups[self.groups..].to_vec();
        let lines = all_lines[self.lines..].to_vec();
        let records = all_records[self.records..].to_vec();
        self.groups = all_groups.len();
        self.lines = all_lines.len();
        self.records = all_records.len();
        (groups, lines, records)
    }
}

fn group_field<'a>(group: &'a TraceGroup, key: &str) -> Option<&'a str> {
    group.fields.get(key).map(|value| value.trim_matches('"'))
}

fn line_field<'a>(line: &'a TraceLine, key: &str) -> Option<&'a str> {
    line.fields.get(key).map(|value| value.trim_matches('"'))
}

fn field_usize(line: &TraceLine, key: &str) -> Option<usize> {
    line_field(line, key).and_then(|value| value.parse().ok())
}

fn abs_canary_path(parts: &[&str]) -> PathBuf {
    #[cfg(windows)]
    let mut path = PathBuf::from(r"C:\").join(CANARY_ROOT);
    #[cfg(not(windows))]
    let mut path = PathBuf::from("/").join(CANARY_ROOT);
    for part in parts {
        path.push(part);
    }
    path
}

fn init_shell_app(cx: &mut App) -> (Arc<FakeWatchBackend>, Arc<ManualWatchClock>) {
    yard_settings::init(cx);
    yard_i18n::init(cx);
    yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    yard_ui::init(cx);
    yard_ui::bind_text_input_keys(cx);
    shell::init(cx);
    shell::bind_default_keys(cx);
    let backend = Arc::new(FakeWatchBackend::new());
    let clock = Arc::new(ManualWatchClock::new());
    shell::set_file_watch_for_tests(cx, backend.clone(), clock.clone());
    (backend, clock)
}

fn assert_trace_batch_counts(
    trace: &Trace,
    lines: &[TraceLine],
    watch_span_id: u64,
    expected: (usize, usize, usize, usize, usize),
) {
    let (changed, removed, renamed, rescan, folder_removed) = expected;
    let ids = yard_log_capture::group_and_descendants(&trace.groups(), watch_span_id);
    let trace_batches: Vec<&TraceLine> = lines
        .iter()
        .filter(|line| line.level == Level::TRACE && line.group.is_some_and(|id| ids.contains(&id)))
        .collect();
    assert!(
        trace_batches.iter().any(|line| {
            field_usize(line, "changed") == Some(changed)
                && field_usize(line, "removed") == Some(removed)
                && field_usize(line, "renamed") == Some(renamed)
                && field_usize(line, "rescan") == Some(rescan)
                && field_usize(line, "folder_removed") == Some(folder_removed)
        }),
        "expected TRACE batch with counts (changed={changed}, removed={removed}, renamed={renamed}, \
         rescan={rescan}, folder_removed={folder_removed}) inside file-watch span {watch_span_id}; \
         got trace_batches={trace_batches:#?}, all_events={lines:#?}"
    );
}

#[track_caller]
fn advance_batch_window(clock: &ManualWatchClock) {
    // The five-second native check may still be armed while the worker schedules this batch.
    let window = Duration::from_millis(100);
    clock.wait_for_polled_sleep_matching(WAIT, |duration| duration == window);
    clock.advance(window);
}

#[gpui::test(iterations = 20)]
fn file_watch_groups_batch_counts_refusals_and_privacy(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let mut app = cx.new_app();
        let (backend, clock, notes, draw_ext, limit_exts) = app.update(|cx| {
            let (backend, clock) = init_shell_app(cx);
            let notes = Extension::new(cx, "notes").unwrap();
            let draw_ext = Extension::new(cx, "draw").unwrap();
            let limit_exts = [
                Extension::new(cx, "cap-1").unwrap(),
                Extension::new(cx, "cap-2").unwrap(),
                Extension::new(cx, "cap-3").unwrap(),
                Extension::new(cx, "cap-4").unwrap(),
                Extension::new(cx, "cap-5").unwrap(),
            ];
            (backend, clock, notes, draw_ext, limit_exts)
        });

        let folder = abs_canary_path(&[CANARY_FOLDER]);
        let watched_file = folder.join(CANARY_FILE);
        let renamed_file = folder.join(CANARY_RENAMED);
        let gone_folder = abs_canary_path(&[CANARY_GONE_DIR]);
        let gone_file = gone_folder.join(CANARY_GONE_FILE);
        let poll_folder = abs_canary_path(&[CANARY_POLL_FOLDER]);
        let poll_file = poll_folder.join(CANARY_POLL_FILE);
        let limit_file = abs_canary_path(&[CANARY_LIMIT_DIR, CANARY_LIMIT_FILE]);

        backend.set_probe(&watched_file, present(10, 1));
        backend.set_probe(&gone_file, present(10, 1));
        backend.set_probe(&poll_file, present(10, 1));

        let mut debug_outputs: Vec<String> = Vec::new();

        // 1. Native subscription: Changed, Removed, Renamed, Rescan batches logged at TRACE with counts.
        let mut marks = Marks::now(trace);
        let native_batches: Rc<RefCell<Vec<Vec<FileWatchEvent>>>> =
            Rc::new(RefCell::new(Vec::new()));
        let native_sink = native_batches.clone();
        let native_sub = app.update(|cx| {
            notes
                .watch_file(cx, watched_file.clone(), move |events, _| {
                    native_sink.borrow_mut().push(events.to_vec());
                })
                .unwrap()
        });
        backend.wait_for_watch_count(&folder, 1, WAIT);

        // Check redacted Debug on FileWatchSubscription.
        debug_outputs.push(format!("{native_sub:?}"));

        // Changed batch.
        backend.emit(RawWatchEvent::Changed(watched_file.clone()));
        advance_batch_window(&clock);
        wait_until(&mut app, WAIT, || native_batches.borrow().len() == 1);

        // Removed batch.
        backend.set_probe(&watched_file, FileWatchProbe::Missing);
        backend.emit(RawWatchEvent::Removed(watched_file.clone()));
        advance_batch_window(&clock);
        wait_until(&mut app, WAIT, || native_batches.borrow().len() == 2);

        // Renamed batch (also check redacted Debug on FileWatchEvent::Renamed).
        backend.set_probe(&renamed_file, present(10, 2));
        backend.emit(RawWatchEvent::Renamed {
            from: watched_file.clone(),
            to: renamed_file.clone(),
        });
        advance_batch_window(&clock);
        wait_until(&mut app, WAIT, || native_batches.borrow().len() == 3);
        debug_outputs.push(format!("{:?}", native_batches.borrow()[2]));

        // Rescan batch.
        backend.emit(RawWatchEvent::Rescan {
            folder: Some(folder.clone()),
        });
        advance_batch_window(&clock);
        wait_until(&mut app, WAIT, || native_batches.borrow().len() == 4);

        drop(native_sub);
        backend.wait_for_unwatch_count(&folder, 1, WAIT);

        let (groups, lines, _) = marks.take(trace);
        let watch_groups: Vec<&TraceGroup> = groups
            .iter()
            .filter(|group| group.name == "file-watch")
            .collect();
        assert_eq!(
            watch_groups.len(),
            1,
            "expected 1 file-watch span for native subscription: {watch_groups:#?}"
        );
        let native_group = watch_groups[0];
        assert!(native_group.entered);
        assert_eq!(native_group.level, Level::INFO);
        assert_eq!(group_field(native_group, "extension"), Some("notes"));
        assert_eq!(group_field(native_group, "polling"), Some("false"));
        assert_trace_batch_counts(trace, &lines, native_group.id, (1, 0, 0, 0, 0));
        assert_trace_batch_counts(trace, &lines, native_group.id, (0, 1, 0, 0, 0));
        assert_trace_batch_counts(trace, &lines, native_group.id, (0, 0, 1, 0, 0));
        assert_trace_batch_counts(trace, &lines, native_group.id, (0, 0, 0, 1, 0));

        // 2. FolderRemoved batch logged at TRACE with folder_removed = 1.
        marks = Marks::now(trace);
        let gone_batches: Rc<RefCell<Vec<Vec<FileWatchEvent>>>> = Rc::new(RefCell::new(Vec::new()));
        let gone_sink = gone_batches.clone();
        let gone_sub = app.update(|cx| {
            notes
                .watch_file(cx, gone_file.clone(), move |events, _| {
                    gone_sink.borrow_mut().push(events.to_vec());
                })
                .unwrap()
        });
        backend.wait_for_watch_count(&gone_folder, 1, WAIT);

        backend.set_probe(&gone_file, FileWatchProbe::FolderMissing);
        backend.emit(RawWatchEvent::Removed(gone_folder.clone()));
        advance_batch_window(&clock);
        wait_until(&mut app, WAIT, || gone_batches.borrow().len() == 1);
        assert_eq!(
            gone_batches.borrow()[0],
            vec![FileWatchEvent::FolderRemoved]
        );
        backend.wait_for_unwatch_count(&gone_folder, 1, WAIT);
        // FolderRemoved no longer ends the watch: recreating the folder resumes it with one Rescan.
        backend.set_probe(&gone_file, present(20, 2));
        clock.wait_for_polled_sleep(WAIT);
        clock.advance(Duration::from_secs(5));
        backend.wait_for_watch_count(&gone_folder, 2, WAIT);
        wait_until(&mut app, WAIT, || gone_batches.borrow().len() == 2);
        assert_eq!(gone_batches.borrow()[1], vec![FileWatchEvent::Rescan]);
        drop(gone_sub);

        let (groups, lines, _) = marks.take(trace);
        let gone_group = groups
            .iter()
            .find(|group| group.name == "file-watch")
            .expect("expected file-watch span for folder-removed subscription");
        assert!(gone_group.entered);
        assert_eq!(gone_group.level, Level::INFO);
        assert_trace_batch_counts(trace, &lines, gone_group.id, (0, 0, 0, 0, 1));
        assert_trace_batch_counts(trace, &lines, gone_group.id, (0, 0, 0, 1, 0));

        // 3. Polling subscription: `file-watch{extension = "draw", polling = true}` + TRACE batch.
        marks = Marks::now(trace);
        let poll_batches: Rc<RefCell<Vec<Vec<FileWatchEvent>>>> = Rc::new(RefCell::new(Vec::new()));
        let poll_sink = poll_batches.clone();
        let poll_sub = app.update(|cx| {
            draw_ext
                .watch_file_polling(cx, poll_file.clone(), move |events, _| {
                    poll_sink.borrow_mut().push(events.to_vec());
                })
                .unwrap()
        });
        backend.wait_for_probe_count(&poll_file, 1, WAIT);
        let poll_interval = Duration::from_secs(1);
        clock.wait_for_polled_sleep_matching(WAIT, |duration| duration == poll_interval);

        backend.set_probe(&poll_file, present(99, 5));
        clock.advance(poll_interval);
        wait_until(&mut app, WAIT, || poll_batches.borrow().len() == 1);
        drop(poll_sub);

        let (groups, lines, _) = marks.take(trace);
        let poll_group = groups
            .iter()
            .find(|group| group.name == "file-watch")
            .expect("expected file-watch span for polling subscription");
        assert!(poll_group.entered);
        assert_eq!(poll_group.level, Level::INFO);
        assert_eq!(group_field(poll_group, "extension"), Some("draw"));
        assert_eq!(group_field(poll_group, "polling"), Some("true"));
        assert_trace_batch_counts(trace, &lines, poll_group.id, (1, 0, 0, 0, 0));

        // 4. Refusals: InvalidPath, ExtensionLimitReached (64), FolderLimitReached (256)
        //    must log INFO with a fixed `reason` inside `file-watch{extension, polling}`, never ERROR.
        marks = Marks::now(trace);
        let invalid_err = app.update(|cx| {
            notes
                .watch_file(
                    cx,
                    PathBuf::from(CANARY_REL_DIR).join(CANARY_REL_FILE),
                    |_, _| {},
                )
                .unwrap_err()
        });
        assert_eq!(invalid_err, FileWatchRefusal::InvalidPath);
        debug_outputs.push(format!("{invalid_err:?} / {invalid_err}"));

        let (groups, lines, _) = marks.take(trace);
        assert_refusal_logged(trace, &groups, &lines, "notes", "false", "invalid-path");

        // Fill 4 x 64 = 256 folders across limit_exts[0..4], and wait for all 256 folder
        // reservations to finish background identity resolution.
        let mut held: Vec<FileWatchSubscription> = Vec::with_capacity(256);
        app.update(|cx| {
            for (ext_idx, ext) in limit_exts[..4].iter().enumerate() {
                for slot in 0..64 {
                    let path =
                        abs_canary_path(&[&format!("cap-folder-{ext_idx}-{slot}"), "entry.note"]);
                    held.push(ext.watch_file(cx, path, |_, _| {}).unwrap());
                }
            }
        });
        let ready_deadline = std::time::Instant::now() + WAIT;
        loop {
            app.run_until_parked();
            if app.read(|cx| {
                held.iter()
                    .all(|sub| shell::file_watch_ready_for_tests(cx, sub))
            }) {
                break;
            }
            assert!(
                std::time::Instant::now() < ready_deadline,
                "timed out waiting for 256 folder reservations to become ready"
            );
            std::thread::sleep(Duration::from_millis(2));
        }

        // Extension limit refusal on limit_exts[0].
        marks = Marks::now(trace);
        let ext_limit_err = app.update(|cx| {
            limit_exts[0]
                .watch_file(cx, limit_file.clone(), |_, _| {})
                .unwrap_err()
        });
        assert_eq!(ext_limit_err, FileWatchRefusal::ExtensionLimitReached);
        debug_outputs.push(format!("{ext_limit_err:?} / {ext_limit_err}"));
        let (groups, lines, _) = marks.take(trace);
        assert_refusal_logged(trace, &groups, &lines, "cap-1", "false", "extension-limit");

        // Folder limit refusal on limit_exts[4] (polling = true to verify polling field on refusal too).
        marks = Marks::now(trace);
        let folder_limit_events: Rc<RefCell<Vec<Vec<FileWatchEvent>>>> =
            Rc::new(RefCell::new(Vec::new()));
        let folder_limit_sink = folder_limit_events.clone();
        let folder_limit_result = app.update(|cx| {
            limit_exts[4].watch_file_polling(cx, limit_file.clone(), move |events, _| {
                folder_limit_sink.borrow_mut().push(events.to_vec());
            })
        });
        match folder_limit_result {
            Err(err) => {
                assert_eq!(err, FileWatchRefusal::FolderLimitReached);
                debug_outputs.push(format!("{err:?} / {err}"));
            }
            Ok(sub) => {
                wait_until(&mut app, WAIT, || folder_limit_events.borrow().len() == 1);
                assert_eq!(
                    folder_limit_events.borrow()[0],
                    vec![FileWatchEvent::Refused(
                        FileWatchRefusal::FolderLimitReached
                    )]
                );
                debug_outputs.push(format!("{:?}", folder_limit_events.borrow()[0]));
                drop(sub);
            }
        }
        let (groups, lines, _) = marks.take(trace);
        assert_refusal_logged(trace, &groups, &lines, "cap-5", "true", "folder-limit");

        drop(held);

        // 5. No ERROR anywhere in lifecycle trace or diagnostic logs.
        trace.assert_no_errors();

        // 6. Privacy: no planted path, folder name, or file name in any span, event,
        //    diagnostic log, or public Debug output.
        let watched_str = watched_file.display().to_string();
        let renamed_str = renamed_file.display().to_string();
        let poll_str = poll_file.display().to_string();
        let limit_str = limit_file.display().to_string();
        let gone_str = gone_file.display().to_string();

        let secrets = [
            CANARY_ROOT,
            CANARY_FOLDER,
            CANARY_FILE,
            CANARY_RENAMED,
            CANARY_POLL_FOLDER,
            CANARY_POLL_FILE,
            CANARY_REL_DIR,
            CANARY_REL_FILE,
            CANARY_LIMIT_DIR,
            CANARY_LIMIT_FILE,
            CANARY_GONE_DIR,
            CANARY_GONE_FILE,
            watched_str.as_str(),
            renamed_str.as_str(),
            poll_str.as_str(),
            limit_str.as_str(),
            gone_str.as_str(),
        ];
        trace.assert_absent(&secrets, "file-watch logs must never leak planted secret");
        let debug_rendered = format!("{debug_outputs:?}");
        for secret in secrets {
            assert!(
                !debug_rendered.contains(secret),
                "Debug output leaked planted secret {secret:?}:\n{debug_rendered}"
            );
        }

        app.quit();
        app.run_until_parked();
    });
}

fn assert_refusal_logged(
    trace: &Trace,
    groups: &[TraceGroup],
    lines: &[TraceLine],
    expected_ext: &str,
    expected_polling: &str,
    expected_reason: &str,
) {
    let refusal_groups: Vec<&TraceGroup> = groups
        .iter()
        .filter(|group| group.name == "file-watch")
        .collect();
    assert_eq!(
        refusal_groups.len(),
        1,
        "expected 1 file-watch span for refusal {expected_reason:?}: {groups:#?}"
    );
    let group = refusal_groups[0];
    assert_eq!(group.level, Level::INFO);
    assert_eq!(group_field(group, "extension"), Some(expected_ext));
    assert_eq!(group_field(group, "polling"), Some(expected_polling));
    let ids = yard_log_capture::group_and_descendants(&trace.groups(), group.id);
    assert!(
        lines.iter().any(|line| {
            line.level == Level::INFO
                && line.group.is_some_and(|id| ids.contains(&id))
                && line_field(line, "reason") == Some(expected_reason)
        }),
        "expected INFO refusal with reason={expected_reason:?} inside file-watch: {lines:#?}"
    );
}
