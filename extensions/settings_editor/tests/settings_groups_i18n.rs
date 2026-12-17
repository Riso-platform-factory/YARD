use serde_json::Value;

#[test]
fn grouped_settings_strings_exist_and_are_translated_in_both_catalogs() {
    let en: Value = serde_json::from_str(include_str!("../locales/en.json")).unwrap();
    let vi: Value = serde_json::from_str(include_str!("../locales/vi.json")).unwrap();
    for key in [
        "group.preferences",
        "group.system",
        "advanced",
        "breadcrumb",
        "page.general.title",
        "page.appearance.title",
        "page.accessibility.title",
        "page.network.title",
        "page.extensions.title",
        "page.general.description",
        "page.appearance.description",
        "page.accessibility.description",
        "page.network.description",
        "page.extensions.description",
        "subgroup.general.language",
        "subgroup.general.updates",
        "subgroup.appearance.theme",
        "subgroup.appearance.font",
        "subgroup.appearance.advanced",
        "subgroup.accessibility.accessibility",
        "subgroup.network.proxy",
        "subgroup.extensions.extensions",
    ] {
        let english = en[key]
            .as_str()
            .unwrap_or_else(|| panic!("S44 missing en settings_editor.{key}"));
        let vietnamese = vi[key]
            .as_str()
            .unwrap_or_else(|| panic!("S44 missing vi settings_editor.{key}"));
        assert!(!english.trim().is_empty() && !vietnamese.trim().is_empty());
        assert_ne!(english, vietnamese, "untranslated settings_editor.{key}");
    }
}
