#[path = "support/vscode.rs"]
mod support;

use gpui::TestAppContext;
use std::{
    collections::BTreeMap,
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};
use support::ThemeHome;
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
};

#[derive(Debug, Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }
}

#[derive(Default)]
struct Capture {
    spans: BTreeMap<u64, Fields>,
    snapshots: usize,
    events: Vec<(Level, Fields, bool)>,
    entered: Vec<u64>,
    diagnostics: Vec<(log::Level, String, bool)>,
}

static TEST_LOCK: Mutex<()> = Mutex::new(());
static CAPTURE: Mutex<Option<Capture>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, ()> {
    let guard = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    *CAPTURE.lock().unwrap_or_else(PoisonError::into_inner) = None;
    guard
}

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Logger).is_ok() {
        log::set_max_level(log::LevelFilter::Warn);
    }
}

struct Logger;

impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_ui::")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata())
            && let Some(capture) = CAPTURE.lock().unwrap().as_mut()
        {
            let in_load = !capture.entered.is_empty();
            capture
                .diagnostics
                .push((record.level(), record.args().to_string(), in_load));
        }
    }

    fn flush(&self) {}
}

struct Trace(AtomicU64);

impl Subscriber for Trace {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_ui::")
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let id = self.0.fetch_add(1, Ordering::Relaxed);
        if attributes.metadata().name() == "color-snapshot" {
            CAPTURE.lock().unwrap().as_mut().unwrap().snapshots += 1;
        }
        if attributes.metadata().name() == "theme-load" {
            let mut fields = Fields::default();
            attributes.record(&mut fields);
            CAPTURE
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .spans
                .insert(id, fields);
        }
        Id::from_u64(id)
    }

    fn record(&self, id: &Id, values: &Record<'_>) {
        let mut capture = CAPTURE.lock().unwrap();
        if let Some(fields) = capture.as_mut().unwrap().spans.get_mut(&id.into_u64()) {
            values.record(fields);
        }
    }

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut capture = CAPTURE.lock().unwrap();
        let capture = capture.as_mut().unwrap();
        let in_load = !capture.entered.is_empty();
        capture
            .events
            .push((*event.metadata().level(), fields, in_load));
    }

    fn enter(&self, id: &Id) {
        let mut capture = CAPTURE.lock().unwrap();
        let capture = capture.as_mut().unwrap();
        if capture.spans.contains_key(&id.into_u64()) {
            capture.entered.push(id.into_u64());
        }
    }

    fn exit(&self, id: &Id) {
        let mut capture = CAPTURE.lock().unwrap();
        let capture = capture.as_mut().unwrap();
        if capture.spans.contains_key(&id.into_u64()) {
            assert_eq!(capture.entered.pop(), Some(id.into_u64()));
        }
    }
}

// Kept alone in this integration binary because the diagnostic logger is process-wide.
#[gpui::test]
fn user_load_groups_counts_and_warns_once_without_logging_color_values(cx: &mut TestAppContext) {
    let _guard = lock();
    let home = ThemeHome::new();
    home.add_refused_themes();
    home.add("invalid.json", include_str!("fixtures/vscode/invalid.json"));
    home.add("broken.json", include_str!("fixtures/vscode/broken.json"));
    cx.update(yard_ui::init);
    *CAPTURE.lock().unwrap() = Some(Capture::default());
    let count = cx.update(|cx| {
        tracing::subscriber::with_default(Trace(AtomicU64::new(1)), || {
            yard_ui::load_user_themes(cx, &home.themes())
        })
    });
    let capture = CAPTURE.lock().unwrap().take().unwrap();

    assert_eq!(capture.spans.len(), 1, "{:?}", capture.spans);
    let group = &capture.spans.values().next().unwrap().0;
    assert!(
        group.get("source").is_some_and(|source| !source.is_empty()),
        "{group:?}"
    );
    assert!(
        group
            .get("count")
            .is_some_and(|value| value.parse::<usize>() == Ok(count)),
        "{group:?}"
    );

    let warnings = [
        ("invalid.json", "foreground"),
        ("broken.json", ""),
        ("cycle.json", "cycl"),
        ("escaping.json", ""),
        ("depth.json", ""),
        ("absolute.json", "relative"),
        #[cfg(unix)]
        ("symlink-include.json", "escape"),
    ];
    for (file, reason) in warnings {
        let matching: Vec<_> = capture
            .diagnostics
            .iter()
            .filter(|(_, message, _)| message.contains(file))
            .collect();
        assert_eq!(matching.len(), 1, "{file}: {:?}", capture.diagnostics);
        let (level, message, in_load) = matching[0];
        assert_eq!(*level, log::Level::Warn, "{message}");
        assert!(*in_load, "{message} must be logged within theme-load");
        assert!(message.to_lowercase().contains(reason), "{message}");
    }
    assert_eq!(
        capture.diagnostics.len(),
        warnings.len(),
        "{:?}",
        capture.diagnostics
    );

    let ignored: Vec<_> = capture
        .events
        .iter()
        .filter(|(_, fields, _)| {
            fields.0.keys().any(|key| key.contains("ignored"))
                || fields
                    .0
                    .get("message")
                    .is_some_and(|message| message.contains("ignor"))
        })
        .collect();
    assert_eq!(ignored.len(), 1, "{:?}", capture.events);
    let (level, fields, in_load) = ignored[0];
    assert_eq!(*level, Level::DEBUG);
    assert!(*in_load);
    assert!(
        fields
            .0
            .iter()
            .any(|(key, value)| { (key == "count" || key.contains("ignored")) && value == "2" })
            || fields
                .0
                .get("message")
                .is_some_and(|message| message.contains("2")),
        "{fields:?}"
    );

    let output = format!(
        "{:?} {:?} {:?}",
        capture.diagnostics, capture.events, capture.spans
    );
    for value in ["private-invalid-color", "711a39", "e12b47", "f13b57"] {
        assert!(
            !output.contains(value),
            "sensitive color value logged: {output}"
        );
    }
    for key in ["activityBar.foreground", "terminal.background"] {
        assert!(
            !output.contains(key),
            "ignored ID must only be counted: {output}"
        );
    }
    assert_same_name_reload_rebuilds_once(cx);
    assert_unreadable_folder_logs_zero_count(cx);
}

fn assert_same_name_reload_rebuilds_once(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    let theme = |value| {
        serde_json::json!({
            "name": "Reload Sample",
            "type": "dark",
            "colors": {"foreground": "#525354"},
            "yard.colors": {"sample.badge": value}
        })
        .to_string()
    };
    home.add("reload.json", &theme("#112233"));
    home.write(
        "settings.json",
        r#"{"theme":{"mode":"dark","dark":"Reload Sample"}}"#,
    );
    let app = cx.new_app();
    app.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, home.themes().with_file_name("settings.json"));
        yard_ui::init(cx);
        assert_eq!(yard_ui::load_user_themes(cx, &home.themes()), 1);
        yard_ui::apply_theme_setting(cx);
        let owner = yard_ui::claim_color_namespace(cx, "sample").unwrap();
        yard_ui::close_color_namespace_claims(cx);
        yard_ui::register_colors(
            cx,
            &owner,
            &[yard_ui::ColorDefinition::new("badge", "Badge")
                .light(gpui::rgb(0xffffff))
                .dark(gpui::rgb(0x101010))],
        );
        yard_ui::describe_theme_settings(cx);
        assert_eq!(yard_ui::active_theme(cx), "Reload Sample");
        assert_eq!(
            yard_ui::color("sample.badge", cx),
            Some(gpui::rgb(0x112233).into())
        );
    });

    home.add("reload.json", &theme("#334455"));
    *CAPTURE.lock().unwrap() = Some(Capture::default());
    app.update(|cx| {
        tracing::subscriber::with_default(Trace(AtomicU64::new(1)), || {
            assert_eq!(yard_ui::load_user_themes(cx, &home.themes()), 1);
        });
        assert_eq!(yard_ui::active_theme(cx), "Reload Sample");
        assert_eq!(
            yard_ui::color("sample.badge", cx),
            Some(gpui::rgb(0x334455).into())
        );
        assert_eq!(yard_ui::color("text", cx), Some(gpui::rgb(0x525354).into()));
    });
    let capture = CAPTURE.lock().unwrap().take().unwrap();
    assert_eq!(
        capture.snapshots, 1,
        "reload must rebuild exactly one snapshot"
    );
}

fn assert_unreadable_folder_logs_zero_count(cx: &mut TestAppContext) {
    let home = ThemeHome::new();
    // A regular file produces a directory-read failure independent of permissions.
    home.write("not-a-directory", "");
    let path = home.themes().with_file_name("not-a-directory");
    *CAPTURE.lock().unwrap() = Some(Capture::default());
    cx.update(|cx| {
        tracing::subscriber::with_default(Trace(AtomicU64::new(1)), || {
            assert_eq!(yard_ui::load_user_themes(cx, &path), 0);
        });
    });
    let capture = CAPTURE.lock().unwrap().take().unwrap();
    let [(level, message, in_load)] = capture.diagnostics.as_slice() else {
        panic!("expected one diagnostic: {:?}", capture.diagnostics);
    };
    assert_eq!(*level, log::Level::Warn);
    assert!(*in_load && message.contains("not-a-directory"), "{message}");
    assert!(
        capture.events.iter().any(|(level, fields, in_load)| {
            *in_load
                && *level == Level::DEBUG
                && fields.0.get("count").is_some_and(|value| value == "0")
        }),
        "expected a DEBUG count=0 inside theme-load, got {:?}",
        capture.events
    );
}

fn rgba_bytes(color: gpui::Hsla) -> [u8; 4] {
    let rgba = gpui::Rgba::from(color);
    [rgba.r, rgba.g, rgba.b, rgba.a].map(|v| (v * 255.).round() as u8)
}

#[gpui::test]
fn low_contrast_user_vscode_theme_warns_without_color_values_and_loads_unchanged(
    cx: &mut TestAppContext,
) {
    let _guard = lock();
    let home = ThemeHome::new();
    // WCAG 2.0 on #ffffff: #777777 is 4.4781:1 -> cut to 4.4 (not rounded to 4.5).
    home.add(
        "low-vscode.json",
        r##"{"name":"Low VS Code","type":"light","colors":{"foreground":"#777777","editor.background":"#ffffff"}}"##,
    );
    cx.update(yard_ui::init);
    *CAPTURE.lock().unwrap() = Some(Capture::default());
    let count = cx.update(|cx| {
        tracing::subscriber::with_default(Trace(AtomicU64::new(1)), || {
            yard_ui::load_user_themes(cx, &home.themes())
        })
    });
    assert_eq!(count, 1);
    let capture = CAPTURE.lock().unwrap().take().unwrap();
    let [(level, message, in_load)] = capture.diagnostics.as_slice() else {
        panic!("expected 1 warning, got {:?}", capture.diagnostics);
    };
    assert_eq!(*level, log::Level::Warn, "{message}");
    assert!(*in_load, "{message} must be logged within theme-load");
    for part in [
        "low-vscode.json",
        "hard to read",
        "\"Low VS Code\"",
        "4.4:1",
        "4.5:1",
    ] {
        assert!(message.contains(part), "{message}");
    }
    assert!(!message.contains('#'), "{message}");
    let output = format!(
        "{:?} {:?} {:?}",
        capture.diagnostics, capture.events, capture.spans
    );
    for value in ["777777", "ffffff"] {
        assert!(!output.contains(value), "color value logged: {output}");
    }
    cx.read(|cx| {
        let theme = theme::ThemeRegistry::global(cx)
            .get("Low VS Code")
            .expect("low-contrast theme must still be registered");
        assert_eq!(
            rgba_bytes(theme.styles.colors.text),
            [0x77, 0x77, 0x77, 0xff]
        );
        assert_eq!(
            rgba_bytes(theme.styles.colors.background),
            [0xff, 0xff, 0xff, 0xff]
        );
    });
}

#[gpui::test]
fn vscode_contrast_limit_and_translucent_text(cx: &mut TestAppContext) {
    let _guard = lock();
    let home = ThemeHome::new();
    // WCAG 2.0 on #ffffff: #767676 is 4.5422:1 (over 4.5); #00000070 composites to 3.2340:1 -> 3.2.
    home.add(
        "just-over.json",
        r##"{"name":"Just Over VS Code","type":"light","colors":{"foreground":"#767676","editor.background":"#ffffff"}}"##,
    );
    home.add(
        "translucent.json",
        r##"{"name":"Translucent VS Code","type":"light","colors":{"foreground":"#00000070","editor.background":"#ffffff"}}"##,
    );
    cx.update(yard_ui::init);
    *CAPTURE.lock().unwrap() = Some(Capture::default());
    let count = cx.update(|cx| {
        tracing::subscriber::with_default(Trace(AtomicU64::new(1)), || {
            yard_ui::load_user_themes(cx, &home.themes())
        })
    });
    assert_eq!(count, 2);
    let capture = CAPTURE.lock().unwrap().take().unwrap();
    let [(level, message, in_load)] = capture.diagnostics.as_slice() else {
        panic!("expected 1 warning, got {:?}", capture.diagnostics);
    };
    assert_eq!(*level, log::Level::Warn, "{message}");
    assert!(*in_load, "{message} must be logged within theme-load");
    for part in [
        "translucent.json",
        "hard to read",
        "\"Translucent VS Code\"",
        "3.2:1",
        "4.5:1",
    ] {
        assert!(message.contains(part), "{message}");
    }
    assert!(!message.contains('#'), "{message}");
    cx.read(|cx| {
        let theme = theme::ThemeRegistry::global(cx)
            .get("Translucent VS Code")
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
