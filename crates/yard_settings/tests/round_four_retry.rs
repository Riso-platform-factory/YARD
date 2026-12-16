use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Sample {
    folders: Vec<String>,
    greeting: String,
}
impl yard_settings::Settings for Sample {
    const KEY: &'static str = "sample";
}

type Replacement = Arc<Mutex<Option<(std::path::PathBuf, Vec<u8>)>>>;
#[derive(Clone, Default)]
struct Retry {
    replacement: Replacement,
    attempts: Arc<AtomicU64>,
}
impl tracing::Subscriber for Retry {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, attrs: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        if attrs.metadata().name() == "file-write" {
            self.attempts.fetch_add(1, Ordering::Relaxed);
            // This span opens after the candidate bytes are prepared but before
            // write_atomic_if re-reads the original bytes for its replacement check.
            if let Some((path, bytes)) = self.replacement.lock().unwrap().take() {
                std::fs::write(path, bytes).unwrap();
            }
        }
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, _: &tracing::Event<'_>) {}
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[gpui::test]
fn retry_of_field_repair_preserves_a_new_wrong_shaped_section(cx: &mut TestAppContext) {
    let path = std::env::temp_dir().join(format!("round-four-retry-{}.json", std::process::id()));
    std::fs::write(&path, br#"{"sample":{"folders":42,"greeting":"keep"}}"#).unwrap();
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, path.clone());
        yard_settings::register_described::<Sample>(cx);
    });
    let fresh = br#"{"sample":42,"other":1}"#;
    let retry = Retry::default();
    *retry.replacement.lock().unwrap() = Some((path.clone(), fresh.to_vec()));
    let outcome = tracing::subscriber::with_default(retry.clone(), || {
        cx.update(|cx| yard_settings::repair_value(cx, "sample", Some("folders")))
    });
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert!(
        retry.replacement.lock().unwrap().is_none(),
        "external replacement must run inside the first write attempt"
    );
    assert!(retry.attempts.load(Ordering::Relaxed) >= 1);
    assert_eq!(
        bytes, fresh,
        "retry must retain the original field authorization: {outcome:?}"
    );
    cx.read(|cx| assert_eq!(yard_settings::invalid_fields(cx, "sample"), vec!["sample"]));
}
