use gpui::{App, TestAppContext, rgb};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    time::{Duration, SystemTime},
};
use yard_test::{TestApp, Trace, capture_trace};
use yard_ui::{active_theme, color, theme_list};

yard_test::install_before_main!();

fn tick(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
}

fn old_time(seconds_ago: u64) -> SystemTime {
    SystemTime::now() - Duration::from_secs(seconds_ago)
}

fn write_with_time(path: &Path, content: &str, mtime: SystemTime) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut file = fs::File::create(path).unwrap();
    file.write_all(content.as_bytes()).unwrap();
    file.flush().unwrap();
    file.set_modified(mtime).unwrap();
}

fn set_mtime(path: &Path, mtime: SystemTime) {
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(mtime).unwrap();
}

fn expect(cx: &App, name: &str, background: u32) {
    assert_eq!(active_theme(cx), name);
    assert_eq!(color("background", cx), Some(rgb(background).into()));
}

fn unquote(value: &str) -> String {
    match value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    {
        Some(inner) => inner.replace("\\\\", "\\"),
        None => value.to_owned(),
    }
}

fn file_matches(recorded: &str, path: &Path, canonical: Option<&Path>) -> bool {
    let recorded = unquote(recorded);
    let recorded_path = Path::new(&recorded);
    recorded_path == path
        || canonical.is_some_and(|canon| recorded_path == canon)
        || fs::canonicalize(recorded_path)
            .ok()
            .zip(canonical)
            .is_some_and(|(actual, canon)| actual == canon)
}

fn read_count(trace: &Trace, path: &Path) -> usize {
    let canonical = fs::canonicalize(path).ok();
    trace
        .lines()
        .iter()
        .filter(|line| {
            line.level == tracing::Level::TRACE
                && line.message == "theme file read"
                && line
                    .fields
                    .get("file")
                    .is_some_and(|value| file_matches(value, path, canonical.as_deref()))
        })
        .count()
}

fn total_reads(trace: &Trace) -> usize {
    trace
        .lines()
        .iter()
        .filter(|line| line.level == tracing::Level::TRACE && line.message == "theme file read")
        .count()
}

fn group_count(trace: &Trace, name: &str) -> usize {
    trace
        .groups()
        .iter()
        .filter(|group| group.name == name)
        .count()
}

fn vscode_theme(name: &str, background: &str) -> Value {
    json!({"name": name, "type": "dark", "colors": {"editor.background": background}})
}

fn zed_theme(name: &str, background: &str) -> Value {
    json!({
        "name": name,
        "author": "yard",
        "themes": [{"name": name, "appearance": "dark", "style": {"background": background}}]
    })
}

#[gpui::test]
fn old_themes_and_include_are_not_read_again_after_first_pass(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .settings(json!({"theme": {"mode": "dark"}}))
        .boot(cx);
    let dir = app.paths().themes_dir();
    let zed = dir.join("zed.json");
    let include = dir.join("base/shared.json");
    let vscode = dir.join("vscode.json");
    let t1 = old_time(60);

    write_with_time(&zed, &zed_theme("Zed Idle", "#112233ff").to_string(), t1);
    write_with_time(
        &include,
        &json!({"type": "dark", "colors": {"editor.background": "#223344"}}).to_string(),
        t1,
    );
    write_with_time(
        &vscode,
        &json!({"name": "VS Code Idle", "include": "./base/shared.json"}).to_string(),
        t1,
    );

    capture_trace(|trace| {
        tick(cx);
        assert_eq!(read_count(trace, &zed), 1);
        assert_eq!(read_count(trace, &vscode), 1);
        assert_eq!(read_count(trace, &include), 1);
    });
    cx.read(|cx| {
        let names: Vec<_> = theme_list(cx).into_iter().map(|entry| entry.name).collect();
        assert!(names.iter().any(|name| name == "Zed Idle"), "{names:?}");
        assert!(names.iter().any(|name| name == "VS Code Idle"), "{names:?}");
    });

    capture_trace(|trace| {
        for _ in 0..10 {
            tick(cx);
        }
        assert_eq!(total_reads(trace), 0, "{:?}", trace.lines());
        assert_eq!(group_count(trace, "theme-load"), 0);
    });
}

#[gpui::test]
fn editing_length_or_time_reads_the_file_and_updates_the_theme(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .settings(json!({"theme": {"mode": "dark"}}))
        .boot(cx);
    let path = app.paths().themes_dir().join("edited.json");
    let t1 = old_time(60);
    let t2 = old_time(30);

    let initial = vscode_theme("Edited Theme", "#112233").to_string();
    write_with_time(&path, &initial, t1);
    tick(cx);
    cx.update(|cx| yard_ui::choose_theme(cx, "Edited Theme"));
    cx.run_until_parked();
    cx.read(|cx| expect(cx, "Edited Theme", 0x112233));

    let longer = vscode_theme("Edited Theme", "#223344ff").to_string();
    assert_ne!(longer.len(), initial.len());
    write_with_time(&path, &longer, t1);
    capture_trace(|trace| {
        tick(cx);
        assert_eq!(read_count(trace, &path), 1);
    });
    cx.read(|cx| expect(cx, "Edited Theme", 0x223344));

    let same_len = vscode_theme("Edited Theme", "#334455ff").to_string();
    assert_eq!(same_len.len(), longer.len());
    write_with_time(&path, &same_len, t2);
    capture_trace(|trace| {
        tick(cx);
        assert_eq!(read_count(trace, &path), 1);
    });
    cx.read(|cx| expect(cx, "Edited Theme", 0x334455));

    capture_trace(|trace| {
        tick(cx);
        assert_eq!(total_reads(trace), 0, "{:?}", trace.lines());
    });
}

#[gpui::test]
fn file_with_current_time_is_read_until_given_an_old_time_without_reloading(
    cx: &mut TestAppContext,
) {
    let app = TestApp::builder()
        .settings(json!({"theme": {"mode": "dark"}}))
        .boot(cx);
    let path = app.paths().themes_dir().join("fresh.json");
    let body = vscode_theme("Fresh Theme", "#123456").to_string();

    write_with_time(&path, &body, SystemTime::now());
    tick(cx);
    cx.update(|cx| yard_ui::choose_theme(cx, "Fresh Theme"));
    cx.run_until_parked();
    cx.read(|cx| expect(cx, "Fresh Theme", 0x123456));

    for _ in 0..3 {
        capture_trace(|trace| {
            tick(cx);
            assert_eq!(read_count(trace, &path), 1);
            assert_eq!(group_count(trace, "theme-load"), 0);
        });
    }

    set_mtime(&path, old_time(60));
    capture_trace(|trace| {
        tick(cx);
        assert_eq!(read_count(trace, &path), 1);
        assert_eq!(group_count(trace, "theme-load"), 0);
        assert_eq!(group_count(trace, "themes-reconcile"), 0);
        assert_eq!(group_count(trace, "color-snapshot"), 0);
    });

    capture_trace(|trace| {
        for _ in 0..3 {
            tick(cx);
        }
        assert_eq!(total_reads(trace), 0, "{:?}", trace.lines());
        assert_eq!(group_count(trace, "theme-load"), 0);
    });
}

#[gpui::test]
fn changed_shared_include_is_read_once_and_updates_both_themes(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .settings(json!({"theme": {"mode": "dark"}}))
        .boot(cx);
    let dir = app.paths().themes_dir();
    let shared = dir.join("base/shared.json");
    let first = dir.join("first.json");
    let second = dir.join("second.json");
    let t1 = old_time(60);
    let t2 = old_time(30);

    write_with_time(
        &shared,
        &json!({"type": "dark", "colors": {"editor.background": "#112233"}}).to_string(),
        t1,
    );
    write_with_time(
        &first,
        &json!({"name": "First Shared", "include": "./base/shared.json"}).to_string(),
        t1,
    );
    write_with_time(
        &second,
        &json!({"name": "Second Shared", "include": "./base/shared.json"}).to_string(),
        t1,
    );
    tick(cx);

    capture_trace(|trace| {
        tick(cx);
        assert_eq!(total_reads(trace), 0, "{:?}", trace.lines());
    });

    write_with_time(
        &shared,
        &json!({"type": "dark", "colors": {"editor.background": "#445566ff"}}).to_string(),
        t2,
    );
    capture_trace(|trace| {
        tick(cx);
        assert_eq!(read_count(trace, &shared), 1);
        assert_eq!(read_count(trace, &first), 0);
        assert_eq!(read_count(trace, &second), 0);
    });

    for name in ["First Shared", "Second Shared"] {
        cx.update(|cx| yard_ui::choose_theme(cx, name));
        cx.run_until_parked();
        cx.read(|cx| expect(cx, name, 0x445566));
    }
}

#[gpui::test]
fn broken_file_with_old_time_is_not_read_again_until_repaired(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .settings(json!({"theme": {"mode": "dark"}}))
        .boot(cx);
    let path = app.paths().themes_dir().join("broken.json");
    let t1 = old_time(60);
    let broken = "{ broken";

    write_with_time(&path, broken, t1);
    tick(cx);
    cx.read(|cx| assert!(!theme_list(cx).iter().any(|entry| entry.name == "broken")));

    capture_trace(|trace| {
        for _ in 0..3 {
            tick(cx);
        }
        assert_eq!(total_reads(trace), 0, "{:?}", trace.lines());
    });

    let repaired = vscode_theme("Repaired Theme", "#334455").to_string();
    assert_ne!(repaired.len(), broken.len());
    write_with_time(&path, &repaired, t1);
    capture_trace(|trace| {
        tick(cx);
        assert_eq!(read_count(trace, &path), 1);
    });
    cx.update(|cx| yard_ui::choose_theme(cx, "Repaired Theme"));
    cx.run_until_parked();
    cx.read(|cx| expect(cx, "Repaired Theme", 0x334455));

    capture_trace(|trace| {
        tick(cx);
        assert_eq!(total_reads(trace), 0, "{:?}", trace.lines());
    });
}

#[gpui::test]
fn removed_file_returning_with_same_length_and_time_loads_again(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .settings(json!({"theme": {"mode": "dark"}}))
        .boot(cx);
    let path = app.paths().themes_dir().join("returning.json");
    let t1 = old_time(60);
    let body = vscode_theme("Returning Theme", "#234567").to_string();

    write_with_time(&path, &body, t1);
    tick(cx);
    cx.update(|cx| yard_ui::choose_theme(cx, "Returning Theme"));
    cx.run_until_parked();
    cx.read(|cx| expect(cx, "Returning Theme", 0x234567));

    fs::remove_file(&path).unwrap();
    tick(cx);
    cx.read(|cx| {
        assert_eq!(active_theme(cx), "One Dark");
        assert!(
            !theme_list(cx)
                .iter()
                .any(|entry| entry.name == "Returning Theme")
        );
    });

    write_with_time(&path, &body, t1);
    capture_trace(|trace| {
        tick(cx);
        assert_eq!(read_count(trace, &path), 1);
    });
    cx.read(|cx| expect(cx, "Returning Theme", 0x234567));
}

#[cfg(unix)]
#[gpui::test]
fn symlink_target_change_with_same_length_and_time_updates_theme(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .settings(json!({"theme": {"mode": "dark"}}))
        .boot(cx);
    let dir = app.paths().themes_dir();
    let first = dir.join("targets/first.json");
    let second = dir.join("targets/second.json");
    let link = dir.join("active-link.json");
    let t1 = old_time(60);

    let first_body = vscode_theme("Linked Theme", "#112233").to_string();
    let second_body = vscode_theme("Linked Theme", "#445566").to_string();
    assert_eq!(first_body.len(), second_body.len());
    write_with_time(&first, &first_body, t1);
    write_with_time(&second, &second_body, t1);
    std::os::unix::fs::symlink(&first, &link).unwrap();

    tick(cx);
    cx.update(|cx| yard_ui::choose_theme(cx, "Linked Theme"));
    cx.run_until_parked();
    cx.read(|cx| expect(cx, "Linked Theme", 0x112233));

    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&second, &link).unwrap();
    tick(cx);
    cx.read(|cx| expect(cx, "Linked Theme", 0x445566));
}

#[gpui::test]
fn unreadable_include_loads_once_it_becomes_a_file(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .settings(json!({"theme": {"mode": "dark"}}))
        .boot(cx);
    let dir = app.paths().themes_dir();
    let include = dir.join("base/shared.json");
    let child = dir.join("child.json");
    let t1 = old_time(60);

    fs::create_dir_all(&include).unwrap();
    write_with_time(
        &child,
        &json!({"name": "Folder Include", "include": "./base/shared.json"}).to_string(),
        t1,
    );
    tick(cx);
    cx.read(|cx| {
        assert!(
            !theme_list(cx)
                .iter()
                .any(|entry| entry.name == "Folder Include")
        );
    });

    fs::remove_dir(&include).unwrap();
    write_with_time(
        &include,
        &json!({"type": "dark", "colors": {"editor.background": "#336699"}}).to_string(),
        t1,
    );
    capture_trace(|trace| {
        tick(cx);
        assert_eq!(read_count(trace, &include), 1);
    });
    cx.update(|cx| yard_ui::choose_theme(cx, "Folder Include"));
    cx.run_until_parked();
    cx.read(|cx| expect(cx, "Folder Include", 0x336699));

    capture_trace(|trace| {
        tick(cx);
        assert_eq!(total_reads(trace), 0, "{:?}", trace.lines());
    });
}
