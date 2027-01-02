#[path = "support/groups.rs"]
mod support;

use gpui::{Role, TestAppContext, px, size};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use support::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Decorations {
    #[default]
    Client,
    Server,
}

/// Window
#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
#[schemars(extend("x-yard-page" = "appearance", "x-yard-groups" = [
    {"key": "window", "fields": ["decorations"]}
]))]
struct WindowSection {
    /// Choose whether the app or the desktop draws the window frame. Some desktops do not offer system frames.
    decorations: Decorations,
}

impl yard_settings::Settings for WindowSection {
    const KEY: &'static str = "window";
}

fn open_appearance(cx: &mut TestAppContext) -> Fixture {
    let mut f = Fixture::with(cx, "{}", |cx| {
        cx.set_app_identity("test.settings.decorations", "Decorations Product");
        yard_shell::set_window_title(cx, "Decorations Product");
        yard_settings::register_described::<WindowSection>(cx);
    });
    cx.simulate_window_resize(f.window.into(), size(px(1200.), px(1200.)));
    f.open();
    click(&mut f, "settings-nav:appearance");
    f
}

#[test]
fn window_decorations_catalog_keys_exist_and_differ_in_en_and_vi() {
    let en: Value = serde_json::from_str(include_str!("../locales/en.json")).unwrap();
    let vi: Value = serde_json::from_str(include_str!("../locales/vi.json")).unwrap();

    for (key, expected_en, expected_vi) in [
        ("subgroup.appearance.window", Some("Window"), Some("Cửa sổ")),
        (
            "field.window.decorations",
            Some("Window frame"),
            Some("Khung cửa sổ"),
        ),
        ("help.window.decorations", None, None),
        (
            "option.window.decorations.client",
            Some("Drawn by the app"),
            Some("Ứng dụng vẽ"),
        ),
        (
            "option.window.decorations.server",
            Some("Drawn by the system"),
            Some("Hệ thống vẽ"),
        ),
    ] {
        let english = en[key]
            .as_str()
            .unwrap_or_else(|| panic!("missing en settings_editor.{key}"));
        let vietnamese = vi[key]
            .as_str()
            .unwrap_or_else(|| panic!("missing vi settings_editor.{key}"));
        assert!(!english.trim().is_empty(), "empty en settings_editor.{key}");
        assert!(
            !vietnamese.trim().is_empty(),
            "empty vi settings_editor.{key}"
        );
        assert_ne!(english, vietnamese, "untranslated settings_editor.{key}");
        if let Some(expected) = expected_en {
            assert_eq!(english, expected, "en settings_editor.{key}");
        }
        if let Some(expected) = expected_vi {
            assert_eq!(vietnamese, expected, "vi settings_editor.{key}");
        }
    }
}

#[gpui::test]
fn window_subgroup_shows_translated_title_help_and_choices_on_appearance(cx: &mut TestAppContext) {
    let mut f = open_appearance(cx);

    for (locale, group_title, field_title, client_label, server_label) in [
        (
            "en",
            "Window",
            "Window frame",
            "Drawn by the app",
            "Drawn by the system",
        ),
        ("vi", "Cửa sổ", "Khung cửa sổ", "Ứng dụng vẽ", "Hệ thống vẽ"),
    ] {
        f.visual
            .update(|_, cx| yard_i18n::set_system_locale_for_tests(cx, Some(locale)));
        f.draw();

        let subgroup = bounds(&mut f, "settings-subgroup:appearance.window");
        let card = bounds(&mut f, "settings-card:appearance.window");
        contains(subgroup, card);
        let row = bounds(&mut f, "settings-row:window.decorations");
        contains(card, row);
        let field = bounds(&mut f, "field:window.decorations");
        contains(row, field);

        let help = f
            .visual
            .read(|cx| yard_i18n::try_t(cx, "settings_editor.help.window.decorations"));
        let help = help.unwrap_or_else(|| {
            panic!("missing localized settings_editor.help.window.decorations for {locale}")
        });
        assert!(!help.trim().is_empty());

        let tree = f.tree();
        assert_eq!(
            node_at(
                &mut f,
                &tree,
                "settings-subgroup:appearance.window",
                Role::Group
            )
            .label(),
            Some(group_title)
        );
        assert!(
            tree.nodes
                .iter()
                .any(|(_, n)| n.role() == Role::Heading && n.label() == Some(group_title)),
            "missing heading {group_title:?} for {locale}"
        );
        let combo = node_at(&mut f, &tree, "field:window.decorations", Role::ComboBox);
        assert_eq!(combo.label(), Some(field_title));
        assert_eq!(combo.value(), Some(client_label));
        assert_eq!(combo.description(), Some(help.as_ref()));

        f.click("field:window.decorations");
        bounds(&mut f, &format!("MENU_ITEM-{client_label}"));
        bounds(&mut f, &format!("MENU_ITEM-{server_label}"));
        f.visual.simulate_keystrokes("escape");
        f.draw();
    }
}

#[gpui::test]
fn choosing_a_window_frame_option_writes_it_to_settings_json(cx: &mut TestAppContext) {
    let mut f = open_appearance(cx);
    f.click("field:window.decorations");
    f.click("MENU_ITEM-Drawn by the system");
    assert_eq!(f.json()["window"]["decorations"], json!("server"));

    f.click("field:window.decorations");
    f.click("MENU_ITEM-Drawn by the app");
    assert_eq!(f.json()["window"]["decorations"], json!("client"));
}
