use gpui::TestAppContext;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_log_capture::{DiagnosticRecord, Trace, TraceGroup, TraceLine};
use yard_ui::load_user_themes;

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-ui-user-themes-logging-{}-{}-{nanos:x}",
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

fn crate_of(target: &str) -> &str {
    target.split("::").next().unwrap_or(target)
}

fn watched(target: &str) -> bool {
    !target.starts_with("yard_ui::colors") && crate_of(target) == "yard_ui"
}

fn watched_groups(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|g| watched(&g.target))
        .collect()
}

fn watched_events(trace: &Trace) -> Vec<TraceLine> {
    trace
        .lines()
        .into_iter()
        .filter(|e| watched(&e.target))
        .collect()
}

fn watched_diagnostics(trace: &Trace) -> Vec<DiagnosticRecord> {
    trace
        .records()
        .into_iter()
        .filter(|d| watched(&d.target))
        .collect()
}

fn text(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(value)
}

const FAMILY: &str = r##"{
    "name": "Logged",
    "author": "yard's tests",
    "themes": [
        {"name": "Logged One", "appearance": "dark", "style": {"background": "#101010ff"}},
        {"name": "Logged Two", "appearance": "light", "style": {"background": "#efeff0ff"}}
    ]
}"##;

fn load_in_app_init(cx: &mut gpui::App, dir: &Path) -> (u64, usize) {
    let app_init = tracing::info_span!("app-init");
    let app_init_id = app_init.id().unwrap().into_u64();
    let count = {
        let _group = app_init.entered();
        yard_ui::init(cx);
        load_user_themes(cx, dir)
    };
    (app_init_id, count)
}

fn assert_group(group: &TraceGroup, name: &str) {
    assert_eq!(group.level, tracing::Level::INFO);
    assert_eq!(group.name, name);
    assert!(
        group.entered,
        "group {} was opened but never entered",
        group.name
    );
}

fn assert_theme_load_group(group: &TraceGroup, app_init: u64, expected_path: &Path, count: usize) {
    assert_group(group, "theme-load");
    assert_eq!(
        group.parent,
        Some(app_init),
        "theme-load must sit inside the group open when load_user_themes is called"
    );
    assert_eq!(
        group.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        ["count", "path", "source"],
        "unexpected theme-load fields: {:#?}",
        group.fields
    );
    assert_eq!(group.fields["source"], "user");
    assert_eq!(group.fields["count"], count.to_string());
    let actual = &group.fields["path"];
    let display = expected_path.display().to_string();
    let debug = format!("{expected_path:?}");
    assert!(
        actual == &display || actual == &debug,
        "expected theme-load path {display} (or {debug}), got {actual}"
    );
}

fn assert_debug_event(
    event: &TraceLine,
    expected_group: u64,
    expected_message: &str,
    expected_fields: &[(&str, &str)],
) {
    assert_eq!(event.group, Some(expected_group));
    assert_eq!(event.level, tracing::Level::DEBUG);
    assert_eq!(event.message, expected_message);
    let expected: BTreeMap<String, String> = expected_fields
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    let actual: BTreeMap<String, String> = event
        .fields
        .iter()
        .map(|(key, value)| (key.clone(), text(value).to_owned()))
        .collect();
    assert_eq!(actual, expected);
}

fn events_in_group(events: &[TraceLine], cursor: usize, group: u64) -> Vec<&TraceLine> {
    events[cursor..]
        .iter()
        .filter(|event| event.group == Some(group))
        .collect()
}

#[gpui::test]
fn load_user_themes_opens_themes_load_and_logs_every_contract_line(cx: &mut TestAppContext) {
    let temp = TempDir::new();

    yard_log_capture::capture_logs(|trace| {
        // 1. Folder whose files meet every fate, in the order of their names.
        let dir = temp.path().join("themes");
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("a-family.json"), FAMILY).unwrap();
        fs::write(
            dir.join("b-broken.json"),
            r#"{"name": "Broken", "themes": ["#,
        )
        .unwrap();
        fs::write(dir.join("c-notafamily.json"), r#"{"name": "No themes"}"#).unwrap();
        fs::write(dir.join("d-notes.txt"), FAMILY).unwrap();
        fs::write(dir.join("sub/e-inner.json"), FAMILY).unwrap();

        let (app_init, count) = cx.update(|cx| load_in_app_init(cx, &dir));
        assert_eq!(count, 2);
        let (groups_cursor, events_cursor, diagnostics_cursor) = {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let [ui_init, bundled, load] = &groups[..] else {
                panic!("expected ui-init and two theme-load groups, got {groups:#?}");
            };
            assert_group(ui_init, "ui-init");
            assert_group(bundled, "theme-load");
            assert_eq!(bundled.parent, Some(ui_init.id));
            assert_theme_load_group(load, app_init, &dir, count);

            let matched = events_in_group(&events, 0, load.id);
            assert_eq!(
                matched.len(),
                2,
                "expected 2 events inside theme-load, got {matched:#?}"
            );
            let (loaded, done) = (matched[0], matched[1]);
            assert_debug_event(
                loaded,
                load.id,
                "theme file loaded",
                &[("file", "a-family.json"), ("themes", "2")],
            );
            assert_debug_event(done, load.id, "user themes loaded", &[("count", "2")]);

            let [broken_warn, family_warn] = &diagnostics[..] else {
                panic!("expected 2 diagnostics, got {diagnostics:#?}");
            };
            assert_eq!(broken_warn.level, log::Level::Warn);
            assert_eq!(broken_warn.group, Some(load.id));
            let Some(reason) = broken_warn
                .message
                .strip_prefix("the theme file b-broken.json cannot be read: ")
            else {
                panic!("unexpected diagnostic message: {}", broken_warn.message);
            };
            assert!(!reason.trim().is_empty());
            assert_eq!(family_warn.level, log::Level::Warn);
            assert_eq!(family_warn.group, Some(load.id));
            assert_eq!(
                family_warn.message,
                "the theme file c-notafamily.json cannot be read: not a theme in Zed or VS Code format"
            );

            assert!(
                loaded.order < broken_warn.order
                    && broken_warn.order < family_warn.order
                    && family_warn.order < done.order,
                "the load must take the files in the order of their names"
            );
            (groups.len(), events.len(), diagnostics.len())
        };

        // 2. Missing folder logs absence and zero themes inside theme-load.
        let missing = temp.path().join("absent");
        assert!(!missing.exists());
        let app = cx.new_app();
        let (app_init, count) = app.update(|cx| load_in_app_init(cx, &missing));
        assert_eq!(count, 0);
        {
            let groups = watched_groups(trace);
            let events = watched_events(trace);
            let diagnostics = watched_diagnostics(trace);
            let [ui_init, bundled, load] = &groups[groups_cursor..] else {
                panic!(
                    "expected ui-init and two theme-load groups, got {:#?}",
                    &groups[groups_cursor..]
                );
            };
            assert_group(ui_init, "ui-init");
            assert_group(bundled, "theme-load");
            assert_eq!(bundled.parent, Some(ui_init.id));
            assert_theme_load_group(load, app_init, &missing, count);

            let matched = events_in_group(&events, events_cursor, load.id);
            assert_eq!(
                matched.len(),
                2,
                "expected `no themes folder` and a zero-count summary inside theme-load, got {matched:#?}"
            );
            assert_debug_event(matched[0], load.id, "no themes folder", &[]);
            assert_debug_event(matched[1], load.id, "user themes loaded", &[("count", "0")]);
            assert!(
                diagnostics[diagnostics_cursor..].is_empty(),
                "expected no diagnostics, got {:#?}",
                &diagnostics[diagnostics_cursor..]
            );
        }
    });
}

fn rgba_bytes(color: gpui::Hsla) -> [u8; 4] {
    let rgba = gpui::Rgba::from(color);
    [rgba.r, rgba.g, rgba.b, rgba.a].map(|v| (v * 255.).round() as u8)
}

fn assert_contrast_warning(diagnostic: &DiagnosticRecord, file: &str, name: &str, ratio: &str) {
    assert_eq!(diagnostic.level, log::Level::Warn, "{}", diagnostic.message);
    assert!(diagnostic.group.is_some(), "{}", diagnostic.message);
    let message = &diagnostic.message;
    assert!(message.contains(file), "{message}");
    assert!(message.contains("hard to read"), "{message}");
    assert!(message.contains(&format!("\"{name}\"")), "{message}");
    assert!(message.contains(&format!("{ratio}:1")), "{message}");
    assert!(message.contains("4.5:1"), "{message}");
    assert!(!message.contains('#'), "{message}");
}

fn load_themes_checked(
    cx: &mut TestAppContext,
    dir: &Path,
    expected_count: usize,
    secrets: &[&str],
) -> Vec<DiagnosticRecord> {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_log_capture::capture_logs(|trace| {
            let count = load_user_themes(cx, dir);
            assert_eq!(count, expected_count);
            if !secrets.is_empty() {
                trace.assert_absent(secrets, "color value logged");
            }
            watched_diagnostics(trace)
        })
    })
}

#[gpui::test]
fn low_contrast_user_zed_theme_warns_without_color_values_and_loads_unchanged(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let dir = temp.path().join("themes");
    fs::create_dir_all(&dir).unwrap();
    // #555555 on #000000 is 2.8168:1 -> cut to 2.8.
    fs::write(
        dir.join("low-dark.json"),
        r##"{
            "name": "Low Family",
            "author": "yard's tests",
            "themes": [
                {
                    "name": "Low Dark",
                    "appearance": "dark",
                    "style": {"text": "#555555ff", "background": "#000000ff"}
                }
            ]
        }"##,
    )
    .unwrap();

    let diagnostics = load_themes_checked(cx, &dir, 1, &["555555", "000000"]);
    let [diag] = diagnostics.as_slice() else {
        panic!("expected 1 warning, got {diagnostics:#?}");
    };
    assert_contrast_warning(diag, "low-dark.json", "Low Dark", "2.8");

    cx.read(|cx| {
        let theme = theme::ThemeRegistry::global(cx)
            .get("Low Dark")
            .expect("low-contrast theme must still be registered");
        assert_eq!(
            rgba_bytes(theme.styles.colors.text),
            [0x55, 0x55, 0x55, 0xff]
        );
        assert_eq!(
            rgba_bytes(theme.styles.colors.background),
            [0x00, 0x00, 0x00, 0xff]
        );
    });
}

#[gpui::test]
fn contrast_limit_warns_just_under_and_stays_silent_just_over(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let dir = temp.path().join("themes");
    fs::create_dir_all(&dir).unwrap();
    // WCAG 2.0 on #ffffff: #767676 is 4.5422:1; #777777 is 4.4781:1 -> cut to 4.4.
    fs::write(
        dir.join("just-over.json"),
        r##"{
            "name": "Over",
            "author": "yard's tests",
            "themes": [
                {
                    "name": "Just Over",
                    "appearance": "light",
                    "style": {"text": "#767676ff", "background": "#ffffffff"}
                }
            ]
        }"##,
    )
    .unwrap();
    fs::write(
        dir.join("just-under.json"),
        r##"{
            "name": "Under",
            "author": "yard's tests",
            "themes": [
                {
                    "name": "Just Under",
                    "appearance": "light",
                    "style": {"text": "#777777ff", "background": "#ffffffff"}
                }
            ]
        }"##,
    )
    .unwrap();

    let diagnostics = load_themes_checked(cx, &dir, 2, &[]);
    let [diag] = diagnostics.as_slice() else {
        panic!("expected 1 warning, got {diagnostics:#?}");
    };
    assert_contrast_warning(diag, "just-under.json", "Just Under", "4.4");
}

#[gpui::test]
fn translucent_text_is_composited_over_background_for_contrast(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let dir = temp.path().join("themes");
    fs::create_dir_all(&dir).unwrap();
    // #00000070 on #ffffff composites to gray 143/255, 3.2340:1 -> 3.2.
    fs::write(
        dir.join("translucent.json"),
        r##"{
            "name": "Translucent",
            "author": "yard's tests",
            "themes": [
                {
                    "name": "Translucent Text",
                    "appearance": "light",
                    "style": {"text": "#00000070", "background": "#ffffffff"}
                }
            ]
        }"##,
    )
    .unwrap();

    let diagnostics = load_themes_checked(cx, &dir, 1, &["000000", "ffffff"]);
    let [diag] = diagnostics.as_slice() else {
        panic!("expected 1 warning, got {diagnostics:#?}");
    };
    assert_contrast_warning(diag, "translucent.json", "Translucent Text", "3.2");

    cx.read(|cx| {
        let theme = theme::ThemeRegistry::global(cx)
            .get("Translucent Text")
            .expect("translucent theme must still be registered");
        assert_eq!(
            rgba_bytes(theme.styles.colors.text),
            [0x00, 0x00, 0x00, 0x70]
        );
        assert_eq!(
            rgba_bytes(theme.styles.colors.background),
            [0xff, 0xff, 0xff, 0xff]
        );
    });
}

#[gpui::test]
fn family_with_one_low_contrast_theme_warns_only_for_that_theme(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let dir = temp.path().join("themes");
    fs::create_dir_all(&dir).unwrap();
    // #dce0e5 on #101010 is 14.3497:1; #888888 on #ffffff is 3.5449:1 -> 3.5.
    fs::write(
        dir.join("mixed.json"),
        r##"{
            "name": "Mixed Family",
            "author": "yard's tests",
            "themes": [
                {
                    "name": "Readable Pair",
                    "appearance": "dark",
                    "style": {"text": "#dce0e5ff", "background": "#101010ff"}
                },
                {
                    "name": "Dim Pair",
                    "appearance": "light",
                    "style": {"text": "#888888ff", "background": "#ffffffff"}
                }
            ]
        }"##,
    )
    .unwrap();

    let diagnostics = load_themes_checked(cx, &dir, 2, &[]);
    let [diag] = diagnostics.as_slice() else {
        panic!("expected 1 warning, got {diagnostics:#?}");
    };
    assert_contrast_warning(diag, "mixed.json", "Dim Pair", "3.5");
    assert!(!diag.message.contains("Readable Pair"), "{}", diag.message);

    cx.read(|cx| {
        let registry = theme::ThemeRegistry::global(cx);
        assert!(registry.get("Readable Pair").is_ok());
        assert!(registry.get("Dim Pair").is_ok());
    });
}
