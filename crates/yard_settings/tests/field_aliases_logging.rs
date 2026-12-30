use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_settings::{Settings, get, init, load, register_described, watch};

const SENTINEL_OLD_VALUE: &str = "secret-old-val-7a91c3";
const SENTINEL_NEW_VALUE: &str = "secret-new-val-4f82e1";
const SENTINEL_BAD_VALUE: &str = "secret-bad-val-2d60b5";
const SENTINEL_RELOAD_VALUE: &str = "secret-reload-val-9e35f7";

const SENTINELS: [&str; 4] = [
    SENTINEL_OLD_VALUE,
    SENTINEL_NEW_VALUE,
    SENTINEL_BAD_VALUE,
    SENTINEL_RELOAD_VALUE,
];

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-field-aliases-log-{}-{}-{nanos:x}",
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
        fs::remove_dir_all(&self.0).ok(); // best-effort test cleanup
    }
}

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    level: log::Level,
    message: String,
}

#[derive(Debug)]
struct TraceRecord {
    level: tracing::Level,
    fields: BTreeMap<&'static str, String>,
}

struct Captured {
    diagnostics: Vec<DiagnosticRecord>,
    events: Vec<TraceRecord>,
}

impl Captured {
    const fn new() -> Self {
        Self {
            diagnostics: Vec::new(),
            events: Vec::new(),
        }
    }
}

static CAPTURED: Mutex<Captured> = Mutex::new(Captured::new());

// Alone in this binary: installs the process-wide diagnostic logger and captures every callsite.
#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_settings")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            CAPTURED.lock().unwrap().diagnostics.push(DiagnosticRecord {
                level: record.level(),
                message: record.args().to_string(),
            });
        }
    }

    fn flush(&self) {}
}

#[derive(Default)]
struct Fields(BTreeMap<&'static str, String>);

impl tracing::field::Visit for Fields {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name(), value.to_owned());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name(), format!("{value:?}"));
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

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        if !event.metadata().target().starts_with("yard_settings") {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        CAPTURED.lock().unwrap().events.push(TraceRecord {
            level: *event.metadata().level(),
            fields: fields.0,
        });
    }

    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

fn contains_token(text: &str, token: &str) -> bool {
    let is_ident = |ch: char| ch.is_ascii_alphanumeric() || ch == '_' || ch == ':';
    let mut start = 0;
    while let Some(pos) = text[start..].find(token) {
        let abs = start + pos;
        let end = abs + token.len();
        let before_ok = text[..abs].chars().next_back().is_none_or(|c| !is_ident(c));
        let after_ok = text[end..].chars().next().is_none_or(|c| !is_ident(c));
        if before_ok && after_ok {
            return true;
        }
        start = abs + token.len();
    }
    false
}

fn warns_for(diagnostics: &[DiagnosticRecord], section: &str, old: &str, new: &str) -> Vec<String> {
    diagnostics
        .iter()
        .filter(|d| {
            d.level == log::Level::Warn
                && contains_token(&d.message, section)
                && contains_token(&d.message, old)
                && contains_token(&d.message, new)
        })
        .map(|d| d.message.clone())
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Aliased {
    label: String,
    count: u32,
}

impl Default for Aliased {
    fn default() -> Self {
        Self {
            label: "default-label".into(),
            count: 5,
        }
    }
}

impl Settings for Aliased {
    const KEY: &'static str = "aliased";
    const FIELD_ALIASES: &'static [(&'static str, &'static str)] = &[("old_label", "label")];
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct BothAliased {
    title: String,
}

impl Default for BothAliased {
    fn default() -> Self {
        Self {
            title: "default-title".into(),
        }
    }
}

impl Settings for BothAliased {
    const KEY: &'static str = "both_aliased";
    const FIELD_ALIASES: &'static [(&'static str, &'static str)] = &[("old_title", "title")];
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct BadAliased {
    limit: u32,
}

impl Default for BadAliased {
    fn default() -> Self {
        Self { limit: 10 }
    }
}

impl Settings for BadAliased {
    const KEY: &'static str = "bad_aliased";
    const FIELD_ALIASES: &'static [(&'static str, &'static str)] = &[("old_limit", "limit")];
}

#[gpui::test]
fn alias_warnings_fire_once_per_section_and_old_key_without_values(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(
        &path,
        serde_json::to_vec(&json!({
            "aliased": {
                "old_label": SENTINEL_OLD_VALUE,
                "count": 1
            },
            "both_aliased": {
                "old_title": SENTINEL_OLD_VALUE,
                "title": SENTINEL_NEW_VALUE
            },
            "bad_aliased": {
                "old_limit": SENTINEL_BAD_VALUE
            }
        }))
        .unwrap(),
    )
    .unwrap();

    tracing::subscriber::with_default(Trace, || {
        let cx = &cx.new_app();
        cx.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register_described::<Aliased>(cx);
            register_described::<BothAliased>(cx);
            register_described::<BadAliased>(cx);
            watch(cx);
            assert_eq!(get::<Aliased>(cx).label, SENTINEL_OLD_VALUE);
            assert_eq!(get::<BothAliased>(cx).title, SENTINEL_NEW_VALUE);
            assert_eq!(get::<BadAliased>(cx).limit, 10);
        });

        // Reload with changed values under the same old keys: must NOT warn again.
        fs::write(
            &path,
            serde_json::to_vec(&json!({
                "aliased": {
                    "old_label": SENTINEL_RELOAD_VALUE,
                    "count": 2
                },
                "both_aliased": {
                    "old_title": SENTINEL_RELOAD_VALUE,
                    "title": SENTINEL_NEW_VALUE
                },
                "bad_aliased": {
                    "old_limit": SENTINEL_BAD_VALUE
                }
            }))
            .unwrap(),
        )
        .unwrap();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        cx.read(|cx| {
            assert_eq!(get::<Aliased>(cx).label, SENTINEL_RELOAD_VALUE);
            assert_eq!(get::<Aliased>(cx).count, 2);
            assert_eq!(get::<BothAliased>(cx).title, SENTINEL_NEW_VALUE);
        });
    });

    let captured = CAPTURED.lock().unwrap();
    assert!(
        captured
            .diagnostics
            .iter()
            .all(|d| d.level != log::Level::Error),
        "unexpected ERROR diagnostics: {:#?}",
        captured.diagnostics
    );

    let aliased_warns = warns_for(&captured.diagnostics, "aliased", "old_label", "label");
    assert_eq!(
        aliased_warns.len(),
        1,
        "expected exactly 1 WARN for (aliased, old_label), got: {aliased_warns:#?}\nall: {:#?}",
        captured.diagnostics
    );

    let both_warns = warns_for(&captured.diagnostics, "both_aliased", "old_title", "title");
    assert_eq!(
        both_warns.len(),
        1,
        "expected exactly 1 WARN for (both_aliased, old_title), got: {both_warns:#?}\nall: {:#?}",
        captured.diagnostics
    );

    let bad_warns = warns_for(&captured.diagnostics, "bad_aliased", "old_limit", "limit");
    assert!(
        !bad_warns.is_empty(),
        "expected a WARN for (bad_aliased, old_limit), got: {:#?}",
        captured.diagnostics
    );

    for sentinel in SENTINELS {
        for diag in &captured.diagnostics {
            assert!(
                !diag.message.contains(sentinel),
                "diagnostic leaked setting value {sentinel}: {:?}",
                diag.message
            );
        }
        for event in &captured.events {
            if event.level <= tracing::Level::WARN {
                for (name, value) in &event.fields {
                    assert!(
                        !name.contains(sentinel) && !value.contains(sentinel),
                        "tracing event leaked setting value {sentinel}: {event:?}"
                    );
                }
            }
        }
    }
}
