#[path = "support/groups.rs"]
mod support;
use gpui::{Role, TestAppContext};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use support::*;

#[derive(Default, Deserialize, Serialize, JsonSchema)]
struct OwnedAccessibility {
    application_only: String,
}
impl yard_settings::Settings for OwnedAccessibility {
    const KEY: &'static str = "accessibility";
}
#[derive(Default, Deserialize, Serialize, JsonSchema)]
struct OwnedNetwork {
    application_only: String,
}
impl yard_settings::Settings for OwnedNetwork {
    const KEY: &'static str = "network";
}

// The shell reserves network and extensions. Give their fields the same
// section metadata as the fixture's application registration.
fn use_app_metadata<T: yard_settings::Settings>(cx: &mut gpui::App) {
    let app = yard_settings::described_sections(cx)
        .into_iter()
        .find(|section| section.key == "sample")
        .unwrap();
    assert!(yard_settings::update_described_schema::<T>(cx, |schema| {
        let root = schema.as_object_mut().unwrap();
        root.retain(|key, _| !key.starts_with("x-yard-"));
        for (key, value) in app.schema.as_object().unwrap() {
            if key.starts_with("x-yard-") {
                root.insert(key.clone(), value.clone());
            }
        }
        true
    }));
}

fn owned(cx: &mut TestAppContext, key: &str) -> Fixture {
    Fixture::with(cx, "{}", |cx| match key {
        "accessibility" => yard_shell::Extension::new(cx, key)
            .unwrap()
            .register_editable_settings::<OwnedAccessibility>(cx),
        "network" => {
            yard_settings::register_described::<OwnedNetwork>(cx);
            use_app_metadata::<OwnedNetwork>(cx);
        }
        "extensions" => use_app_metadata::<yard_shell::ExtensionSettings>(cx),
        _ => unreachable!(),
    })
}

fn assert_owned(cx: &mut TestAppContext, key: &str, search: bool) {
    let mut f = owned(cx, key);
    f.open();
    let subgroup = match key {
        "network" => "proxy",
        "extensions" => "extensions",
        _ => "accessibility",
    };
    let field = if key == "extensions" {
        "sample"
    } else {
        "application_only"
    };
    if search {
        f.search(&format!("{key}.{field}"));
        let tree = f.tree();
        let role = if key == "extensions" {
            Role::Switch
        } else {
            Role::TextInput
        };
        let label = if key == "extensions" {
            "sample"
        } else {
            "Application only"
        };
        let controls: Vec<_> = tree
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == role && n.label() == Some(label))
            .collect();
        assert_eq!(
            controls.len(),
            1,
            "an owned field renders once in search, without duplicate control identities"
        );
        let ids: std::collections::HashSet<_> = tree.nodes.iter().map(|(id, _)| id).collect();
        assert_eq!(
            ids.len(),
            tree.nodes.len(),
            "production nodes have unique IDs"
        );
    } else {
        assert!(
            f.visual
                .debug_bounds(Box::leak(format!("settings-nav:{key}").into_boxed_str()))
                .is_none(),
            "owned section never creates a platform page"
        );
        click(&mut f, &format!("settings-nav:app:{key}"));
    }
    bounds(&mut f, &format!("settings-card:app:{key}.{key}"));
    assert!(
        f.visual
            .debug_bounds(Box::leak(
                format!("settings-card:{key}.{subgroup}").into_boxed_str()
            ))
            .is_none(),
        "owned section never also renders in a platform card"
    );
}

#[gpui::test]
fn app_accessibility_only_appears_on_its_app_page(cx: &mut TestAppContext) {
    assert_owned(cx, "accessibility", false);
}
#[gpui::test]
fn app_network_only_appears_on_its_app_page(cx: &mut TestAppContext) {
    assert_owned(cx, "network", false);
}
#[gpui::test]
fn app_extensions_only_appears_on_its_app_page(cx: &mut TestAppContext) {
    assert_owned(cx, "extensions", false);
}
#[gpui::test]
fn app_accessibility_search_has_one_control(cx: &mut TestAppContext) {
    assert_owned(cx, "accessibility", true);
}
#[gpui::test]
fn app_network_search_has_one_control(cx: &mut TestAppContext) {
    assert_owned(cx, "network", true);
}
#[gpui::test]
fn app_extensions_search_has_one_control(cx: &mut TestAppContext) {
    assert_owned(cx, "extensions", true);
}

fn repair_from_search(cx: &mut TestAppContext, app: bool) {
    let (bytes, query, section, entry) = if app {
        (
            r#"{"sample":42}"#,
            "sample.greeting",
            "sample",
            "settings-nav:app:sample",
        )
    } else {
        (
            r#"{"network":42}"#,
            "network.proxy",
            "network",
            "settings-nav:network",
        )
    };
    let mut f = fixture(cx, bytes);
    f.open();
    click(&mut f, "settings-nav:general");
    f.search(query);
    f.focus(&format!("repair-section:{section}"));
    f.visual.simulate_keystrokes("enter");
    f.draw();
    f.focus("repair-confirm");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert!(f.json().get(section).is_none());
    contracts::assert_native_focus(&mut f, entry);
}
#[gpui::test]
fn search_network_section_repair_focuses_network_entry(cx: &mut TestAppContext) {
    repair_from_search(cx, false);
}
#[gpui::test]
fn search_app_section_repair_focuses_its_app_entry(cx: &mut TestAppContext) {
    repair_from_search(cx, true);
}

#[gpui::test]
fn reset_equal_default_override_discards_refused_scalar_draft(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r#"{"sample":{"greeting":"hello"}}"#);
    f.open();
    f.click("settings-nav:app:sample");
    f.edit("field:sample.greeting", "REFUSED_EQUAL_DEFAULT");
    let tree = f.tree();
    assert_eq!(
        node_at(&mut f, &tree, "field:sample.greeting", Role::TextInput).invalid(),
        Some(gpui::accesskit::Invalid::True)
    );
    f.click("reset:sample.greeting");
    assert!(f.json().get("sample").is_none());
    let tree = f.tree();
    let control = node_at(&mut f, &tree, "field:sample.greeting", Role::TextInput);
    assert_eq!(
        control.value(),
        Some("hello"),
        "reset replaces a refused draft even when the effective value is unchanged"
    );
    assert_eq!(control.invalid(), None);
    assert_eq!(control.description(), Some(contracts::GREETING_HELP));
}

#[gpui::test]
fn different_reloaded_list_drops_error_and_half_typed_entry(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{}", yard_settings::watch);
    f.open();
    f.click("settings-nav:app:sample");
    f.edit_with_keyboard("item:sample.folders:0", " ");
    let tree = f.tree();
    assert_eq!(
        node_at(&mut f, &tree, "item:sample.folders:0", Role::TextInput).invalid(),
        Some(gpui::accesskit::Invalid::True)
    );
    f.focus("add:sample.folders");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    f.focus("draft:sample.folders");
    f.visual.simulate_input("half-typed pending entry");
    f.draw();
    f.click("settings-nav:general");
    let saved = serde_json::json!({"sample":{"folders":["externally replaced valid folder"]}});
    std::fs::write(&f.path, saved.to_string()).unwrap();
    f.visual
        .executor()
        .advance_clock(std::time::Duration::from_secs(2));
    f.visual.run_until_parked();
    f.draw();
    assert_eq!(
        f.visual
            .read(|cx| yard_settings::get::<contracts::Sample>(cx).folders.clone()),
        ["externally replaced valid folder"]
    );
    f.click("settings-nav:app:sample");
    let tree = f.tree();
    let control = node_at(&mut f, &tree, "item:sample.folders:0", Role::TextInput);
    assert_eq!(control.value(), Some("externally replaced valid folder"));
    assert_eq!(
        control.invalid(),
        None,
        "valid reload clears the old structured error"
    );
    assert_eq!(control.description(), Some(contracts::HELP));
    assert!(
        f.visual.debug_bounds("draft:sample.folders").is_none(),
        "reload closes the old add-entry draft"
    );
}
