#[path = "../../../extensions/settings_editor/tests/support/repair_policy.rs"]
mod policy;

use gpui::TestAppContext;
use serde::Serialize;
use serde_json::json;
use yard_settings::{Settings, WriteOutcome, WriteRefusal};

struct TempDir(std::path::PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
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

fn repair<T: Settings + Serialize + schemars::JsonSchema>(
    cx: &mut TestAppContext,
    raw: &str,
) -> (WriteOutcome, serde_json::Value) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = TempDir(std::env::temp_dir().join(format!(
        "repair-policy-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )));
    std::fs::create_dir_all(&dir.0).unwrap();
    let path = dir.0.join("settings.json");
    std::fs::write(&path, raw).unwrap();
    let task = cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, path.clone());
        yard_settings::load_policies(cx, &policy::Source);
        yard_settings::register_described::<T>(cx);
        assert!(yard_settings::is_managed(cx, "theme", "mode"));
        yard_settings::repair_value(cx, "theme", None)
    });
    let result = settle(cx, task);
    let bytes = std::fs::read(&path).unwrap();
    if matches!(result, WriteOutcome::Refused(_)) {
        assert_eq!(
            bytes,
            raw.as_bytes(),
            "refused repair must leave every byte intact"
        );
    }
    assert!(String::from_utf8_lossy(&bytes).contains(r#""other" : { "keep" : [1,  2] }"#));
    (result, serde_json::from_slice(&bytes).unwrap())
}

#[gpui::test]
fn mixed_diagnosis_repairs_unlocked_key_without_removing_locked_key(cx: &mut TestAppContext) {
    let (outcome, saved) = repair::<policy::DarkFirst>(
        cx,
        r#"{"theme":{"mode":42,"ui_font_size":"bad","dark":"keep"}, "other" : { "keep" : [1,  2] }}"#,
    );
    assert_eq!(outcome, WriteOutcome::Written);
    assert_eq!(
        saved["theme"],
        json!({"mode":42,"dark":"keep"}),
        "section repair must authorize each removed key"
    );
}

#[gpui::test]
fn locked_first_default_does_not_block_unlocked_invalid_sibling(cx: &mut TestAppContext) {
    let (outcome, saved) = repair::<policy::ModeFirst>(
        cx,
        r#"{"theme":{"mode":"light","ui_font_size":"bad","dark":"keep"}, "other" : { "keep" : [1,  2] }}"#,
    );
    assert_eq!(
        outcome,
        WriteOutcome::Written,
        "unrelated first default must not authorize repair"
    );
    assert_eq!(saved["theme"], json!({"mode":"light","dark":"keep"}));
}

#[gpui::test]
fn nonobject_section_repair_cannot_bypass_locked_key(cx: &mut TestAppContext) {
    let (outcome, saved) =
        repair::<policy::DarkFirst>(cx, r#"{"theme":42, "other" : { "keep" : [1,  2] }}"#);
    assert_eq!(outcome, WriteOutcome::Refused(WriteRefusal::Managed));
    assert_eq!(saved["theme"], json!(42));
}
