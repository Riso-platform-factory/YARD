#[path = "support/groups.rs"]
mod support;
use gpui::{Role, TestAppContext, px, size};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use support::*;

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[schemars(title = "Application general")]
struct AppGeneral {
    enabled: bool,
}
impl yard_settings::Settings for AppGeneral {
    const KEY: &'static str = "general";
}
#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[schemars(title = "Application accessibility")]
struct AppAccessibility {
    high_contrast: bool,
    reduce_motion: bool,
    text_scale: bool,
    application_only: bool,
}
impl yard_settings::Settings for AppAccessibility {
    const KEY: &'static str = "accessibility";
}

fn register_app<T: yard_settings::Settings + Serialize + JsonSchema>(cx: &mut gpui::App) {
    yard_shell::Extension::new(cx, T::KEY)
        .unwrap()
        .register_editable_settings::<T>(cx);
}

#[gpui::test]
fn app_general_and_platform_general_select_independently(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{}", register_app::<AppGeneral>);
    f.open();
    for (selected, absent, card, absent_card) in [
        (
            "settings-nav:general",
            "settings-nav:app:general",
            "settings-card:general.language",
            "settings-card:app:general.general",
        ),
        (
            "settings-nav:app:general",
            "settings-nav:general",
            "settings-card:app:general.general",
            "settings-card:general.language",
        ),
    ] {
        bounds(&mut f, selected);
        bounds(&mut f, absent);
        click(&mut f, selected);
        bounds(&mut f, card);
        assert!(
            f.visual.debug_bounds(absent_card).is_none(),
            "one page drawn"
        );
        let tree = f.tree();
        assert_eq!(
            node_at(&mut f, &tree, selected, Role::ListBoxOption).is_selected(),
            Some(true)
        );
        assert_eq!(
            node_at(&mut f, &tree, absent, Role::ListBoxOption).is_selected(),
            Some(false)
        );
        assert_eq!(
            tree.nodes
                .iter()
                .filter(|(_, n)| n.role() == Role::ListBoxOption && n.is_selected() == Some(true))
                .count(),
            1
        );
    }
}

#[gpui::test]
fn app_accessibility_has_its_own_navigation_and_subgroup(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{}", register_app::<AppAccessibility>);
    f.open();
    assert!(
        f.visual
            .debug_bounds("settings-nav:accessibility")
            .is_none(),
        "app-owned Accessibility must not create a platform page"
    );
    click(&mut f, "settings-nav:app:accessibility");
    bounds(&mut f, "settings-subgroup:app:accessibility.accessibility");
    bounds(&mut f, "settings-card:app:accessibility.accessibility");
    assert!(
        f.visual
            .debug_bounds("settings-card:accessibility.accessibility")
            .is_none()
    );
}

#[gpui::test]
fn keyboard_section_repair_moves_focus_to_a_remaining_control(cx: &mut TestAppContext) {
    let mut f = fixture(cx, r#"{"network":42}"#);
    f.open();
    click(&mut f, "settings-nav:network");
    f.focus("repair-section:network");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    f.focus("repair-confirm");
    let removed = f
        .visual
        .update(|w, cx| settings_editor::debug_control_focus(w, cx, "repair-confirm").unwrap());
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert!(f.json().get("network").is_none());
    assert!(f.visual.debug_bounds("repair-confirm").is_none());
    assert!(
        !f.visual.update(|w, _| removed.is_focused(w)),
        "focus left the removed confirmation"
    );
    contracts::assert_native_focus(&mut f, "settings-nav:network");
}

// Reach app pages through search so state regressions can be exercised before
// the independent app identity fix has been implemented.
fn sample_page(f: &mut Fixture) {
    f.search("sample.greeting");
    let at = f
        .visual
        .debug_bounds("settings-nav:app:sample")
        .or_else(|| f.visual.debug_bounds("settings-nav:sample"))
        .expect("sample navigation")
        .center();
    f.visual.simulate_click(at, Default::default());
    f.search("");
    f.draw();
}

#[gpui::test]
fn refused_scalar_keeps_draft_help_error_and_invalid_state_across_pages(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, "{}");
    f.open();
    sample_page(&mut f);
    f.edit("field:sample.greeting", "REFUSED_DRAFT_S44");
    let before = f.bytes();
    click(&mut f, "settings-nav:general");
    sample_page(&mut f);
    let tree = f.tree();
    let input = node_at(&mut f, &tree, "field:sample.greeting", Role::TextInput);
    assert_eq!(input.value(), Some("REFUSED_DRAFT_S44"));
    assert_eq!(input.invalid(), Some(gpui::accesskit::Invalid::True));
    let description = input.description().unwrap();
    assert!(description.starts_with(contracts::GREETING_HELP));
    assert!(description.contains(contracts::GREETING_ERROR));
    assert_eq!(f.bytes(), before);
    f.edit("field:sample.greeting", "accepted");
    let tree = f.tree();
    assert_eq!(
        node_at(&mut f, &tree, "field:sample.greeting", Role::TextInput).invalid(),
        None
    );
    f.edit("field:sample.greeting", "REFUSED_SECOND_DRAFT");
    click(&mut f, "settings-nav:general");
    sample_page(&mut f);
    let tree = f.tree();
    assert_eq!(
        node_at(&mut f, &tree, "field:sample.greeting", Role::TextInput).invalid(),
        Some(gpui::accesskit::Invalid::True)
    );
    f.click("reset:sample.greeting");
    let tree = f.tree();
    let input = node_at(&mut f, &tree, "field:sample.greeting", Role::TextInput);
    assert_eq!(input.value(), Some("hello"));
    assert_eq!(input.invalid(), None);
    assert!(f.json().get("sample").is_none());
}

fn tab_until_visible(f: &mut Fixture, target: &str) {
    let focus = f.visual.update(|w, cx| {
        settings_editor::debug_control_focus(w, cx, target).expect("target focus handle")
    });
    for _ in 0..160 {
        f.visual.simulate_keystrokes("tab");
        f.draw();
        if f.visual.update(|w, _| focus.is_focused(w)) {
            let b = bounds(f, target);
            let viewport = f.visual.update(|w, _| w.viewport_size());
            assert!(
                b.top() >= px(32.) && b.bottom() <= viewport.height,
                "focused {target} outside viewport: {b:?}, viewport={viewport:?}"
            );
            f.draw();
            assert_eq!(bounds(f, target), b, "redraw keeps focused row in view");
            return;
        }
    }
    panic!("Tab never reached {target}");
}

#[gpui::test]
fn tab_into_later_search_section_reveals_its_first_field(cx: &mut TestAppContext) {
    let bytes = serde_json::json!({"sample":{"folders":(0..18).map(|i| format!("folder{i}")).collect::<Vec<_>>()}}).to_string();
    let mut f = Fixture::with(cx, &bytes, register_app::<AppGeneral>);
    cx.simulate_window_resize(f.window.into(), size(px(1100.), px(340.)));
    f.open();
    // Both sections match through their common field help; all Sample fields precede General.
    f.visual.update(|_, cx| {
        yard_i18n::register(
            cx,
            "sample",
            "en",
            r#"{"settings.folders.help":"scrollneedle","settings.greeting.help":"scrollneedle"}"#,
        )
        .unwrap();
        yard_i18n::register(
            cx,
            "general",
            "en",
            r#"{"settings.enabled.help":"scrollneedle"}"#,
        )
        .unwrap();
    });
    f.search("scrollneedle");
    assert!(bounds(&mut f, "field:general.enabled").top() > px(340.));
    f.focus("settings-search");
    tab_until_visible(&mut f, "field:general.enabled");
}

#[gpui::test]
fn tab_into_long_page_fields_keeps_them_in_view(cx: &mut TestAppContext) {
    let bytes = serde_json::json!({"sample":{"folders":(0..18).map(|i| format!("folder{i}")).collect::<Vec<_>>()}}).to_string();
    let mut f = Fixture::new(cx, &bytes);
    cx.simulate_window_resize(f.window.into(), size(px(1100.), px(340.)));
    f.open();
    sample_page(&mut f);
    f.focus("settings-search");
    tab_until_visible(&mut f, "item:sample.folders:17");
    tab_until_visible(&mut f, "item:sample.folders:0");
}

fn assert_nested_invalid_color(cx: &mut TestAppContext, invalid: serde_json::Value) {
    let mut f = fixture(
        cx,
        &serde_json::json!({"theme":{"color_customizations":invalid}}).to_string(),
    );
    f.open();
    click(&mut f, "settings-nav:appearance");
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
    bounds(&mut f, "repair-field:theme.color_customizations");
}

#[gpui::test]
fn invalid_nested_color_opens_advanced_and_offers_repair(cx: &mut TestAppContext) {
    assert_nested_invalid_color(cx, serde_json::json!({"background":42}));
}

#[gpui::test]
fn invalid_theme_scope_opens_advanced_and_offers_repair(cx: &mut TestAppContext) {
    assert_nested_invalid_color(cx, serde_json::json!({"[One Dark]":42}));
}
