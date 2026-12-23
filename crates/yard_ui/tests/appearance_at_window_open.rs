//! YARD#166 item 2: the appearance is read when a window opens, so a change
//! made while no window was open is followed (docs/src/themes.md, "System
//! Appearance and Choosing a Theme"). Every platform runs this file.
//!
//! A test window always reports the light appearance. A change nothing saw is
//! therefore staged the other way round: the application last recorded dark,
//! and the window that opens finds light.

use gpui::{App, TestAppContext};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, Once, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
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

static LOCK: Mutex<()> = Mutex::new(());
static INIT: Once = Once::new();
static PROBLEMS: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard") && metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            PROBLEMS.lock().unwrap().push(record.args().to_string());
        }
    }

    fn flush(&self) {}
}

#[derive(Default)]
struct Records {
    spans: Vec<String>,
    entered: Vec<u64>,
    // Each event as `group: fields`.
    events: Vec<String>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Records>>);

#[derive(Default)]
struct Fields(String);

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write as _;
        write!(self.0, " {}={value:?}", field.name()).unwrap();
    }
}

impl tracing::Subscriber for Trace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        let mut records = self.0.lock().unwrap();
        records
            .spans
            .push(format!("{}{}", attributes.metadata().name(), fields.0));
        tracing::span::Id::from_u64(records.spans.len() as u64)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        if !event.metadata().target().starts_with("yard_ui") {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut records = self.0.lock().unwrap();
        let group = records
            .entered
            .last()
            .map_or("none", |id| records.spans[*id as usize - 1].as_str());
        let line = format!("{group}:{}", fields.0);
        records.events.push(line);
    }

    fn enter(&self, id: &tracing::span::Id) {
        self.0.lock().unwrap().entered.push(id.into_u64());
    }

    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(self.0.lock().unwrap().entered.pop(), Some(id.into_u64()));
    }
}

impl Trace {
    fn mark(&self) -> (usize, usize) {
        let records = self.0.lock().unwrap();
        (records.spans.len(), records.events.len())
    }

    // The groups opened since `mark` whose name is `name`.
    fn groups(&self, mark: (usize, usize), name: &str) -> Vec<String> {
        self.0.lock().unwrap().spans[mark.0..]
            .iter()
            .filter(|span| span.split(' ').next() == Some(name))
            .cloned()
            .collect()
    }

    fn events(&self, mark: (usize, usize)) -> Vec<String> {
        self.0.lock().unwrap().events[mark.1..].to_vec()
    }
}

fn lock() -> MutexGuard<'static, ()> {
    INIT.call_once(|| {
        log::set_logger(&Diagnostics).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
    });
    let guard = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    PROBLEMS.lock().unwrap().clear();
    guard
}

fn problems() -> Vec<String> {
    PROBLEMS.lock().unwrap().clone()
}

// Every test runs, startup and all, under the lock and its own subscriber.
fn captured(cx: &mut TestAppContext, test: impl FnOnce(&mut TestAppContext, &Trace)) {
    let _guard = lock();
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || test(cx, &trace));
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
    captured(cx, |cx, _| {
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
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let settings = temp.settings("{}");
        cx.update(|cx| startup(cx, settings, theme::Appearance::Dark));
        let mark = trace.mark();

        open_window(cx);
        // The second window finds what the first one recorded.
        open_window(cx);

        assert_eq!(
            trace.groups(mark, "appearance-change"),
            ["appearance-change appearance=light"]
        );
        assert_eq!(trace.groups(mark, "theme-apply").len(), 1);
        let events = trace.events(mark);
        assert!(
            events.iter().any(|line| line.starts_with("theme-apply")
                && line.contains("theme=One Light")
                && line.ends_with("message=applied")),
            "{events:?}"
        );
        assert!(
            !events.iter().any(|line| line.contains("unchanged")),
            "{events:?}"
        );
        assert!(problems().is_empty(), "{:?}", problems());
    });
}

// Guard: an appearance that did not change is not reported at all.
#[gpui::test]
fn an_unchanged_appearance_at_open_logs_nothing(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let settings = temp.settings("{}");
        cx.update(|cx| startup(cx, settings, theme::Appearance::Light));
        let (switches, _subscription) = cx.update(theme_switches);
        let mark = trace.mark();

        open_window(cx);

        cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
        assert_eq!(switches.load(Ordering::Relaxed), 0);
        assert!(trace.groups(mark, "appearance-change").is_empty());
        assert!(trace.groups(mark, "theme-apply").is_empty());
        assert!(problems().is_empty(), "{:?}", problems());
    });
}

// Guard: the application's startup order, then its first window.
#[gpui::test]
fn the_startup_theme_is_not_applied_again_by_the_first_window(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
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
        let mark = trace.mark();

        open_window(cx);

        assert_eq!(switches.load(Ordering::Relaxed), 0);
        assert!(trace.groups(mark, "theme-apply").is_empty());
    });
}

// Guard: a fixed mode does not follow what the window finds.
#[gpui::test]
fn a_fixed_mode_ignores_the_appearance_found_at_open(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        for (mode, theme_name) in [("dark", "One Dark"), ("light", "One Light")] {
            let mut app = cx.new_app();
            let temp = TempDir::new();
            let settings = temp.settings(&format!(r#"{{"theme": {{"mode": "{mode}"}}}}"#));
            app.update(|cx| startup(cx, settings, theme::Appearance::Dark));
            let (switches, _subscription) = app.update(theme_switches);
            let mark = trace.mark();

            open_window(&mut app);

            app.read(|cx| assert_eq!(active_theme(cx), theme_name, "mode {mode}"));
            assert_eq!(switches.load(Ordering::Relaxed), 0, "mode {mode}");
            assert!(trace.groups(mark, "theme-apply").is_empty(), "mode {mode}");
        }
    });
}
