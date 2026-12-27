use gpui::TestAppContext;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_ui::{
    ThemeAppearance, active_theme, apply_theme_setting, choose_theme, load_user_themes, theme_list,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-ui-theme-list-{}-{}-{nanos:x}",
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

// A family of a dark and a light theme whose names sort between the bundled
// One Dark and One Light, as an extension ships them.
const BETWEEN: &str = r##"{
    "name": "Between",
    "author": "yard's tests",
    "themes": [
        {"name": "One Evening", "appearance": "dark", "style": {"background": "#223344ff"}},
        {"name": "One Late", "appearance": "light", "style": {"background": "#eeddccff"}}
    ]
}"##;

fn theme_dir(temp: &TempDir, files: &[(&str, &str)]) -> PathBuf {
    let dir = temp.path().join("themes");
    fs::create_dir_all(&dir).unwrap();
    for (name, content) in files {
        fs::write(dir.join(name), content).unwrap();
    }
    dir
}

// The store, the file, the UI, then the theme setting, as the application's
// startup does it.
fn startup(cx: &mut gpui::App, settings: &Path, content: &str, appearance: theme::Appearance) {
    fs::write(settings, content).unwrap();
    yard_settings::init(cx);
    yard_settings::load(cx, settings.to_path_buf());
    yard_ui::init(cx);
    theme::SystemAppearance::global_mut(cx).0 = appearance;
    apply_theme_setting(cx);
}

// The list as (name, appearance) pairs, in the order it is read.
fn listed(cx: &gpui::App) -> Vec<(String, &'static str)> {
    theme_list(cx)
        .into_iter()
        .map(|entry| {
            let appearance = match entry.appearance {
                ThemeAppearance::Light => "light",
                ThemeAppearance::Dark => "dark",
            };
            (entry.name.to_string(), appearance)
        })
        .collect()
}

#[gpui::test]
fn the_list_is_dark_themes_first_then_light_ones_each_group_by_name(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let settings = temp.path().join("settings.json");
    cx.update(|cx| {
        startup(
            cx,
            &settings,
            r#"{"theme": {"mode": "dark"}}"#,
            theme::Appearance::Light,
        )
    });

    // The bundled themes alone: One Dark, then One Light.
    cx.read(|cx| {
        assert_eq!(
            listed(cx),
            [
                ("One Dark".to_owned(), "dark"),
                ("One Light".to_owned(), "light"),
            ]
        )
    });

    // With the user's themes loaded, each one is in its place by name.
    let dir = theme_dir(&temp, &[("between.json", BETWEEN)]);
    cx.update(|cx| assert_eq!(load_user_themes(cx, &dir), 2));
    cx.read(|cx| {
        assert_eq!(
            listed(cx),
            [
                ("One Dark".to_owned(), "dark"),
                ("One Evening".to_owned(), "dark"),
                ("One Late".to_owned(), "light"),
                ("One Light".to_owned(), "light"),
            ]
        )
    });
}

#[gpui::test]
fn choosing_a_light_theme_with_mode_dark_writes_light_and_mode(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let settings = temp.path().join("settings.json");
    cx.update(|cx| {
        startup(
            cx,
            &settings,
            r#"{"b": 1, "theme": {"mode": "dark", "note": "kept"}, "a": 2}"#,
            theme::Appearance::Light,
        )
    });
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));

    cx.update(|cx| choose_theme(cx, "One Light"));
    cx.run_until_parked();

    // The light theme's name goes into `light`, `mode` becomes `light`, and
    // every other key and untouched bytes stay in place. One Light is active at once.
    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
    let written = fs::read_to_string(&settings).unwrap();
    assert!(
        written.starts_with(r#"{"b": 1, "theme": {"mode": "#),
        "bytes before the edited value changed: {written}"
    );
    assert!(
        written.contains(r#""note": "kept""#) && written.ends_with(r#", "a": 2}"#),
        "untouched bytes changed: {written}"
    );
    let parsed: serde_json::Value = serde_json::from_str(&written).unwrap();
    assert_eq!(
        parsed,
        serde_json::json!({
            "b": 1,
            "theme": {
                "mode": "light",
                "note": "kept",
                "light": "One Light"
            },
            "a": 2
        })
    );
    assert_eq!(
        parsed
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["b", "theme", "a"]
    );
    assert_eq!(
        parsed["theme"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["mode", "note", "light"]
    );
}

#[gpui::test]
fn choosing_a_theme_of_the_systems_appearance_with_mode_system_keeps_system(
    cx: &mut TestAppContext,
) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let settings = temp.path().join("settings.json");
    let dir = theme_dir(&temp, &[("between.json", BETWEEN)]);
    cx.update(|cx| {
        startup(
            cx,
            &settings,
            r#"{"theme": {"mode": "system"}}"#,
            theme::Appearance::Dark,
        );
        assert_eq!(load_user_themes(cx, &dir), 2);
    });
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));

    // The dark theme goes into `dark`; `mode` stays `system` and the system
    // keeps choosing, so the new theme shows because it is the one for the
    // system's appearance.
    cx.update(|cx| choose_theme(cx, "One Evening"));
    cx.run_until_parked();
    cx.read(|cx| assert_eq!(active_theme(cx), "One Evening"));
    let written = fs::read_to_string(&settings).unwrap();
    assert!(
        written.starts_with(r#"{"theme": {"mode": "system""#),
        "untouched bytes changed: {written}"
    );
    let parsed: serde_json::Value = serde_json::from_str(&written).unwrap();
    assert_eq!(
        parsed,
        serde_json::json!({
            "theme": {
                "mode": "system",
                "dark": "One Evening"
            }
        })
    );
    assert_eq!(
        parsed["theme"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["mode", "dark"]
    );

    // The light theme goes into `light`, and `mode` becomes `light`.
    cx.update(|cx| choose_theme(cx, "One Late"));
    cx.run_until_parked();
    cx.read(|cx| assert_eq!(active_theme(cx), "One Late"));
    let written = fs::read_to_string(&settings).unwrap();
    assert!(
        written.starts_with(r#"{"theme": {"mode": "#)
            && written.contains(r#""dark": "One Evening""#),
        "untouched bytes changed: {written}"
    );
    let parsed: serde_json::Value = serde_json::from_str(&written).unwrap();
    assert_eq!(
        parsed,
        serde_json::json!({
            "theme": {
                "mode": "light",
                "dark": "One Evening",
                "light": "One Late"
            }
        })
    );
    assert_eq!(
        parsed["theme"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["mode", "dark", "light"]
    );
}

#[gpui::test]
fn choosing_a_name_that_is_not_registered_writes_nothing(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let settings = temp.path().join("settings.json");
    cx.update(|cx| {
        startup(
            cx,
            &settings,
            r#"{"theme": {"mode": "dark"}}"#,
            theme::Appearance::Light,
        )
    });
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));

    // A fixed modification time makes any rewrite of the file visible.
    // Windows sets a time only through a handle open for writing.
    fs::OpenOptions::new()
        .write(true)
        .open(&settings)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000))
        .unwrap();
    let before = fs::read(&settings).unwrap();
    let before_mtime = fs::metadata(&settings).unwrap().modified().unwrap();

    cx.update(|cx| choose_theme(cx, "Solarized"));
    cx.run_until_parked();

    assert_eq!(fs::read(&settings).unwrap(), before);
    assert_eq!(
        fs::metadata(&settings).unwrap().modified().unwrap(),
        before_mtime
    );
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
}

#[derive(Default)]
struct FieldRecorder(BTreeMap<&'static str, String>);

impl tracing::field::Visit for FieldRecorder {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name(), value.to_owned());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name(), format!("{value:?}"));
    }
}

#[derive(Default)]
struct WriteEvents {
    next_id: u64,
    span_fields: BTreeMap<u64, String>,
    sequence: Vec<String>,
    chosen: usize,
}

static TRACE_LOCK: Mutex<()> = Mutex::new(());
static TRACING_INIT: OnceLock<()> = OnceLock::new();
static WRITE_EVENTS: Mutex<Option<WriteEvents>> = Mutex::new(None);

fn trace_lock() -> MutexGuard<'static, ()> {
    TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

struct OrderTrace;

impl tracing::Subscriber for OrderTrace {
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
        let mut guard = WRITE_EVENTS.lock().unwrap_or_else(|e| e.into_inner());
        let state = guard.as_mut().expect("trace state initialized");
        state.next_id += 1;
        let id = state.next_id;
        if attributes.metadata().name() == "settings-write" {
            let mut fields = FieldRecorder::default();
            attributes.record(&mut fields);
            if let Some(field) = fields.0.get("field") {
                state.span_fields.insert(id, field.clone());
                state.sequence.push(format!("open:{field}"));
            }
        }
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = FieldRecorder::default();
        event.record(&mut fields);
        if fields.0.get("message").map(String::as_str) == Some("theme chosen") {
            let mut guard = WRITE_EVENTS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(state) = guard.as_mut() {
                state.chosen += 1;
            }
        }
    }

    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}

    fn try_close(&self, id: tracing::span::Id) -> bool {
        let mut guard = WRITE_EVENTS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(state) = guard.as_mut()
            && let Some(field) = state.span_fields.remove(&id.into_u64())
        {
            state.sequence.push(format!("close:{field}"));
        }
        true
    }
}

fn with_write_trace<R>(f: impl FnOnce() -> R) -> (R, Vec<String>, usize) {
    TRACING_INIT.get_or_init(|| {
        tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::default(), || {});
    });
    *WRITE_EVENTS.lock().unwrap_or_else(|e| e.into_inner()) = Some(WriteEvents::default());
    let out = tracing::subscriber::with_default(OrderTrace, || {
        tracing::callsite::rebuild_interest_cache();
        f()
    });
    let state = WRITE_EVENTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .unwrap();
    (out, state.sequence, state.chosen)
}

struct ModePolicy;

impl yard_settings::PolicySource for ModePolicy {
    fn name(&self) -> &'static str {
        "test-mode-policy"
    }

    fn read(&self) -> yard_settings::PolicyRead {
        yard_settings::PolicyRead::Loaded(BTreeMap::from([(
            "ThemeMode".to_owned(),
            serde_json::json!("dark"),
        )]))
    }
}

#[gpui::test]
fn mode_write_runs_after_name_write_and_checks_both_outcomes(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();

    // 1. Both succeed: `light` write completes before `mode` write opens.
    let settings = temp.path().join("ordered.json");
    cx.update(|cx| {
        startup(
            cx,
            &settings,
            r#"{"theme": {"mode": "dark"}}"#,
            theme::Appearance::Light,
        )
    });
    let ((), sequence, chosen) = with_write_trace(|| {
        cx.update(|cx| choose_theme(cx, "One Light"));
        cx.run_until_parked();
    });
    assert_eq!(
        sequence,
        vec!["open:light", "close:light", "open:mode", "close:mode"],
        "mode write must start only after the name write completes"
    );
    assert_eq!(chosen, 1);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));

    // 2. Name write refused (malformed settings file): `mode` write never starts.
    let broken_settings = temp.path().join("broken.json");
    let broken_app = cx.new_app();
    broken_app.update(|cx| {
        startup(
            cx,
            &broken_settings,
            r#"{"theme": {"mode": "dark"}}"#,
            theme::Appearance::Light,
        )
    });
    let broken = b"{ not json";
    fs::write(&broken_settings, broken).unwrap();
    let ((), sequence, chosen) = with_write_trace(|| {
        broken_app.update(|cx| choose_theme(cx, "One Light"));
        broken_app.run_until_parked();
    });
    assert_eq!(
        sequence,
        vec!["open:light", "close:light"],
        "a refused name write must prevent the mode write"
    );
    assert_eq!(chosen, 0);
    assert_eq!(fs::read(&broken_settings).unwrap(), broken);
    broken_app.read(|cx| assert_eq!(active_theme(cx), "One Dark"));

    // 3. Name write succeeds, mode write refused by policy: does not report theme chosen.
    let managed_settings = temp.path().join("managed.json");
    let managed_app = cx.new_app();
    managed_app.update(|cx| {
        fs::write(&managed_settings, r#"{"theme": {"mode": "dark"}}"#).unwrap();
        yard_settings::init(cx);
        yard_settings::load(cx, managed_settings.clone());
        yard_settings::load_policies(cx, &ModePolicy);
        yard_ui::init(cx);
        theme::SystemAppearance::global_mut(cx).0 = theme::Appearance::Light;
        apply_theme_setting(cx);
    });
    let ((), sequence, chosen) = with_write_trace(|| {
        managed_app.update(|cx| choose_theme(cx, "One Light"));
        managed_app.run_until_parked();
    });
    assert_eq!(
        sequence,
        vec!["open:light", "close:light", "open:mode", "close:mode"]
    );
    assert_eq!(chosen, 0, "a refused mode write must not log theme chosen");
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(&managed_settings).unwrap()).unwrap();
    assert_eq!(saved["theme"]["light"], "One Light");
    assert_eq!(saved["theme"]["mode"], "dark");
    managed_app.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
}

#[gpui::test]
fn immediate_quit_saves_the_name_and_mode(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    cx.update(|cx| {
        startup(
            cx,
            &path,
            r#"{"theme":{"mode":"dark"}}"#,
            theme::Appearance::Dark,
        );
        choose_theme(cx, "One Light");
    });
    cx.quit();
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(saved["theme"]["light"], "One Light");
    assert_eq!(saved["theme"]["mode"], "light");
}

#[gpui::test]
fn quick_choices_save_the_last_name_and_appearance(cx: &mut TestAppContext) {
    let _guard = trace_lock();
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let dir = theme_dir(&temp, &[("between.json", BETWEEN)]);
    cx.update(|cx| {
        startup(
            cx,
            &path,
            r#"{"theme":{"mode":"system"}}"#,
            theme::Appearance::Dark,
        );
        assert_eq!(load_user_themes(cx, &dir), 2);
        choose_theme(cx, "One Late");
        choose_theme(cx, "One Evening");
    });
    cx.run_until_parked();
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(saved["theme"]["dark"], "One Evening");
    assert_eq!(saved["theme"]["mode"], "dark");
    cx.read(|cx| assert_eq!(active_theme(cx), "One Evening"));
}
