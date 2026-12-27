use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
use yard_settings::{
    Settings, WriteOutcome, WriteRefusal, get, init, load, register_described, reset_value,
    write_value,
};

const REASON: &str = "blocked value is not allowed";
#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Checked {
    blocked: bool,
    sibling: bool,
}
impl Settings for Checked {
    const KEY: &'static str = "checked";
    fn validate(&self) -> Result<(), &'static str> {
        if self.blocked { Err(REASON) } else { Ok(()) }
    }
}
#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Plain {
    enabled: bool,
}
impl Settings for Plain {
    const KEY: &'static str = "plain";
}
struct Fixture(PathBuf);
impl Fixture {
    fn new(bytes: &[u8], cx: &mut TestAppContext) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "settings-validation-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        fs::write(&path, bytes).unwrap();
        cx.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register_described::<Checked>(cx);
            register_described::<Plain>(cx);
        });
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0.parent().unwrap());
    }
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
fn rejected_value_returns_reason_and_preserves_file_bytes(cx: &mut TestAppContext) {
    let before = b"{ \"checked\": { \"sibling\": true }, \"unrelated\": [1, 2] }\n";
    let f = Fixture::new(before, cx);
    let task = cx.update(|cx| write_value(cx, "checked", "blocked", json!(true)));
    let result = settle(cx, task);
    assert_eq!(result, WriteOutcome::Refused(WriteRefusal::Invalid(REASON)));
    assert_eq!(fs::read(&f.0).unwrap(), before);
    cx.read(|cx| {
        assert!(!get::<Checked>(cx).blocked);
        assert!(get::<Checked>(cx).sibling);
    });
}

#[gpui::test]
fn invalid_saved_value_loads_and_reset_bypasses_validation(cx: &mut TestAppContext) {
    let f = Fixture::new(br#"{"checked":{"blocked":true,"sibling":true}}"#, cx);
    cx.read(|cx| assert!(get::<Checked>(cx).blocked));
    // Reset a sibling while the section remains invalid: reset must not validate.
    let task = cx.update(|cx| reset_value(cx, "checked", "sibling"));
    assert_eq!(settle(cx, task), WriteOutcome::Written);
    cx.read(|cx| {
        assert!(get::<Checked>(cx).blocked);
        assert!(!get::<Checked>(cx).sibling);
    });
    let task = cx.update(|cx| reset_value(cx, "checked", "blocked"));
    assert_eq!(settle(cx, task), WriteOutcome::Written);
    cx.read(|cx| assert!(!get::<Checked>(cx).blocked));
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&f.0).unwrap()).unwrap();
    assert!(saved.get("checked").is_none());
}

#[gpui::test]
fn section_without_validate_writes_as_before(cx: &mut TestAppContext) {
    let f = Fixture::new(b"{}\n", cx);
    let task = cx.update(|cx| write_value(cx, "plain", "enabled", json!(true)));
    assert_eq!(settle(cx, task), WriteOutcome::Written);
    let task = cx.update(|cx| write_value(cx, "plain", "enabled", json!(true)));
    assert_eq!(settle(cx, task), WriteOutcome::Unchanged);
    cx.read(|cx| assert!(get::<Plain>(cx).enabled));
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&f.0).unwrap()).unwrap();
    assert_eq!(saved["plain"]["enabled"], json!(true));
}
