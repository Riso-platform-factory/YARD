#[path = "support/contracts.rs"]
mod support;
use gpui::TestAppContext;
use serde_json::json;
use support::Fixture;

#[gpui::test]
fn string_list_keyboard_operations_commit_one_whole_value_and_refuse_invalid_items(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::new(cx, "{}");
    f.open();
    f.click("settings-nav:app:sample");
    // The writer counter counts successful file replacements, not notifications.
    let writes = |f: &Fixture| f.visual.read(yard_settings::debug_write_count);
    let mut count = writes(&f);
    f.focus("add:sample.folders");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    f.visual.simulate_input("three");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert_eq!(
        f.json()["sample"]["folders"],
        json!(["one", "two", "three"])
    );
    count += 1;
    assert_eq!(writes(&f), count);
    f.edit_with_keyboard("item:sample.folders:1", "second");
    assert_eq!(
        f.json()["sample"]["folders"],
        json!(["one", "second", "three"])
    );
    count += 1;
    assert_eq!(writes(&f), count);
    // Reorder and remove through focusable buttons, without pointer activation.
    f.focus("item:sample.folders:1");
    f.visual.simulate_keystrokes("tab");
    f.draw();
    // Focus the public control's handle through the shared control focus seam.
    f.focus("move-up:sample.folders:1");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert_eq!(
        f.json()["sample"]["folders"],
        json!(["second", "one", "three"])
    );
    count += 1;
    assert_eq!(writes(&f), count);
    f.focus("remove:sample.folders:2");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert_eq!(f.json()["sample"]["folders"], json!(["second", "one"]));
    count += 1;
    assert_eq!(writes(&f), count);
    let before = f.bytes();
    f.edit_with_keyboard("item:sample.folders:0", " ");
    assert_eq!(f.bytes(), before);
    assert_eq!(writes(&f), count);
    assert!(
        f.tree()
            .nodes
            .iter()
            .any(|(_, n)| n.description().is_some_and(|d| d.contains(support::ERROR)))
    );
}

#[gpui::test]
fn colour_map_adds_and_renames_keys_and_refuses_duplicates(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r##"{"sample":{"colours":{"blue":"#0000ff"}}}"##);
    f.open();
    f.click("settings-nav:app:sample");
    f.click("add:sample.colours");
    f.edit("new-key:sample.colours", "red");
    f.edit("new-value:sample.colours", "#ff0000");
    f.focus("confirm-add:sample.colours");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert_eq!(
        f.json()["sample"]["colours"],
        json!({"blue":"#0000ff","red":"#ff0000"})
    );
    f.edit("key:sample.colours:red", "accent");
    assert_eq!(
        f.json()["sample"]["colours"],
        json!({"blue":"#0000ff","accent":"#ff0000"})
    );
    let before = f.bytes();
    f.edit("key:sample.colours:accent", "blue");
    assert_eq!(f.bytes(), before);
    assert!(
        f.tree()
            .nodes
            .iter()
            .any(|(_, n)| n.invalid() == Some(gpui::accesskit::Invalid::True))
    );
}
