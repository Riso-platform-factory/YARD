#[path = "support/groups.rs"]
mod support;
use gpui::{Role, TestAppContext};
use support::*;

#[gpui::test]
fn advanced_collapses_expands_and_exposes_button_expanded_state(cx: &mut TestAppContext) {
    let mut f = fixture(cx, "{}");
    f.open();
    click(&mut f, "settings-nav:appearance");
    for expanded in [false, true, false] {
        let tree = f.tree();
        let button = node_at(
            &mut f,
            &tree,
            "settings-advanced:appearance.advanced",
            Role::Button,
        );
        assert_eq!(button.label(), Some("Advanced"));
        assert_eq!(button.is_expanded(), Some(expanded));
        assert_eq!(
            f.visual
                .debug_bounds("field:theme.color_customizations")
                .is_some(),
            expanded
        );
        if expanded {
            bounds(&mut f, "settings-row:theme.color_customizations");
        }
        click(&mut f, "settings-advanced:appearance.advanced");
    }
}

#[gpui::test]
fn advanced_opens_automatically_for_a_saved_override_even_equal_to_default(
    cx: &mut TestAppContext,
) {
    let mut f = fixture(cx, r#"{"theme":{"color_customizations":{}}}"#);
    f.open();
    click(&mut f, "settings-nav:appearance");
    bounds(&mut f, "field:theme.color_customizations");
    let row = bounds(&mut f, "settings-row:theme.color_customizations");
    contains(row, bounds(&mut f, "reset:theme.color_customizations"));
}

#[derive(
    Clone, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize, schemars::JsonSchema,
)]
#[serde(default)]
#[schemars(extend("x-yard-page" = "appearance", "x-yard-groups" = [
    {"key": "advanced", "fields": ["color_customizations"], "collapsed": true}
]))]
struct TypedAdvancedTheme {
    color_customizations: std::collections::BTreeMap<String, String>,
}

impl yard_settings::Settings for TypedAdvancedTheme {
    const KEY: &'static str = "theme";
}

#[gpui::test]
fn advanced_opens_for_invalid_saved_field(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, r#"{"theme":{"color_customizations":42}}"#, |cx| {
        cx.set_app_identity("test.settings.groups", "S44 Product");
        yard_shell::set_window_title(cx, "S44 Product");
        yard_settings::register_described::<TypedAdvancedTheme>(cx);
    });
    f.open();
    click(&mut f, "settings-nav:appearance");
    bounds(&mut f, "repair-field:theme.color_customizations");
    let tree = f.tree();
    assert_eq!(
        node_at(
            &mut f,
            &tree,
            "settings-advanced:appearance.advanced",
            Role::Button
        )
        .is_expanded(),
        Some(true)
    );
}

#[gpui::test]
fn search_opens_advanced_and_clearing_returns_to_selected_page(cx: &mut TestAppContext) {
    let mut f = fixture(cx, "{}");
    let before = f.bytes();
    f.open();
    click(&mut f, "settings-nav:network");
    f.search("color_customizations");
    bounds(&mut f, "field:theme.color_customizations");
    text_at(
        &mut f,
        "settings-subgroup:appearance.advanced",
        "Appearance › Advanced",
    );
    assert!(f.visual.debug_bounds("field:network.proxy").is_none());
    f.search("");
    text_at(&mut f, "settings-breadcrumb", "Settings › Network");
    bounds(&mut f, "field:network.proxy");
    assert!(f.visual.debug_bounds("field:theme.mode").is_none());
    assert_eq!(f.bytes(), before);
}

#[gpui::test]
fn search_collects_matches_from_multiple_pages_and_keeps_unmatched_navigation(
    cx: &mut TestAppContext,
) {
    let mut f = fixture(cx, "{}");
    f.open();
    // Give one field on each of two pages the same help; search must include both.
    f.visual.update(|_, cx| {
        let mut catalog: serde_json::Value =
            serde_json::from_str(include_str!("../locales/en.json")).unwrap();
        catalog["help.language.locale"] = serde_json::json!("crosspage needle");
        catalog["help.network.proxy"] = serde_json::json!("crosspage needle");
        yard_i18n::register(cx, "settings_editor", "en", &catalog.to_string()).unwrap();
    });
    f.search("crosspage needle");
    bounds(&mut f, "field:language.locale");
    bounds(&mut f, "field:network.proxy");
    text_at(
        &mut f,
        "settings-subgroup:general.language",
        "General › Language",
    );
    text_at(&mut f, "settings-subgroup:network.proxy", "Network › Proxy");
    for &(page, _, _) in PAGES {
        bounds(&mut f, &format!("settings-nav:{page}"));
    }
    f.search("no-settings-match-7264");
    text_at(&mut f, "settings-no-matches", "No settings match");
    for &(page, _, _) in PAGES {
        bounds(&mut f, &format!("settings-nav:{page}"));
    }
}
