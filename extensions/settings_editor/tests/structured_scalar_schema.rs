#[path = "support/nullable_schema.rs"]
mod nullable_schema;
#[path = "support/structured_schema.rs"]
mod schema;
#[path = "support/contracts.rs"]
mod support;
use gpui::TestAppContext;
use serde_json::json;
use support::Fixture;

fn fixture(cx: &mut TestAppContext) -> Fixture {
    let mut f = Fixture::with(cx, "{}", schema::register);
    f.open();
    f.click("settings-nav:app:schema_probe");
    f
}

#[gpui::test]
fn nested_number_enforces_the_same_range_as_an_ordinary_number(cx: &mut TestAppContext) {
    let mut f = fixture(cx);
    let before = f.bytes();
    f.edit_with_keyboard("field:schema_probe.ordinary", "101");
    assert_eq!(f.bytes(), before, "ordinary range is enforced");
    f.edit_with_keyboard("field:schema_probe.advanced.width", "101");
    assert_eq!(f.bytes(), before, "nested range must also be enforced");
    f.edit_with_keyboard("field:schema_probe.advanced.width", "100");
    assert_eq!(f.json()["schema_probe"]["advanced"]["width"], json!(100));
}

#[gpui::test]
fn null_nested_optional_string_saves_boolean_looking_text_as_a_string(cx: &mut TestAppContext) {
    let mut f = fixture(cx);
    f.edit_with_keyboard("field:schema_probe.advanced.caption", "true");
    assert_eq!(
        f.json()["schema_probe"]["advanced"]["caption"],
        json!("true")
    );
}

#[gpui::test]
fn null_list_item_saves_boolean_looking_text_as_a_string(cx: &mut TestAppContext) {
    let mut f = fixture(cx);
    f.edit_with_keyboard("item:schema_probe.nullable_list:0", "true");
    assert_eq!(f.json()["schema_probe"]["nullable_list"], json!(["true"]));
}

#[gpui::test]
fn optional_string_list_draft_saves_boolean_looking_text_as_a_string(cx: &mut TestAppContext) {
    let mut f = fixture(cx);
    f.focus("add:schema_probe.nullable_list");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    f.edit_with_keyboard("draft:schema_probe.nullable_list", "true");
    assert_eq!(
        f.json()["schema_probe"]["nullable_list"],
        json!([null, "true"])
    );
}

#[gpui::test]
fn null_map_value_saves_boolean_looking_text_as_a_string(cx: &mut TestAppContext) {
    let mut f = fixture(cx);
    f.edit_with_keyboard("value:schema_probe.nullable_map:initial", "true");
    assert_eq!(
        f.json()["schema_probe"]["nullable_map"]["initial"],
        json!("true")
    );
}

#[gpui::test]
fn optional_string_map_addition_saves_boolean_looking_text_as_a_string(cx: &mut TestAppContext) {
    let mut f = fixture(cx);
    f.focus("add:schema_probe.nullable_map");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    f.edit_with_keyboard("new-key:schema_probe.nullable_map", "added");
    f.edit_with_keyboard("new-value:schema_probe.nullable_map", "true");
    f.focus("confirm-add:schema_probe.nullable_map");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert_eq!(
        f.json()["schema_probe"]["nullable_map"]["added"],
        json!("true")
    );
}

#[gpui::test]
fn number_list_draft_refuses_out_of_range_values(cx: &mut TestAppContext) {
    let mut f = fixture(cx);
    f.focus("add:schema_probe.numbers");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    let before = f.bytes();
    f.edit_with_keyboard("draft:schema_probe.numbers", "101");
    assert_eq!(f.bytes(), before, "draft uses item schema bounds");
    f.edit_with_keyboard("draft:schema_probe.numbers", "100");
    assert_eq!(f.json()["schema_probe"]["numbers"], json!([50, 100]));
}

#[gpui::test]
fn number_map_addition_refuses_out_of_range_values(cx: &mut TestAppContext) {
    let mut f = fixture(cx);
    f.focus("add:schema_probe.number_map");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    f.edit_with_keyboard("new-key:schema_probe.number_map", "added");
    f.edit_with_keyboard("new-value:schema_probe.number_map", "101");
    let before = f.bytes();
    f.focus("confirm-add:schema_probe.number_map");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert_eq!(f.bytes(), before, "map addition uses value schema bounds");
    f.edit_with_keyboard("new-value:schema_probe.number_map", "100");
    f.focus("confirm-add:schema_probe.number_map");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert_eq!(f.json()["schema_probe"]["number_map"]["added"], json!(100));
}

#[gpui::test]
fn nullable_enum_existing_list_item_saves_json_null(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{}", nullable_schema::register);
    f.open();
    f.click("settings-nav:app:enum_probe");
    f.click("item:enum_probe.enum_list:0");
    f.click("MENU_ITEM-Follow system");
    assert_eq!(f.json()["enum_probe"]["enum_list"], json!([null]));
}
#[gpui::test]
fn nullable_enum_map_value_saves_json_null(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{}", nullable_schema::register);
    f.open();
    f.click("settings-nav:app:enum_probe");
    f.click("value:enum_probe.enum_map:initial");
    f.click("MENU_ITEM-Follow system");
    assert_eq!(f.json()["enum_probe"]["enum_map"], json!({"initial":null}));
}
#[gpui::test]
fn nullable_enum_nested_property_saves_json_null(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{}", nullable_schema::register);
    f.open();
    f.click("settings-nav:app:enum_probe");
    f.click("field:enum_probe.advanced.mode");
    f.click("MENU_ITEM-Follow system");
    let saved = f.json();
    assert_eq!(saved["enum_probe"]["advanced"]["mode"], json!(null));
    assert!(saved["enum_probe"]["advanced"].get("mode").is_some());
}
#[gpui::test]
fn nullable_enum_list_draft_saves_json_null(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{}", nullable_schema::register);
    f.open();
    f.click("settings-nav:app:enum_probe");
    f.focus("add:enum_probe.enum_list");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    f.click("draft:enum_probe.enum_list");
    f.click("MENU_ITEM-Follow system");
    assert_eq!(f.json()["enum_probe"]["enum_list"], json!(["light", null]));
}
#[gpui::test]
fn literal_null_in_nullable_strings_remains_text_in_existing_items_and_drafts(
    cx: &mut TestAppContext,
) {
    let mut f = fixture(cx);
    for selector in [
        "field:schema_probe.advanced.caption",
        "item:schema_probe.nullable_list:0",
        "value:schema_probe.nullable_map:initial",
    ] {
        f.edit_with_keyboard(selector, "null");
    }
    f.focus("add:schema_probe.nullable_list");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    f.edit_with_keyboard("draft:schema_probe.nullable_list", "null");
    let saved = f.json();
    assert_eq!(saved["schema_probe"]["advanced"]["caption"], json!("null"));
    assert_eq!(
        saved["schema_probe"]["nullable_list"],
        json!(["null", "null"])
    );
    assert_eq!(
        saved["schema_probe"]["nullable_map"]["initial"],
        json!("null")
    );
}

#[cfg(feature = "dev")]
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
