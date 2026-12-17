#![cfg(feature = "dev")]

#[path = "support/contracts.rs"]
mod support;

use gpui::TestAppContext;
use support::Fixture;

#[gpui::test]
fn stale_immediate_field_repair_never_becomes_a_section_reset(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r#"{"sample":{"folders":42,"greeting":"keep"}}"#);
    f.open();
    f.click("settings-nav:app:sample");
    let fresh = br#"{"sample":42,"other":{"keep":true}}"#;
    std::fs::write(&f.path, fresh).unwrap();
    f.click("repair-field:sample.folders");
    assert_eq!(f.bytes(), fresh, "field authorization must never widen");
    assert!(
        f.visual
            .debug_bounds("repair-field:sample.folders")
            .is_none()
    );
    assert!(
        f.visual.debug_bounds("repair-section:sample").is_some(),
        "show the fresh section diagnosis"
    );
    f.click("repair-section:sample");
    assert_eq!(
        f.bytes(),
        fresh,
        "section reset still requires confirmation"
    );
    f.click("repair-confirm");
    assert!(f.json().get("sample").is_none());
    assert_eq!(f.json()["other"]["keep"], true);
}
