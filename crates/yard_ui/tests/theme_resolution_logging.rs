// Every test in this binary takes TEST_LOCK and runs inside
// `tracing::subscriber::with_default(Trace, ...)`, matching the pattern used
// by `theme_switch_logging.rs` and `user_themes_logging.rs` (yard_ui has no
// dependency on yard_test and no shared log capture in `tests/support/`).
use gpui::{TestAppContext, WindowAppearance};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_ui::{
    A11yPreferences, active_theme, finish_theme_startup,
    forced_colors::{PaletteSource, SystemColorRole},
    load_user_themes, register_accessibility_setting, register_theme_setting,
    set_system_a11y_preferences_for_test, set_system_forced_colors_for_test,
    set_window_appearance_adapter_for_test,
};

struct TempHome(PathBuf);

impl TempHome {
    fn new(prefix: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-ui-res-log-{prefix}-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(path.join("themes")).unwrap();
        Self(path)
    }

    fn settings(&self) -> PathBuf {
        self.0.join("settings.json")
    }

    fn themes(&self) -> PathBuf {
        self.0.join("themes")
    }

    fn write_settings(&self, value: &Value) {
        fs::write(self.settings(), value.to_string()).unwrap();
    }

    fn write_theme(&self, name: &str, value: &Value) {
        fs::write(self.themes().join(name), value.to_string()).unwrap();
    }

    fn remove_theme(&self, name: &str) {
        fs::remove_file(self.themes().join(name)).unwrap();
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug)]
struct Group {
    id: u64,
    parent: Option<u64>,
    name: &'static str,
    fields: BTreeMap<&'static str, String>,
}

#[derive(Debug)]
struct Event {
    group: Option<u64>,
    level: tracing::Level,
    message: Option<String>,
    fields: BTreeMap<&'static str, String>,
}

#[derive(Debug)]
struct Diagnostic {
    level: log::Level,
    group: Option<u64>,
    message: String,
}

struct Captured {
    next_id: u64,
    spans: BTreeMap<u64, &'static str>,
    entered: Vec<u64>,
    entered_groups: BTreeSet<u64>,
    groups: Vec<Group>,
    events: Vec<Event>,
    diagnostics: Vec<Diagnostic>,
}

impl Captured {
    const fn new() -> Self {
        Self {
            next_id: 1,
            spans: BTreeMap::new(),
            entered: Vec::new(),
            entered_groups: BTreeSet::new(),
            groups: Vec::new(),
            events: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    fn current_group(&self, target: &str) -> Option<u64> {
        let krate = crate_of(target);
        self.entered
            .iter()
            .rev()
            .copied()
            .find(|id| crate_of(self.spans[id]) == krate)
    }

    fn is_inside_named(&self, mut group: Option<u64>, name: &str) -> bool {
        while let Some(id) = group {
            let Some(found) = self.groups.iter().find(|g| g.id == id) else {
                return false;
            };
            if found.name == name {
                return true;
            }
            group = found.parent;
        }
        false
    }

    fn group_by_id(&self, id: u64) -> Option<&Group> {
        self.groups.iter().find(|g| g.id == id)
    }

    fn mark(&self) -> (usize, usize, usize) {
        (self.groups.len(), self.events.len(), self.diagnostics.len())
    }
}

fn crate_of(target: &str) -> &str {
    target.split("::").next().unwrap_or(target)
}

fn watched(target: &str) -> bool {
    matches!(crate_of(target), "yard_ui" | "yard_settings")
}

static TEST_LOCK: Mutex<()> = Mutex::new(());
static ACTIVE: Mutex<Option<Arc<Mutex<Captured>>>> = Mutex::new(None);

fn active() -> Arc<Mutex<Captured>> {
    ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .expect("capture must be active")
}

struct ClearActive;

impl Drop for ClearActive {
    fn drop(&mut self) {
        *ACTIVE.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        watched(metadata.target())
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let Some(state) = ACTIVE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        else {
            return;
        };
        let message = record.args().to_string();
        let mut captured = state.lock().unwrap_or_else(PoisonError::into_inner);
        let group = captured.current_group(record.metadata().target());
        captured.diagnostics.push(Diagnostic {
            level: record.level(),
            group,
            message,
        });
    }

    fn flush(&self) {}
}

#[derive(Default)]
struct Fields {
    message: Option<String>,
    values: BTreeMap<&'static str, String>,
}

impl Fields {
    fn insert(&mut self, field: &tracing::field::Field, value: String) {
        if field.name() == "message" {
            self.message = Some(value);
        } else {
            self.values.insert(field.name(), value);
        }
    }
}

impl tracing::field::Visit for Fields {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.insert(field, value.to_owned());
    }

    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.insert(field, value.to_string());
    }

    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.insert(field, value.to_string());
    }

    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.insert(field, value.to_string());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.insert(field, format!("{value:?}"));
    }
}

struct Trace(Arc<Mutex<Captured>>);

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
        let metadata = attributes.metadata();
        let mut captured = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let id = captured.next_id;
        captured.next_id += 1;
        let parent = if attributes.is_contextual() {
            captured.entered.last().copied()
        } else {
            attributes.parent().map(|id| id.into_u64())
        };
        if watched(metadata.target()) {
            captured.groups.push(Group {
                id,
                parent,
                name: metadata.name(),
                fields: fields.values,
            });
        }
        captured.spans.insert(id, metadata.target());
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, id: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        let mut captured = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let id = id.into_u64();
        if let Some(group) = captured.groups.iter_mut().find(|group| group.id == id) {
            group.fields.extend(fields.values);
        }
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let metadata = event.metadata();
        if !watched(metadata.target()) {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut captured = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let group = captured.current_group(metadata.target());
        captured.events.push(Event {
            group,
            level: *metadata.level(),
            message: fields.message,
            fields: fields.values,
        });
    }

    fn enter(&self, id: &tracing::span::Id) {
        let id = id.into_u64();
        let mut captured = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if watched(captured.spans[&id]) {
            captured.entered_groups.insert(id);
        }
        captured.entered.push(id);
    }

    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entered
                .pop(),
            Some(id.into_u64())
        );
    }
}

fn with_capture<R>(run: impl FnOnce() -> R) -> R {
    let _guard = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let state = Arc::new(Mutex::new(Captured::new()));
    *ACTIVE.lock().unwrap_or_else(PoisonError::into_inner) = Some(state.clone());
    let _clear = ClearActive;
    let result = tracing::subscriber::with_default(Trace(state.clone()), run);
    let captured = state.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(
        captured.entered.is_empty(),
        "spans still entered: {:?}",
        captured.entered
    );
    result
}

fn mark() -> (usize, usize, usize) {
    active()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .mark()
}

fn snapshot_count(since: (usize, usize, usize)) -> usize {
    active()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .groups[since.0..]
        .iter()
        .filter(|g| g.name == "color-snapshot")
        .count()
}

fn warnings_since(since: (usize, usize, usize)) -> Vec<(Option<String>, String)> {
    let state = active();
    let captured = state.lock().unwrap_or_else(PoisonError::into_inner);
    captured.diagnostics[since.2..]
        .iter()
        .filter(|d| d.level == log::Level::Warn)
        .map(|d| {
            let group = d
                .group
                .and_then(|id| captured.group_by_id(id))
                .map(|g| g.name.to_owned());
            (group, d.message.clone())
        })
        .collect()
}

fn debug_messages_in(since: (usize, usize, usize), group_name: &str) -> Vec<String> {
    let state = active();
    let captured = state.lock().unwrap_or_else(PoisonError::into_inner);
    captured.events[since.1..]
        .iter()
        .filter(|e| {
            e.level == tracing::Level::DEBUG
                && e.group
                    .and_then(|id| captured.group_by_id(id))
                    .is_some_and(|g| g.name == group_name)
        })
        .filter_map(|e| e.message.clone())
        .collect()
}

fn tick(cx: &TestAppContext) {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
}

fn read_theme_setting(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

struct FixedPalette([u32; 8]);

impl PaletteSource for FixedPalette {
    fn read_color(&mut self, role: SystemColorRole) -> Result<u32, &'static str> {
        let index = match role {
            SystemColorRole::Window => 0,
            SystemColorRole::WindowText => 1,
            SystemColorRole::ButtonFace => 2,
            SystemColorRole::ButtonText => 3,
            SystemColorRole::Highlight => 4,
            SystemColorRole::HighlightText => 5,
            SystemColorRole::GrayText => 6,
            SystemColorRole::Hotlight => 7,
        };
        Ok(self.0[index])
    }
}

const FORCED_PALETTE: [u32; 8] = [
    0x0010_1010,
    0x00F0_F0F0,
    0x0020_2020,
    0x00E0_E0E0,
    0x0000_80FF,
    0x00FF_FFFF,
    0x0080_8080,
    0x0000_FFFF,
];

fn boot_finished(
    cx: &mut gpui::App,
    home: &TempHome,
    settings: &Value,
    contrast: bool,
    forced: bool,
) {
    home.write_settings(settings);
    yard_settings::init(cx);
    yard_settings::load(cx, home.settings());
    yard_settings::watch(cx);
    yard_ui::init(cx);
    register_theme_setting(cx);
    register_accessibility_setting(cx);
    set_window_appearance_adapter_for_test(cx, |_, _| {}, |_| WindowAppearance::Light);
    if forced {
        set_system_forced_colors_for_test(cx, FixedPalette(FORCED_PALETTE));
    }
    set_system_a11y_preferences_for_test(
        cx,
        A11yPreferences {
            high_contrast: Some(contrast),
            reduce_motion: None,
            text_scale: None,
        },
    );
    load_user_themes(cx, &home.themes());
    finish_theme_startup(cx);
}

#[gpui::test]
fn missing_theme_warns_once_until_found_or_different_name_is_missing(cx: &mut TestAppContext) {
    with_capture(|| {
        let home = TempHome::new("missing");
        let ghost = json!({"theme": {"mode": "dark", "dark": "Ghost Theme"}});

        let m = mark();
        cx.update(|cx| boot_finished(cx, &home, &ghost, false, false));
        let warnings = warnings_since(m);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert_eq!(warnings[0].0.as_deref(), Some("theme-apply"));
        assert!(warnings[0].1.contains("Ghost Theme"), "{warnings:?}");
        assert_eq!(
            read_theme_setting(&home.settings())["theme"]["dark"],
            "Ghost Theme"
        );

        // Unrelated setting change does not warn again.
        let m = mark();
        home.write_settings(&json!({
            "theme": {"mode": "dark", "dark": "Ghost Theme", "ui_density": "compact"}
        }));
        tick(cx);
        assert!(warnings_since(m).is_empty());
        assert_eq!(
            read_theme_setting(&home.settings())["theme"]["dark"],
            "Ghost Theme"
        );

        // Reloading user themes without Ghost Theme does not warn again.
        let m = mark();
        home.write_theme(
            "unrelated.json",
            &json!({
                "name": "Unrelated",
                "author": "yard tests",
                "themes": [{"name": "Other Dark", "appearance": "dark", "style": {"background": "#111111ff"}}]
            }),
        );
        cx.update(|cx| load_user_themes(cx, &home.themes()));
        assert!(warnings_since(m).is_empty());

        // A different missing name warns once.
        let m = mark();
        home.write_settings(&json!({
            "theme": {"mode": "dark", "dark": "Phantom Theme", "ui_density": "compact"}
        }));
        tick(cx);
        let warnings = warnings_since(m);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].1.contains("Phantom Theme"), "{warnings:?}");

        // Switching back to Ghost Theme warns again because another name was missing in between.
        let m = mark();
        home.write_settings(&json!({
            "theme": {"mode": "dark", "dark": "Ghost Theme", "ui_density": "compact"}
        }));
        tick(cx);
        let warnings = warnings_since(m);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].1.contains("Ghost Theme"), "{warnings:?}");

        // Ghost Theme arrives, becomes active, and warns nothing.
        let m = mark();
        home.write_theme(
            "ghost.json",
            &json!({
                "name": "Ghost",
                "author": "yard tests",
                "themes": [{"name": "Ghost Theme", "appearance": "dark", "style": {"background": "#222222ff"}}]
            }),
        );
        cx.update(|cx| load_user_themes(cx, &home.themes()));
        cx.read(|cx| assert_eq!(active_theme(cx), "Ghost Theme"));
        assert!(warnings_since(m).is_empty());

        // Ghost Theme is removed again: warns once because it was found in between.
        let m = mark();
        home.remove_theme("ghost.json");
        cx.update(|cx| load_user_themes(cx, &home.themes()));
        cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
        let warnings = warnings_since(m);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].1.contains("Ghost Theme"), "{warnings:?}");
        assert_eq!(
            read_theme_setting(&home.settings())["theme"]["dark"],
            "Ghost Theme"
        );

        // Another theme is found in between, then Ghost Theme is missing again -> warns again.
        let m = mark();
        home.write_settings(&json!({
            "theme": {"mode": "dark", "dark": "One Dark", "ui_density": "compact"}
        }));
        tick(cx);
        assert!(warnings_since(m).is_empty());

        let m = mark();
        home.write_settings(&json!({
            "theme": {"mode": "dark", "dark": "Ghost Theme", "ui_density": "compact"}
        }));
        tick(cx);
        let warnings = warnings_since(m);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].1.contains("Ghost Theme"), "{warnings:?}");
    });
}

#[gpui::test]
fn unchanged_settings_rebuild_no_colors_and_log_unchanged(cx: &mut TestAppContext) {
    with_capture(|| {
        let home = TempHome::new("unchanged");
        cx.update(|cx| {
            boot_finished(
                cx,
                &home,
                &json!({
                    "theme": {
                        "mode": "dark",
                        "dark": "One Dark",
                        "light": "One Light",
                        "ui_font_size": 16,
                        "ui_density": "default",
                    },
                    "accessibility": {"high_contrast": "off"},
                }),
                false,
                false,
            );
        });

        // Unrelated top-level section.
        let m = mark();
        home.write_settings(&json!({
            "theme": {
                "mode": "dark",
                "dark": "One Dark",
                "light": "One Light",
                "ui_font_size": 16,
                "ui_density": "default",
            },
            "accessibility": {"high_contrast": "off"},
            "unrelated": {"value": 1},
        }));
        tick(cx);
        assert_eq!(snapshot_count(m), 0);

        // Touching the unused light slot logs unchanged in all three groups.
        let m = mark();
        home.write_settings(&json!({
            "theme": {
                "mode": "dark",
                "dark": "One Dark",
                "light": "Light+",
                "ui_font_size": 16,
                "ui_density": "default",
            },
            "accessibility": {"high_contrast": "off"},
        }));
        tick(cx);
        assert_eq!(snapshot_count(m), 0);
        assert_eq!(debug_messages_in(m, "theme-apply"), ["unchanged"]);
        assert_eq!(debug_messages_in(m, "ui-font-apply"), ["unchanged"]);
        assert_eq!(debug_messages_in(m, "density-apply"), ["unchanged"]);

        // One theme change rebuilds once.
        let m = mark();
        home.write_settings(&json!({
            "theme": {
                "mode": "dark",
                "dark": "Dark+",
                "light": "Light+",
                "ui_font_size": 16,
                "ui_density": "default",
            },
            "accessibility": {"high_contrast": "off"},
        }));
        tick(cx);
        assert_eq!(snapshot_count(m), 1);
        assert_eq!(debug_messages_in(m, "theme-apply"), ["applied"]);

        // One contrast change rebuilds once.
        let m = mark();
        home.write_settings(&json!({
            "theme": {
                "mode": "dark",
                "dark": "Dark+",
                "light": "Light+",
                "ui_font_size": 16,
                "ui_density": "default",
            },
            "accessibility": {"high_contrast": "on"},
        }));
        tick(cx);
        assert_eq!(snapshot_count(m), 1);

        // One font change rebuilds no colors.
        let m = mark();
        home.write_settings(&json!({
            "theme": {
                "mode": "dark",
                "dark": "Dark+",
                "light": "Light+",
                "ui_font_size": 20,
                "ui_density": "default",
            },
            "accessibility": {"high_contrast": "on"},
        }));
        tick(cx);
        assert_eq!(snapshot_count(m), 0);
        assert_eq!(debug_messages_in(m, "ui-font-apply"), ["applied"]);

        // One density change rebuilds no colors.
        let m = mark();
        home.write_settings(&json!({
            "theme": {
                "mode": "dark",
                "dark": "Dark+",
                "light": "Light+",
                "ui_font_size": 20,
                "ui_density": "compact",
            },
            "accessibility": {"high_contrast": "on"},
        }));
        tick(cx);
        assert_eq!(snapshot_count(m), 0);
        assert_eq!(debug_messages_in(m, "density-apply"), ["applied"]);
    });
}

#[gpui::test]
fn font_fallback_and_size_clamp_warn_once_and_stay_silent_on_unrelated_change(
    cx: &mut TestAppContext,
) {
    with_capture(|| {
        let home = TempHome::new("font-warn");
        let m = mark();
        cx.update(|cx| {
            boot_finished(
                cx,
                &home,
                &json!({
                    "theme": {
                        "mode": "light",
                        "ui_font_family": "Nope Sans",
                        "ui_font_size": 200,
                    }
                }),
                false,
                false,
            );
        });
        let warnings = warnings_since(m);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(
            warnings
                .iter()
                .any(|(g, msg)| g.as_deref() == Some("ui-font-apply")
                    && msg.contains("Nope Sans")
                    && msg.contains("not installed")),
            "{warnings:?}"
        );
        assert!(
            warnings
                .iter()
                .any(|(g, msg)| g.as_deref() == Some("ui-font-apply")
                    && msg.contains("200")
                    && msg.contains("100")),
            "{warnings:?}"
        );
        cx.read(|cx| {
            assert_eq!(yard_ui::ui_font(cx).family, "IBM Plex Sans");
            assert_eq!(yard_ui::ui_font_size(cx), gpui::px(100.));
        });

        // Unrelated mode change does not repeat either warning.
        let m = mark();
        home.write_settings(&json!({
            "theme": {
                "mode": "dark",
                "ui_font_family": "Nope Sans",
                "ui_font_size": 200,
            }
        }));
        tick(cx);
        assert!(warnings_since(m).is_empty());
        assert_eq!(debug_messages_in(m, "ui-font-apply"), ["unchanged"]);

        // Unrelated density change does not repeat either warning.
        let m = mark();
        home.write_settings(&json!({
            "theme": {
                "mode": "dark",
                "ui_font_family": "Nope Sans",
                "ui_font_size": 200,
                "ui_density": "compact",
            }
        }));
        tick(cx);
        assert!(warnings_since(m).is_empty());
        assert_eq!(debug_messages_in(m, "ui-font-apply"), ["unchanged"]);

        // Clamping below minimum warns once and stays silent on unrelated change.
        let m = mark();
        home.write_settings(&json!({
            "theme": {
                "mode": "dark",
                "ui_font_size": 2,
                "ui_density": "compact",
            }
        }));
        tick(cx);
        let warnings = warnings_since(m);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].1.contains('2') && warnings[0].1.contains('6'));
        cx.read(|cx| assert_eq!(yard_ui::ui_font_size(cx), gpui::px(6.)));

        let m = mark();
        home.write_settings(&json!({
            "theme": {
                "mode": "light",
                "ui_font_size": 2,
                "ui_density": "compact",
            }
        }));
        tick(cx);
        assert!(warnings_since(m).is_empty());
    });
}

#[gpui::test]
fn accessibility_and_theme_changing_together_rebuild_once(cx: &mut TestAppContext) {
    with_capture(|| {
        // Case A: theme mode and accessibility.high_contrast change in one save.
        let home = TempHome::new("a11y-together");
        cx.update(|cx| {
            boot_finished(
                cx,
                &home,
                &json!({
                    "theme": {"mode": "dark", "dark": "One Dark", "light": "One Light"},
                    "accessibility": {"high_contrast": "off"},
                }),
                false,
                false,
            );
        });
        let m = mark();
        home.write_settings(&json!({
            "theme": {"mode": "light", "dark": "One Dark", "light": "One Light"},
            "accessibility": {"high_contrast": "on"},
        }));
        tick(cx);
        cx.read(|cx| {
            assert_eq!(active_theme(cx), "Light High Contrast");
            assert!(yard_ui::high_contrast(cx));
        });
        assert_eq!(
            snapshot_count(m),
            1,
            "mode + high_contrast in one save must rebuild once"
        );

        // Case B: theme name and forced colors turn on together in one save.
        let home_forced = TempHome::new("forced-together");
        home_forced.write_theme(
            "custom.json",
            &json!({
                "name": "Custom",
                "author": "yard tests",
                "themes": [
                    {"name": "Custom Dark", "appearance": "dark", "style": {"background": "#121314ff"}}
                ]
            }),
        );
        let app = cx.new_app();
        app.update(|cx| {
            boot_finished(
                cx,
                &home_forced,
                &json!({
                    "theme": {"mode": "dark", "dark": "One Dark"},
                    "accessibility": {"high_contrast": "off"},
                }),
                true,
                true,
            );
        });
        app.read(|cx| {
            assert_eq!(active_theme(cx), "One Dark");
            assert!(!yard_ui::forced_colors_active(cx));
        });

        let m = mark();
        home_forced.write_settings(&json!({
            "theme": {"mode": "dark", "dark": "Custom Dark"},
            "accessibility": {"high_contrast": "system"},
        }));
        tick(&app);
        app.read(|cx| {
            assert_eq!(active_theme(cx), "Custom Dark");
            assert!(yard_ui::forced_colors_active(cx));
            assert!(yard_ui::high_contrast(cx));
        });
        assert_eq!(
            snapshot_count(m),
            1,
            "theme + forced_colors in one save must rebuild once"
        );

        // Case C: system notification flips contrast + forced colors together.
        let m = mark();
        app.update(|cx| {
            set_system_a11y_preferences_for_test(
                cx,
                A11yPreferences {
                    high_contrast: Some(false),
                    reduce_motion: None,
                    text_scale: None,
                },
            );
        });
        app.read(|cx| {
            assert_eq!(active_theme(cx), "Custom Dark");
            assert!(!yard_ui::forced_colors_active(cx));
            assert!(!yard_ui::high_contrast(cx));
        });
        assert_eq!(
            snapshot_count(m),
            1,
            "turning off contrast + forced_colors must rebuild once"
        );
    });
}

#[gpui::test]
fn zed_unused_keys_and_background_appearance_log_debug_once_without_values(
    cx: &mut TestAppContext,
) {
    with_capture(|| {
        let home = TempHome::new("zed-unused");
        home.write_theme(
            "unused-keys.json",
            &json!({
                "name": "Unused Keys",
                "author": "yard tests",
                "themes": [
                    {
                        "name": "Unused Keys Dark",
                        "appearance": "dark",
                        "style": {
                            "background": "#102030ff",
                            "text": "#e0e6f0ff",
                            "background.appearance": "blurred",
                            "vendor.unused_flag": "never-log-this-value",
                            "vendor.unused_color": "#13579bff"
                        }
                    }
                ]
            }),
        );
        cx.update(yard_ui::init);

        let m = mark();
        let count = cx.update(|cx| load_user_themes(cx, &home.themes()));
        assert_eq!(count, 1);

        let state = active();
        let captured = state.lock().unwrap_or_else(PoisonError::into_inner);
        let events_in_load: Vec<_> = captured.events[m.1..]
            .iter()
            .filter(|event| captured.is_inside_named(event.group, "theme-load"))
            .collect();
        for key in [
            "background.appearance",
            "vendor.unused_flag",
            "vendor.unused_color",
        ] {
            let matching: Vec<_> = events_in_load
                .iter()
                .filter(|event| {
                    let rendered = format!("{:?} {:?}", event.message, event.fields);
                    event.level == tracing::Level::DEBUG
                        && rendered.contains("unused-keys.json")
                        && rendered.contains(key)
                })
                .collect();
            assert_eq!(
                matching.len(),
                1,
                "expected one DEBUG line inside theme-load for {key} in unused-keys.json, got: {events_in_load:#?}"
            );
        }

        let all_output = format!(
            "{:?} {:?} {:?}",
            &captured.groups[m.0..],
            &captured.events[m.1..],
            &captured.diagnostics[m.2..],
        )
        .to_lowercase();
        for secret in [
            "blurred",
            "never-log-this-value",
            "13579b",
            "102030",
            "e0e6f0",
        ] {
            assert!(
                !all_output.contains(secret),
                "theme value {secret:?} leaked into logs: {all_output}"
            );
        }
    });
}

#[gpui::test]
fn bundled_themes_log_nothing_above_debug(cx: &mut TestAppContext) {
    with_capture(|| {
        let home = TempHome::new("bundled");
        home.write_settings(&json!({}));
        let m = mark();
        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, home.settings());
            yard_ui::init(cx);
            register_theme_setting(cx);
            register_accessibility_setting(cx);
            finish_theme_startup(cx);
        });

        let state = active();
        let captured = state.lock().unwrap_or_else(PoisonError::into_inner);
        let bundled_load_ids: BTreeSet<u64> = captured.groups[m.0..]
            .iter()
            .filter(|g| {
                g.name == "theme-load"
                    && g.fields
                        .get("source")
                        .is_some_and(|source| source.trim_matches('"') == "bundled")
            })
            .map(|g| g.id)
            .collect();
        assert!(
            bundled_load_ids.len() >= 2,
            "expected bundled Zed and bundled VS Code theme-load spans, got {:#?}",
            &captured.groups[m.0..]
        );
        for id in &bundled_load_ids {
            assert!(
                captured.entered_groups.contains(id),
                "bundled theme-load span {id} was never entered"
            );
        }

        let in_bundled = |group: Option<u64>| {
            let mut current = group;
            while let Some(id) = current {
                if bundled_load_ids.contains(&id) {
                    return true;
                }
                current = captured.group_by_id(id).and_then(|g| g.parent);
            }
            false
        };

        let loud_events: Vec<_> = captured.events[m.1..]
            .iter()
            .filter(|e| in_bundled(e.group) && e.level < tracing::Level::DEBUG)
            .collect();
        assert!(
            loud_events.is_empty(),
            "bundled themes logged tracing events above DEBUG: {loud_events:#?}"
        );

        let loud_diagnostics: Vec<_> = captured.diagnostics[m.2..]
            .iter()
            .filter(|d| in_bundled(d.group) && d.level <= log::Level::Info)
            .collect();
        assert!(
            loud_diagnostics.is_empty(),
            "bundled themes logged diagnostics above DEBUG: {loud_diagnostics:#?}"
        );
    });
}
