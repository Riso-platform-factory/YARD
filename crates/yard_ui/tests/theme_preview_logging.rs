use gpui::{
    App, IntoElement, KeyUpEvent, Keystroke, Modifiers, ParentElement, Render, SharedString,
    Styled, TestAppContext, VisualTestContext, Window, div, px, size,
};
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use theme::Appearance;
use yard_log_capture::{DiagnosticRecord, Trace, TraceGroup, TraceLine};
use yard_ui::{Dropdown, ThemePreview, apply_theme_setting, load_user_themes, preview_theme};

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-ui-theme-preview-logging-{}-{}-{nanos:x}",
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
        // Best-effort cleanup of the temporary test directory.
        fs::remove_dir_all(&self.0).ok();
    }
}

const PREVIEW_THEMES: &str = r##"{
    "name": "Preview Log Fixtures",
    "author": "yard tests",
    "themes": [
        {"name": "One Dusk", "appearance": "dark", "style": {"background": "#1a2430ff"}},
        {"name": "One Evening", "appearance": "dark", "style": {"background": "#223344ff"}}
    ]
}"##;

struct PreviewDropdownHost {
    options: Vec<SharedString>,
    held: Rc<RefCell<Option<ThemePreview>>>,
}

impl Render for PreviewDropdownHost {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let options = self.options.clone();
        let held = self.held.clone();
        div().size_full().child(
            Dropdown::new("theme-preview", "Theme", self.options.clone(), Some(0))
                .on_select(|_, _, _| {})
                .on_highlight(move |index, cx| {
                    let next = index
                        .and_then(|i| options.get(i))
                        .map(|name| preview_theme(cx, name));
                    *held.borrow_mut() = next;
                }),
        )
    }
}

fn crate_of(target: &str) -> &str {
    target.split("::").next().unwrap_or(target)
}

fn watched(target: &str) -> bool {
    matches!(crate_of(target), "yard_ui" | "yard_settings")
}

fn info_groups(trace: &Trace, cursor: usize) -> Vec<TraceGroup> {
    trace.groups()[cursor..]
        .iter()
        .filter(|g| watched(&g.target) && g.level <= tracing::Level::INFO)
        .cloned()
        .collect()
}

fn warnings_or_errors(
    trace: &Trace,
    lines_cursor: usize,
    diag_cursor: usize,
) -> (Vec<TraceLine>, Vec<DiagnosticRecord>) {
    let lines = trace.lines()[lines_cursor..]
        .iter()
        .filter(|line| watched(&line.target) && line.level <= tracing::Level::WARN)
        .cloned()
        .collect();
    let diagnostics = trace.records()[diag_cursor..]
        .iter()
        .filter(|record| watched(&record.target) && record.level <= log::Level::Warn)
        .cloned()
        .collect();
    (lines, diagnostics)
}

fn pump_frames(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..3 {
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
        });
        visual.run_until_parked();
    }
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    pump_frames(visual);
}

fn startup(cx: &mut App, settings: &Path, themes_dir: &Path) {
    fs::write(
        settings,
        r#"{"theme": {"mode": "dark", "dark": "One Dark"}}"#,
    )
    .unwrap();
    yard_settings::init(cx);
    yard_settings::load(cx, settings.to_path_buf());
    yard_ui::init(cx);
    theme::SystemAppearance::global_mut(cx).0 = Appearance::Light;
    assert_eq!(load_user_themes(cx, themes_dir), 2);
    apply_theme_setting(cx);
}

#[gpui::test]
fn previewing_through_a_list_and_unregistered_names_log_no_info_groups_or_warnings(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let settings = temp.path().join("settings.json");
    let themes_dir = temp.path().join("themes");
    fs::create_dir_all(&themes_dir).unwrap();
    fs::write(themes_dir.join("preview.json"), PREVIEW_THEMES).unwrap();

    yard_log_capture::capture_logs_on_all_threads(|trace| {
        cx.update(|cx| startup(cx, &settings, &themes_dir));
        let held = Rc::new(RefCell::new(None));
        let window = cx.open_window(size(px(500.), px(360.)), move |_, _| PreviewDropdownHost {
            options: vec!["One Dark".into(), "One Dusk".into(), "One Evening".into()],
            held,
        });
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        pump_frames(&mut visual);

        let trigger = visual
            .debug_bounds("theme-preview")
            .expect("dropdown trigger bounds");
        visual.simulate_click(trigger.center(), Modifiers::default());
        pump_frames(&mut visual);

        // Moving through the list after it opens writes no INFO group and no WARN/ERROR.
        let groups_cursor = trace.groups().len();
        let lines_cursor = trace.lines().len();
        let diag_cursor = trace.records().len();
        for key in ["down", "down", "up", "home", "end", "escape"] {
            press_key(&mut visual, key);
        }
        let groups = info_groups(trace, groups_cursor);
        assert!(
            groups.is_empty(),
            "moving through a preview list must open no INFO group: {groups:#?}"
        );
        let (lines, diagnostics) = warnings_or_errors(trace, lines_cursor, diag_cursor);
        assert!(
            lines.is_empty() && diagnostics.is_empty(),
            "moving through a preview list must log no warning or error: {lines:#?} {diagnostics:#?}"
        );

        // An unregistered preview logs nothing about the missing name.
        let missing = "No Such Preview Theme";
        let groups_cursor = trace.groups().len();
        let lines_cursor = trace.lines().len();
        let diag_cursor = trace.records().len();
        let preview = cx.update(|cx| preview_theme(cx, missing));
        drop(preview);
        pump_frames(&mut visual);

        let groups = info_groups(trace, groups_cursor);
        assert!(
            groups.is_empty(),
            "previewing an unregistered theme must open no INFO group: {groups:#?}"
        );
        let (lines, diagnostics) = warnings_or_errors(trace, lines_cursor, diag_cursor);
        assert!(
            lines.is_empty() && diagnostics.is_empty(),
            "previewing an unregistered theme must log no warning or error: {lines:#?} {diagnostics:#?}"
        );
        assert!(
            !trace.groups()[groups_cursor..]
                .iter()
                .any(|g| format!("{:?}", g.fields).contains(missing))
                && !trace.lines()[lines_cursor..]
                    .iter()
                    .any(|line| line.message.contains(missing)
                        || format!("{:?}", line.fields).contains(missing))
                && !trace.records()[diag_cursor..]
                    .iter()
                    .any(|record| record.message.contains(missing)),
            "previewing an unregistered theme must not log its name"
        );
    });
}
