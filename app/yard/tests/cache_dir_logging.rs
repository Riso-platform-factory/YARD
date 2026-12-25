use gpui::{Global, TestAppContext};
use std::{env, fs, path::Path, process::Command};
use tracing::Level;
use yard_shell::{CacheDirError, Extension};
use yard_test::{TestApp, Trace, TraceGroup, capture_logs, capture_trace};

yard_test::install_before_main!();

struct CacheProbe(Extension);
impl Global for CacheProbe {}

fn boot(cx: &mut TestAppContext) -> (TestApp, Extension) {
    let app = TestApp::builder()
        .extension("cache-probe", |cx, ext| {
            cx.set_global(CacheProbe(ext.clone()))
        })
        .boot(cx);
    let ext = cx.read(|cx| cx.global::<CacheProbe>().0.clone());
    (app, ext)
}

fn cache_group(trace: &Trace) -> TraceGroup {
    let groups: Vec<_> = trace
        .groups()
        .into_iter()
        .filter(|group| group.name == "cache-dir")
        .collect();
    assert_eq!(groups.len(), 1, "{groups:#?}");
    let group = groups.into_iter().next().unwrap();
    assert_eq!(group.level, Level::INFO, "{group:#?}");
    assert_eq!(
        group.fields.get("extension").map(String::as_str),
        Some("cache-probe")
    );
    group
}

fn assert_debug_path(trace: &Trace, group: &TraceGroup, path: &Path) {
    let lines = trace.lines_in(group);
    let path = path.to_string_lossy();
    let matching = lines
        .iter()
        .filter(|line| {
            line.level == Level::DEBUG
                && (line
                    .fields
                    .get("path")
                    .is_some_and(|value| value == path.as_ref())
                    || line.message.contains(path.as_ref()))
        })
        .count();
    assert_eq!(
        matching, 1,
        "expected one DEBUG line naming {path}, got {lines:#?}"
    );
}

#[gpui::test]
fn cache_dir_logs_the_path_at_debug_on_first_use(cx: &mut TestAppContext) {
    let (app, ext) = boot(cx);
    let expected = app.paths().cache_dir().join("cache-probe");
    let another_handle = ext.clone();

    capture_trace(|trace| {
        assert_eq!(cx.update(|cx| ext.cache_dir(cx)).unwrap(), expected);
        let group = cache_group(trace);
        assert_debug_path(trace, &group, &expected);
        assert!(trace.warnings().is_empty());
    });

    capture_trace(|trace| {
        assert_eq!(
            cx.update(|cx| another_handle.cache_dir(cx)).unwrap(),
            expected
        );
        let group = cache_group(trace);
        let lines = trace.lines_in(&group);
        assert!(
            lines.iter().all(|line| line.level != Level::DEBUG),
            "{lines:#?}"
        );
        assert!(trace.warnings().is_empty());
    });
}

#[gpui::test]
fn cache_dir_warns_once_on_failure_and_retries_on_the_next_call(cx: &mut TestAppContext) {
    let (app, ext) = boot(cx);
    let root = app.paths().cache_dir();
    let expected = root.join("cache-probe");
    fs::write(root, b"a file where the cache root should be").unwrap();
    let expected_source = fs::create_dir_all(&expected).unwrap_err();

    capture_logs(|trace| {
        let result = cx.update(|cx| ext.cache_dir(cx));
        let Err(CacheDirError::Create { path, source }) = result else {
            panic!("expected a cache creation error, got {result:?}");
        };
        assert_eq!(path, expected);
        assert_eq!(source.kind(), expected_source.kind());
        assert_eq!(source.raw_os_error(), expected_source.raw_os_error());
        assert!(root.is_file());
        let group = cache_group(trace);
        let lines = trace.lines_in(&group);
        assert!(
            lines.iter().all(|line| line.level != Level::DEBUG),
            "{lines:#?}"
        );
        // capture_logs stores log records separately and does not forward them into tracing.
        let lines = trace.lines();
        assert!(
            lines.iter().all(|line| line.level != Level::WARN),
            "unexpected direct tracing WARN: {lines:#?}"
        );
        let diagnostics = trace.records();
        assert_eq!(
            diagnostics
                .iter()
                .filter(|record| record.level == log::Level::Warn)
                .count(),
            1,
            "{diagnostics:#?}"
        );
        trace.assert_no_errors();
    });

    fs::remove_file(root).unwrap();
    capture_logs(|trace| {
        assert_eq!(cx.update(|cx| ext.cache_dir(cx)).unwrap(), expected);
        assert!(expected.is_dir());
        let group = cache_group(trace);
        assert_debug_path(trace, &group, &expected);
        assert!(trace.warnings().is_empty());
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn unset_cache_root_reports_one_error_without_creating_folders(cx: &mut TestAppContext) {
    const CHILD: &str = "YARD_CACHE_NOT_SET_TEST_CHILD";
    if env::var_os(CHILD).is_none() {
        let app = TestApp::builder().boot(cx);
        let sandbox = app.paths().data_dir().join("cache-not-set-test");
        let working = sandbox.join("working");
        let temp = sandbox.join("temp");
        fs::create_dir_all(&working).unwrap();
        fs::create_dir(&temp).unwrap();
        let output = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "unset_cache_root_reports_one_error_without_creating_folders",
            ])
            .current_dir(&working)
            .env(CHILD, "1")
            .env("TMPDIR", &temp)
            // Windows uses TMP or TEMP for its temporary folder.
            .env("TMP", &temp)
            .env("TEMP", &temp)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let working = env::current_dir().unwrap();
    let temp = env::temp_dir();
    assert_eq!(
        fs::canonicalize(&temp).unwrap(),
        fs::canonicalize(working.with_file_name("temp")).unwrap()
    );
    let names = ["cache-probe-one", "cache-probe-two"];
    let first_extension = cx.update(|cx| Extension::new(cx, names[0]).unwrap());
    let other_app = cx.new_app();
    let second_extension = other_app.update(|cx| Extension::new(cx, names[1]).unwrap());

    capture_logs(|trace| {
        for result in [
            cx.update(|cx| first_extension.cache_dir(cx)),
            cx.update(|cx| first_extension.cache_dir(cx)),
            other_app.update(|cx| second_extension.cache_dir(cx)),
        ] {
            assert!(matches!(result, Err(CacheDirError::NotSet)), "{result:?}");
        }
        let records = trace.records();
        let errors: Vec<_> = records
            .iter()
            .filter(|record| record.level == log::Level::Error)
            .collect();
        assert_eq!(errors.len(), 1, "{records:#?}");
        assert!(errors[0].message.contains("cache"), "{errors:#?}");
        assert_eq!(trace.errors().len(), 1, "{:?}", trace.errors());
        let groups = trace.groups();
        let callers: Vec<_> = groups
            .iter()
            .filter(|group| group.name == "cache-dir")
            .map(|group| group.fields.get("extension").map(String::as_str))
            .collect();
        assert_eq!(callers, [Some(names[0]), Some(names[0]), Some(names[1])]);
    });

    for dir in [working, temp] {
        assert!(
            fs::read_dir(&dir).unwrap().next().is_none(),
            "unexpected files in {dir:?}"
        );
    }
}
