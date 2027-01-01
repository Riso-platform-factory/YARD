#[path = "support/nullable_schema.rs"]
mod nullable_schema;
#[path = "support/structured_schema.rs"]
mod schema;
#[path = "support/contracts.rs"]
mod support;

use gpui::{
    AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement,
    Keystroke, ParentElement, Role, Styled, TestAppContext, Window,
    accesskit::{Invalid, TreeUpdate},
    div,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fs,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use support::{Fixture, Sample};
use yard_keymap::{
    BindingSource, BindingSpec, KeymapProblems, load_user_keymap, register_bindings,
    watch_user_keymap,
};
use yard_settings::Settings;
use yard_shell::{Extension, Page};
use yard_ui::TextInput;

gpui::actions!(settings_live_test, [Save]);

#[cfg(target_os = "macos")]
const SAVE_KEY: &str = "cmd-s";
#[cfg(not(target_os = "macos"))]
const SAVE_KEY: &str = "ctrl-s";

const EXTRA_SAVE_KEY: &str = "ctrl-alt-9";

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct BoolProbe {
    flags: Vec<bool>,
}

impl Settings for BoolProbe {
    const KEY: &'static str = "bool_probe";
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct PrefsInner {
    name: String,
}

impl Default for PrefsInner {
    fn default() -> Self {
        Self { name: "A".into() }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Prefs {
    inner: PrefsInner,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct NestedPrefsDemo {
    prefs: Prefs,
}

impl Settings for NestedPrefsDemo {
    const KEY: &'static str = "demo";
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct EmptyNameDemo {
    #[serde(rename = "")]
    count: i32,
    other: String,
}

impl Default for EmptyNameDemo {
    fn default() -> Self {
        Self {
            count: 1,
            other: "ok".into(),
        }
    }
}

impl Settings for EmptyNameDemo {
    const KEY: &'static str = "demo";
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct ModeProbe {
    mode: String,
}

impl Settings for ModeProbe {
    const KEY: &'static str = "mode_probe";
}

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Shapes {
    mixed: Value,
    nested: Value,
}

impl Settings for Shapes {
    const KEY: &'static str = "shapes";
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Unrelated {
    note: String,
}

impl Default for Unrelated {
    fn default() -> Self {
        Self {
            note: "initial".into(),
        }
    }
}

impl Settings for Unrelated {
    const KEY: &'static str = "unrelated";
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct CollidingMaps {
    a: BTreeMap<String, bool>,
    #[serde(rename = "a:b")]
    a_b: BTreeMap<String, bool>,
}

impl Settings for CollidingMaps {
    const KEY: &'static str = "demo";
}

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
#[schemars(extend("x-yard-page" = "network", "x-yard-groups" = [
    {"key": "proxy", "fields": ["proxy"]}
]))]
struct Network {
    proxy: Option<String>,
}

impl Settings for Network {
    const KEY: &'static str = "network";
}

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
#[schemars(extend("x-yard-page" = "general"))]
struct Updates {
    automatic: bool,
}

impl Settings for Updates {
    const KEY: &'static str = "updates";
}

struct InputPage {
    input: Entity<TextInput>,
}

impl gpui::Render for InputPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("other-page")
            .debug_selector(|| "other-page".into())
            .size_full()
            .child(self.input.clone())
    }
}

struct KeymapDir(PathBuf);

impl KeymapDir {
    fn new(contents: &str) -> (Self, PathBuf) {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.temp/settings-live-tests")
            .join(format!(
                "keymap-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("keymap.json");
        fs::write(&path, contents).unwrap();
        (Self(dir), path)
    }
}

impl Drop for KeymapDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn register_other_input_page(cx: &mut gpui::App) -> (Extension, Rc<RefCell<Option<FocusHandle>>>) {
    let ext = Extension::new(cx, "other").unwrap();
    let focus_slot = Rc::new(RefCell::new(None));
    let focus_out = focus_slot.clone();
    ext.register_page(
        cx,
        Page::new("other.tab").title("Other"),
        move |window, cx| {
            let input = cx.new(|cx| TextInput::new(window, cx).placeholder("Other input"));
            let focus = input.read(cx).focus_handle(cx);
            *focus_out.borrow_mut() = Some(focus);
            cx.new(|_| InputPage { input }).into()
        },
    );
    (ext, focus_slot)
}

fn node_at<'a>(
    f: &mut Fixture,
    tree: &'a TreeUpdate,
    selector: &str,
    role: Role,
) -> &'a gpui::accesskit::Node {
    let bounds = f
        .visual
        .debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
        .unwrap_or_else(|| panic!("missing {selector}"));
    let scale = f.visual.update(|w, _| f64::from(w.scale_factor()));
    let x = f64::from(f32::from(bounds.center().x)) * scale;
    let y = f64::from(f32::from(bounds.center().y)) * scale;
    let matches: Vec<_> = tree
        .nodes
        .iter()
        .map(|(_, n)| n)
        .filter(|n| {
            n.role() == role
                && n.bounds()
                    .is_some_and(|b| b.x0 <= x && x <= b.x1 && b.y0 <= y && y <= b.y1)
        })
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "expected one {role:?} at {selector}, found {}: {matches:?}",
        matches.len()
    );
    matches[0]
}

fn has_focus(f: &mut Fixture, selector: &str) -> bool {
    f.visual.update(|window, cx| {
        settings_editor::debug_control_focus(window, cx, selector)
            .is_some_and(|handle| handle.is_focused(window))
    })
}

fn click_dynamic(f: &mut Fixture, selector: &str) {
    let bounds = f
        .visual
        .debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
        .unwrap_or_else(|| panic!("missing {selector}"));
    f.visual
        .simulate_click(bounds.center(), gpui::Modifiers::default());
    f.draw();
}

fn text_values_in(f: &mut Fixture, selector: &str) -> Vec<String> {
    let tree = f.tree();
    let bounds = f
        .visual
        .debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
        .unwrap_or_else(|| panic!("missing {selector}"));
    let scale = f.visual.update(|w, _| f64::from(w.scale_factor()));
    let x0 = f64::from(f32::from(bounds.left())) * scale - 1.0;
    let y0 = f64::from(f32::from(bounds.top())) * scale - 1.0;
    let x1 = f64::from(f32::from(bounds.right())) * scale + 1.0;
    let y1 = f64::from(f32::from(bounds.bottom())) * scale + 1.0;
    let mut out = Vec::new();
    for (_, node) in &tree.nodes {
        if let Some(b) = node.bounds()
            && b.x0 >= x0
            && b.y0 >= y0
            && b.x1 <= x1
            && b.y1 <= y1
        {
            if let Some(label) = node.label() {
                out.push(label.to_owned());
            }
            if let Some(value) = node.value() {
                out.push(value.to_owned());
            }
        }
    }
    out
}

fn key_display(f: &Fixture, keys: &str) -> String {
    f.visual.read(|cx| {
        let os = cx.platform_info().os;
        let parsed: Vec<Keystroke> = keys
            .split_whitespace()
            .map(|part| Keystroke::parse_with_os(part, os).expect("valid keystroke"))
            .collect();
        yard_ui::text_for_keystrokes(&parsed, cx)
    })
}

fn shortcuts_fixture(cx: &mut TestAppContext) -> (Fixture, KeymapDir) {
    let (dir, keymap_path) = KeymapDir::new("[]");
    let path_for_init = keymap_path.clone();
    let f = Fixture::with(cx, "{}", move |cx| {
        cx.set_app_identity("test.settings.live", "Live Product");
        yard_shell::set_window_title(cx, "Live Product");
        yard_settings::register_described::<Network>(cx);
        yard_settings::register_described::<Updates>(cx);
        yard_ui::register_theme_setting(cx);
        yard_ui::describe_theme_settings(cx);
        yard_ui::register_accessibility_setting(cx);

        let ext = Extension::new(cx, "settings_live_test").unwrap();
        ext.register_strings(cx, "en", r#"{"action.save": "Save"}"#)
            .unwrap();
        ext.on_action::<Save>(cx, |_, _, _| {});
        register_bindings(
            cx,
            vec![BindingSpec::new(
                SAVE_KEY,
                Box::new(Save),
                Some("Shell"),
                BindingSource::Shell,
            )],
        );
        load_user_keymap(cx, &path_for_init);
        watch_user_keymap(cx, path_for_init);
    });
    (f, dir)
}

#[gpui::test]
fn late_registered_section_appears_and_reflects_new_publications(cx: &mut TestAppContext) {
    let mut f = Fixture::without_app_section(cx);
    f.open();
    assert!(f.visual.debug_bounds("settings-nav:app:sample").is_none());

    f.visual.update(|window, cx| {
        f.ext.register_editable_settings::<Sample>(cx);
        window.refresh();
    });
    f.draw();

    f.visual
        .update(|_, cx| cx.set_global(KeymapProblems::default()));
    f.draw();

    click_dynamic(&mut f, "settings-nav:app:sample");
    let tree = f.tree();
    assert_eq!(
        node_at(&mut f, &tree, "field:sample.greeting", Role::TextInput).value(),
        Some("hello")
    );
    assert_eq!(
        node_at(&mut f, &tree, "item:sample.folders:0", Role::TextInput).value(),
        Some("one")
    );
    assert_eq!(
        node_at(&mut f, &tree, "item:sample.folders:1", Role::TextInput).value(),
        Some("two")
    );

    let greeting_task = f
        .visual
        .update(|_, cx| yard_settings::write_value(cx, "sample", "greeting", json!("updated")));
    greeting_task.detach();
    f.visual.run_until_parked();
    let folders_task = f.visual.update(|_, cx| {
        yard_settings::write_value(cx, "sample", "folders", json!(["one", "two", "three"]))
    });
    folders_task.detach();
    f.visual.run_until_parked();
    f.draw();

    let tree = f.tree();
    assert_eq!(
        node_at(&mut f, &tree, "field:sample.greeting", Role::TextInput).value(),
        Some("updated")
    );
    assert_eq!(
        node_at(&mut f, &tree, "item:sample.folders:2", Role::TextInput).value(),
        Some("three")
    );
}

#[gpui::test]
fn schema_change_from_enum_to_text_shows_text_input(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, r#"{"mode_probe":{"mode":"alpha"}}"#, |cx| {
        Extension::new(cx, "mode_probe")
            .unwrap()
            .register_editable_settings::<ModeProbe>(cx);
        yard_settings::update_described_schema::<ModeProbe>(cx, |schema| {
            schema
                .as_object_mut()
                .unwrap()
                .get_mut("properties")
                .unwrap()["mode"] = json!({"type": "string", "enum": ["alpha", "beta"]});
            true
        });
    });
    f.open();

    f.visual.update(|window, cx| {
        yard_settings::update_described_schema::<ModeProbe>(cx, |schema| {
            schema
                .as_object_mut()
                .unwrap()
                .get_mut("properties")
                .unwrap()["mode"] = json!({"type": "string"});
            true
        });
        window.refresh();
    });
    f.draw();

    click_dynamic(&mut f, "settings-nav:app:mode_probe");
    let tree = f.tree();
    assert_eq!(
        node_at(&mut f, &tree, "field:mode_probe.mode", Role::TextInput).value(),
        Some("alpha")
    );
    f.edit_with_keyboard("field:mode_probe.mode", "custom");
    assert_eq!(f.json()["mode_probe"]["mode"], json!("custom"));
}

#[gpui::test]
fn changed_numeric_maximum_on_unvisited_field_rejects_out_of_range_value(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{}", schema::register);
    f.open();
    let before = f.bytes();

    f.visual.update(|window, cx| {
        yard_settings::update_described_schema::<schema::SchemaSample>(cx, |s| {
            s.as_object_mut().unwrap().get_mut("properties").unwrap()["ordinary"]["maximum"] =
                json!(60);
            true
        });
        window.refresh();
    });
    f.draw();

    click_dynamic(&mut f, "settings-nav:app:schema_probe");
    f.edit_with_keyboard("field:schema_probe.ordinary", "75");

    assert_eq!(
        f.bytes(),
        before,
        "updated maximum must reject 75 without writing"
    );
    let tree = f.tree();
    let field = node_at(
        &mut f,
        &tree,
        "field:schema_probe.ordinary",
        Role::TextInput,
    );
    assert_eq!(field.value(), Some("50"));
    assert_eq!(field.invalid(), Some(Invalid::True));
    let description = field.description().unwrap_or_default();
    assert!(
        description.contains("60"),
        "description must reflect updated bound 60: {description:?}"
    );
}

#[gpui::test]
fn reset_completing_while_another_tab_is_active_keeps_focus_on_that_tab(cx: &mut TestAppContext) {
    let other_slot = Rc::new(RefCell::new(None));
    let focus_slot = Rc::new(RefCell::new(None));
    let other_init = other_slot.clone();
    let focus_init = focus_slot.clone();
    let mut f = Fixture::with(cx, r#"{"sample":{"greeting":"custom"}}"#, move |cx| {
        let (ext, focus) = register_other_input_page(cx);
        *other_init.borrow_mut() = Some(ext);
        *focus_init.borrow_mut() = Some(focus);
    });
    let other_ext = other_slot.borrow().clone().unwrap();
    let other_focus_cell = focus_slot.borrow().clone().unwrap();
    f.open();
    click_dynamic(&mut f, "settings-nav:app:sample");

    let gate = f
        .visual
        .update(|_, cx| yard_settings::hold_writes(cx).unwrap());
    let bounds = f
        .visual
        .debug_bounds("reset:sample.greeting")
        .expect("reset button bounds");
    f.visual
        .simulate_click(bounds.center(), gpui::Modifiers::default());
    f.visual.run_until_parked();

    f.visual
        .update(|w, cx| other_ext.open_page(w, cx, "other.tab"));
    f.draw();
    let other_focus = other_focus_cell.borrow().clone().expect("other tab input");
    f.visual.update(|w, cx| w.focus(&other_focus, cx));
    f.draw();
    assert!(f.visual.update(|w, _| other_focus.is_focused(w)));

    f.visual.update(|_, cx| gate.release(cx));
    f.visual.run_until_parked();
    f.draw();

    assert!(f.json()["sample"].get("greeting").is_none());
    assert!(
        f.visual.update(|w, _| other_focus.is_focused(w)),
        "completing reset in a hidden tab must not steal focus"
    );
}

#[gpui::test]
fn reset_completing_after_closing_settings_keeps_focus_on_root(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r#"{"sample":{"greeting":"custom"}}"#);
    f.open();
    click_dynamic(&mut f, "settings-nav:app:sample");

    let gate = f
        .visual
        .update(|_, cx| yard_settings::hold_writes(cx).unwrap());
    let bounds = f
        .visual
        .debug_bounds("reset:sample.greeting")
        .expect("reset button bounds");
    f.visual
        .simulate_click(bounds.center(), gpui::Modifiers::default());
    f.visual.run_until_parked();

    f.visual.dispatch_action(yard_shell::ClosePage);
    f.draw();
    let root_focus = f.previous.clone();
    f.visual.update(|w, cx| w.focus(&root_focus, cx));
    f.draw();
    assert!(f.visual.update(|w, _| root_focus.is_focused(w)));

    f.visual.update(|_, cx| gate.release(cx));
    f.visual.run_until_parked();
    f.draw();

    assert!(f.json()["sample"].get("greeting").is_none());
    assert!(
        f.visual.update(|w, _| root_focus.is_focused(w)),
        "completing reset after closing Settings must not steal focus"
    );
}

#[gpui::test]
fn reset_completing_after_switching_to_general_focuses_sample_nav(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r#"{"sample":{"greeting":"custom"}}"#);
    f.open();
    click_dynamic(&mut f, "settings-nav:app:sample");

    let gate = f
        .visual
        .update(|_, cx| yard_settings::hold_writes(cx).unwrap());
    let bounds = f
        .visual
        .debug_bounds("reset:sample.greeting")
        .expect("reset button bounds");
    f.visual
        .simulate_click(bounds.center(), gpui::Modifiers::default());
    f.visual.run_until_parked();

    click_dynamic(&mut f, "settings-nav:general");

    f.visual.update(|_, cx| gate.release(cx));
    f.visual.run_until_parked();
    f.draw();

    assert!(f.json()["sample"].get("greeting").is_none());
    assert!(
        has_focus(&mut f, "settings-nav:app:sample"),
        "when the reset field is on another settings page, focus moves to its nav entry"
    );
    assert!(!has_focus(&mut f, "field:sample.greeting"));
}

#[gpui::test]
fn repair_completing_while_another_tab_is_active_keeps_focus_on_that_tab(cx: &mut TestAppContext) {
    let other_slot = Rc::new(RefCell::new(None));
    let focus_slot = Rc::new(RefCell::new(None));
    let other_init = other_slot.clone();
    let focus_init = focus_slot.clone();
    let mut f = Fixture::with(cx, r#"{"sample":{"folders":42}}"#, move |cx| {
        let (ext, focus) = register_other_input_page(cx);
        *other_init.borrow_mut() = Some(ext);
        *focus_init.borrow_mut() = Some(focus);
    });
    let other_ext = other_slot.borrow().clone().unwrap();
    let other_focus_cell = focus_slot.borrow().clone().unwrap();
    f.open();
    click_dynamic(&mut f, "settings-nav:app:sample");
    click_dynamic(&mut f, "repair-section:sample");

    let gate = f
        .visual
        .update(|_, cx| yard_settings::hold_writes(cx).unwrap());
    f.focus("repair-confirm");
    f.visual.simulate_keystrokes("enter");
    f.visual.run_until_parked();

    f.visual
        .update(|w, cx| other_ext.open_page(w, cx, "other.tab"));
    f.draw();
    let other_focus = other_focus_cell.borrow().clone().expect("other tab input");
    f.visual.update(|w, cx| w.focus(&other_focus, cx));
    f.draw();
    assert!(f.visual.update(|w, _| other_focus.is_focused(w)));

    f.visual.update(|_, cx| gate.release(cx));
    f.visual.run_until_parked();
    f.draw();

    assert!(f.json().get("sample").is_none());
    assert!(
        f.visual.update(|w, _| other_focus.is_focused(w)),
        "completing repair in a hidden tab must not steal focus"
    );
}

#[gpui::test]
fn first_add_on_enum_list_focuses_draft_control(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{}", nullable_schema::register);
    f.open();
    click_dynamic(&mut f, "settings-nav:app:enum_probe");

    f.focus("add:enum_probe.enum_list");
    f.visual.simulate_keystrokes("enter");
    f.draw();

    assert!(
        has_focus(&mut f, "draft:enum_probe.enum_list"),
        "first Add on a list of choices must focus its draft control"
    );
}

#[gpui::test]
fn first_add_on_boolean_list_focuses_draft_control(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{}", |cx| {
        Extension::new(cx, "bool_probe")
            .unwrap()
            .register_editable_settings::<BoolProbe>(cx);
    });
    f.open();
    click_dynamic(&mut f, "settings-nav:app:bool_probe");

    f.focus("add:bool_probe.flags");
    f.visual.simulate_keystrokes("enter");
    f.draw();

    assert!(
        has_focus(&mut f, "draft:bool_probe.flags"),
        "first Add on a list of booleans must focus its draft control"
    );
}

#[gpui::test]
fn resetting_nested_object_focuses_first_editable_descendant(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, r#"{"demo":{"prefs":{"inner":{"name":"B"}}}}"#, |cx| {
        Extension::new(cx, "demo")
            .unwrap()
            .register_editable_settings::<NestedPrefsDemo>(cx);
    });
    f.open();
    click_dynamic(&mut f, "settings-nav:app:demo");

    click_dynamic(&mut f, "reset:demo.prefs");

    assert!(f.json().get("demo").is_none());
    let tree = f.tree();
    assert_eq!(
        node_at(
            &mut f,
            &tree,
            "field:demo.prefs.inner.name",
            Role::TextInput
        )
        .value(),
        Some("A")
    );
    assert!(
        has_focus(&mut f, "field:demo.prefs.inner.name"),
        "resetting a nested object must focus its first editable descendant"
    );
    assert!(!has_focus(&mut f, "settings-nav:app:demo"));
}

#[gpui::test]
fn searching_in_shortcuts_and_switching_to_general_expands_matching_advanced_setting(
    cx: &mut TestAppContext,
) {
    let (mut f, _dir) = shortcuts_fixture(cx);
    f.open();
    click_dynamic(&mut f, "settings-nav:appearance");
    let tree = f.tree();
    assert_eq!(
        node_at(
            &mut f,
            &tree,
            "settings-advanced:appearance.advanced",
            Role::Button
        )
        .is_expanded(),
        Some(false)
    );

    click_dynamic(&mut f, "settings-nav:shortcuts");
    f.search("color_customizations");
    click_dynamic(&mut f, "settings-nav:general");

    assert!(
        f.visual
            .debug_bounds("field:theme.color_customizations")
            .is_some(),
        "matching advanced setting must be visible after leaving Shortcuts"
    );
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
fn shortcuts_page_shows_binding_registered_after_opening_without_changing_query(
    cx: &mut TestAppContext,
) {
    let (mut f, _dir) = shortcuts_fixture(cx);
    f.open();
    click_dynamic(&mut f, "settings-nav:shortcuts");
    assert!(
        f.visual
            .debug_bounds("shortcut-remove:settings_live_test::Save:1")
            .is_none()
    );

    let expected_key = key_display(&f, EXTRA_SAVE_KEY);
    f.visual.update(|window, cx| {
        register_bindings(
            cx,
            vec![BindingSpec::new(
                EXTRA_SAVE_KEY,
                Box::new(Save),
                Some("Shell"),
                BindingSource::Shell,
            )],
        );
        window.refresh();
    });
    f.draw();

    assert!(
        f.visual
            .debug_bounds("shortcut-remove:settings_live_test::Save:1")
            .is_some(),
        "added binding's Remove action must appear without changing search query"
    );
    let texts = text_values_in(&mut f, "shortcut-row:settings_live_test::Save");
    assert!(
        texts.iter().any(|text| text == &expected_key),
        "added binding key {expected_key:?} must appear in row texts: {texts:?}"
    );
}

#[gpui::test]
fn replacing_english_catalog_updates_first_visit_title_and_help(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, "{}");
    f.open();

    f.visual.update(|_, cx| {
        yard_i18n::register(
            cx,
            "sample",
            "en",
            r#"{"settings.greeting.title":"Welcome","settings.greeting.help":"New welcome hint"}"#,
        )
        .unwrap();
    });
    f.draw();

    click_dynamic(&mut f, "settings-nav:app:sample");
    let tree = f.tree();
    let input = node_at(&mut f, &tree, "field:sample.greeting", Role::TextInput);
    assert_eq!(input.label(), Some("Welcome"));
    assert_eq!(input.description(), Some("New welcome hint"));
}

#[gpui::test]
fn replacing_english_catalog_updates_open_search_results(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, "{}");
    f.open();
    f.search("new welcome hint");
    assert!(f.visual.debug_bounds("settings-no-matches").is_some());

    f.visual.update(|_, cx| {
        yard_i18n::register(
            cx,
            "sample",
            "en",
            r#"{"settings.greeting.title":"Welcome","settings.greeting.help":"New welcome hint"}"#,
        )
        .unwrap();
    });
    f.draw();

    assert!(f.visual.debug_bounds("settings-no-matches").is_none());
    assert!(f.visual.debug_bounds("field:sample.greeting").is_some());
}

#[gpui::test]
fn section_repair_preserves_unrelated_error_on_empty_named_field(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, r#"{"demo":{"":5,"other":42}}"#, |cx| {
        Extension::new(cx, "demo")
            .unwrap()
            .register_editable_settings::<EmptyNameDemo>(cx);
    });
    f.open();
    click_dynamic(&mut f, "settings-nav:app:demo");

    f.edit_with_keyboard("field:demo.", "x");
    let tree = f.tree();
    let count = node_at(&mut f, &tree, "field:demo.", Role::TextInput);
    assert_eq!(count.value(), Some("5"));
    assert_eq!(count.invalid(), Some(Invalid::True));
    let error_description = count.description().unwrap_or_default().to_owned();
    assert!(
        !error_description.is_empty(),
        "number error must appear in description"
    );

    click_dynamic(&mut f, "repair-section:demo");
    click_dynamic(&mut f, "repair-confirm");

    assert_eq!(f.json()["demo"][""], json!(5));
    assert!(f.json()["demo"].get("other").is_none());
    let tree = f.tree();
    let count = node_at(&mut f, &tree, "field:demo.", Role::TextInput);
    assert_eq!(count.value(), Some("5"));
    assert_eq!(
        count.invalid(),
        Some(Invalid::True),
        "repairing another field in the section must keep the empty-named field's error"
    );
    assert_eq!(count.description(), Some(error_description.as_str()));
}

#[gpui::test]
fn omitted_nested_object_shows_schema_leaf_text_input(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, r#"{"shapes":{"nested":{}}}"#, |cx| {
        Extension::new(cx, "shapes")
            .unwrap()
            .register_editable_settings::<Shapes>(cx);
        yard_settings::update_described_schema::<Shapes>(cx, |schema| {
            let properties = schema
                .as_object_mut()
                .unwrap()
                .get_mut("properties")
                .unwrap();
            properties["nested"] = json!({
                "type": "object",
                "properties": {
                    "inner": {
                        "type": "object",
                        "properties": {
                            "label": { "type": "string" }
                        }
                    }
                }
            });
            true
        });
    });
    f.open();
    click_dynamic(&mut f, "settings-nav:app:shapes");

    let tree = f.tree();
    assert_eq!(
        node_at(
            &mut f,
            &tree,
            "field:shapes.nested.inner.label",
            Role::TextInput
        )
        .value(),
        Some("null")
    );
}

#[gpui::test]
fn typing_in_search_keeps_drafts_errors_and_search_focus(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r#"{"sample":{"greeting":"saved","folders":["one"]}}"#);
    f.open();
    click_dynamic(&mut f, "settings-nav:app:sample");

    f.edit_with_keyboard("field:sample.greeting", "REFUSED-search");
    f.focus("add:sample.folders");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    f.focus("draft:sample.folders");
    f.visual.simulate_input("half-folder");
    f.draw();

    f.focus("settings-search");
    f.visual.simulate_input("e");
    f.draw();

    assert!(
        has_focus(&mut f, "settings-search"),
        "typing one character in search must keep focus in search"
    );
    let tree = f.tree();
    let greeting = node_at(&mut f, &tree, "field:sample.greeting", Role::TextInput);
    assert_eq!(greeting.value(), Some("REFUSED-search"));
    assert_eq!(greeting.invalid(), Some(Invalid::True));
    assert_eq!(
        node_at(&mut f, &tree, "draft:sample.folders", Role::TextInput).value(),
        Some("half-folder")
    );
}

#[gpui::test]
fn unrelated_section_change_keeps_drafts_errors_and_focus(cx: &mut TestAppContext) {
    let mut f = Fixture::with(
        cx,
        r#"{"sample":{"greeting":"saved","folders":["one"]},"unrelated":{"note":"before"}}"#,
        |cx| {
            Extension::new(cx, "unrelated")
                .unwrap()
                .register_editable_settings::<Unrelated>(cx);
            yard_settings::watch(cx);
        },
    );
    f.open();
    click_dynamic(&mut f, "settings-nav:app:sample");

    f.focus("add:sample.folders");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    f.focus("draft:sample.folders");
    f.visual.simulate_input("half-folder");
    f.draw();

    f.edit_with_keyboard("field:sample.greeting", "REFUSED-unrelated");
    assert!(has_focus(&mut f, "field:sample.greeting"));

    fs::write(
        &f.path,
        r#"{"sample":{"greeting":"saved","folders":["one"]},"unrelated":{"note":"after"}}"#,
    )
    .unwrap();
    f.visual.executor().advance_clock(Duration::from_secs(2));
    f.visual.run_until_parked();
    f.draw();

    assert_eq!(
        f.visual
            .read(|cx| yard_settings::get::<Unrelated>(cx).note.clone()),
        "after"
    );
    assert!(
        has_focus(&mut f, "field:sample.greeting"),
        "changing an unrelated section must keep focus where it is"
    );
    let tree = f.tree();
    let greeting = node_at(&mut f, &tree, "field:sample.greeting", Role::TextInput);
    assert_eq!(greeting.value(), Some("REFUSED-unrelated"));
    assert_eq!(greeting.invalid(), Some(Invalid::True));
    assert_eq!(
        node_at(&mut f, &tree, "draft:sample.folders", Role::TextInput).value(),
        Some("half-folder")
    );
}

#[gpui::test]
fn boolean_maps_with_colliding_joined_names_change_their_own_values(cx: &mut TestAppContext) {
    let mut f = Fixture::with(
        cx,
        r#"{"demo":{"a":{"b:c":true},"a:b":{"c":false}}}"#,
        |cx| {
            Extension::new(cx, "demo")
                .unwrap()
                .register_editable_settings::<CollidingMaps>(cx);
        },
    );
    f.open();
    click_dynamic(&mut f, "settings-nav:app:demo");

    let tree = f.tree();
    let switches: Vec<_> = tree
        .nodes
        .iter()
        .map(|(_, n)| n)
        .filter(|n| n.role() == Role::Switch)
        .collect();
    assert_eq!(switches.len(), 2, "expected two boolean map switches");

    let first_bounds = switches[0].bounds().expect("first switch bounds");
    let scale = f.visual.update(|w, _| w.scale_factor());
    let first_center = gpui::point(
        gpui::px(((first_bounds.x0 + first_bounds.x1) / 2.0) as f32 / scale),
        gpui::px(((first_bounds.y0 + first_bounds.y1) / 2.0) as f32 / scale),
    );
    f.visual
        .simulate_click(first_center, gpui::Modifiers::default());
    f.draw();

    let after_first = f.json();
    let a_val = after_first["demo"]["a"]["b:c"].as_bool().unwrap();
    let ab_val = after_first["demo"]["a:b"]["c"].as_bool().unwrap();
    assert!(
        !a_val,
        "clicking the first switch must toggle demo.a[\"b:c\"]"
    );
    assert!(
        !ab_val,
        "clicking the first switch must leave demo[\"a:b\"].c untouched"
    );

    let tree = f.tree();
    let switches: Vec<_> = tree
        .nodes
        .iter()
        .map(|(_, n)| n)
        .filter(|n| n.role() == Role::Switch)
        .collect();
    let second_bounds = switches[1].bounds().expect("second switch bounds");
    let second_center = gpui::point(
        gpui::px(((second_bounds.x0 + second_bounds.x1) / 2.0) as f32 / scale),
        gpui::px(((second_bounds.y0 + second_bounds.y1) / 2.0) as f32 / scale),
    );
    f.visual
        .simulate_click(second_center, gpui::Modifiers::default());
    f.draw();

    let after_second = f.json();
    assert_eq!(after_second["demo"]["a"]["b:c"], json!(false));
    assert_eq!(
        after_second["demo"]["a:b"]["c"],
        json!(true),
        "clicking the second switch must toggle demo[\"a:b\"].c"
    );
}
