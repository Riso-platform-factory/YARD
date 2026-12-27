use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use yard_settings::WriteOutcome;

type Lines = Arc<Mutex<Vec<String>>>;
type Content = serde_json::Map<String, Value>;
static DIAGNOSTICS: Mutex<Vec<String>> = Mutex::new(Vec::new());
#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;
impl log::Log for Diagnostics {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, r: &log::Record<'_>) {
        DIAGNOSTICS.lock().unwrap().push(r.args().to_string());
    }
    fn flush(&self) {}
}
#[derive(Clone, Default)]
struct Trace {
    lines: Lines,
    next: Arc<AtomicU64>,
}
struct Fields<'a>(&'a mut Vec<String>);
impl tracing::field::Visit for Fields<'_> {
    fn record_debug(&mut self, field: &tracing::field::Field, v: &dyn std::fmt::Debug) {
        self.0.push(format!("{field}={v:?}"));
    }
}
impl tracing::Subscriber for Trace {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, a: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        a.record(&mut Fields(&mut self.lines.lock().unwrap()));
        tracing::span::Id::from_u64(self.next.fetch_add(1, Ordering::Relaxed) + 1)
    }
    fn record(&self, _: &tracing::span::Id, v: &tracing::span::Record<'_>) {
        v.record(&mut Fields(&mut self.lines.lock().unwrap()));
    }
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, e: &tracing::Event<'_>) {
        e.record(&mut Fields(&mut self.lines.lock().unwrap()));
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Sample {
    folders: Vec<String>,
    greeting: String,
}
impl yard_settings::Settings for Sample {
    const KEY: &'static str = "sample";
}

// Alone in this binary because it installs a diagnostic logger.
#[gpui::test]
fn duplicate_target_members_refuse_repair_and_write_without_leaks(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for (index, (raw, repair)) in [
        (
            r#"{"sample":{},"sample":42,"other":"PRIVATE_DUPLICATE_TEXT"}"#,
            true,
        ),
        (
            r#"{"sample":{"folders":[]},"sample":{"folders":42},"other":"PRIVATE_DUPLICATE_TEXT"}"#,
            true,
        ),
        (
            r#"{"sample":{"greeting":"first"},"sample":{"greeting":"PRIVATE_DUPLICATE_TEXT"}}"#,
            false,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let app = cx.new_app();
        let path = std::env::temp_dir().join(format!(
            "round-four-duplicates-{}-{index}.json",
            std::process::id()
        ));
        std::fs::write(&path, raw).unwrap();
        let trace = Trace::default();
        let outcome = tracing::subscriber::with_default(trace.clone(), || {
            let task = app.update(|cx| {
                yard_settings::init(cx);
                yard_settings::load(cx, path.clone());
                yard_settings::register_described::<Sample>(cx);
                if repair {
                    yard_settings::repair_value(cx, "sample", None)
                } else {
                    yard_settings::write_value(cx, "sample", "greeting", json!("replacement"))
                }
            });
            let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let out = slot.clone();
            app.update(|cx| {
                cx.spawn(async move |_| {
                    *out.borrow_mut() = Some(task.await);
                })
                .detach();
            });
            app.run_until_parked();
            slot.borrow_mut().take().expect("task did not complete")
        });
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let disk: Value = serde_json::from_slice(&bytes).unwrap();
        let published = app.read(|cx| {
            let content: Content = ["sample", "other"]
                .into_iter()
                .filter_map(|key| {
                    yard_settings::saved_section(cx, key).map(|value| (key.into(), value))
                })
                .collect();
            Value::Object(content)
        });
        if outcome == WriteOutcome::Written && disk != published {
            failures.push(format!(
                "case {index}: Written disk {disk:?} disagrees with published {published:?}"
            ));
        }
        if !matches!(outcome, WriteOutcome::Refused(_)) {
            failures.push(format!(
                "case {index}: duplicate target accepted: {outcome:?}"
            ));
        }
        if bytes != raw.as_bytes() {
            failures.push(format!("case {index}: refusal changed bytes"));
        }
        let logs = format!(
            "{outcome:?} {:?} {:?}",
            trace.lines.lock().unwrap(),
            DIAGNOSTICS.lock().unwrap()
        );
        if logs.contains("PRIVATE_DUPLICATE_TEXT") {
            failures.push(format!("case {index}: private text in refusal or logs"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
