use gpui::TestAppContext;
use serde_json::json;
use std::{
    collections::BTreeMap,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn is_diagnostic_target(target: &str) -> bool {
    target.starts_with("yard_shell")
        || target.starts_with("yard_state")
        || target.starts_with("yard_paths")
        || target.starts_with("yard_migrate")
}

fn is_trace_target(target: &str) -> bool {
    target.starts_with("yard_shell")
        || target.starts_with("yard_state")
        || target.starts_with("yard_paths")
}

fn warnings(trace: &Trace) -> Vec<(String, String)> {
    trace
        .records()
        .into_iter()
        .filter(|record| is_diagnostic_target(&record.target) && record.level == log::Level::Warn)
        .map(|record| (record.target, record.message))
        .collect()
}

fn assert_one_migration_warning(trace: &Trace, before: usize) {
    let warns = warnings(trace);
    let new = &warns[before..];
    assert_eq!(
        new.len(),
        1,
        "expected exactly one WARN from yard_migrate and zero from yard_shell: {new:?}"
    );
    assert!(
        new[0].0.starts_with("yard_migrate"),
        "expected WARN from yard_migrate, got: {new:?}"
    );
    assert!(
        !new.iter()
            .any(|(target, _)| target.starts_with("yard_shell")),
        "unexpected duplicate WARN from yard_shell: {new:?}"
    );
}

fn errors(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| is_diagnostic_target(&record.target) && record.level == log::Level::Error)
        .map(|record| record.message)
        .collect()
}

fn format_group(group: &TraceGroup) -> String {
    let mut text = group.name.clone();
    for (key, value) in &group.fields {
        let rendered = match key.as_str() {
            "path" | "file" => value
                .trim_matches('"')
                .rsplit(['/', '\\'])
                .next()
                .unwrap()
                .to_owned(),
            _ => value.trim_matches('"').to_owned(),
        };
        write!(text, " {key}={rendered}").unwrap();
    }
    text
}

fn mark(trace: &Trace) -> usize {
    trace.lines().len()
}

fn since(trace: &Trace, from: usize) -> Vec<String> {
    let groups: BTreeMap<u64, String> = trace
        .groups()
        .into_iter()
        .map(|group| (group.id, format_group(&group)))
        .collect();
    trace.lines()[from..]
        .iter()
        .filter(|line| is_trace_target(&line.target) && line.level != tracing::Level::TRACE)
        .map(|line| {
            let group = line
                .group
                .and_then(|id| groups.get(&id))
                .map(String::as_str)
                .unwrap_or("none");
            let mut text = format!("{group}: {}", line.level);
            if !line.message.is_empty() {
                write!(text, " message={}", line.message).unwrap();
            }
            for (key, value) in &line.fields {
                let rendered = match key.as_str() {
                    "path" | "file" => value
                        .trim_matches('"')
                        .rsplit(['/', '\\'])
                        .next()
                        .unwrap()
                        .to_owned(),
                    _ => value.trim_matches('"').to_owned(),
                };
                write!(text, " {key}={rendered}").unwrap();
            }
            text
        })
        .collect()
}

fn store_saves(trace: &Trace) -> usize {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == "store-save")
        .count()
}

fn file_writes(trace: &Trace) -> usize {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == "file-write")
        .count()
}

fn captured(cx: &mut TestAppContext, test: impl FnOnce(&mut TestAppContext, &Trace)) {
    yard_log_capture::capture_logs(|trace| test(cx, trace));
}

// `host` is the `tour` extension's handle on a shell whose store folder is
// `dir`: an extension keeps its named values in `<dir>/tour.json`.
fn extension(app: &TestAppContext, dir: &Path) -> shell::Extension {
    app.update(|cx| {
        yard_ui::init(cx);
        shell::set_store_dir(cx, dir.to_path_buf());
        shell::Extension::new(cx, "tour").unwrap()
    })
}

// The extension's own file in the store folder.
fn store_file(dir: &Path, extension: &str) -> PathBuf {
    dir.join(format!("{extension}.json"))
}

fn store_json(file: &Path) -> serde_json::Value {
    serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap()
}

// The writes made so far reach the store file: deferred work runs, the
// 300 ms wait of a save passes, and the write itself finishes.
fn settle(app: &TestAppContext) {
    app.run_until_parked();
    app.executor().advance_clock(Duration::from_millis(400));
    app.run_until_parked();
}

// A value stored is saved at quit, and a new run with the same folder reads
// it back through `stored`.
#[gpui::test]
fn a_stored_value_is_saved_at_quit_and_read_back_in_the_next_run(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let dir = tempfile::tempdir().unwrap();
        let file = store_file(dir.path(), "tour");
        let app = cx.new_app();
        let host = extension(&app, dir.path());
        app.update(|cx| host.store(cx, "count", json!(3)));
        // A write changes the value in memory at once, so the next read
        // gives it back.
        assert_eq!(app.update(|cx| host.stored(cx, "count")), Some(json!(3)));
        app.quit();
        app.run_until_parked();

        // The file: a `version` (1) and the `values`, a map from key to
        // value.
        let json = store_json(&file);
        assert_eq!(json["version"], json!(1), "{json}");
        assert_eq!(json["values"]["count"], json!(3), "{json}");

        let restart = cx.new_app();
        let host = extension(&restart, dir.path());
        assert_eq!(
            restart.update(|cx| host.stored(cx, "count")),
            Some(json!(3)),
            "a new run with the folder did not give the stored value back"
        );
        assert!(
            restart.update(|cx| host.stored(cx, "missing")).is_none(),
            "a key that was never stored read back a value"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// Two extensions can use the same key: each reads its own value, and each
// file holds only its own extension's values.
#[gpui::test]
fn two_extensions_store_the_same_key_in_their_own_files(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let dir = tempfile::tempdir().unwrap();
        let app = cx.new_app();
        let (tour, guest) = app.update(|cx| {
            yard_ui::init(cx);
            shell::set_store_dir(cx, dir.path().to_path_buf());
            let tour = shell::Extension::new(cx, "tour").unwrap();
            let guest = shell::Extension::new(cx, "guest").unwrap();
            let _idle = shell::Extension::new(cx, "idle").unwrap();
            (tour, guest)
        });
        app.update(|cx| {
            tour.store(cx, "key", json!(1));
            tour.store(cx, "tours", json!(1));
            guest.store(cx, "key", json!(2));
            guest.store(cx, "guests", json!(2));
        });
        // The same key reads back each extension's own value: there is no
        // call that takes another extension's name.
        assert_eq!(app.update(|cx| tour.stored(cx, "key")), Some(json!(1)));
        assert_eq!(app.update(|cx| guest.stored(cx, "key")), Some(json!(2)));
        app.quit();
        app.run_until_parked();

        let tour_json = store_json(&store_file(dir.path(), "tour"));
        assert_eq!(tour_json["version"], json!(1), "{tour_json}");
        assert_eq!(
            tour_json["values"],
            json!({"key": 1, "tours": 1}),
            "{tour_json}"
        );
        let guest_json = store_json(&store_file(dir.path(), "guest"));
        assert_eq!(guest_json["version"], json!(1), "{guest_json}");
        assert_eq!(
            guest_json["values"],
            json!({"key": 2, "guests": 2}),
            "{guest_json}"
        );
        // Only the extensions whose values changed are written.
        assert!(
            !store_file(dir.path(), "idle").exists(),
            "an extension that never wrote got a file"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// Ten writes 10 ms apart are one burst: the file is written once, when no
// write has come for 300 ms, and holds the last value.
#[gpui::test]
fn ten_writes_ten_ms_apart_save_the_file_once(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let dir = tempfile::tempdir().unwrap();
        let file = store_file(dir.path(), "tour");
        let app = cx.new_app();
        let host = extension(&app, dir.path());

        for count in 1..=10u64 {
            app.update(|cx| host.store(cx, "count", json!(count)));
            if count < 10 {
                app.executor().advance_clock(Duration::from_millis(10));
            }
        }
        assert!(
            !file.exists(),
            "a burst of ten writes saved before its last write"
        );

        app.executor().advance_clock(Duration::from_millis(299));
        app.run_until_parked();
        assert!(
            !file.exists(),
            "the save did not wait until no write had come for 300 ms"
        );

        app.executor().advance_clock(Duration::from_millis(10));
        app.run_until_parked();
        assert_eq!(store_json(&file)["values"]["count"], json!(10));
        assert_eq!(
            store_saves(trace),
            1,
            "a burst of ten writes saved the file more than once"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// Quitting with a save waiting writes the file once, holding the value as
// it was at the quit.
#[gpui::test]
fn quitting_with_a_save_waiting_writes_the_file_once(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let dir = tempfile::tempdir().unwrap();
        let file = store_file(dir.path(), "tour");
        let app = cx.new_app();
        let host = extension(&app, dir.path());
        app.update(|cx| host.store(cx, "count", json!(5)));

        app.quit();
        app.run_until_parked();

        assert_eq!(store_json(&file)["values"]["count"], json!(5));
        assert_eq!(
            store_saves(trace),
            1,
            "quitting with a save waiting wrote the file more than once"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// The save after the wait writes without a quit, so a process that ends
// after it keeps the stored value for the next run.
#[gpui::test]
fn the_wait_writes_the_file_before_the_process_ends(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let dir = tempfile::tempdir().unwrap();
        let file = store_file(dir.path(), "tour");
        let app = cx.new_app();
        let host = extension(&app, dir.path());
        app.update(|cx| host.store(cx, "count", json!(7)));
        settle(&app);
        assert_eq!(
            store_json(&file)["values"]["count"],
            json!(7),
            "the save after the wait did not write the value"
        );

        // The process ends without quitting: a new run with the folder
        // still reads the value back.
        let restart = cx.new_app();
        let host = extension(&restart, dir.path());
        assert_eq!(
            restart.update(|cx| host.stored(cx, "count")),
            Some(json!(7))
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// A missing file means no values, with the `debug` `no saved values`
// ending `store-read`, and the next save writes a good file.
#[gpui::test]
fn a_missing_file_means_no_values_until_the_next_save(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let dir = tempfile::tempdir().unwrap();
        let file = store_file(dir.path(), "tour");
        let app = cx.new_app();
        let host = extension(&app, dir.path());
        let from = mark(trace);
        assert!(app.update(|cx| host.stored(cx, "count")).is_none());
        let lines = since(trace, from);
        assert!(
            lines.iter().any(|line| {
                line.starts_with("store-read")
                    && line.contains("extension=tour")
                    && line.contains("file=tour.json")
                    && line.contains("DEBUG")
                    && line.contains("no saved values")
            }),
            "missing `no saved values` inside store-read: {lines:#?}"
        );

        app.update(|cx| host.store(cx, "count", json!(5)));
        settle(&app);
        let json = store_json(&file);
        assert_eq!(json["version"], json!(1), "{json}");
        assert_eq!(json["values"]["count"], json!(5), "{json}");
        assert!(
            warnings(trace).is_empty(),
            "a missing store file warned: {:?}",
            warnings(trace)
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// A file that cannot be read means no values, with one `WARN` and never an
// `ERROR`, and the next save writes a good file over it.
#[gpui::test]
fn a_broken_file_warns_and_the_next_save_writes_a_good_file(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let dir = tempfile::tempdir().unwrap();
        let file = store_file(dir.path(), "tour");
        fs::write(&file, "this is not json").unwrap();
        let app = cx.new_app();
        let host = extension(&app, dir.path());
        let warnings_before = warnings(trace).len();
        assert!(app.update(|cx| host.stored(cx, "count")).is_none());
        assert_one_migration_warning(trace, warnings_before);
        assert!(!file.exists());
        assert_eq!(
            fs::read_to_string(file.with_file_name("tour.json.corrupt.bak")).unwrap(),
            "this is not json"
        );

        app.update(|cx| host.store(cx, "count", json!(5)));
        settle(&app);
        let json = store_json(&file);
        assert_eq!(json["version"], json!(1), "{json}");
        assert_eq!(
            json["values"],
            json!({"count": 5}),
            "the next save did not write a good file over the broken one: {json}"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// A file of another `version` means no values either, with one `WARN`, and
// the next save writes the current version over it.
#[gpui::test]
fn a_file_of_another_version_warns_and_the_next_save_writes_a_good_file(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let dir = tempfile::tempdir().unwrap();
        let file = store_file(dir.path(), "tour");
        fs::write(
            &file,
            json!({"version": 2, "values": {"count": 9}}).to_string(),
        )
        .unwrap();
        let app = cx.new_app();
        let host = extension(&app, dir.path());
        let warnings_before = warnings(trace).len();
        assert!(app.update(|cx| host.stored(cx, "count")).is_none());
        assert_one_migration_warning(trace, warnings_before);

        app.update(|cx| host.store(cx, "count", json!(5)));
        settle(&app);
        let json = store_json(&file);
        assert_eq!(json["version"], json!(2), "{json}");
        assert_eq!(
            json["values"],
            json!({"count": 9}),
            "the newer version's values were overwritten: {json}"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// With no store folder the values still work for the run, the `debug`
// `no store folder` is logged once, and nothing is written.
#[gpui::test]
fn without_a_folder_values_work_for_the_run_and_nothing_is_written(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let from = mark(trace);
        let app = cx.new_app();
        let host = app.update(|cx| {
            yard_ui::init(cx);
            shell::Extension::new(cx, "tour").unwrap()
        });
        app.update(|cx| host.store(cx, "count", json!(4)));
        assert_eq!(app.update(|cx| host.stored(cx, "count")), Some(json!(4)));
        app.update(|cx| host.unstore(cx, "count"));
        assert!(app.update(|cx| host.stored(cx, "count")).is_none());
        app.update(|cx| host.store(cx, "count", json!(7)));
        assert_eq!(app.update(|cx| host.stored(cx, "count")), Some(json!(7)));

        settle(&app);
        app.quit();
        app.run_until_parked();

        let lines = since(trace, from);
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.contains("DEBUG") && line.contains("no store folder"))
                .count(),
            1,
            "`no store folder` is not logged exactly once: {lines:#?}"
        );
        assert_eq!(
            file_writes(trace),
            0,
            "a run with no store folder wrote a file"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// An empty key is refused with an `INFO` `refused {reason}`: `stored`
// gives nothing back, and `store` and `unstore` change nothing.
#[gpui::test]
fn an_empty_key_is_refused(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let dir = tempfile::tempdir().unwrap();
        let file = store_file(dir.path(), "tour");
        let app = cx.new_app();
        let host = extension(&app, dir.path());

        let from = mark(trace);
        assert!(app.update(|cx| host.stored(cx, "")).is_none());
        assert!(
            since(trace, from)
                .iter()
                .any(|line| line.contains(": INFO") && line.contains("refused")),
            "an empty key to `stored` was not refused"
        );

        let from = mark(trace);
        app.update(|cx| host.store(cx, "", json!(1)));
        assert!(
            since(trace, from)
                .iter()
                .any(|line| line.contains(": INFO") && line.contains("refused")),
            "an empty key to `store` was not refused"
        );
        settle(&app);
        assert!(
            !file.exists() && store_saves(trace) == 0,
            "a refused write still changed the store"
        );

        let from = mark(trace);
        app.update(|cx| host.unstore(cx, ""));
        assert!(
            since(trace, from)
                .iter()
                .any(|line| line.contains(": INFO") && line.contains("refused")),
            "an empty key to `unstore` was not refused"
        );
        settle(&app);
        assert!(!file.exists(), "a refused remove still wrote the store");

        // A good key still works after the refusals.
        app.update(|cx| host.store(cx, "count", json!(1)));
        assert_eq!(app.update(|cx| host.stored(cx, "count")), Some(json!(1)));
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// Removing a key that is not there does nothing; removing a key saves the
// file without it, and removing the last key writes a file with no values.
#[gpui::test]
fn removing_a_key_and_the_last_key(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let dir = tempfile::tempdir().unwrap();
        let file = store_file(dir.path(), "tour");
        let app = cx.new_app();
        let host = extension(&app, dir.path());
        app.update(|cx| {
            host.store(cx, "count", json!(1));
            host.store(cx, "tries", json!(2));
        });
        settle(&app);
        assert_eq!(store_json(&file)["values"], json!({"count": 1, "tries": 2}));

        // Removing a key that is not there does nothing: no save, and the
        // file is as it was.
        let saves = store_saves(trace);
        app.update(|cx| host.unstore(cx, "absent"));
        settle(&app);
        assert_eq!(
            store_saves(trace),
            saves,
            "removing a key that is not there saved anyway"
        );
        assert_eq!(store_json(&file)["values"], json!({"count": 1, "tries": 2}));

        // Removing `count` saves a file that holds only `tries`.
        app.update(|cx| host.unstore(cx, "count"));
        assert!(app.update(|cx| host.stored(cx, "count")).is_none());
        settle(&app);
        assert_eq!(store_json(&file)["values"], json!({"tries": 2}));

        // Removing the last key writes a file with no values.
        app.update(|cx| host.unstore(cx, "tries"));
        settle(&app);
        let json = store_json(&file);
        assert_eq!(json["version"], json!(1), "{json}");
        assert!(
            json["values"].as_object().is_some_and(|v| v.is_empty()),
            "removing the last key did not write a file with no values: {json}"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}
