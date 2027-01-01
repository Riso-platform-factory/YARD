#[path = "support/contracts.rs"]
mod support;
use gpui::TestAppContext;
use serde_json::json;
use support::Fixture;

#[gpui::test]
fn override_equal_to_default_is_modified_and_reset_removes_the_key(cx: &mut TestAppContext) {
    let mut f = Fixture::new(
        cx,
        r#"{"sample":{"greeting":"hello"},"other":{"enabled":false}}"#,
    );
    f.open();
    f.click("settings-nav:app:sample");
    support::named(&f.tree(), "Modified");
    assert!(f.visual.debug_bounds("reset:sample.greeting").is_some());
    f.click("reset:sample.greeting");
    assert!(f.json()["sample"].get("greeting").is_none());
    assert_eq!(f.json()["other"]["enabled"], json!(false));
    assert!(f.visual.debug_bounds("reset:sample.greeting").is_none());
}

#[gpui::test]
fn optional_boolean_has_three_distinct_saved_values(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, "{}");
    f.open();
    f.click("settings-nav:app:sample");
    for (choice, expected) in [
        ("MENU_ITEM-On", json!(true)),
        ("MENU_ITEM-Off", json!(false)),
        ("MENU_ITEM-Follow system", json!(null)),
    ] {
        f.click("field:sample.enabled");
        f.click(choice);
        assert_eq!(f.json()["sample"]["enabled"], expected);
        assert!(
            f.json()["sample"].get("enabled").is_some(),
            "Follow system saves an explicit null"
        );
        assert!(f.visual.debug_bounds("reset:sample.enabled").is_some());
    }
}

#[gpui::test]
fn locked_setting_keeps_name_value_and_managed_description(cx: &mut TestAppContext) {
    use std::collections::BTreeMap;
    struct Policy;
    impl yard_settings::PolicySource for Policy {
        fn name(&self) -> &'static str {
            "test"
        }
        fn read(&self) -> yard_settings::PolicyRead {
            yard_settings::PolicyRead::Loaded(BTreeMap::from([("ThemeMode".into(), json!("dark"))]))
        }
    }
    #[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
    #[serde(default)]
    #[schemars(extend("x-yard-page" = "appearance"))]
    struct Theme {
        mode: String,
    }
    impl yard_settings::Settings for Theme {
        const KEY: &'static str = "theme";
    }
    let mut f = Fixture::with_policies(cx, "{}", &Policy, |cx| {
        yard_settings::register_described::<Theme>(cx);
    });
    f.open();
    f.click("settings-nav:appearance");
    let tree = f.tree();
    let row = support::named(&tree, "Mode");
    assert_eq!(row.description(), Some("Managed by your organization"));
    assert!(tree.nodes.iter().any(|(_, n)| n.value() == Some("Dark")));
    assert!(f.visual.debug_bounds("managed:theme.mode").is_some());
    assert!(f.visual.debug_bounds("field:theme.mode").is_none());
    assert!(f.visual.debug_bounds("reset:theme.mode").is_none());
}
