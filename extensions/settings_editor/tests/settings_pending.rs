#[path = "support/groups.rs"]
mod groups;

use gpui::{
    AppContext, IntoElement, MouseButton, MouseUpEvent, PlatformInput, Role, TestAppContext,
};
use groups::{
    Fixture,
    contracts::{ALL, GREETING_ERROR, Sample, assert_native_focus},
    node_at,
};
use serde_json::json;
use std::{cell::Cell, rc::Rc};
use yard_i18n::LanguageSettings;

const SAMPLE: &str = "settings-nav:app:sample";
const GREETING: &str = "field:sample.greeting";

fn sample(cx: &mut TestAppContext, bytes: &str) -> Fixture {
    let mut f = Fixture::new(cx, bytes);
    f.open();
    f.click(SAMPLE);
    f
}

fn assert_saved(f: &Fixture, greeting: &str) {
    assert_eq!(f.json()["sample"]["greeting"], greeting);
    f.visual
        .read(|cx| assert_eq!(yard_settings::get::<Sample>(cx).greeting, greeting));
}

fn queue_greetings(cx: &mut TestAppContext, second: &str) -> (Fixture, yard_settings::WriteGate) {
    let mut f = sample(cx, r#"{"sample":{"greeting":"initial"}}"#);
    let gate = f
        .visual
        .update(|_, cx| yard_settings::hold_writes(cx).unwrap());
    f.edit_with_keyboard(GREETING, "accepted");
    f.edit_with_keyboard(GREETING, second);
    assert_saved(&f, "initial");
    assert_native_focus(&mut f, GREETING);
    (f, gate)
}

// A later observer can release the button after Settings sees the publication
// but before GPUI replaces the painted frame that received the press.
fn click_across_publication(
    f: &mut Fixture,
    selector: &'static str,
    publish: impl FnOnce(&mut gpui::App),
) -> Sample {
    let position = f.visual.debug_bounds(selector).unwrap().center();
    f.visual
        .simulate_mouse_down(position, MouseButton::Left, Default::default());
    let window = f.window.into();
    let mut release = Some(PlatformInput::MouseUp(MouseUpEvent {
        position,
        button: MouseButton::Left,
        modifiers: Default::default(),
        click_count: 1,
    }));
    let first = Rc::new(Cell::new(None));
    let published = first.clone();
    let _observer = f.visual.update(|_, cx| {
        yard_settings::observe::<Sample>(cx, move |cx| {
            if let Some(event) = release.take() {
                published.set(Some(yard_settings::get::<Sample>(cx).clone()));
                cx.update_window(window, |_, window, cx| window.dispatch_event(event, cx))
                    .unwrap();
            }
        })
    });
    f.visual.update(|_, cx| publish(cx));
    f.draw();
    first.take().expect("publication during click")
}

#[gpui::test]
fn confirming_after_an_outside_map_change_never_saves_an_empty_pair(cx: &mut TestAppContext) {
    let mut f = sample(cx, r##"{"sample":{"colours":{"blue":"#0000ff"}}}"##);
    f.click("add:sample.colours");
    f.edit("new-key:sample.colours", "red");
    f.edit("new-value:sample.colours", "#ff0000");
    let outside = click_across_publication(&mut f, "confirm-add:sample.colours", |cx| {
        yard_settings::write_value(cx, "sample", "colours", json!({"blue":"#123456"})).detach();
    });
    assert_eq!(outside.colours["blue"], "#123456");
    let colours = &f.json()["sample"]["colours"];
    assert_eq!(colours["blue"], "#123456");
    assert!(
        colours
            .as_object()
            .unwrap()
            .iter()
            .all(|(key, value)| !key.is_empty() && value != ""),
        "{colours}"
    );
}

#[gpui::test]
fn leaving_during_the_first_publication_keeps_the_second_greeting(cx: &mut TestAppContext) {
    let (mut f, gate) = queue_greetings(cx, "newest");
    let first = click_across_publication(&mut f, "settings-nav:general", |cx| gate.release(cx));
    assert_eq!(first.greeting, "accepted");
    assert_native_focus(&mut f, "settings-nav:general");
    assert_saved(&f, "newest");
    f.click(SAMPLE);
    groups::text_at(&mut f, GREETING, "newest");
}

#[gpui::test]
fn a_hidden_refusal_never_marks_the_accepted_greeting_invalid(cx: &mut TestAppContext) {
    let (mut f, gate) = queue_greetings(cx, "REFUSED-next");
    f.visual.update(|window, cx| {
        f.ext.register_page(
            cx,
            yard_shell::Page::new("sample.other").title("Other"),
            |_, cx| cx.new(|_| gpui::Empty).into(),
        );
        f.ext.open_page(window, cx, "sample.other");
    });
    f.draw();
    f.visual.update(|window, cx| {
        assert!(yard_shell::page_is_visible(window, cx, "sample.other"));
        gate.release(cx);
    });
    f.draw();
    assert_saved(&f, "accepted");
    f.click("page-tab:settings_editor.settings");
    let tree = f.tree();
    let input = node_at(&mut f, &tree, GREETING, Role::TextInput);
    let refused = input.value() == Some("REFUSED-next");
    if !refused {
        assert_eq!(input.value(), Some("accepted"));
        assert_eq!(input.invalid(), None);
    }
    assert_eq!(
        input
            .description()
            .is_some_and(|d| d.contains(GREETING_ERROR)),
        refused
    );
}

fn publish_greeting(f: &mut Fixture, text: &str) {
    f.visual
        .update(|_, cx| yard_settings::write_value(cx, "sample", "greeting", json!(text)))
        .detach();
    f.draw();
    assert_saved(f, text);
}

#[gpui::test]
fn a_section_described_while_opening_settings_tracks_later_publications(cx: &mut TestAppContext) {
    let mut f = Fixture::without_app_section(cx);
    let ext = f.ext.clone();
    f.visual.update(|window, cx| {
        // Dispatch defers Open, so queue both schema changes around it in the same update.
        cx.defer(|cx| {
            assert!(yard_settings::update_described_schema::<LanguageSettings>(
                cx,
                |schema| {
                    schema.insert("title".into(), json!("Languages"));
                    true
                }
            ));
        });
        window.dispatch_action(Box::new(settings_editor::Open), cx);
        cx.defer(move |cx| ext.register_editable_settings::<Sample>(cx));
    });
    f.draw();
    f.click(SAMPLE);
    groups::text_at(&mut f, GREETING, "hello");
    publish_greeting(&mut f, "updated");
    groups::text_at(&mut f, GREETING, "updated");
}

#[gpui::test]
fn described_sections_listener_follows_late_sections_until_dropped(cx: &mut TestAppContext) {
    let mut f = Fixture::without_app_section(cx);
    let seen = Rc::new(Cell::new(None));
    let changes = seen.clone();
    let listener = f.visual.update(|_, cx| {
        yard_settings::observe_described_sections(cx, move |cx| {
            changes.set(Some(yard_settings::get::<Sample>(cx).greeting.clone()));
        })
    });
    f.visual
        .update(|_, cx| f.ext.register_editable_settings::<Sample>(cx));
    assert_eq!(seen.take().as_deref(), Some("hello"));
    publish_greeting(&mut f, "updated");
    assert_eq!(seen.take().as_deref(), Some("updated"));
    drop(listener);
    publish_greeting(&mut f, "after drop");
    assert_eq!(seen.take(), None);
}

#[gpui::test]
fn confirming_an_unchanged_row_keeps_the_addition_until_it_is_confirmed(cx: &mut TestAppContext) {
    let mut f = sample(cx, r#"{"sample":{"folders":["one","two"]}}"#);
    f.focus("add:sample.folders");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert_native_focus(&mut f, "draft:sample.folders");
    f.visual.simulate_input("half");
    f.focus("item:sample.folders:0");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert_eq!(f.json()["sample"]["folders"], json!(["one", "two"]));
    groups::text_at(&mut f, "draft:sample.folders", "half");
    f.focus("draft:sample.folders");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert_eq!(f.json()["sample"]["folders"], json!(["one", "two", "half"]));
    assert!(f.visual.debug_bounds("draft:sample.folders").is_none());
}

fn hold_writes(f: &mut Fixture) -> yard_settings::WriteGate {
    f.visual
        .update(|_, cx| yard_settings::hold_writes(cx).unwrap())
}

#[gpui::test]
fn confirming_after_a_reorder_preserves_the_moved_item_and_pending_edit(cx: &mut TestAppContext) {
    let mut f = sample(cx, r#"{"sample":{"folders":["one","two","three"]}}"#);
    // Each write captures the gate installed when it is queued.
    let reorder = hold_writes(&mut f);
    f.focus("move-down:sample.folders:0");
    f.visual.simulate_keystrokes("enter");
    let edit = hold_writes(&mut f);
    f.edit_with_keyboard("item:sample.folders:2", "edited");
    f.visual.update(|_, cx| reorder.release(cx));
    f.draw();
    assert_eq!(
        f.json()["sample"]["folders"],
        json!(["two", "one", "three"])
    );
    let tree = f.tree();
    let mut row = |id| node_at(&mut f, &tree, id, Role::TextInput).value().unwrap();
    assert_eq!(row("item:sample.folders:2"), "edited");
    let first = row("item:sample.folders:0");
    f.focus("item:sample.folders:0");
    f.visual.simulate_keystrokes("enter");
    f.visual.update(|_, cx| edit.release(cx));
    f.draw();
    assert_eq!(
        f.json()["sample"]["folders"],
        json!(["two", "one", "edited"]),
        "Enter on the first row showing {first:?} must preserve the reordered folders"
    );
    assert_eq!(first, "two");
}

#[gpui::test]
fn half_typed_list_item_moves_with_its_item_between_pending_writes(cx: &mut TestAppContext) {
    let mut f = sample(cx, r#"{"sample":{"folders":["one","two","three"]}}"#);
    let reorder = hold_writes(&mut f);
    f.focus("move-down:sample.folders:1");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    let edit = hold_writes(&mut f);
    f.edit_with_keyboard("item:sample.folders:0", "edited one");
    f.focus("item:sample.folders:2");
    f.visual.simulate_keystrokes(ALL);
    f.visual.simulate_input("half typed three");
    f.draw();
    let before = f.tree();
    assert_eq!(
        node_at(&mut f, &before, "item:sample.folders:2", Role::TextInput).value(),
        Some("half typed three")
    );
    assert_eq!(
        f.json()["sample"]["folders"],
        json!(["one", "two", "three"])
    );

    f.visual.update(|_, cx| reorder.release(cx));
    f.draw();
    assert_eq!(
        f.json()["sample"]["folders"],
        json!(["one", "three", "two"])
    );
    let tree = f.tree();
    let moved = node_at(&mut f, &tree, "item:sample.folders:1", Role::TextInput)
        .value()
        .map(str::to_owned);
    let displaced = node_at(&mut f, &tree, "item:sample.folders:2", Role::TextInput)
        .value()
        .map(str::to_owned);
    f.visual.update(|_, cx| edit.release(cx));
    f.draw();
    assert_eq!(
        (moved.as_deref(), displaced.as_deref()),
        (Some("half typed three"), Some("two")),
        "the unsaved text follows three from row 2 to row 1 while the second write is held"
    );
}

#[gpui::test]
fn leaving_a_string_field_commits_a_draft_allowed_by_new_choices(cx: &mut TestAppContext) {
    let mut f = sample(cx, r#"{"sample":{"greeting":"hello"}}"#);
    f.focus(GREETING);
    f.visual.simulate_keystrokes(ALL);
    f.visual.simulate_input("welcome");
    let position = f
        .visual
        .debug_bounds("settings-nav:general")
        .unwrap()
        .center();
    f.visual
        .simulate_mouse_down(position, MouseButton::Left, Default::default());
    assert_native_focus(&mut f, GREETING);
    let window = f.window.into();
    // Release over the same painted row after the schema observers have run.
    f.visual.update(|_, cx| {
        assert!(yard_settings::update_described_schema::<Sample>(
            cx,
            |schema| {
                schema
                    .as_object_mut()
                    .unwrap()
                    .get_mut("properties")
                    .unwrap()["greeting"]["enum"] = json!(["hello", "welcome"]);
                true
            }
        ));
        cx.defer(move |cx| {
            let event = PlatformInput::MouseUp(MouseUpEvent {
                position,
                button: MouseButton::Left,
                modifiers: Default::default(),
                click_count: 1,
            });
            cx.update_window(window, |_, window, cx| window.dispatch_event(event, cx))
                .unwrap();
        });
    });
    f.draw();
    assert_native_focus(&mut f, "settings-nav:general");
    assert_saved(&f, "welcome");
}

fn finish_before_redraw(
    f: &mut Fixture,
    button: &'static str,
    previous: &str,
    expected: &str,
    before: impl FnOnce(&mut gpui::App),
) {
    let gate = hold_writes(f);
    f.click(button);
    let old = f
        .visual
        .update(|w, cx| settings_editor::debug_control_focus(w, cx, previous).unwrap());
    // TestAppContext normally draws after every publication. Paint the shell
    // explicitly only once the write and its completion callback have run.
    f.visual.skip_drawing();
    f.visual.update(|_, cx| {
        before(cx);
        gate.release(cx);
    });
    f.visual.run_until_parked();
    assert!(f.visual.update(|w, cx| yard_shell::has_toast(w, cx)));
    let (size, at_completion) = f.visual.update(|w, cx| (w.viewport_size(), w.focused(cx)));
    f.visual.draw(gpui::Point::default(), size, |window, _| {
        window
            .root::<yard_shell::Shell>()
            .flatten()
            .unwrap()
            .into_element()
    });
    assert!(f.json().get("sample").is_none());
    // Read focus before GPUI's next automatic (empty) draw drops the shell's focus path.
    let (focused, target) = f.visual.update(|w, cx| {
        w.simulate_next_frame(cx);
        let target =
            settings_editor::debug_control_focus(w, cx, expected).expect("rendered target");
        (w.focused(cx), target)
    });
    assert_eq!(
        focused,
        Some(target),
        "expected {expected} after redraw, previous {previous} was {old:?}, focus at completion was {at_completion:?}"
    );
}

fn sample_without_a11y(cx: &mut TestAppContext, bytes: &str) -> Fixture {
    cx.disable_accessibility();
    sample(cx, bytes)
}

#[gpui::test]
fn resetting_to_an_empty_map_before_redraw_focuses_add(cx: &mut TestAppContext) {
    let mut f = sample_without_a11y(cx, r##"{"sample":{"colours":{"red":"#f00"}}}"##);
    finish_before_redraw(
        &mut f,
        "reset:sample.colours",
        "value:sample.colours:red",
        "add:sample.colours",
        |_| {},
    );
}

#[gpui::test]
fn resetting_an_empty_list_before_redraw_focuses_the_first_default_item(cx: &mut TestAppContext) {
    let mut f = sample_without_a11y(cx, r#"{"sample":{"folders":[]}}"#);
    finish_before_redraw(
        &mut f,
        "reset:sample.folders",
        "add:sample.folders",
        "item:sample.folders:0",
        |_| {},
    );
}

#[gpui::test]
fn repair_before_redraw_focuses_the_section_after_a_page_is_inserted(cx: &mut TestAppContext) {
    let mut f = sample_without_a11y(cx, r#"{"sample":{"folders":42}}"#);
    f.click("repair-section:sample");
    assert!(
        f.visual
            .debug_bounds("settings-nav:accessibility")
            .is_none()
    );
    finish_before_redraw(
        &mut f,
        "repair-confirm",
        SAMPLE,
        SAMPLE,
        yard_ui::register_accessibility_setting,
    );
    assert!(f.visual.update(|w, cx| {
        settings_editor::debug_control_focus(w, cx, "settings-nav:accessibility").is_some()
    }));
}

#[gpui::test]
fn advanced_stays_closed_after_searching_for_another_appearance_field(cx: &mut TestAppContext) {
    let mut f = groups::fixture(cx, r#"{"theme":{"color_customizations":{}}}"#);
    f.open();
    f.click("settings-nav:appearance");
    let advanced = "settings-advanced:appearance.advanced";
    let expanded = |f: &mut Fixture| {
        let tree = f.tree();
        node_at(f, &tree, advanced, Role::Button)
            .is_expanded()
            .unwrap()
    };
    assert!(expanded(&mut f));
    f.click(advanced);
    assert!(!expanded(&mut f));
    f.search("theme.mode");
    assert!(f.visual.debug_bounds("field:theme.mode").is_some());
    assert!(f.visual.debug_bounds(advanced).is_none());
    f.search("");
    assert!(!expanded(&mut f));
}
