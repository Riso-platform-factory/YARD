use gpui::{App, TestAppContext, rgb};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf, sync::Mutex};
use theme::ActiveTheme;

#[derive(Debug)]
struct Diagnostic {
    level: log::Level,
    message: String,
    in_theme_apply: bool,
}

#[derive(Debug)]
struct TraceEvent {
    text: String,
}

struct Captured {
    spans: BTreeMap<u64, &'static str>,
    next_id: u64,
    entered: Vec<u64>,
    diagnostics: Vec<Diagnostic>,
    events: Vec<TraceEvent>,
}

impl Captured {
    const fn new() -> Self {
        Self {
            spans: BTreeMap::new(),
            next_id: 1,
            entered: Vec::new(),
            diagnostics: Vec::new(),
            events: Vec::new(),
        }
    }

    fn in_theme_apply(&self) -> bool {
        self.entered
            .iter()
            .any(|id| self.spans.get(id) == Some(&"theme-apply"))
    }
}

static TEST_LOCK: Mutex<()> = Mutex::new(());
static CAPTURED: Mutex<Captured> = Mutex::new(Captured::new());

fn watched(target: &str) -> bool {
    target.starts_with("yard_ui::colors")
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
        let message = record.args().to_string();
        let mut captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        let in_theme_apply = captured.in_theme_apply();
        captured.diagnostics.push(Diagnostic {
            level: record.level(),
            message,
            in_theme_apply,
        });
    }

    fn flush(&self) {}
}

#[derive(Default)]
struct Fields(String);

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write;
        let _ = write!(&mut self.0, " {}={value:?}", field.name());
    }
}

struct Trace;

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
        let mut captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        let id = captured.next_id;
        captured.next_id += 1;
        captured.spans.insert(id, attributes.metadata().name());
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        if !watched(event.metadata().target()) {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
        captured.events.push(TraceEvent { text: fields.0 });
    }

    fn enter(&self, id: &tracing::span::Id) {
        CAPTURED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entered
            .push(id.into_u64());
    }

    fn exit(&self, _id: &tracing::span::Id) {
        CAPTURED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entered
            .pop();
    }
}

struct TempSettings {
    _dir: tempfile::TempDir,
    file: PathBuf,
}

impl TempSettings {
    fn new(content: &Value) -> Self {
        let dir = tempfile::tempdir().expect("create temp dir");
        let file = dir.path().join("settings.json");
        std::fs::write(&file, content.to_string()).expect("write settings");
        Self { _dir: dir, file }
    }
}

fn boot(cx: &mut App, settings: &TempSettings) {
    yard_settings::init(cx);
    yard_settings::load(cx, settings.file.clone());
    yard_ui::init(cx);
    yard_ui::register_theme_setting(cx);
    yard_ui::register_accessibility_setting(cx);
    yard_ui::finish_theme_startup(cx);
}

fn write_setting(cx: &mut TestAppContext, key: &str, value: Value) {
    let task = cx.update(|cx| yard_settings::write_value(cx, "theme", key, value));
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let outcome = slot.borrow_mut().take().expect("write task did not finish");
    assert!(
        matches!(outcome, yard_settings::WriteOutcome::Written),
        "expected Written outcome, got {outcome:?}"
    );
}

fn run_isolated(f: impl FnOnce()) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    *CAPTURED.lock().unwrap_or_else(|e| e.into_inner()) = Captured::new();
    tracing::subscriber::with_default(Trace, f);
    let captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    assert!(
        captured.entered.is_empty(),
        "spans still entered: {:?}",
        captured.entered
    );
}

fn warnings() -> Vec<(String, bool)> {
    CAPTURED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .diagnostics
        .iter()
        .filter(|d| d.level == log::Level::Warn)
        .map(|d| (d.message.clone(), d.in_theme_apply))
        .collect()
}

fn assert_no_secret_values(secrets: &[&str]) {
    let captured = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    for secret in secrets {
        let needle = secret.to_ascii_lowercase();
        for diag in &captured.diagnostics {
            assert!(
                !diag.message.to_ascii_lowercase().contains(&needle),
                "diagnostic leaked color value {secret}: {}",
                diag.message
            );
        }
        for event in &captured.events {
            assert!(
                !event.text.to_ascii_lowercase().contains(&needle),
                "trace event leaked color value {secret}: {}",
                event.text
            );
        }
    }
}

#[gpui::test]
fn content_keys_log_no_warnings(cx: &mut TestAppContext) {
    run_isolated(|| {
        let settings = TempSettings::new(&json!({
            "theme": {
                "mode": "dark",
                "color_customizations": {
                    "content_background": "#112233",
                    "content_foreground": "#445566"
                }
            }
        }));
        cx.update(|cx| boot(cx, &settings));
        cx.read(|cx| {
            assert_eq!(cx.theme().colors().editor_background, rgb(0x112233).into());
            assert_eq!(cx.theme().colors().editor_foreground, rgb(0x445566).into());
        });
        assert!(
            warnings().is_empty(),
            "new content_* keys must not log WARN, got {:?}",
            warnings()
        );
    });
}

#[gpui::test]
fn legacy_keys_warn_once_per_run_without_color_values(cx: &mut TestAppContext) {
    run_isolated(|| {
        let settings = TempSettings::new(&json!({
            "theme": {
                "mode": "dark",
                "color_customizations": {
                    "editor_background": "#112233",
                    "editor_foreground": "#445566"
                }
            }
        }));
        cx.update(|cx| boot(cx, &settings));
        cx.read(|cx| {
            assert_eq!(cx.theme().colors().editor_background, rgb(0x112233).into());
            assert_eq!(cx.theme().colors().editor_foreground, rgb(0x445566).into());
        });

        // Repeated theme switches and updated values must not repeat the WARN.
        write_setting(cx, "mode", json!("light"));
        write_setting(cx, "mode", json!("dark"));
        write_setting(
            cx,
            "color_customizations",
            json!({
                "editor_background": "#778899",
                "editor_foreground": "#aabbcc"
            }),
        );
        cx.read(|cx| {
            assert_eq!(cx.theme().colors().editor_background, rgb(0x778899).into());
            assert_eq!(cx.theme().colors().editor_foreground, rgb(0xaabbcc).into());
        });

        let warns = warnings();
        let bg_warns: Vec<_> = warns
            .iter()
            .filter(|(msg, _)| msg.contains("editor_background"))
            .collect();
        let fg_warns: Vec<_> = warns
            .iter()
            .filter(|(msg, _)| msg.contains("editor_foreground"))
            .collect();
        assert_eq!(
            bg_warns.len(),
            1,
            "expected exactly one WARN for editor_background, got {warns:?}"
        );
        assert!(
            bg_warns[0].0.contains("content_background"),
            "WARN for editor_background must name content_background: {}",
            bg_warns[0].0
        );
        assert!(
            bg_warns[0].1,
            "WARN for editor_background must sit inside theme-apply"
        );

        assert_eq!(
            fg_warns.len(),
            1,
            "expected exactly one WARN for editor_foreground, got {warns:?}"
        );
        assert!(
            fg_warns[0].0.contains("content_foreground"),
            "WARN for editor_foreground must name content_foreground: {}",
            fg_warns[0].0
        );
        assert!(
            fg_warns[0].1,
            "WARN for editor_foreground must sit inside theme-apply"
        );

        assert_eq!(warns.len(), 2, "unexpected extra warnings: {warns:?}");
        assert_no_secret_values(&["112233", "445566", "778899", "aabbcc"]);
    });
}

#[gpui::test]
fn both_names_in_one_scope_warn_once_and_keep_content_value(cx: &mut TestAppContext) {
    run_isolated(|| {
        let settings = TempSettings::new(&json!({
            "theme": {
                "mode": "dark",
                "color_customizations": {
                    "editor_background": "#445566",
                    "content_background": "#112233",
                    "editor_foreground": "#556677",
                    "content_foreground": "#223344"
                }
            }
        }));
        cx.update(|cx| boot(cx, &settings));
        cx.read(|cx| {
            assert_eq!(cx.theme().colors().editor_background, rgb(0x112233).into());
            assert_eq!(cx.theme().colors().editor_foreground, rgb(0x223344).into());
        });

        let warns = warnings();
        let bg_warns: Vec<_> = warns
            .iter()
            .filter(|(msg, _)| msg.contains("editor_background"))
            .collect();
        let fg_warns: Vec<_> = warns
            .iter()
            .filter(|(msg, _)| msg.contains("editor_foreground"))
            .collect();
        assert_eq!(
            bg_warns.len(),
            1,
            "expected exactly one WARN for editor_background when both names exist, got {warns:?}"
        );
        assert!(
            bg_warns[0].0.contains("content_background"),
            "WARN must name content_background: {}",
            bg_warns[0].0
        );
        assert_eq!(
            fg_warns.len(),
            1,
            "expected exactly one WARN for editor_foreground when both names exist, got {warns:?}"
        );
        assert!(
            fg_warns[0].0.contains("content_foreground"),
            "WARN must name content_foreground: {}",
            fg_warns[0].0
        );
        assert_no_secret_values(&["112233", "445566", "223344", "556677"]);
    });
}

#[gpui::test]
fn unknown_key_keeps_existing_warning_alongside_alias(cx: &mut TestAppContext) {
    run_isolated(|| {
        let settings = TempSettings::new(&json!({
            "theme": {
                "mode": "dark",
                "color_customizations": {
                    "editor_background": "#112233",
                    "no_such.color": "#998877"
                }
            }
        }));
        cx.update(|cx| boot(cx, &settings));
        let warns = warnings();
        let unknown: Vec<_> = warns
            .iter()
            .filter(|(msg, _)| msg.starts_with("unknown color customization key "))
            .collect();
        assert_eq!(
            unknown.len(),
            1,
            "expected only the unknown key to emit unknown-key WARN, got {warns:?}"
        );
        assert_eq!(
            unknown[0].0,
            "unknown color customization key \"no_such.color\""
        );
        assert_no_secret_values(&["112233", "998877"]);
    });
}

#[gpui::test]
fn status_keys_log_no_warnings(cx: &mut TestAppContext) {
    run_isolated(|| {
        let settings = TempSettings::new(&json!({
            "theme": {
                "mode": "dark",
                "color_customizations": {
                    "error": "#111111",
                    "error_background": "#111122",
                    "error_border": "#111133",
                    "warning": "#222211",
                    "warning_background": "#222222",
                    "warning_border": "#222233",
                    "success": "#333311",
                    "success_background": "#333322",
                    "success_border": "#333333",
                    "info": "#444411",
                    "info_background": "#444422",
                    "info_border": "#444433"
                }
            }
        }));
        cx.update(|cx| boot(cx, &settings));
        let warns = warnings();
        assert!(
            warns.is_empty(),
            "status keys must not log WARN, got {warns:?}"
        );
        assert_no_secret_values(&[
            "111111", "111122", "111133", "222211", "222222", "222233", "333311", "333322",
            "333333", "444411", "444422", "444433",
        ]);
    });
}

#[gpui::test]
fn invalid_status_key_value_is_ignored_with_usual_warning(cx: &mut TestAppContext) {
    run_isolated(|| {
        let settings = TempSettings::new(&json!({ "theme": { "mode": "dark" } }));
        cx.update(|cx| boot(cx, &settings));
        let baseline = cx.read(|cx| cx.theme().status().warning_background);

        write_setting(
            cx,
            "color_customizations",
            json!({ "warning_background": "private-invalid-value" }),
        );
        cx.read(|cx| {
            assert_eq!(cx.theme().status().warning_background, baseline);
        });

        let warns = warnings();
        let invalid: Vec<_> = warns
            .iter()
            .filter(|(msg, _)| msg == "invalid color customization for \"warning_background\"")
            .collect();
        assert_eq!(
            invalid.len(),
            1,
            "expected invalid-value WARN for warning_background, got {warns:?}"
        );
        assert!(
            !warns
                .iter()
                .any(|(msg, _)| msg.starts_with("unknown color customization key ")),
            "invalid status key value must not emit unknown-key WARN, got {warns:?}"
        );
        assert_no_secret_values(&["private-invalid-value"]);
    });
}
