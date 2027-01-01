//! The appearance is read when a window opens, so a change made while no
//! window was open is followed (docs/src/themes.md, "System Appearance and
//! Choosing a Theme"). Every platform runs this file.
//!
//! A test window always reports the light appearance. A change nothing saw is
//! therefore staged the other way round: the application last recorded dark,
//! and the window that opens finds light.

yard_log_capture::install_before_main!();

use gpui::{App, TestAppContext};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use yard_log_capture::Trace;
use yard_ui::{active_theme, apply_theme_setting, follow_appearance};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-ui-appearance-at-open-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn settings(&self, content: &str) -> PathBuf {
        let path = self.0.join("settings.json");
        fs::write(&path, content).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn mark(trace: &Trace) -> (usize, usize) {
    (trace.groups().len(), trace.lines().len())
}

fn groups_since(
    trace: &Trace,
    mark: (usize, usize),
    name: &str,
) -> Vec<yard_log_capture::TraceGroup> {
    trace.groups()[mark.0..]
        .iter()
        .filter(|group| group.target.starts_with("yard_ui") && group.name == name)
        .cloned()
        .collect()
}

fn lines_since(trace: &Trace, mark: (usize, usize)) -> Vec<yard_log_capture::TraceLine> {
    trace.lines()[mark.1..]
        .iter()
        .filter(|line| line.target.starts_with("yard_ui"))
        .cloned()
        .collect()
}

fn problems(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| record.target.starts_with("yard") && record.level <= log::Level::Warn)
        .map(|record| record.message)
        .collect()
}

fn record(cx: &mut App, appearance: theme::Appearance) {
    theme::SystemAppearance::global_mut(cx).0 = appearance;
}

fn recorded(cx: &TestAppContext) -> theme::Appearance {
    cx.read(|cx| theme::SystemAppearance::global(cx).0)
}

// The startup of an application whose last recorded appearance is `last`.
fn startup(cx: &mut App, settings: PathBuf, last: theme::Appearance) {
    yard_settings::init(cx);
    yard_settings::load(cx, settings);
    yard_ui::init(cx);
    record(cx, last);
    apply_theme_setting(cx);
}

// A window the theme setting follows, as the startup opens one.
fn open_window(cx: &mut TestAppContext) {
    cx.add_window(|window, cx| {
        follow_appearance(window, cx);
        gpui::EmptyView
    });
    cx.run_until_parked();
}

// A switch sets the theme global again.
fn theme_switches(cx: &mut App) -> (Arc<AtomicU64>, gpui::Subscription) {
    let switches = Arc::new(AtomicU64::new(0));
    let counted = switches.clone();
    let subscription = cx.observe_global::<theme::GlobalTheme>(move |_| {
        counted.fetch_add(1, Ordering::Relaxed);
    });
    (switches, subscription)
}

// Guard: GPUI reports the appearance to a new window's observers.
#[gpui::test]
fn a_window_opened_after_the_system_changed_uses_the_new_appearance(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|_| {
        let temp = TempDir::new();
        let settings = temp.settings("{}");
        cx.update(|cx| startup(cx, settings, theme::Appearance::Dark));
        cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
        assert!(cx.windows().is_empty());

        open_window(cx);

        cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
        assert_eq!(recorded(cx), theme::Appearance::Light);
    });
}

#[gpui::test]
fn a_change_found_at_open_is_logged_once(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let temp = TempDir::new();
        let settings = temp.settings("{}");
        cx.update(|cx| startup(cx, settings, theme::Appearance::Dark));
        let mark = mark(trace);

        open_window(cx);
        // The second window finds what the first one recorded.
        open_window(cx);

        let changes = groups_since(trace, mark, "appearance-change");
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert_eq!(
            changes[0].fields.get("appearance").map(String::as_str),
            Some("light")
        );
        let applies = groups_since(trace, mark, "theme-apply");
        assert_eq!(applies.len(), 1, "{applies:?}");
        assert_eq!(
            applies[0].fields.get("theme").map(String::as_str),
            Some("One Light"),
            "{applies:?}"
        );
        let events = lines_since(trace, mark);
        assert!(
            events
                .iter()
                .any(|line| line.group == Some(applies[0].id) && line.message == "applied"),
            "{events:?}"
        );
        assert!(
            !events.iter().any(|line| line.message.contains("unchanged")),
            "{events:?}"
        );
        assert!(problems(trace).is_empty(), "{:?}", problems(trace));
    });
}

// Guard: an appearance that did not change is not reported at all.
#[gpui::test]
fn an_unchanged_appearance_at_open_logs_nothing(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let temp = TempDir::new();
        let settings = temp.settings("{}");
        cx.update(|cx| startup(cx, settings, theme::Appearance::Light));
        let (switches, _subscription) = cx.update(theme_switches);
        let mark = mark(trace);

        open_window(cx);

        cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
        assert_eq!(switches.load(Ordering::Relaxed), 0);
        assert!(groups_since(trace, mark, "appearance-change").is_empty());
        assert!(groups_since(trace, mark, "theme-apply").is_empty());
        assert!(problems(trace).is_empty(), "{:?}", problems(trace));
    });
}

// Guard: the application's startup order, then its first window.
#[gpui::test]
fn the_startup_theme_is_not_applied_again_by_the_first_window(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let temp = TempDir::new();
        let settings = temp.settings("{}");
        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, settings);
            yard_ui::init(cx);
            yard_ui::register_window_bar_colors(cx);
            yard_ui::register_theme_setting(cx);
            yard_ui::register_accessibility_setting(cx);
            yard_ui::finish_theme_startup(cx);
        });
        cx.run_until_parked();
        cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
        let (switches, _subscription) = cx.update(theme_switches);
        let mark = mark(trace);

        open_window(cx);

        assert_eq!(switches.load(Ordering::Relaxed), 0);
        assert!(groups_since(trace, mark, "theme-apply").is_empty());
    });
}

// Guard: a fixed mode does not follow what the window finds.
#[gpui::test]
fn a_fixed_mode_ignores_the_appearance_found_at_open(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        for (mode, theme_name) in [("dark", "One Dark"), ("light", "One Light")] {
            let mut app = cx.new_app();
            let temp = TempDir::new();
            let settings = temp.settings(&format!(r#"{{"theme": {{"mode": "{mode}"}}}}"#));
            app.update(|cx| startup(cx, settings, theme::Appearance::Dark));
            let (switches, _subscription) = app.update(theme_switches);
            let mark = mark(trace);

            open_window(&mut app);

            app.read(|cx| assert_eq!(active_theme(cx), theme_name, "mode {mode}"));
            assert_eq!(switches.load(Ordering::Relaxed), 0, "mode {mode}");
            assert!(
                groups_since(trace, mark, "theme-apply").is_empty(),
                "mode {mode}"
            );
        }
    });
}
