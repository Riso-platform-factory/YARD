#[path = "support/contracts.rs"]
mod support;

use gpui::{
    AppContext, InteractiveElement, IntoElement, Role, Styled, TestAppContext, VisualTestContext,
    WindowHandle,
    accesskit::{Invalid, Live, TreeUpdate},
    px, size,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::BTreeMap, fs, rc::Rc, time::Duration};
use support::Fixture;
use yard_settings::Settings;
use yard_shell::{Extension, Shell};

const MAP_KEYS: [&str; 5] = ["x", "x.y", "x:0", "/x", ""];

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct PrefixScalar {
    a: String,
    #[serde(rename = "a.b")]
    a_b: String,
    items: Vec<String>,
    entries: BTreeMap<String, String>,
}

impl Default for PrefixScalar {
    fn default() -> Self {
        Self {
            a: "a-default".into(),
            a_b: "ab-default".into(),
            items: vec!["one".into(), "two".into()],
            entries: MAP_KEYS
                .iter()
                .map(|key| ((*key).to_owned(), format!("val-{key}")))
                .collect(),
        }
    }
}

impl Settings for PrefixScalar {
    const KEY: &'static str = "prefix";
    fn validate(&self) -> Result<(), &'static str> {
        if self.a.contains("REFUSED")
            || self.a_b.contains("REFUSED")
            || self.items.iter().any(|item| item.contains("REFUSED"))
            || self.entries.values().any(|value| value.contains("REFUSED"))
        {
            Err("Value refused by validation.")
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct PrefixStructured {
    a: Vec<String>,
    #[serde(rename = "a.b")]
    a_b: Vec<String>,
    #[serde(rename = "a.m")]
    a_m: BTreeMap<String, String>,
}

impl Default for PrefixStructured {
    fn default() -> Self {
        Self {
            a: vec!["alpha".into(), "beta".into()],
            a_b: vec!["sub-one".into(), "sub-two".into()],
            a_m: BTreeMap::from([("k".into(), "v".into())]),
        }
    }
}

impl Settings for PrefixStructured {
    const KEY: &'static str = "prefix_struct";
    fn validate(&self) -> Result<(), &'static str> {
        if self
            .a
            .iter()
            .chain(&self.a_b)
            .any(|item| item.trim().is_empty())
            || self.a_m.values().any(|value| value.contains("REFUSED"))
        {
            Err("Structured value refused.")
        } else {
            Ok(())
        }
    }
}

fn register_prefix_scalar(cx: &mut gpui::App) {
    Extension::new(cx, "prefix")
        .unwrap()
        .register_editable_settings::<PrefixScalar>(cx);
}

fn register_prefix_structured(cx: &mut gpui::App) {
    Extension::new(cx, "prefix_struct")
        .unwrap()
        .register_editable_settings::<PrefixStructured>(cx);
}

struct OtherPage;

impl gpui::Render for OtherPage {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .id("other-page")
            .debug_selector(|| "other-page".into())
            .size_full()
    }
}

fn register_other_page(slot: &Rc<RefCell<Option<Extension>>>, cx: &mut gpui::App) {
    let ext = Extension::new(cx, "other").unwrap();
    ext.register_page(
        cx,
        yard_shell::Page::new("other.tab").title("Other"),
        |_, cx| cx.new(|_| OtherPage).into(),
    );
    *slot.borrow_mut() = Some(ext);
}

fn polite_texts(frames: &[TreeUpdate]) -> Vec<String> {
    frames
        .iter()
        .flat_map(|t| &t.nodes)
        .filter(|(_, n)| matches!(n.live(), Some(Live::Polite | Live::Assertive)))
        .map(|(_, n)| n.label().or(n.value()).unwrap_or_default().to_owned())
        .collect()
}

fn draw_n(visual: &mut VisualTestContext, n: usize) -> Vec<TreeUpdate> {
    let mut frames = support::a11y_frames::A11yFrames::default();
    frames.draw(visual, n);
    frames.drain()
}

fn click_collect(visual: &mut VisualTestContext, selector: &str) -> Vec<TreeUpdate> {
    let bounds = visual
        .debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
        .unwrap_or_else(|| panic!("missing {selector}"));
    let mut frames = support::a11y_frames::A11yFrames::default();
    frames.record_pending(visual);
    frames.drain();
    frames.click(visual, bounds.center(), gpui::Modifiers::default());
    frames.draw(visual, 3);
    frames.drain()
}

fn click(visual: &mut VisualTestContext, selector: &str) {
    click_collect(visual, selector);
}

fn focus(visual: &mut VisualTestContext, selector: &str) {
    visual.update(|window, cx| {
        let focus = settings_editor::debug_control_focus(window, cx, selector)
            .unwrap_or_else(|| panic!("missing focus handle for {selector}"));
        window.focus(&focus, cx);
    });
    draw_n(visual, 3);
}

fn edit(visual: &mut VisualTestContext, selector: &str, text: &str) {
    focus(visual, selector);
    visual.simulate_keystrokes(support::ALL);
    if text.is_empty() {
        visual.simulate_keystrokes("backspace");
    } else {
        visual.simulate_input(text);
    }
    visual.simulate_keystrokes("enter");
    draw_n(visual, 3);
}

fn node_at<'a>(
    visual: &mut VisualTestContext,
    tree: &'a TreeUpdate,
    selector: &str,
    role: Role,
) -> &'a gpui::accesskit::Node {
    let bounds = visual
        .debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
        .unwrap_or_else(|| panic!("missing {selector}"));
    let scale = visual.update(|w, _| f64::from(w.scale_factor()));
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

fn open_second_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let open =
        cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    cx.simulate_window_resize(window.into(), size(px(1100.), px(900.)));
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_accessibility_activation();
    draw_n(&mut visual, 3);
    window
}

#[gpui::test]
fn resetting_scalar_field_a_preserves_draft_error_and_text_of_a_dot_b(cx: &mut TestAppContext) {
    let initial = json!({
        "prefix": {
            "a": "a-saved",
            "a.b": "ab-saved"
        }
    });
    let mut f = Fixture::with(cx, &initial.to_string(), register_prefix_scalar);
    f.open();
    click(&mut f.visual, "settings-nav:app:prefix");

    edit(&mut f.visual, "field:prefix.a.b", "REFUSED-ab");
    // Move focus away so clicking reset on `a` does not blur `a.b` and re-commit it.
    focus(&mut f.visual, "settings-search");
    let tree = f.tree();
    let ab = node_at(&mut f.visual, &tree, "field:prefix.a.b", Role::TextInput);
    assert_eq!(ab.value(), Some("REFUSED-ab"));
    assert_eq!(ab.invalid(), Some(Invalid::True));

    click(&mut f.visual, "reset:prefix.a");

    assert!(f.json()["prefix"].get("a").is_none());
    assert_eq!(f.json()["prefix"]["a.b"], "ab-saved");
    let tree = f.tree();
    let a = node_at(&mut f.visual, &tree, "field:prefix.a", Role::TextInput);
    assert_eq!(a.value(), Some("a-default"));
    assert_eq!(a.invalid(), None);
    let ab = node_at(&mut f.visual, &tree, "field:prefix.a.b", Role::TextInput);
    assert_eq!(
        ab.value(),
        Some("REFUSED-ab"),
        "resetting field a must not discard field a.b's refused draft text"
    );
    assert_eq!(
        ab.invalid(),
        Some(Invalid::True),
        "resetting field a must not clear field a.b's error"
    );
}

#[gpui::test]
fn reloading_field_a_preserves_draft_error_and_text_of_a_dot_b(cx: &mut TestAppContext) {
    let initial = json!({
        "prefix": {
            "a": "a-one",
            "a.b": "ab-saved"
        }
    });
    let mut f = Fixture::with(cx, &initial.to_string(), |cx| {
        register_prefix_scalar(cx);
        yard_settings::watch(cx);
    });
    f.open();
    click(&mut f.visual, "settings-nav:app:prefix");

    edit(&mut f.visual, "field:prefix.a.b", "REFUSED-ab");
    focus(&mut f.visual, "settings-search");
    let tree = f.tree();
    let ab = node_at(&mut f.visual, &tree, "field:prefix.a.b", Role::TextInput);
    assert_eq!(ab.value(), Some("REFUSED-ab"));
    assert_eq!(ab.invalid(), Some(Invalid::True));

    let reloaded = json!({
        "prefix": {
            "a": "a-two",
            "a.b": "ab-saved"
        }
    });
    fs::write(&f.path, reloaded.to_string()).unwrap();
    f.visual.executor().advance_clock(Duration::from_secs(2));
    f.visual.run_until_parked();
    draw_n(&mut f.visual, 3);

    let tree = f.tree();
    assert_eq!(
        node_at(&mut f.visual, &tree, "field:prefix.a", Role::TextInput).value(),
        Some("a-two")
    );
    let ab = node_at(&mut f.visual, &tree, "field:prefix.a.b", Role::TextInput);
    assert_eq!(
        ab.value(),
        Some("REFUSED-ab"),
        "reloading field a must not discard field a.b's refused draft text"
    );
    assert_eq!(
        ab.invalid(),
        Some(Invalid::True),
        "reloading field a must not clear field a.b's error"
    );
}

#[gpui::test]
fn resetting_scalar_field_a_dot_b_preserves_draft_error_and_text_of_a(cx: &mut TestAppContext) {
    let initial = json!({
        "prefix": {
            "a": "a-saved",
            "a.b": "ab-saved"
        }
    });
    let mut f = Fixture::with(cx, &initial.to_string(), register_prefix_scalar);
    f.open();
    click(&mut f.visual, "settings-nav:app:prefix");

    edit(&mut f.visual, "field:prefix.a", "REFUSED-a");
    let tree = f.tree();
    assert_eq!(
        node_at(&mut f.visual, &tree, "field:prefix.a", Role::TextInput).invalid(),
        Some(Invalid::True)
    );

    click(&mut f.visual, "reset:prefix.a.b");

    let tree = f.tree();
    assert_eq!(
        node_at(&mut f.visual, &tree, "field:prefix.a.b", Role::TextInput).value(),
        Some("ab-default")
    );
    let a = node_at(&mut f.visual, &tree, "field:prefix.a", Role::TextInput);
    assert_eq!(a.value(), Some("REFUSED-a"));
    assert_eq!(a.invalid(), Some(Invalid::True));
}

#[gpui::test]
fn resetting_structured_field_a_preserves_drafts_errors_and_text_of_a_dot_b_and_a_dot_m(
    cx: &mut TestAppContext,
) {
    let initial = json!({
        "prefix_struct": {
            "a": ["alpha-override"],
            "a.b": ["sub-one"],
            "a.m": { "k": "v" }
        }
    });
    let mut f = Fixture::with(cx, &initial.to_string(), register_prefix_structured);
    f.open();
    click(&mut f.visual, "settings-nav:app:prefix_struct");

    focus(&mut f.visual, "add:prefix_struct.a.b");
    f.visual.simulate_keystrokes("enter");
    draw_n(&mut f.visual, 3);
    focus(&mut f.visual, "draft:prefix_struct.a.b");
    f.visual.simulate_input("half-typed-ab");
    draw_n(&mut f.visual, 3);

    focus(&mut f.visual, "add:prefix_struct.a.m");
    f.visual.simulate_keystrokes("enter");
    draw_n(&mut f.visual, 3);
    focus(&mut f.visual, "new-key:prefix_struct.a.m");
    f.visual.simulate_input("half-key");
    draw_n(&mut f.visual, 3);
    focus(&mut f.visual, "new-value:prefix_struct.a.m");
    f.visual.simulate_input("half-val");
    draw_n(&mut f.visual, 3);

    edit(&mut f.visual, "item:prefix_struct.a.b:0", " ");
    let tree = f.tree();
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "item:prefix_struct.a.b:0",
            Role::TextInput
        )
        .invalid(),
        Some(Invalid::True)
    );
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "draft:prefix_struct.a.b",
            Role::TextInput
        )
        .value(),
        Some("half-typed-ab")
    );

    click(&mut f.visual, "reset:prefix_struct.a");

    assert!(f.json()["prefix_struct"].get("a").is_none());
    assert!(
        f.visual.debug_bounds("draft:prefix_struct.a.b").is_some(),
        "resetting field a must not close field a.b's add draft"
    );
    assert!(
        f.visual.debug_bounds("new-key:prefix_struct.a.m").is_some(),
        "resetting field a must not close field a.m's add draft"
    );
    let tree = f.tree();
    let ab_item = node_at(
        &mut f.visual,
        &tree,
        "item:prefix_struct.a.b:0",
        Role::TextInput,
    );
    assert_eq!(
        ab_item.value(),
        Some(" "),
        "resetting field a must not reset field a.b's refused item text"
    );
    assert_eq!(
        ab_item.invalid(),
        Some(Invalid::True),
        "resetting field a must not clear field a.b's error"
    );
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "draft:prefix_struct.a.b",
            Role::TextInput
        )
        .value(),
        Some("half-typed-ab")
    );
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "new-key:prefix_struct.a.m",
            Role::TextInput
        )
        .value(),
        Some("half-key")
    );
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "new-value:prefix_struct.a.m",
            Role::TextInput
        )
        .value(),
        Some("half-val")
    );
}

#[gpui::test]
fn map_with_dot_colon_slash_and_empty_keys_keeps_entries_independent(cx: &mut TestAppContext) {
    let mut map = serde_json::Map::new();
    for key in MAP_KEYS {
        map.insert(key.to_owned(), json!(format!("val-{key}")));
    }
    let initial = json!({
        "prefix": {
            "entries": Value::Object(map)
        }
    });
    let mut f = Fixture::with(cx, &initial.to_string(), register_prefix_scalar);
    f.open();
    click(&mut f.visual, "settings-nav:app:prefix");

    let tree = f.tree();
    for key in MAP_KEYS {
        assert_eq!(
            node_at(
                &mut f.visual,
                &tree,
                &format!("key:prefix.entries:{key}"),
                Role::TextInput
            )
            .value(),
            Some(key),
            "key control for {key:?}"
        );
        assert_eq!(
            node_at(
                &mut f.visual,
                &tree,
                &format!("value:prefix.entries:{key}"),
                Role::TextInput
            )
            .value(),
            Some(format!("val-{key}").as_str()),
            "value control for {key:?}"
        );
    }

    edit(&mut f.visual, "value:prefix.entries:x.y", "edited-xy");
    assert_eq!(f.json()["prefix"]["entries"]["x.y"], "edited-xy");
    for untouched in ["x", "x:0", "/x", ""] {
        assert_eq!(
            f.json()["prefix"]["entries"][untouched],
            format!("val-{untouched}"),
            "editing x.y must not alter {untouched:?}"
        );
    }

    edit(&mut f.visual, "value:prefix.entries:x:0", "REFUSED-x0");
    let tree = f.tree();
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "value:prefix.entries:x:0",
            Role::TextInput
        )
        .value(),
        Some("REFUSED-x0")
    );
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "value:prefix.entries:x.y",
            Role::TextInput
        )
        .value(),
        Some("edited-xy")
    );
    for untouched in ["x", "/x", ""] {
        assert_eq!(
            node_at(
                &mut f.visual,
                &tree,
                &format!("value:prefix.entries:{untouched}"),
                Role::TextInput
            )
            .value(),
            Some(format!("val-{untouched}").as_str()),
            "refusing x:0 must not alter text of {untouched:?}"
        );
    }

    focus(&mut f.visual, "remove:prefix.entries:/x");
    f.visual.simulate_keystrokes("enter");
    draw_n(&mut f.visual, 3);
    assert!(f.json()["prefix"]["entries"].get("/x").is_none());
    assert_eq!(f.json()["prefix"]["entries"]["x"], "val-x");
    assert_eq!(f.json()["prefix"]["entries"]["x.y"], "edited-xy");
    assert_eq!(f.json()["prefix"]["entries"]["x:0"], "val-x:0");
    assert_eq!(f.json()["prefix"]["entries"][""], "val-");
}

#[gpui::test]
fn list_beside_map_keeps_drafts_errors_and_text_independent(cx: &mut TestAppContext) {
    let initial = json!({
        "prefix": {
            "items": ["item-a", "item-b"],
            "entries": { "x": "vx", "x:0": "vx0" }
        }
    });
    let mut f = Fixture::with(cx, &initial.to_string(), register_prefix_scalar);
    f.open();
    click(&mut f.visual, "settings-nav:app:prefix");

    focus(&mut f.visual, "add:prefix.entries");
    f.visual.simulate_keystrokes("enter");
    draw_n(&mut f.visual, 3);
    focus(&mut f.visual, "new-key:prefix.entries");
    f.visual.simulate_input("pending-key");
    draw_n(&mut f.visual, 3);
    focus(&mut f.visual, "new-value:prefix.entries");
    f.visual.simulate_input("pending-val");
    draw_n(&mut f.visual, 3);
    edit(&mut f.visual, "value:prefix.entries:x", "REFUSED-map");

    focus(&mut f.visual, "add:prefix.items");
    f.visual.simulate_keystrokes("enter");
    draw_n(&mut f.visual, 3);
    focus(&mut f.visual, "draft:prefix.items");
    f.visual.simulate_input("pending-item");
    draw_n(&mut f.visual, 3);

    click(&mut f.visual, "reset:prefix.items");
    assert!(f.visual.debug_bounds("new-key:prefix.entries").is_some());
    assert!(f.visual.debug_bounds("draft:prefix.items").is_none());
    let tree = f.tree();
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "value:prefix.entries:x",
            Role::TextInput
        )
        .value(),
        Some("REFUSED-map")
    );
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "value:prefix.entries:x",
            Role::TextInput
        )
        .invalid(),
        Some(Invalid::True)
    );
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "new-key:prefix.entries",
            Role::TextInput
        )
        .value(),
        Some("pending-key")
    );
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "new-value:prefix.entries",
            Role::TextInput
        )
        .value(),
        Some("pending-val")
    );

    focus(&mut f.visual, "add:prefix.items");
    f.visual.simulate_keystrokes("enter");
    draw_n(&mut f.visual, 3);
    focus(&mut f.visual, "draft:prefix.items");
    f.visual.simulate_input("pending-item-2");
    draw_n(&mut f.visual, 3);
    click(&mut f.visual, "reset:prefix.entries");
    assert!(f.visual.debug_bounds("draft:prefix.items").is_some());
    let tree = f.tree();
    assert_eq!(
        node_at(&mut f.visual, &tree, "draft:prefix.items", Role::TextInput).value(),
        Some("pending-item-2")
    );
}

// Hide Settings behind another tab before releasing the write gate because
// `run_until_parked()` draws after `cx.notify()`; with Settings hidden, its
// `render` does not run. `SettingsEditor` exposes no public getter for
// pre-frame field errors or published text without a private field.

#[gpui::test]
fn reset_queues_announcement_without_a_settings_editor_frame(cx: &mut TestAppContext) {
    let other_slot = Rc::new(RefCell::new(None));
    let other_init = other_slot.clone();
    let mut f = Fixture::with(cx, r#"{"sample":{"greeting":"custom"}}"#, move |cx| {
        register_other_page(&other_init, cx);
    });
    let other_ext = other_slot.borrow().clone().unwrap();
    f.open();
    click(&mut f.visual, "settings-nav:app:sample");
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
    draw_n(&mut f.visual, 3);
    assert!(!f.visual.update(|w, cx| yard_shell::page_is_visible(
        w,
        cx,
        "settings_editor.settings"
    )));

    f.visual.update(|_, cx| gate.release(cx));
    f.visual.run_until_parked();
    let has_toast = f.visual.update(|w, cx| yard_shell::has_toast(w, cx));
    let waiting = f
        .visual
        .update(|w, cx| yard_shell::toast_waiting_count(w, cx));
    assert!(
        has_toast || waiting > 0,
        "reset announcement must be queued on the window toast layer before Settings draws a frame \
         (has_toast={has_toast}, waiting={waiting})"
    );
}

#[gpui::test]
fn refused_write_queues_announcement_without_a_settings_editor_frame(cx: &mut TestAppContext) {
    let other_slot = Rc::new(RefCell::new(None));
    let other_init = other_slot.clone();
    let mut f = Fixture::with(cx, r#"{"sample":{"greeting":"saved"}}"#, move |cx| {
        register_other_page(&other_init, cx);
    });
    let other_ext = other_slot.borrow().clone().unwrap();
    f.open();
    click(&mut f.visual, "settings-nav:app:sample");
    let gate = f
        .visual
        .update(|_, cx| yard_settings::hold_writes(cx).unwrap());

    focus(&mut f.visual, "field:sample.greeting");
    f.visual.simulate_keystrokes(support::ALL);
    f.visual.simulate_input("REFUSED-no-frame");
    f.visual.simulate_keystrokes("enter");
    f.visual.run_until_parked();
    f.visual
        .update(|w, cx| other_ext.open_page(w, cx, "other.tab"));
    draw_n(&mut f.visual, 3);
    assert!(!f.visual.update(|w, cx| yard_shell::page_is_visible(
        w,
        cx,
        "settings_editor.settings"
    )));

    f.visual.update(|_, cx| gate.release(cx));
    f.visual.run_until_parked();
    let has_toast = f.visual.update(|w, cx| yard_shell::has_toast(w, cx));
    let waiting = f
        .visual
        .update(|w, cx| yard_shell::toast_waiting_count(w, cx));
    assert!(
        has_toast || waiting > 0,
        "refusal announcement must be queued on the window toast layer before Settings draws a frame \
         (has_toast={has_toast}, waiting={waiting})"
    );
}

#[gpui::test]
fn repair_queues_announcement_without_a_settings_editor_frame(cx: &mut TestAppContext) {
    let other_slot = Rc::new(RefCell::new(None));
    let other_init = other_slot.clone();
    let mut f = Fixture::with(cx, r#"{"sample":{"folders":42}}"#, move |cx| {
        register_other_page(&other_init, cx);
    });
    let other_ext = other_slot.borrow().clone().unwrap();
    f.open();
    click(&mut f.visual, "settings-nav:app:sample");
    click(&mut f.visual, "repair-section:sample");
    let gate = f
        .visual
        .update(|_, cx| yard_settings::hold_writes(cx).unwrap());

    focus(&mut f.visual, "repair-confirm");
    f.visual.simulate_keystrokes("enter");
    f.visual.run_until_parked();
    f.visual
        .update(|w, cx| other_ext.open_page(w, cx, "other.tab"));
    draw_n(&mut f.visual, 3);
    assert!(!f.visual.update(|w, cx| yard_shell::page_is_visible(
        w,
        cx,
        "settings_editor.settings"
    )));

    f.visual.update(|_, cx| gate.release(cx));
    f.visual.run_until_parked();
    let has_toast = f.visual.update(|w, cx| yard_shell::has_toast(w, cx));
    let waiting = f
        .visual
        .update(|w, cx| yard_shell::toast_waiting_count(w, cx));
    assert!(
        has_toast || waiting > 0,
        "repair announcement must be queued on the window toast layer before Settings draws a frame \
         (has_toast={has_toast}, waiting={waiting})"
    );
}

#[gpui::test]
fn reload_and_language_switch_apply_without_explicit_draw(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, r#"{"sample":{"greeting":"before"}}"#, |cx| {
        yard_settings::watch(cx);
    });
    f.open();
    click(&mut f.visual, "settings-nav:app:sample");

    fs::write(&f.path, r#"{"sample":{"greeting":"after"}}"#).unwrap();
    f.visual.executor().advance_clock(Duration::from_secs(2));
    f.visual.run_until_parked();
    assert_eq!(
        f.visual
            .read(|cx| yard_settings::get::<support::Sample>(cx).greeting.clone()),
        "after"
    );

    f.visual
        .update(|_, cx| yard_i18n::set_system_locale_for_tests(cx, Some("vi")));
    f.visual.run_until_parked();
    assert_eq!(f.visual.read(|cx| yard_i18n::locale(cx).to_string()), "vi");

    draw_n(&mut f.visual, 3);
    let tree = f.tree();
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "field:sample.greeting",
            Role::TextInput
        )
        .value(),
        Some("after")
    );
}

#[gpui::test]
fn ten_frames_without_an_event_cause_no_toast_write_focus_or_page_change(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r#"{"sample":{"greeting":"custom"}}"#);
    f.open();
    click(&mut f.visual, "settings-nav:app:sample");
    focus(&mut f.visual, "field:sample.greeting");
    let initial = click_collect(&mut f.visual, "reset:sample.greeting");
    assert_eq!(polite_texts(&initial).len(), 1);
    let writes_before = f.visual.read(yard_settings::debug_write_count);
    let bytes_before = f.bytes();
    let pages_before = f
        .visual
        .update(|window, cx| yard_shell::open_pages(window, cx));
    let focus_before = f
        .visual
        .update(|w, cx| settings_editor::debug_control_focus(w, cx, "field:sample.greeting"))
        .expect("greeting focus handle");
    assert!(f.visual.update(|w, _| focus_before.is_focused(w)));

    let after = draw_n(&mut f.visual, 10);
    assert!(
        polite_texts(&after).is_empty(),
        "ten redraws must not produce a second toast announcement: {:?}",
        polite_texts(&after)
    );
    assert_eq!(
        f.visual
            .update(|w, cx| yard_shell::toast_waiting_count(w, cx)),
        0
    );
    assert_eq!(
        f.visual.read(yard_settings::debug_write_count),
        writes_before,
        "ten redraws must not write settings"
    );
    assert_eq!(f.bytes(), bytes_before);
    assert!(
        f.visual.update(|w, _| focus_before.is_focused(w)),
        "ten redraws must not move focus"
    );
    assert_eq!(
        f.visual
            .update(|window, cx| yard_shell::open_pages(window, cx)),
        pages_before
    );
    let tree = f.tree();
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "settings-nav:app:sample",
            Role::ListBoxOption
        )
        .is_selected(),
        Some(true),
        "ten redraws must not change the selected settings page"
    );
}

#[gpui::test]
fn hidden_settings_tab_shows_new_value_on_return_and_announces_once(cx: &mut TestAppContext) {
    let other_slot = Rc::new(RefCell::new(None));
    let other_init = other_slot.clone();
    let mut f = Fixture::with(
        cx,
        r#"{"sample":{"greeting":"initial","folders":["old"]}}"#,
        move |cx| {
            register_other_page(&other_init, cx);
            yard_settings::watch(cx);
        },
    );
    let other_ext = other_slot.borrow().clone().unwrap();
    f.open();
    click(&mut f.visual, "settings-nav:app:sample");

    let gate = f
        .visual
        .update(|_, cx| yard_settings::hold_writes(cx).unwrap());
    focus(&mut f.visual, "field:sample.greeting");
    f.visual.simulate_keystrokes(support::ALL);
    f.visual.simulate_input("REFUSED-while-hidden");
    f.visual.simulate_keystrokes("enter");
    f.visual.run_until_parked();

    f.visual
        .update(|w, cx| other_ext.open_page(w, cx, "other.tab"));
    draw_n(&mut f.visual, 3);
    assert!(!f.visual.update(|w, cx| yard_shell::page_is_visible(
        w,
        cx,
        "settings_editor.settings"
    )));

    f.a11y_frames.record_pending(&mut f.visual);
    f.a11y_frames.drain();
    f.visual.update(|_, cx| gate.release(cx));
    f.a11y_frames.step_executor(&mut f.visual);
    f.a11y_frames.draw(&mut f.visual, 3);
    let hidden_frames = f.a11y_frames.drain();

    fs::write(
        &f.path,
        r#"{"sample":{"greeting":"initial","folders":["updated-while-hidden"]}}"#,
    )
    .unwrap();
    f.visual.executor().advance_clock(Duration::from_secs(2));
    f.visual.run_until_parked();
    let hidden_reload_frames = draw_n(&mut f.visual, 3);

    let return_frames = click_collect(&mut f.visual, "page-tab:settings_editor.settings");
    let extra_frames = draw_n(&mut f.visual, 3);

    let all_polite: Vec<String> = polite_texts(&hidden_frames)
        .into_iter()
        .chain(polite_texts(&hidden_reload_frames))
        .chain(polite_texts(&return_frames))
        .chain(polite_texts(&extra_frames))
        .collect();
    let refusal_count = all_polite
        .iter()
        .filter(|text| text.contains(support::GREETING_ERROR))
        .count();
    assert_eq!(
        refusal_count, 1,
        "each announcement must be shown once across hidden completion, return, and redraw: {all_polite:?}"
    );
    let tree = f.tree();
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "item:sample.folders:0",
            Role::TextInput
        )
        .value(),
        Some("updated-while-hidden"),
        "returning to the hidden Settings tab must show the changed value"
    );
}

#[gpui::test]
fn two_windows_keep_drafts_errors_search_focus_and_toasts_separate(cx: &mut TestAppContext) {
    let f = Fixture::new(cx, r#"{"sample":{"greeting":"saved"}}"#);
    let win_a = f.window;
    let win_b = open_second_window(cx);

    let mut va = VisualTestContext::from_window(win_a.into(), cx);
    va.update(|w, _| w.activate_window());
    va.dispatch_action(settings_editor::Open);
    draw_n(&mut va, 3);
    click(&mut va, "settings-nav:app:sample");
    drop(va);

    let mut vb = VisualTestContext::from_window(win_b.into(), cx);
    vb.update(|w, _| w.activate_window());
    vb.dispatch_action(settings_editor::Open);
    draw_n(&mut vb, 3);
    click(&mut vb, "settings-nav:app:sample");
    drop(vb);

    let mut va = VisualTestContext::from_window(win_a.into(), cx);
    va.update(|w, _| w.activate_window());
    edit(&mut va, "field:sample.greeting", "REFUSED-win-a");
    focus(&mut va, "add:sample.folders");
    va.simulate_keystrokes("enter");
    draw_n(&mut va, 3);
    focus(&mut va, "draft:sample.folders");
    va.simulate_input("draft-win-a");
    draw_n(&mut va, 3);
    focus(&mut va, "settings-search");
    va.simulate_input("greeting");
    draw_n(&mut va, 3);
    drop(va);

    let mut vb = VisualTestContext::from_window(win_b.into(), cx);
    vb.update(|w, _| w.activate_window());
    draw_n(&mut vb, 3);
    assert!(
        vb.debug_bounds("draft:sample.folders").is_none(),
        "draft in window A must not appear in window B"
    );
    let tree_b = support::a11y::draw_tree(&mut vb);
    assert_eq!(
        node_at(&mut vb, &tree_b, "settings-search", Role::TextInput).value(),
        Some(""),
        "search in window A must not affect window B"
    );
    let greeting_b = node_at(&mut vb, &tree_b, "field:sample.greeting", Role::TextInput);
    assert_eq!(greeting_b.value(), Some("saved"));
    assert_eq!(greeting_b.invalid(), None);
    focus(&mut vb, "settings-nav:app:sample");
    drop(vb);

    let mut va = VisualTestContext::from_window(win_a.into(), cx);
    va.update(|w, _| w.activate_window());
    focus(&mut va, "settings-nav:app:sample");
    va.dispatch_action(settings_editor::Open);
    draw_n(&mut va, 3);
    assert!(va.update(|w, cx| {
        settings_editor::debug_control_focus(w, cx, "settings-search")
            .unwrap()
            .is_focused(w)
    }));
    focus(&mut va, "settings-search");
    va.simulate_keystrokes(support::ALL);
    va.simulate_keystrokes("backspace");
    draw_n(&mut va, 3);
    assert!(va.debug_bounds("draft:sample.folders").is_some());
    drop(va);

    let mut vb = VisualTestContext::from_window(win_b.into(), cx);
    assert!(
        !vb.update(|w, cx| {
            settings_editor::debug_control_focus(w, cx, "settings-search")
                .unwrap()
                .is_focused(w)
        }),
        "Open in window A must not focus window B's search field"
    );
    drop(vb);

    let mut va = VisualTestContext::from_window(win_a.into(), cx);
    va.update(|w, _| w.activate_window());
    // Dismiss earlier refusal toasts (edit and blur) so the reset toast renders immediately.
    for _ in 0..5 {
        if !va.update(|w, cx| yard_shell::has_toast(w, cx)) {
            break;
        }
        click(&mut va, "TOAST-DISMISS");
    }
    let frames_a = click_collect(&mut va, "reset:sample.greeting");
    assert!(va.update(|w, cx| yard_shell::has_toast(w, cx)));
    assert!(
        frames_a
            .iter()
            .flat_map(|t| &t.nodes)
            .filter(|(_, n)| n.live().is_some())
            .any(|(_, n)| {
                n.label()
                    .or(n.value())
                    .is_some_and(|t| t.contains("Greeting reset to default"))
            }),
        "reset toast live node must appear in window A"
    );
    drop(va);

    let mut vb = VisualTestContext::from_window(win_b.into(), cx);
    let frames_b = draw_n(&mut vb, 3);
    assert!(
        !vb.update(|w, cx| yard_shell::has_toast(w, cx)),
        "reset pressed in window A must not show a toast in window B"
    );
    assert_eq!(vb.update(|w, cx| yard_shell::toast_waiting_count(w, cx)), 0);
    assert!(
        frames_b.iter().flat_map(|t| &t.nodes).all(|(_, n)| {
            !n.label()
                .or(n.value())
                .is_some_and(|t| t.contains("Greeting reset to default"))
        }),
        "reset toast text must not appear in window B"
    );
    assert!(
        polite_texts(&frames_b).is_empty(),
        "reset pressed in window A must not announce in window B: {:?}",
        polite_texts(&frames_b)
    );
    drop(vb);
    drop(f);
}

#[gpui::test]
fn late_field_write_completion_after_page_closes_persists_cleanly(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r#"{"sample":{"greeting":"before"}}"#);
    f.open();
    click(&mut f.visual, "settings-nav:app:sample");

    let gate = f
        .visual
        .update(|_, cx| yard_settings::hold_writes(cx).unwrap());
    edit(
        &mut f.visual,
        "field:sample.greeting",
        "written-after-close",
    );
    assert_eq!(f.json()["sample"]["greeting"], "before");

    f.visual.dispatch_action(yard_shell::ClosePage);
    draw_n(&mut f.visual, 3);
    assert!(
        f.visual
            .update(|window, cx| yard_shell::open_pages(window, cx))
            .is_empty()
    );

    f.visual.update(|_, cx| gate.release(cx));
    draw_n(&mut f.visual, 3);
    assert_eq!(f.json()["sample"]["greeting"], "written-after-close");

    f.open();
    click(&mut f.visual, "settings-nav:app:sample");
    let tree = f.tree();
    let input = node_at(
        &mut f.visual,
        &tree,
        "field:sample.greeting",
        Role::TextInput,
    );
    assert_eq!(input.value(), Some("written-after-close"));
    assert_eq!(input.invalid(), None);
}

#[gpui::test]
fn late_refused_write_completion_after_page_closes_leaves_disk_and_reopen_clean(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::new(cx, r#"{"sample":{"greeting":"before"}}"#);
    f.open();
    click(&mut f.visual, "settings-nav:app:sample");

    let gate = f
        .visual
        .update(|_, cx| yard_settings::hold_writes(cx).unwrap());
    edit(
        &mut f.visual,
        "field:sample.greeting",
        "REFUSED-after-close",
    );

    f.visual.dispatch_action(yard_shell::ClosePage);
    draw_n(&mut f.visual, 3);
    assert!(
        f.visual
            .update(|window, cx| yard_shell::open_pages(window, cx))
            .is_empty()
    );

    f.visual.update(|_, cx| gate.release(cx));
    draw_n(&mut f.visual, 3);
    assert_eq!(f.json()["sample"]["greeting"], "before");

    f.open();
    click(&mut f.visual, "settings-nav:app:sample");
    let tree = f.tree();
    let input = node_at(
        &mut f.visual,
        &tree,
        "field:sample.greeting",
        Role::TextInput,
    );
    // Shell caches closed page views, so the refused draft and error remain on reopen.
    assert_eq!(input.value(), Some("REFUSED-after-close"));
    assert_eq!(input.invalid(), Some(Invalid::True));
}

#[gpui::test]
fn list_reorder_and_remove_while_an_item_has_refused_text(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r#"{"sample":{"folders":["one","two","three"]}}"#);
    f.open();
    click(&mut f.visual, "settings-nav:app:sample");

    edit(&mut f.visual, "item:sample.folders:0", " ");
    let tree = f.tree();
    let first = node_at(
        &mut f.visual,
        &tree,
        "item:sample.folders:0",
        Role::TextInput,
    );
    assert_eq!(first.value(), Some(" "));
    assert_eq!(first.invalid(), Some(Invalid::True));

    focus(&mut f.visual, "move-down:sample.folders:0");
    f.visual.simulate_keystrokes("enter");
    draw_n(&mut f.visual, 3);
    assert_eq!(
        f.json()["sample"]["folders"],
        json!(["two", "one", "three"]),
        "reorder commits the saved array order"
    );
    let tree = f.tree();
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "item:sample.folders:0",
            Role::TextInput
        )
        .value(),
        Some("two"),
        "after reorder replaces item 0's published value, the input shows the published value"
    );
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "item:sample.folders:1",
            Role::TextInput
        )
        .value(),
        Some("one")
    );
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "item:sample.folders:0",
            Role::TextInput
        )
        .invalid(),
        None
    );

    edit(&mut f.visual, "item:sample.folders:0", " ");
    let tree = f.tree();
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "item:sample.folders:0",
            Role::TextInput
        )
        .invalid(),
        Some(Invalid::True)
    );
    focus(&mut f.visual, "remove:sample.folders:1");
    f.visual.simulate_keystrokes("enter");
    draw_n(&mut f.visual, 3);
    assert_eq!(f.json()["sample"]["folders"], json!(["two", "three"]));
    let tree = f.tree();
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "item:sample.folders:0",
            Role::TextInput
        )
        .value(),
        Some("two"),
        "removing a sibling changes the field value and resets item 0 to its published text"
    );
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "item:sample.folders:0",
            Role::TextInput
        )
        .invalid(),
        None,
        "a successful sibling remove clears the field-level error"
    );
}

#[gpui::test]
fn renaming_a_map_entry_moves_its_value_and_updates_following_edits(cx: &mut TestAppContext) {
    let mut f = Fixture::new(
        cx,
        r##"{"sample":{"colours":{"first":"#112233","second":"#445566"}}}"##,
    );
    f.open();
    click(&mut f.visual, "settings-nav:app:sample");

    edit(&mut f.visual, "key:sample.colours:first", "renamed");
    assert_eq!(
        f.json()["sample"]["colours"],
        json!({"renamed":"#112233","second":"#445566"})
    );
    assert!(f.visual.debug_bounds("key:sample.colours:first").is_none());
    let tree = f.tree();
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "key:sample.colours:renamed",
            Role::TextInput
        )
        .value(),
        Some("renamed")
    );
    assert_eq!(
        node_at(
            &mut f.visual,
            &tree,
            "value:sample.colours:renamed",
            Role::TextInput
        )
        .value(),
        Some("#112233")
    );

    edit(&mut f.visual, "value:sample.colours:renamed", "#abcdef");
    assert_eq!(
        f.json()["sample"]["colours"],
        json!({"renamed":"#abcdef","second":"#445566"})
    );

    edit(&mut f.visual, "key:sample.colours:renamed", "a.b:0/c");
    assert_eq!(
        f.json()["sample"]["colours"],
        json!({"a.b:0/c":"#abcdef","second":"#445566"})
    );
    assert!(
        f.visual
            .debug_bounds("value:sample.colours:a.b:0/c")
            .is_some()
    );
    focus(&mut f.visual, "remove:sample.colours:a.b:0/c");
    f.visual.simulate_keystrokes("enter");
    draw_n(&mut f.visual, 3);
    assert_eq!(f.json()["sample"]["colours"], json!({"second":"#445566"}));
}
