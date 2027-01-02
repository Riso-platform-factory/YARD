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

static SERIAL: Mutex<()> = Mutex::new(());

type Replacement = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;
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
            if let Some(change) = self.replacement.lock().unwrap().take() {
                change();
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

#[gpui::test]
fn retry_of_field_repair_preserves_a_new_wrong_shaped_section(cx: &mut TestAppContext) {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let path = std::env::temp_dir().join(format!("field-repair-retry-{}.json", std::process::id()));
    std::fs::write(&path, br#"{"sample":{"folders":42,"greeting":"keep"}}"#).unwrap();
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, path.clone());
        yard_settings::register_described::<Sample>(cx);
    });
    let fresh = br#"{"sample":42,"other":1}"#;
    let retry = Retry::default();
    let other = path.clone();
    *retry.replacement.lock().unwrap() =
        Some(Box::new(move || std::fs::write(other, fresh).unwrap()));
    let outcome = tracing::subscriber::with_default(retry.clone(), || {
        let task = cx.update(|cx| yard_settings::repair_value(cx, "sample", Some("folders")));
        settle(cx, task)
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

#[cfg(unix)]
#[gpui::test]
fn a_mode_only_change_before_rename_retries_the_linked_write(cx: &mut TestAppContext) {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = std::env::temp_dir().join(format!("yard-mode-retry-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let target = dir.join("target.json");
    let settings = dir.join("settings.json");
    fs::write(&target, br#"{"sample":{"greeting":"before"}}"#).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
    symlink("target.json", &settings).unwrap();
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings.clone());
        yard_settings::register_described::<Sample>(cx);
    });

    // Change only the mode once, after the writer sampled 0644.
    let retry = Retry::default();
    let other = target.clone();
    *retry.replacement.lock().unwrap() = Some(Box::new(move || {
        fs::set_permissions(other, fs::Permissions::from_mode(0o600)).unwrap();
    }));
    let outcome = tracing::subscriber::with_default(retry.clone(), || {
        let task = cx.update(|cx| {
            yard_settings::write_value(cx, "sample", "greeting", serde_json::json!("after"))
        });
        settle(cx, task)
    });
    let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
    let value: serde_json::Value = serde_json::from_slice(&fs::read(&target).unwrap()).unwrap();
    let link = settings.is_symlink();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(outcome, yard_settings::WriteOutcome::Written);
    assert!(link);
    assert_eq!(value["sample"]["greeting"], "after");
    assert!(
        retry.replacement.lock().unwrap().is_none(),
        "chmod did not run"
    );
    assert_eq!(mode, 0o600, "stale mode restored to {mode:o}");
    assert_eq!(retry.attempts.load(Ordering::Relaxed), 2);
}
