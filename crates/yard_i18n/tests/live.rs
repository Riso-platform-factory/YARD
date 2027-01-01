yard_log_capture::install_before_main!();

use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement, Render, SharedString,
    StyleRefinement, Styled, TestAppContext, Window, div,
};
use serde_json::json;
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_i18n::{init, locale, on_locale_change, register, set_system_locale_for_tests, t};
use yard_settings::WriteOutcome;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-i18n-live-{}-{}-{nanos:x}",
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

struct GreetingView {
    shown: SharedString,
}

impl Render for GreetingView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.shown = t(cx, "app.hello");
        div().child(self.shown.clone())
    }
}

struct RootView {
    greeting: Entity<GreetingView>,
}

impl Render for RootView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            self.greeting
                .clone()
                .cached(StyleRefinement::default().size_full()),
        )
    }
}

fn open_greeting_window(cx: &mut TestAppContext) -> Entity<GreetingView> {
    let window = cx.add_window(|_, cx| RootView {
        greeting: cx.new(|_| GreetingView {
            shown: SharedString::default(),
        }),
    });
    cx.read(|cx| window.read(cx).unwrap().greeting.clone())
}

fn shown_text(greeting: &Entity<GreetingView>, cx: &TestAppContext) -> SharedString {
    cx.read(|cx| greeting.read(cx).shown.clone())
}

fn setup(cx: &mut TestAppContext, watch_file: bool) -> (TempDir, PathBuf) {
    let dir = TempDir::new();
    let path = dir.path().join("settings.json");
    fs::write(&path, "{}").unwrap();
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, path.clone());
        if watch_file {
            yard_settings::watch(cx);
        }
        init(cx);
        set_system_locale_for_tests(cx, None);
        register(cx, "app", "en", r#"{"hello": "Hello"}"#).unwrap();
        register(cx, "app", "vi", r#"{"hello": "Xin chào"}"#).unwrap();
    });
    (dir, path)
}

#[gpui::test]
fn changing_language_through_settings_write_redraws_view_and_updates_locale(
    cx: &mut TestAppContext,
) {
    let (_dir, _path) = setup(cx, false);
    let greeting = open_greeting_window(cx);

    cx.read(|cx| assert_eq!(locale(cx).as_str(), "en"));
    assert_eq!(shown_text(&greeting, cx).as_str(), "Hello");

    // Writing `language.locale` updates `locale(cx)` and refreshes windows so
    // the cached child view re-renders with the new language without a restart.
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!("vi")));
    let outcome = settle(cx, task);
    assert_eq!(outcome, WriteOutcome::Written);
    cx.read(|cx| assert_eq!(locale(cx).as_str(), "vi"));
    assert_eq!(shown_text(&greeting, cx).as_str(), "Xin chào");

    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!(null)));
    let outcome = settle(cx, task);
    assert_eq!(outcome, WriteOutcome::Written);
    cx.read(|cx| assert_eq!(locale(cx).as_str(), "en"));
    assert_eq!(shown_text(&greeting, cx).as_str(), "Hello");
}

#[gpui::test]
fn changing_language_in_settings_file_reloads_and_redraws_view(cx: &mut TestAppContext) {
    let (_dir, path) = setup(cx, true);
    let greeting = open_greeting_window(cx);

    cx.read(|cx| assert_eq!(locale(cx).as_str(), "en"));
    assert_eq!(shown_text(&greeting, cx).as_str(), "Hello");

    fs::write(&path, r#"{"language": {"locale": "vi"}}"#).unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();

    cx.read(|cx| assert_eq!(locale(cx).as_str(), "vi"));
    assert_eq!(shown_text(&greeting, cx).as_str(), "Xin chào");

    fs::write(&path, "{}").unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();

    cx.read(|cx| assert_eq!(locale(cx).as_str(), "en"));
    assert_eq!(shown_text(&greeting, cx).as_str(), "Hello");
}

#[gpui::test]
fn on_locale_change_runs_once_per_effective_change_and_skips_unchanged_publications(
    cx: &mut TestAppContext,
) {
    let (_dir, path) = setup(cx, true);
    let seen = Rc::new(RefCell::new(Vec::<String>::new()));
    cx.update(|cx| {
        let seen = seen.clone();
        on_locale_change(cx, move |cx| {
            seen.borrow_mut().push(locale(cx).to_string());
        });
    });

    assert!(seen.borrow().is_empty());

    // Setting publication that keeps the effective locale at "en" does not fire the listener.
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!("en")));
    let outcome = settle(cx, task);
    assert_eq!(outcome, WriteOutcome::Written);
    assert!(
        seen.borrow().is_empty(),
        "unchanged effective locale (null -> en) must not run listener: {:?}",
        seen.borrow()
    );

    // Unsupported language still resolves to "en".
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!("fr")));
    let outcome = settle(cx, task);
    assert_eq!(outcome, WriteOutcome::Written);
    assert!(
        seen.borrow().is_empty(),
        "unchanged effective locale (en -> fr/en) must not run listener: {:?}",
        seen.borrow()
    );

    // Effective change: "en" -> "vi".
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!("vi")));
    let outcome = settle(cx, task);
    assert_eq!(outcome, WriteOutcome::Written);
    assert_eq!(*seen.borrow(), ["vi"]);

    // Regional setting that still resolves to "vi" does not fire the listener again.
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!("vi-VN")));
    let outcome = settle(cx, task);
    assert_eq!(outcome, WriteOutcome::Written);
    assert_eq!(*seen.borrow(), ["vi"]);

    // File reload with unchanged locale does not fire the listener.
    fs::write(&path, r#"{"language": {"locale": "vi-VN"}, "other": 1}"#).unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(*seen.borrow(), ["vi"]);

    // Effective change back: "vi" -> "en".
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!(null)));
    let outcome = settle(cx, task);
    assert_eq!(outcome, WriteOutcome::Written);
    assert_eq!(*seen.borrow(), ["vi", "en"]);
}

#[gpui::test]
fn locale_apply_runs_on_settings_file_reload(cx: &mut TestAppContext) {
    yard_log_capture::capture_trace(|trace| {
        let (_dir, path) = setup(cx, true);
        let group_start = trace.groups().len();
        let line_start = trace.lines().len();

        fs::write(&path, r#"{"language": {"locale": "vi"}}"#).unwrap();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();

        cx.read(|cx| assert_eq!(locale(cx).as_str(), "vi"));
        let all_groups = trace.groups();
        let all_lines = trace.lines();
        let spans = &all_groups[group_start..];
        let events = &all_lines[line_start..];
        let apply_span = spans
            .iter()
            .find(|span| span.target.starts_with("yard_i18n") && span.name == "locale-apply")
            .unwrap_or_else(|| panic!("expected locale-apply span on file reload, got {spans:#?}"));
        assert_eq!(apply_span.level, tracing::Level::INFO);
        assert!(apply_span.entered, "locale-apply span must be entered");
        assert_eq!(
            apply_span.fields.get("status").map(String::as_str),
            Some("matched")
        );
        assert!(
            events.iter().any(|event| {
                event.target.starts_with("yard_i18n")
                    && event.group == Some(apply_span.id)
                    && event.level == tracing::Level::DEBUG
                    && event.message == "applied"
            }),
            "expected debug!(\"applied\") inside locale-apply on file reload, got {events:#?}"
        );

        let group_start = all_groups.len();
        let line_start = all_lines.len();
        fs::write(&path, "{}").unwrap();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();

        cx.read(|cx| assert_eq!(locale(cx).as_str(), "en"));
        let all_groups = trace.groups();
        let all_lines = trace.lines();
        let spans = &all_groups[group_start..];
        let events = &all_lines[line_start..];
        let apply_span = spans
            .iter()
            .find(|span| span.target.starts_with("yard_i18n") && span.name == "locale-apply")
            .unwrap_or_else(|| {
                panic!("expected locale-apply span on reset file reload, got {spans:#?}")
            });
        assert!(apply_span.entered, "locale-apply span must be entered");
        assert_eq!(
            apply_span.fields.get("status").map(String::as_str),
            Some("default")
        );
        assert!(
            events.iter().any(|event| {
                event.target.starts_with("yard_i18n")
                    && event.group == Some(apply_span.id)
                    && event.level == tracing::Level::DEBUG
                    && event.message == "applied"
            }),
            "expected debug!(\"applied\") inside locale-apply on reset file reload, got {events:#?}"
        );
    });
}

fn settle<T: 'static>(cx: &TestAppContext, task: gpui::Task<T>) -> T {
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    slot.borrow_mut().take().expect("task did not complete")
}
