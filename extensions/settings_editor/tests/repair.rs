#[path = "support/contracts.rs"]
mod support;
use gpui::TestAppContext;
use serde_json::json;
use support::Fixture;

const OTHER: &str = r#""other" : { "keep" : [1,  2], "word": "café" }"#;

#[gpui::test]
fn confirmation_preserves_a_field_corrected_on_disk_without_reload(cx: &mut TestAppContext) {
    fresh_repair(cx, r#"{"sample":{"folders":42}}"#);
}

#[gpui::test]
fn confirmation_preserves_a_scalar_section_corrected_on_disk_without_reload(
    cx: &mut TestAppContext,
) {
    fresh_repair(cx, r#"{"sample":42}"#);
}

#[gpui::test]
fn scalar_repair_preserves_a_corrected_member_named_like_the_section(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r#"{"sample":42}"#);
    f.open();
    f.click("settings-nav:app:sample");
    f.click("repair-section:sample");
    // A field may legally have the same name as its containing section.
    let fresh = r#"{"sample":{"sample":"external","folders":["external"]}}"#;
    std::fs::write(&f.path, fresh).unwrap();
    f.click("repair-confirm");
    assert_eq!(
        f.json(),
        serde_json::from_str::<serde_json::Value>(fresh).unwrap()
    );
}

fn fresh_repair(cx: &mut TestAppContext, broken: &str) {
    let mut f = Fixture::new(cx, broken);
    f.open();
    f.click("settings-nav:app:sample");
    f.click("repair-section:sample");
    let fresh =
        format!(r#"{{"sample":{{"folders":["external"],"greeting":"corrected"}}, {OTHER}}}"#);
    // No load/reload or event-loop turn between the external replacement and confirmation.
    std::fs::write(&f.path, fresh.as_bytes()).unwrap();
    f.click("repair-confirm");
    assert_eq!(
        f.json()["sample"],
        json!({"folders":["external"],"greeting":"corrected"})
    );
    assert!(String::from_utf8(f.bytes()).unwrap().contains(OTHER));
}
fn broken() -> String {
    format!(r#"{{"sample":{{"folders":42,"colours":false,"greeting":"keep"}}, {OTHER}}}"#)
}

#[gpui::test]
fn warning_names_bad_keys_and_field_reset_only_removes_that_key(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, &broken());
    let before = f.bytes();
    f.open();
    f.click("settings-nav:app:sample");
    assert_eq!(
        f.bytes(),
        before,
        "opening and rendering never repair the file"
    );
    assert!(
        f.tree()
            .nodes
            .iter()
            .any(|(_, n)| n.label().is_some_and(|s| s.contains("folders"))
                || n.description().is_some_and(|s| s.contains("folders")))
    );
    f.click("repair-field:sample.folders");
    assert!(f.json()["sample"].get("folders").is_none());
    assert_eq!(f.json()["sample"]["colours"], json!(false));
    assert_eq!(f.json()["sample"]["greeting"], json!("keep"));
    assert!(
        String::from_utf8(f.bytes()).unwrap().contains(OTHER),
        "other section bytes survive"
    );
}

#[gpui::test]
fn section_repair_requires_confirmation_and_keeps_valid_keys_and_other_section_bytes(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::new(cx, &broken());
    let before = f.bytes();
    f.open();
    f.click("settings-nav:app:sample");
    f.click("repair-section:sample");
    assert_eq!(f.bytes(), before);
    f.click("repair-cancel");
    assert_eq!(f.bytes(), before);
    f.click("repair-section:sample");
    f.click("repair-confirm");
    assert_eq!(f.json()["sample"], json!({"greeting":"keep"}));
    assert!(String::from_utf8(f.bytes()).unwrap().contains(OTHER));
}

#[gpui::test]
fn nonobject_section_is_visible_and_untouched_until_confirmed(cx: &mut TestAppContext) {
    let bytes = format!(r#"{{"sample":42, {OTHER}}}"#);
    let mut f = Fixture::new(cx, &bytes);
    f.open();
    f.click("settings-nav:app:sample");
    assert_eq!(f.bytes(), bytes.as_bytes());
    assert!(
        f.tree()
            .nodes
            .iter()
            .any(|(_, n)| n.label().is_some_and(|s| s.contains("sample"))
                || n.description().is_some_and(|s| s.contains("sample")))
    );
    f.click("repair-section:sample");
    assert_eq!(f.bytes(), bytes.as_bytes());
    f.click("repair-confirm");
    assert!(f.json().get("sample").is_none());
    assert!(String::from_utf8(f.bytes()).unwrap().contains(OTHER));
}
