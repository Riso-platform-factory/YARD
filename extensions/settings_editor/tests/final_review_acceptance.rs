#![cfg(feature = "dev")]

#[path = "support/nullable_schema.rs"]
mod nullable_schema;
#[path = "support/repair_policy.rs"]
mod policy;
#[path = "support/structured_schema.rs"]
mod schema;
#[path = "support/contracts.rs"]
mod support;

use gpui::TestAppContext;
use serde_json::json;
use support::Fixture;

const OTHER: &str = r#""other" : { "keep" : [1,  2], "word": "café" }"#;

fn register_theme(cx: &mut gpui::App) {
    yard_shell::Extension::new(cx, "theme")
        .unwrap()
        .register_editable_settings::<policy::DarkFirst>(cx);
}

#[gpui::test]
fn new_nullable_enum_map_entry_uses_dropdown_and_saves_present_null(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{}", |cx| {
        nullable_schema::register(cx);
        schema::register(cx);
    });
    f.open();
    // The text 'null' in a nullable string map draft remains text.
    f.click("settings-nav:app:schema_probe");
    f.focus("add:schema_probe.nullable_map");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    f.edit_with_keyboard("new-key:schema_probe.nullable_map", "literal");
    f.edit_with_keyboard("new-value:schema_probe.nullable_map", "null");
    f.focus("confirm-add:schema_probe.nullable_map");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert_eq!(
        f.json()["schema_probe"]["nullable_map"]["literal"],
        json!("null")
    );

    f.click("settings-nav:app:enum_probe");
    f.focus("add:enum_probe.enum_map");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    f.edit_with_keyboard("new-key:enum_probe.enum_map", "added");
    f.click("new-value:enum_probe.enum_map");
    assert!(
        f.visual.debug_bounds("MENU_ITEM-Follow system").is_some(),
        "new optional-enum map value must offer the same Dropdown as an existing value"
    );
    f.click("MENU_ITEM-Follow system");
    f.focus("confirm-add:enum_probe.enum_map");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    let saved = f.json();
    let map = saved["enum_probe"]["enum_map"].as_object().unwrap();
    assert!(
        map.contains_key("added"),
        "null must be a saved entry, not an absent key"
    );
    assert_eq!(map["added"], json!(null));
    assert_eq!(map["initial"], json!("dark"));
}

#[gpui::test]
fn extensions_scalar_section_can_be_repaired_after_confirmation(cx: &mut TestAppContext) {
    let bytes = format!(r#"{{"extensions":42, {OTHER}}}"#);
    let mut f = Fixture::new(cx, &bytes);
    f.open();
    f.click("settings-nav:extensions");
    assert_eq!(f.bytes(), bytes.as_bytes());
    f.click("repair-section:extensions");
    assert_eq!(f.bytes(), bytes.as_bytes());
    f.click("repair-cancel");
    assert_eq!(f.bytes(), bytes.as_bytes());
    f.click("repair-section:extensions");
    f.click("repair-confirm");
    assert!(
        f.json().get("extensions").is_none(),
        "confirmed reset must remove the bad scalar extensions section"
    );
    assert!(String::from_utf8(f.bytes()).unwrap().contains(OTHER));
}

#[gpui::test]
fn managed_bad_field_has_no_repair_control_but_unlocked_sibling_does(cx: &mut TestAppContext) {
    let mut f = Fixture::with_policies(
        cx,
        r#"{"theme":{"mode":42,"ui_font_size":"bad","dark":"keep"}}"#,
        &policy::Source,
        register_theme,
    );
    f.open();
    f.click("settings-nav:appearance");
    assert!(
        f.visual
            .debug_bounds("repair-field:theme.ui_font_size")
            .is_some()
    );
    assert!(
        f.visual.debug_bounds("repair-field:theme.mode").is_none(),
        "a locked key must never offer repair"
    );
    f.click("repair-section:theme");
    f.click("repair-confirm");
    assert_eq!(f.json()["theme"], json!({"mode":42,"dark":"keep"}));
}

#[gpui::test]
fn scalar_section_with_managed_key_offers_no_destructive_repair(cx: &mut TestAppContext) {
    let mut f = Fixture::with_policies(cx, r#"{"theme":42}"#, &policy::Source, register_theme);
    f.open();
    f.click("settings-nav:appearance");
    assert!(
        f.visual.debug_bounds("repair-section:theme").is_none(),
        "removing a scalar section would also remove a locked key's raw override"
    );
    assert_eq!(f.bytes(), br#"{"theme":42}"#);
}
