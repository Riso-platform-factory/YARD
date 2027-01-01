use gpui::TestAppContext;
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use yard_log_capture::{DiagnosticRecord, TraceGroup, TraceLine};
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn watched(target: &str) -> bool {
    target.starts_with("yard_shell")
        || target.starts_with("yard_state")
        || target.starts_with("yard_paths")
        || target.starts_with("yard_migrate")
}

fn group_label(group: &TraceGroup) -> String {
    let mut s = group.name.clone();
    for (k, v) in &group.fields {
        use std::fmt::Write;
        let rendered = v.replace('"', "");
        let rendered = match k.as_str() {
            "path" | "file" => rendered.rsplit(['/', '\\']).next().unwrap().to_owned(),
            _ => rendered,
        };
        write!(s, " {k}={rendered}").unwrap();
    }
    s
}

fn line_label(groups: &[TraceGroup], line: &TraceLine) -> String {
    let group = line
        .group
        .and_then(|id| groups.iter().find(|g| g.id == id))
        .map(group_label)
        .unwrap_or_else(|| "none".to_string());
    let mut s = format!("{group}: {} message={}", line.level, line.message);
    for (k, v) in &line.fields {
        use std::fmt::Write;
        let rendered = v.replace('"', "");
        let rendered = match k.as_str() {
            "path" | "file" => rendered.rsplit(['/', '\\']).next().unwrap().to_owned(),
            _ => rendered,
        };
        write!(s, " {k}={rendered}").unwrap();
    }
    s.replace('"', "")
}

fn lines_since(trace: &yard_log_capture::Trace, lmark: usize, rmark: usize) -> Vec<String> {
    let groups = trace.groups();
    let mut out = Vec::new();
    for l in &trace.lines()[lmark..] {
        if l.target.starts_with("yard_shell")
            || l.target.starts_with("yard_state")
            || l.target.starts_with("yard_paths")
        {
            out.push((l.order, line_label(&groups, l)));
        }
    }
    for r in &trace.records()[rmark..] {
        if watched(&r.target) {
            let group = r
                .group
                .and_then(|id| groups.iter().find(|g| g.id == id))
                .map(group_label)
                .unwrap_or_else(|| "none".to_string());
            let level = match r.level {
                log::Level::Error => "ERROR",
                log::Level::Warn => "WARN",
                log::Level::Info => "INFO",
                log::Level::Debug => "DEBUG",
                log::Level::Trace => "TRACE",
            };
            out.push((
                r.order,
                format!("{group}: {level} message={}", r.message).replace('"', ""),
            ));
        }
    }
    out.sort_by_key(|(order, _)| *order);
    out.into_iter().map(|(_, s)| s).collect()
}

fn stacks_since(trace: &yard_log_capture::Trace, gmark: usize) -> Vec<Vec<String>> {
    let groups = trace.groups();
    groups[gmark..]
        .iter()
        .filter(|g| {
            g.target.starts_with("yard_shell")
                || g.target.starts_with("yard_state")
                || g.target.starts_with("yard_paths")
        })
        .map(|g| {
            let mut stack = Vec::new();
            let mut cur = Some(g.id);
            while let Some(id) = cur {
                let Some(found) = groups.iter().find(|cand| cand.id == id) else {
                    break;
                };
                stack.push(group_label(found));
                cur = found.parent;
            }
            stack.reverse();
            stack
        })
        .collect()
}

fn diag_records(trace: &yard_log_capture::Trace) -> Vec<DiagnosticRecord> {
    trace
        .records()
        .into_iter()
        .filter(|r| watched(&r.target))
        .collect()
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

// The writes made so far reach the store file: deferred work runs, the
// 300 ms wait of a save passes, and the write itself finishes.
fn settle(app: &TestAppContext) {
    app.run_until_parked();
    app.executor().advance_clock(Duration::from_millis(400));
    app.run_until_parked();
}

#[gpui::test]
fn extension_store_logging(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = store_file(dir.path(), "tour");
    yard_log_capture::capture_logs(|trace| {
        let app = cx.new_app();
        let host = extension(&app, dir.path());

        // The first write of an extension opens `store-read{extension,
        // file}`; a missing file ends it with `no saved values`.
        let (lmark, rmark, gmark) = (
            trace.lines().len(),
            trace.records().len(),
            trace.groups().len(),
        );
        app.update(|cx| host.store(cx, "count", json!(3)));
        let stacks = stacks_since(trace, gmark);
        assert!(
            stacks.iter().any(|stack| {
                stack.last().is_some_and(|label| {
                    label.starts_with("store-read")
                        && label.contains("extension=tour")
                        && label.contains("file=tour.json")
                })
            }),
            "no `store-read extension=tour file=tour.json` group: {stacks:#?}"
        );
        let lines = lines_since(trace, lmark, rmark);
        assert!(
            lines.iter().any(|line| {
                line.starts_with("store-read")
                    && line.contains("DEBUG")
                    && line.contains("no saved values")
            }),
            "missing `no saved values` inside store-read: {lines:#?}"
        );
        // `store {key}` runs on every keystroke: it is a `trace`.
        assert!(
            lines.iter().any(|line| {
                line.contains(": TRACE")
                    && line.contains("key=count")
                    && line.contains("message=store")
            }),
            "missing `store {{key}}` at trace: {lines:#?}"
        );

        // `stored {key}` is a `trace` too, and gives the stored value back.
        let (lmark, rmark) = (trace.lines().len(), trace.records().len());
        assert_eq!(app.update(|cx| host.stored(cx, "count")), Some(json!(3)));
        let lines = lines_since(trace, lmark, rmark);
        assert!(
            lines.iter().any(|line| {
                line.contains(": TRACE")
                    && line.contains("key=count")
                    && line.contains("message=stored")
            }),
            "missing `stored {{key}}` at trace: {lines:#?}"
        );

        // And `unstore {key}` is a `trace`.
        let (lmark, rmark) = (trace.lines().len(), trace.records().len());
        app.update(|cx| host.unstore(cx, "absent"));
        let lines = lines_since(trace, lmark, rmark);
        assert!(
            lines.iter().any(|line| {
                line.contains(": TRACE")
                    && line.contains("key=absent")
                    && line.contains("message=unstore")
            }),
            "missing `unstore {{key}}` at trace: {lines:#?}"
        );

        // When no write has come for 300 ms, the save is the
        // `store-save{extension, keys}` group with `reason=change`, holding
        // `file-write`.
        let gmark = trace.groups().len();
        settle(&app);
        let stacks = stacks_since(trace, gmark);
        assert!(
            stacks.iter().any(|stack| {
                let save = stack.iter().position(|label| {
                    label.starts_with("store-save")
                        && label.contains("extension=tour")
                        && label.contains("keys=1")
                        && label.contains("reason=change")
                });
                let write = stack.iter().position(|label| {
                    label.starts_with("file-write") && label.contains("tour.json")
                });
                matches!((save, write), (Some(save), Some(write)) if save < write)
            }),
            "no `store-save{{extension=tour, keys=1, reason=change}}` holding `file-write`: {stacks:#?}"
        );

        // Quitting writes once more: `store-save{reason=quit}` holding
        // `file-write`.
        let gmark = trace.groups().len();
        app.update(|cx| host.store(cx, "count", json!(4)));
        app.quit();
        app.run_until_parked();
        let stacks = stacks_since(trace, gmark);
        assert!(
            stacks.iter().any(|stack| {
                let save = stack.iter().position(|label| {
                    label.starts_with("store-save")
                        && label.contains("extension=tour")
                        && label.contains("keys=1")
                        && label.contains("reason=quit")
                });
                let write = stack.iter().position(|label| {
                    label.starts_with("file-write") && label.contains("tour.json")
                });
                matches!((save, write), (Some(save), Some(write)) if save < write)
            }),
            "no `store-save{{extension=tour, keys=1, reason=quit}}` holding `file-write`: {stacks:#?}"
        );

        // A new run with the folder reads the file once, at the first read
        // or write, and the group ends with `debug` `read {keys}`.
        let restart = cx.new_app();
        let host = extension(&restart, dir.path());
        let (lmark, rmark) = (trace.lines().len(), trace.records().len());
        assert_eq!(
            restart.update(|cx| host.stored(cx, "count")),
            Some(json!(4))
        );
        let lines = lines_since(trace, lmark, rmark);
        assert!(
            lines.iter().any(|line| {
                line.starts_with("store-read")
                    && line.contains("extension=tour")
                    && line.contains("file=tour.json")
                    && line.contains("DEBUG")
                    && line.contains("read")
                    && line.contains("keys=1")
            }),
            "missing `read {{keys}}` inside store-read: {lines:#?}"
        );

        // A file that cannot be read ends `store-read` with the `WARN`,
        // never an `ERROR`.
        fs::write(&file, "this is not json").unwrap();
        let broken = cx.new_app();
        let host = extension(&broken, dir.path());
        let (lmark, rmark) = (trace.lines().len(), trace.records().len());
        let warnings_before = diag_records(trace)
            .into_iter()
            .filter(|r| r.level == log::Level::Warn)
            .count();
        assert!(broken.update(|cx| host.stored(cx, "count")).is_none());
        let lines = lines_since(trace, lmark, rmark);
        let store_read_warns: Vec<_> = lines
            .iter()
            .filter(|line| line.starts_with("store-read") && line.contains(": WARN"))
            .collect();
        assert_eq!(
            store_read_warns.len(),
            1,
            "expected exactly one WARN inside store-read (from yard_migrate, no duplicate from yard_shell): {lines:#?}"
        );
        let all_recs = diag_records(trace);
        let warns: Vec<_> = all_recs
            .iter()
            .filter(|r| r.level == log::Level::Warn)
            .collect();
        let new_warns = &warns[warnings_before..];
        assert_eq!(
            new_warns.len(),
            1,
            "expected exactly one WARN from yard_migrate and zero from yard_shell: {new_warns:?}"
        );
        assert!(
            new_warns[0].target.starts_with("yard_migrate"),
            "expected WARN from yard_migrate, got: {new_warns:?}"
        );
        assert!(
            !new_warns.iter().any(|r| r.target.starts_with("yard_shell")),
            "unexpected duplicate WARN from yard_shell: {new_warns:?}"
        );
        let errors: Vec<_> = all_recs
            .iter()
            .filter(|r| r.level == log::Level::Error)
            .collect();
        assert!(
            errors.is_empty(),
            "an unreadable store file is not an ERROR: {errors:?}"
        );
        for g in trace
            .groups()
            .into_iter()
            .filter(|g| matches!(g.name.as_str(), "store-read" | "store-save" | "file-write"))
        {
            assert!(g.entered, "`{}` must be entered: {g:#?}", g.name);
        }
    });
}
