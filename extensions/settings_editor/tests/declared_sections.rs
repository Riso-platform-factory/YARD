#[path = "support/groups.rs"]
mod support;

use gpui::{Role, TestAppContext, accesskit::TreeUpdate};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use support::*;
use yard_settings::Settings;
use yard_shell::Extension;

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
#[schemars(title = "Book reader", extend("x-yard-groups" = [
    {"key": "visuals", "fields": ["night", "translation", "day", "enabled"]},
    {"key": "details", "fields": ["private_note"], "collapsed": true}
]))]
struct Reader {
    #[schemars(extend("x-yard-control" = "unknown", "x-yard-title" = "reader.missing"))]
    accent_code: String,
    #[schemars(extend("x-yard-control" = "theme-light"))]
    day: String,
    #[schemars(extend("x-yard-control" = "language"))]
    enabled: bool,
    #[schemars(extend("x-yard-control" = "theme-dark"))]
    night: String,
    #[schemars(extend("x-yard-title" = "reader.annotation"))]
    private_note: String,
    #[schemars(extend("x-yard-control" = "language"))]
    translation: Option<String>,
}
impl Settings for Reader {
    const KEY: &'static str = "reader";
}

const VISUALS: &str = "settings-subgroup:app:reader.visuals";
const DETAILS: &str = "settings-subgroup:app:reader.details";
const ADVANCED: &str = "settings-advanced:app:reader.details";
const NOTE: &str = "field:reader.private_note";

fn reader(cx: &mut TestAppContext, bytes: &str) -> Fixture {
    let mut f = Fixture::with(cx, bytes, |cx| {
        let ext = Extension::new(cx, Reader::KEY).unwrap();
        ext.register_editable_settings::<Reader>(cx);
        for (locale, visuals, details, annotation) in [
            ("en", "Reading view", "Book details", "Annotation"),
            ("vi", "Chế độ đọc", "Thông tin sách", "Ghi chú"),
        ] {
            ext.register_strings(
                cx,
                locale,
                &json!({
                    "settings.group.visuals.title": visuals,
                    "settings.group.details.title": details,
                    "annotation": annotation,
                })
                .to_string(),
            )
            .unwrap();
        }
        yard_ui::register_theme_setting(cx);
        yard_ui::describe_theme_settings(cx);
    });
    f.open();
    f.click("settings-nav:app:reader");
    f
}

fn drawn(f: &mut Fixture) -> TreeUpdate {
    f.tree()
}

fn expanded(f: &mut Fixture, expected: bool) {
    let tree = drawn(f);
    assert_eq!(
        node_at(f, &tree, ADVANCED, Role::Button).is_expanded(),
        Some(expected)
    );
    assert_eq!(f.visual.debug_bounds(NOTE).is_some(), expected);
}

fn rows(f: &mut Fixture, card: &str, fields: &[&str]) -> Rect {
    let card = bounds(f, card);
    let mut bottom = card.top();
    for field in fields {
        let row = bounds(f, &format!("settings-row:{field}"));
        contains(card, row);
        assert!(row.top() >= bottom, "out of order at {field}");
        bottom = row.bottom();
    }
    card
}

#[gpui::test]
fn groups_and_rows_follow_the_declaration_with_unlisted_fields_last_in_the_first_card(
    cx: &mut TestAppContext,
) {
    let mut f = reader(cx, "{}");
    let first = rows(
        &mut f,
        "settings-card:app:reader.visuals",
        &[
            "reader.night",
            "reader.translation",
            "reader.day",
            "reader.enabled",
            "reader.accent_code",
        ],
    );
    contains(bounds(&mut f, VISUALS), first);
    assert!(bounds(&mut f, DETAILS).top() >= first.bottom());
    expanded(&mut f, false);
    f.click(ADVANCED);
    expanded(&mut f, true);
    let second = rows(
        &mut f,
        "settings-card:app:reader.details",
        &["reader.private_note"],
    );
    contains(bounds(&mut f, DETAILS), second);
    f.focus(ADVANCED);
    f.visual.simulate_keystrokes("tab");
    f.draw();
    contracts::assert_native_focus(&mut f, NOTE);
    f.click(ADVANCED);
    expanded(&mut f, false);
}

#[gpui::test]
fn application_group_headings_and_field_title_follow_a_live_language_switch(
    cx: &mut TestAppContext,
) {
    let mut f = reader(cx, r#"{"reader":{"private_note":"saved"}}"#);
    for (locale, visuals, details, note) in [
        ("en", "Reading view", "Book details", "Annotation"),
        ("vi", "Chế độ đọc", "Thông tin sách", "Ghi chú"),
    ] {
        f.visual
            .update(|_, cx| yard_i18n::set_system_locale_for_tests(cx, Some(locale)));
        f.draw();
        let tree = drawn(&mut f);
        for (selector, title) in [(VISUALS, visuals), (DETAILS, details)] {
            assert_eq!(
                node_at(&mut f, &tree, selector, Role::Group).label(),
                Some(title)
            );
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, n)| n.role() == Role::Heading && n.label() == Some(title))
            );
        }
        assert_eq!(
            node_at(&mut f, &tree, NOTE, Role::TextInput).label(),
            Some(note)
        );
    }
}

#[gpui::test]
fn search_finds_a_collapsed_field_by_its_declared_title_and_allows_keyboard_editing(
    cx: &mut TestAppContext,
) {
    let mut f = reader(cx, "{}");
    f.click("settings-nav:general");
    f.search("Annotation");
    expanded(&mut f, true);
    let tree = drawn(&mut f);
    assert_eq!(
        node_at(&mut f, &tree, DETAILS, Role::Group).label(),
        Some("Book reader › Book details")
    );
    assert!(f.visual.debug_bounds(VISUALS).is_none());
    f.edit_with_keyboard(NOTE, "margin");
    contracts::assert_native_focus(&mut f, NOTE);
    assert_eq!(f.json()["reader"]["private_note"], "margin");
    f.search("");
    bounds(&mut f, "field:language.locale");
}

#[gpui::test]
fn saved_value_opens_the_collapsed_application_group(cx: &mut TestAppContext) {
    let mut f = reader(cx, r#"{"reader":{"private_note":"bookmark"}}"#);
    expanded(&mut f, true);
    let tree = drawn(&mut f);
    assert_eq!(
        node_at(&mut f, &tree, NOTE, Role::TextInput).value(),
        Some("bookmark")
    );
    bounds(&mut f, "reset:reader.private_note");
}

#[gpui::test]
fn invalid_value_opens_the_collapsed_application_group_for_repair(cx: &mut TestAppContext) {
    let mut f = reader(cx, r#"{"reader":{"private_note":42}}"#);
    expanded(&mut f, true);
    bounds(&mut f, "repair-field:reader.private_note");
}

#[gpui::test]
fn theme_pickers_read_and_write_only_their_declaring_fields(cx: &mut TestAppContext) {
    let mut f = reader(
        cx,
        r#"{"theme":{"dark":"Midnight","light":"Noon"},"reader":{"night":"Dusk","day":"Dawn"}}"#,
    );
    let mut expected = f.json();
    for (field, selector, current, choice, excluded, name) in [
        (
            "night",
            "field:reader.night",
            "Dusk (missing)",
            "MENU_ITEM-One Dark",
            "MENU_ITEM-One Light",
            "One Dark",
        ),
        (
            "day",
            "field:reader.day",
            "Dawn (missing)",
            "MENU_ITEM-One Light",
            "MENU_ITEM-One Dark",
            "One Light",
        ),
    ] {
        let tree = drawn(&mut f);
        assert_eq!(
            node_at(&mut f, &tree, selector, Role::ComboBox).value(),
            Some(current)
        );
        f.click(selector);
        assert!(f.visual.debug_bounds(excluded).is_none());
        f.click(choice);
        expected["reader"][field] = json!(name);
        assert_eq!(f.json(), expected);
    }
}

#[gpui::test]
fn language_picker_can_choose_the_interface_language_for_a_different_field(
    cx: &mut TestAppContext,
) {
    let mut f = reader(
        cx,
        r#"{"language":{"locale":"en"},"reader":{"translation":"vi"}}"#,
    );
    let tree = drawn(&mut f);
    let selector = "field:reader.translation";
    assert_eq!(
        node_at(&mut f, &tree, selector, Role::ComboBox).value(),
        Some("Tiếng Việt")
    );
    f.click(selector);
    f.click("MENU_ITEM-English");
    assert_eq!(
        f.json(),
        json!({"language":{"locale":"en"},"reader":{"translation":"en"}})
    );
    f.click(selector);
    f.click("MENU_ITEM-Tiếng Việt");
    assert_eq!(
        f.json(),
        json!({"language":{"locale":"en"},"reader":{"translation":"vi"}})
    );
    assert_eq!(f.visual.read(yard_i18n::locale).as_str(), "en");
}

#[gpui::test]
fn unknown_and_incompatible_controls_keep_the_field_type(cx: &mut TestAppContext) {
    let mut f = reader(cx, "{}");
    let tree = drawn(&mut f);
    assert_eq!(
        node_at(&mut f, &tree, "field:reader.enabled", Role::Switch).toggled(),
        Some(gpui::accesskit::Toggled::False)
    );
    node_at(&mut f, &tree, "field:reader.accent_code", Role::TextInput);
    f.click("field:reader.enabled");
    let after = drawn(&mut f);
    assert_eq!(
        node_at(&mut f, &after, "field:reader.enabled", Role::Switch).toggled(),
        Some(gpui::accesskit::Toggled::True)
    );
    f.edit("field:reader.accent_code", "blue");
    assert_eq!(
        f.json()["reader"],
        json!({"enabled":true,"accent_code":"blue"})
    );
}

#[gpui::test]
fn missing_declared_title_displays_the_field_name_verbatim(cx: &mut TestAppContext) {
    let mut f = reader(cx, "{}");
    let tree = drawn(&mut f);
    assert_eq!(
        node_at(&mut f, &tree, "field:reader.accent_code", Role::TextInput).label(),
        Some("accent_code")
    );
}

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[schemars(title = "Reading tools")]
struct Tools {
    authors: bool,
    covers: bool,
    indexes: bool,
}
impl Settings for Tools {
    const KEY: &'static str = "tools";
}

fn tools(cx: &mut TestAppContext, groups: Value) -> Fixture {
    let mut f = Fixture::with(cx, "{}", |cx| {
        Extension::new(cx, Tools::KEY)
            .unwrap()
            .register_editable_settings::<Tools>(cx);
        assert!(yard_settings::update_described_schema::<Tools>(
            cx,
            |schema| {
                schema.insert("x-yard-groups".into(), groups);
                true
            }
        ));
    });
    f.open();
    f.click("settings-nav:app:tools");
    f
}

#[gpui::test]
fn malformed_entries_unknown_fields_and_empty_groups_are_skipped(cx: &mut TestAppContext) {
    let mut f = tools(
        cx,
        json!([
            false,
            {"fields":["authors"]},
            {"key":3,"fields":["authors"]},
            {"key":"missing"},
            {"key":"broken","fields":"authors"},
            {"key":"unknown","fields":["gone"]},
            {"key":"empty","fields":[]},
            {"key":"book_data","fields":["gone","covers","authors"]},
            {"key":"lookup","fields":["indexes"]},
        ]),
    );
    for selector in [
        "settings-subgroup:app:tools.missing",
        "settings-subgroup:app:tools.broken",
        "settings-subgroup:app:tools.unknown",
        "settings-subgroup:app:tools.empty",
        "field:tools.gone",
    ] {
        assert!(
            f.visual.debug_bounds(selector).is_none(),
            "unexpected {selector}"
        );
    }
    rows(
        &mut f,
        "settings-card:app:tools.book_data",
        &["tools.covers", "tools.authors"],
    );
    rows(&mut f, "settings-card:app:tools.lookup", &["tools.indexes"]);
    let tree = drawn(&mut f);
    assert_eq!(
        node_at(
            &mut f,
            &tree,
            "settings-subgroup:app:tools.book_data",
            Role::Group
        )
        .label(),
        Some("Book data")
    );
}

#[gpui::test]
fn repeated_fields_only_appear_at_their_first_position(cx: &mut TestAppContext) {
    let mut f = tools(
        cx,
        json!([
            {"key":"first","fields":["indexes","indexes","authors"]},
            {"key":"spent","fields":["authors"]},
            {"key":"last","fields":["indexes","covers"]},
        ]),
    );
    rows(
        &mut f,
        "settings-card:app:tools.first",
        &["tools.indexes", "tools.authors"],
    );
    rows(&mut f, "settings-card:app:tools.last", &["tools.covers"]);
    assert!(
        f.visual
            .debug_bounds("settings-subgroup:app:tools.spent")
            .is_none()
    );
    let tree = drawn(&mut f);
    for label in ["Authors", "Indexes", "Covers"] {
        assert_eq!(
            tree.nodes
                .iter()
                .filter(|(_, n)| n.role() == Role::Switch && n.label() == Some(label))
                .count(),
            1,
            "{label}"
        );
    }
}

#[gpui::test]
fn no_usable_group_falls_back_to_one_card_with_the_page_title(cx: &mut TestAppContext) {
    for groups in [
        json!({}),
        json!([]),
        json!([null, {"key":"empty","fields":["gone"]}]),
    ] {
        let mut app = cx.new_app();
        let mut f = tools(&mut app, groups);
        rows(
            &mut f,
            "settings-card:app:tools.tools",
            &["tools.authors", "tools.covers", "tools.indexes"],
        );
        let tree = drawn(&mut f);
        assert_eq!(
            node_at(
                &mut f,
                &tree,
                "settings-subgroup:app:tools.tools",
                Role::Group
            )
            .label(),
            Some("Reading tools")
        );
        assert!(
            f.visual
                .debug_bounds("settings-subgroup:app:tools.empty")
                .is_none()
        );
    }
}

fn general<T: Settings + Serialize + JsonSchema>(cx: &mut gpui::App, group: &str) {
    Extension::new(cx, T::KEY)
        .unwrap()
        .register_editable_settings::<T>(cx);
    assert!(yard_settings::update_described_schema::<T>(cx, |schema| {
        schema.insert("x-yard-page".into(), json!("general"));
        schema.insert(
            "x-yard-groups".into(),
            json!([{"key":group,"fields":["enabled"]}]),
        );
        true
    }));
}

fn check_general(cx: &mut TestAppContext, register: impl FnOnce(&mut gpui::App)) {
    let mut f = Fixture::with(cx, "{}", register);
    f.open();
    f.click("settings-nav:general");
    let first = rows(&mut f, "settings-card:general.last", &["alpha.enabled"]);
    let middle = rows(
        &mut f,
        "settings-card:general.language",
        &["language.locale"],
    );
    let last = rows(&mut f, "settings-card:general.first", &["zeta.enabled"]);
    assert!(first.bottom() <= middle.top() && middle.bottom() <= last.top());
    assert!(f.visual.debug_bounds("settings-nav:app:alpha").is_none());
    assert!(f.visual.debug_bounds("settings-nav:app:zeta").is_none());
}

#[gpui::test]
fn shared_page_orders_sections_by_key_when_registered_forward(cx: &mut TestAppContext) {
    check_general(cx, |cx| {
        general::<Alpha>(cx, "last");
        general::<Zeta>(cx, "first");
    });
}

#[gpui::test]
fn shared_page_orders_sections_by_key_when_registered_backward(cx: &mut TestAppContext) {
    check_general(cx, |cx| {
        general::<Zeta>(cx, "first");
        general::<Alpha>(cx, "last");
    });
}

#[derive(Default, Deserialize, Serialize, JsonSchema)]
struct Updates {
    notifications: bool,
}
impl Settings for Updates {
    const KEY: &'static str = "updates";
}

fn check_application_page(cx: &mut TestAppContext, page: Option<&str>) {
    let mut f = Fixture::with(cx, "{}", |cx| {
        yard_settings::register_described::<Updates>(cx);
        if let Some(page) = page {
            assert!(yard_settings::update_described_schema::<Updates>(
                cx,
                |schema| {
                    schema.insert("x-yard-page".into(), json!(page));
                    true
                }
            ));
        }
    });
    f.open();
    f.click("settings-nav:general");
    assert!(
        f.visual
            .debug_bounds("field:updates.notifications")
            .is_none()
    );
    f.click("settings-nav:app:updates");
    rows(
        &mut f,
        "settings-card:app:updates.updates",
        &["updates.notifications"],
    );
    let tree = drawn(&mut f);
    assert_eq!(
        node_at(
            &mut f,
            &tree,
            "settings-subgroup:app:updates.updates",
            Role::Group
        )
        .label(),
        Some("Updates")
    );
}

#[gpui::test]
fn a_known_section_key_without_a_page_is_an_application_page(cx: &mut TestAppContext) {
    check_application_page(cx, None);
}

#[gpui::test]
fn an_unknown_page_leaves_the_section_on_its_application_page(cx: &mut TestAppContext) {
    check_application_page(cx, Some("other"));
}
