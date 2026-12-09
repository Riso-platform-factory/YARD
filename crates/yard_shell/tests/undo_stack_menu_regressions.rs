#![cfg(feature = "dev")]
//! undo-stack (#73) part C: regression tests from the two part C reviews.
//!
//! - Availability follows the focus tree as last drawn, even when a focused element moves
//!   between bound parts without a focus change.
//! - The Redo key with an empty redo branch still breaks the open group.
//! - One pair of commands (`yard::Undo`, `yard::Redo`) everywhere: the text controls' context
//!   menu, the drawn Edit menu, and a user's old `text_input::*` / `text_area::*` bindings.
//! - The English-only phrase shown in a Vietnamese UI through the drawn menu.
//! - `bind_undo_target`'s focus-out breaks an open keyed group.
//! - IME composition disables Undo and Redo without falling through to an enclosing stack.

mod undo_stack_support;

use gpui::{
    AnyWindowHandle, App, AppContext, Context, Entity, EntityInputHandler, FocusHandle, Focusable,
    Global, InteractiveElement, IntoElement, Keystroke, Modifiers, MouseButton, ParentElement,
    Render, Styled, Subscription, TestAppContext, VisualTestContext, Window, WindowId, div, px,
    size,
};
use serde_json::json;
use std::{collections::HashMap, fs};
use undo_stack_support::{Doc, FakeClock, add_keyed, items};
use yard_shell::{Extension, Redo, Undo, UndoStack};
use yard_test::{TestApp, press_key};
use yard_ui::{Menu, TextArea, TextInput};

#[cfg(target_os = "macos")]
const UNDO_KEY: &str = "cmd-z";
#[cfg(not(target_os = "macos"))]
const UNDO_KEY: &str = "ctrl-z";

#[cfg(target_os = "macos")]
const REDO_KEYS: &[&str] = &["cmd-shift-z"];
#[cfg(not(target_os = "macos"))]
const REDO_KEYS: &[&str] = &["ctrl-y", "ctrl-shift-z"];

const APP_EN: &str = r#"{
  "menu.edit": "Edit",
  "menu.undo": "Undo",
  "menu.redo": "Redo"
}"#;

const APP_VI: &str = r#"{
  "menu.edit": "Sửa",
  "menu.undo": "Hoàn tác",
  "menu.redo": "Làm lại"
}"#;

const NOTES_EN: &str = r#"{
  "list.add_item.undo": "Undo Add Item",
  "list.add_item.redo": "Redo Add Item",
  "list.english_only.undo": "Undo English Only",
  "list.english_only.redo": "Redo English Only"
}"#;

const NOTES_VI: &str = r#"{
  "list.add_item.undo": "Hoàn tác Thêm mục",
  "list.add_item.redo": "Làm lại Thêm mục"
}"#;

fn test_menus(_product: &yard_product::Product, cx: &App) -> Vec<gpui::Menu> {
    vec![
        gpui::Menu::new(yard_i18n::t(cx, "app.menu.edit")).items(vec![
            gpui::MenuItem::os_action(
                yard_i18n::t(cx, "app.menu.undo"),
                Undo,
                gpui::OsAction::Undo,
            ),
            gpui::MenuItem::os_action(
                yard_i18n::t(cx, "app.menu.redo"),
                Redo,
                gpui::OsAction::Redo,
            ),
        ]),
    ]
}

struct RegView {
    scope_a: FocusHandle,
    scope_b: FocusHandle,
    mover: FocusHandle,
    outside: FocusHandle,
    in_b: bool,
    input: Entity<TextInput>,
    area: Entity<TextArea>,
    _bindings: Vec<Subscription>,
}

impl Render for RegView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mover = div()
            .id("reg-mover")
            .track_focus(&self.mover)
            .h(px(24.))
            .w(px(120.))
            .child("Mover");
        let mut a = div()
            .id("reg-scope-a")
            .track_focus(&self.scope_a)
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .debug_selector(|| "reg-input".into())
                    .w(px(240.))
                    .child(self.input.clone()),
            )
            .child(
                div()
                    .debug_selector(|| "reg-area".into())
                    .w(px(240.))
                    .child(self.area.clone()),
            );
        let mut b = div()
            .id("reg-scope-b")
            .track_focus(&self.scope_b)
            .h(px(24.))
            .w(px(120.))
            .child("Scope B");
        if self.in_b {
            b = b.child(mover);
        } else {
            a = a.child(mover);
        }
        div()
            .size_full()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(a)
            .child(b)
            .child(
                div()
                    .id("reg-outside")
                    .track_focus(&self.outside)
                    .h(px(24.))
                    .w(px(120.))
                    .child("Outside"),
            )
    }
}

#[derive(Clone)]
struct Handles {
    view: Entity<RegView>,
    scope_a: FocusHandle,
    _scope_b: FocusHandle,
    mover: FocusHandle,
    outside: FocusHandle,
    stack_a: Entity<UndoStack<Doc>>,
    stack_b: Entity<UndoStack<Doc>>,
    clock: FakeClock,
    input: Entity<TextInput>,
    area: Entity<TextArea>,
}

#[derive(Default)]
struct Mounted(HashMap<WindowId, Handles>);

impl Global for Mounted {}

fn regress_init(cx: &mut App, ext: &Extension) {
    ext.register_strings(cx, "en", NOTES_EN).unwrap();
    ext.register_strings(cx, "vi", NOTES_VI).unwrap();
    let extension = ext.clone();
    ext.register(cx, "regress.view", &[], move |_, _, window, cx| {
        let scope_a = cx.focus_handle().tab_stop(true);
        let scope_b = cx.focus_handle().tab_stop(true);
        let mover = cx.focus_handle().tab_stop(true);
        let outside = cx.focus_handle().tab_stop(true);
        let clock = FakeClock::default();
        let stack_a = cx.new(|_| UndoStack::with_clock("a", Doc::default(), clock.reader()));
        let stack_b = cx.new(|_| UndoStack::with_clock("b", Doc::default(), clock.reader()));
        let bindings = vec![
            extension.bind_undo_target(window, cx, &scope_a, &stack_a),
            extension.bind_undo_target(window, cx, &scope_b, &stack_b),
        ];
        let input = cx.new(|cx| TextInput::new(window, cx));
        let area = cx.new(|cx| TextArea::new(window, cx));
        let view = cx.new(|cx| {
            cx.observe(&stack_a, |_, _, cx| cx.notify()).detach();
            cx.observe(&stack_b, |_, _, cx| cx.notify()).detach();
            RegView {
                scope_a: scope_a.clone(),
                scope_b: scope_b.clone(),
                mover: mover.clone(),
                outside: outside.clone(),
                in_b: false,
                input: input.clone(),
                area: area.clone(),
                _bindings: bindings,
            }
        });
        cx.default_global::<Mounted>().0.insert(
            window.window_handle().window_id(),
            Handles {
                view: view.clone(),
                scope_a,
                _scope_b: scope_b,
                mover,
                outside,
                stack_a,
                stack_b,
                clock,
                input,
                area,
            },
        );
        view.into()
    });
    ext.place_root(cx, "regress-root", "regress.view");
}

fn boot(cx: &mut TestAppContext) -> (TestApp, VisualTestContext, Handles) {
    cx.update(|cx| {
        yard_i18n::register(cx, "app", "en", APP_EN).unwrap();
        yard_i18n::register(cx, "app", "vi", APP_VI).unwrap();
    });
    let app = TestApp::builder()
        .extension("regress", regress_init)
        .menus(test_menus)
        .settings(json!({}))
        .boot(cx);
    #[cfg(target_os = "macos")]
    cx.update(|cx| yard_shell::force_menu_bar(cx, true));
    let handle: AnyWindowHandle = app.window().into();
    cx.simulate_window_resize(handle, size(px(1000.), px(640.)));
    let mut visual = app.visual(cx);
    visual.update(|window, _| window.activate_window());
    draw(&mut visual);
    let handles = cx.read(|cx| {
        cx.global::<Mounted>()
            .0
            .get(&handle.window_id())
            .cloned()
            .expect("regress view mounted")
    });
    (app, visual, handles)
}

fn draw(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..2 {
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    }
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let at = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} was not drawn"))
        .center();
    visual.simulate_click(at, Modifiers::default());
    draw(visual);
}

fn right_click(visual: &mut VisualTestContext, selector: &'static str) {
    let at = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} was not drawn"))
        .center();
    visual.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
    visual.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
    draw(visual);
}

fn focus(visual: &mut VisualTestContext, handle: &FocusHandle) {
    visual.update(|window, cx| handle.focus(window, cx));
    draw(visual);
}

fn dismiss_menu(visual: &mut VisualTestContext) {
    for _ in 0..3 {
        if visual.debug_bounds("menu-surface").is_none() {
            break;
        }
        press_key(visual, "escape");
        draw(visual);
    }
    assert!(visual.debug_bounds("menu-surface").is_none());
}

/// `(label, enabled, shortcut hint)` of every row of the open menu.
type Row = (String, bool, Option<String>);

fn open_menu_rows(visual: &mut VisualTestContext) -> Vec<Row> {
    let (_, _, rows) =
        visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("a menu must be open"));
    rows.iter()
        .map(|(_, node)| {
            (
                node.label().unwrap_or_default().to_owned(),
                !node.is_disabled(),
                node.keyboard_shortcut().map(str::to_owned),
            )
        })
        .collect()
}

fn row_named(rows: &[Row], label: &str) -> Row {
    rows.iter()
        .find(|row| row.0 == label)
        .unwrap_or_else(|| panic!("no menu row {label:?} in {rows:?}"))
        .clone()
}

/// What the menus print for a key: the display form of its keystroke.
fn shown(visual: &mut VisualTestContext, key: &str) -> String {
    let key = key.to_owned();
    visual.update(move |_, cx| {
        Keystroke::parse_with_os(&key, cx.platform_info().os)
            .unwrap()
            .display(cx.platform_info().os)
            .to_string()
    })
}

/// The drawn Edit menu's Undo and Redo rows.
fn edit_menu_rows(visual: &mut VisualTestContext) -> (Row, Row) {
    click(visual, "app-menu-0");
    let rows = open_menu_rows(visual);
    dismiss_menu(visual);
    (rows[0].clone(), rows[1].clone())
}

fn availability(cx: &TestAppContext, visual: &mut VisualTestContext) -> (bool, bool) {
    let in_window = visual.update(|window, cx| {
        (
            window.is_action_available(&Undo, cx),
            window.is_action_available(&Redo, cx),
        )
    });
    let in_app = cx.update(|cx| (cx.is_action_available(&Undo), cx.is_action_available(&Redo)));
    assert_eq!(in_window, in_app, "window and app availability must agree");
    in_window
}

fn edit_keyed(
    visual: &mut VisualTestContext,
    stack: &Entity<UndoStack<Doc>>,
    label: &'static str,
    key: u64,
    item: &str,
) {
    visual.update(|_, cx| {
        stack.update(cx, |stack, cx| {
            add_keyed(stack, label, key, item);
            stack.sync(cx);
            cx.notify();
        });
    });
    draw(visual);
}

fn stack_items(visual: &VisualTestContext, stack: &Entity<UndoStack<Doc>>) -> Vec<String> {
    stack.read_with(visual, |stack, _| {
        items(stack).into_iter().map(str::to_owned).collect()
    })
}

fn input_text(visual: &VisualTestContext, handles: &Handles) -> String {
    handles
        .input
        .read_with(visual, |input, _| input.text().to_owned())
}

fn area_text(visual: &VisualTestContext, handles: &Handles) -> String {
    handles
        .area
        .read_with(visual, |area, _| area.text().to_owned())
}

fn load_user_keymap(cx: &mut TestAppContext, app: &TestApp, keymap: serde_json::Value) {
    let path = app.paths().keymap_file();
    fs::write(&path, serde_json::to_vec_pretty(&keymap).unwrap()).unwrap();
    let expected: usize = keymap
        .as_array()
        .unwrap()
        .iter()
        .map(|section| section["bindings"].as_object().unwrap().len())
        .sum();
    let loaded = cx.update(|cx| yard_keymap::load_user_keymap(cx, &path));
    assert_eq!(loaded, expected, "every user binding loads");
}

// 1. Availability is current (Codex finding 1).

#[gpui::test]
fn a_focused_handle_moved_between_bound_parts_in_an_idle_redraw_keeps_keys_and_availability_current(
    cx: &mut TestAppContext,
) {
    let (_app, mut visual, handles) = boot(cx);
    // Part A can only undo. Part B can only redo.
    edit_keyed(&mut visual, &handles.stack_a, "list.add_item", 1, "a1");
    edit_keyed(&mut visual, &handles.stack_b, "list.add_item", 1, "b1");
    visual.update(|_, cx| {
        handles.stack_b.update(cx, |stack, cx| {
            assert!(stack.undo());
            cx.notify();
        });
    });
    draw(&mut visual);

    focus(&mut visual, &handles.mover);
    assert_eq!(availability(cx, &mut visual), (true, false), "in part A");

    let move_to = |visual: &mut VisualTestContext, in_b: bool| {
        visual.update(|_, cx| {
            handles.view.update(cx, |view, cx| {
                view.in_b = in_b;
                cx.notify();
            });
        });
        // Only what GPUI draws on its own: no focus change, no stack change, no `draw` of ours.
        visual.run_until_parked();
    };

    move_to(&mut visual, true);
    assert!(
        visual.update(|window, _| handles.mover.is_focused(window)),
        "the focus never changed"
    );
    assert_eq!(
        availability(cx, &mut visual),
        (false, true),
        "the native menu agrees with part B after one idle redraw"
    );
    press_key(&mut visual, UNDO_KEY);
    visual.run_until_parked();
    assert_eq!(stack_items(&visual, &handles.stack_a), ["a1"]);
    assert!(stack_items(&visual, &handles.stack_b).is_empty());
    press_key(&mut visual, REDO_KEYS[0]);
    visual.run_until_parked();
    assert_eq!(
        stack_items(&visual, &handles.stack_b),
        ["b1"],
        "the Redo key reaches part B"
    );
    assert_eq!(stack_items(&visual, &handles.stack_a), ["a1"]);
    assert_eq!(availability(cx, &mut visual), (true, false));

    // Back to part A: B's Undo is available now, but the handle is in A again.
    move_to(&mut visual, false);
    assert_eq!(
        availability(cx, &mut visual),
        (true, false),
        "back in part A after one idle redraw"
    );
    press_key(&mut visual, REDO_KEYS[0]);
    visual.run_until_parked();
    assert_eq!(stack_items(&visual, &handles.stack_b), ["b1"]);
    press_key(&mut visual, UNDO_KEY);
    visual.run_until_parked();
    assert!(
        stack_items(&visual, &handles.stack_a).is_empty(),
        "the Undo key reaches part A"
    );
    assert_eq!(stack_items(&visual, &handles.stack_b), ["b1"]);
    assert_eq!(availability(cx, &mut visual), (false, true));

    // Move back to part B (which can only Undo while A can only Redo): availability flips back.
    move_to(&mut visual, true);
    assert_eq!(
        availability(cx, &mut visual),
        (true, false),
        "moving from redo-only A back to undo-only B flips availability on one idle redraw"
    );
}

// 2. A redo with nothing to redo still breaks the group (Codex finding 2).

#[gpui::test]
fn the_redo_key_with_an_empty_redo_branch_breaks_the_open_group(cx: &mut TestAppContext) {
    let (_app, mut visual, handles) = boot(cx);
    focus(&mut visual, &handles.scope_a);

    for (round, &redo_key) in REDO_KEYS.iter().enumerate() {
        let first = format!("first-{round}");
        let second = format!("second-{round}");
        // A fresh history each round, with the clock moving on.
        visual.update(|_, cx| handles.stack_a.update(cx, |stack, _| stack.reset()));
        handles.clock.advance_ms(1_000);
        let before = stack_items(&visual, &handles.stack_a);

        edit_keyed(&mut visual, &handles.stack_a, "list.add_item", 7, &first);
        let after_first = stack_items(&visual, &handles.stack_a);
        handles.clock.advance_ms(100);
        press_key(&mut visual, redo_key);
        draw(&mut visual);
        assert_eq!(
            stack_items(&visual, &handles.stack_a),
            after_first,
            "nothing to redo changes nothing"
        );
        assert_eq!(
            availability(cx, &mut visual),
            (true, false),
            "the native Redo item stays disabled"
        );
        handles.clock.advance_ms(100);
        edit_keyed(&mut visual, &handles.stack_a, "list.add_item", 7, &second);
        assert_eq!(
            stack_items(&visual, &handles.stack_a),
            [before.clone(), vec![first.clone(), second.clone()]].concat()
        );

        press_key(&mut visual, UNDO_KEY);
        draw(&mut visual);
        assert_eq!(
            stack_items(&visual, &handles.stack_a),
            after_first,
            "one Undo returns to the state after the first edit ({redo_key})"
        );
    }
}

#[gpui::test]
fn without_the_redo_key_matching_edits_in_the_window_still_group(cx: &mut TestAppContext) {
    // The premise of the test above: only the key makes the difference.
    let (_app, mut visual, handles) = boot(cx);
    focus(&mut visual, &handles.scope_a);
    edit_keyed(&mut visual, &handles.stack_a, "list.add_item", 7, "first");
    handles.clock.advance_ms(200);
    edit_keyed(&mut visual, &handles.stack_a, "list.add_item", 7, "second");
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert!(stack_items(&visual, &handles.stack_a).is_empty());
}

// 3. One pair everywhere.

#[gpui::test]
fn the_text_context_menus_show_the_undo_and_redo_shortcuts(cx: &mut TestAppContext) {
    let (_app, mut visual, handles) = boot(cx);
    let undo_hint = shown(&mut visual, UNDO_KEY);
    let redo_hints: Vec<String> = REDO_KEYS
        .iter()
        .map(|key| shown(&mut visual, key))
        .collect();

    for (control, selector) in [("TextInput", "reg-input"), ("TextArea", "reg-area")] {
        let focus_handle = if control == "TextInput" {
            handles.input.read_with(&visual, |i, cx| i.focus_handle(cx))
        } else {
            handles.area.read_with(&visual, |a, cx| a.focus_handle(cx))
        };
        focus(&mut visual, &focus_handle);
        visual.simulate_input("typed");
        draw(&mut visual);

        right_click(&mut visual, selector);
        let rows = open_menu_rows(&mut visual);
        let undo = row_named(&rows, "Undo");
        assert!(undo.1, "{control}: Undo is enabled after typing");
        assert_eq!(
            undo.2.as_deref(),
            Some(undo_hint.as_str()),
            "{control}: the context menu's Undo shows the shared shortcut"
        );
        let redo = row_named(&rows, "Redo");
        assert!(
            redo.2
                .as_ref()
                .is_some_and(|hint| redo_hints.contains(hint)),
            "{control}: the context menu's Redo shows a shared shortcut, got {:?}",
            redo.2
        );
        dismiss_menu(&mut visual);
    }
}

#[gpui::test]
fn a_user_binding_of_the_text_controls_old_undo_and_redo_still_edits_text_and_shows_in_the_edit_menu(
    cx: &mut TestAppContext,
) {
    let (app, mut visual, handles) = boot(cx);
    // The shared default keys stay off in `Shell`, so only the old bindings can undo here.
    let mut shell_bindings = serde_json::Map::new();
    shell_bindings.insert(UNDO_KEY.into(), serde_json::Value::Null);
    for &redo_key in REDO_KEYS {
        shell_bindings.insert(redo_key.into(), serde_json::Value::Null);
    }
    load_user_keymap(
        cx,
        &app,
        json!([
            {
                "context": "Shell",
                "bindings": shell_bindings
            },
            {
                "context": "TextInput",
                "bindings": { "alt-u": "text_input::Undo", "alt-r": "text_input::Redo" }
            },
            {
                "context": "TextArea",
                "bindings": { "alt-u": "text_area::Undo", "alt-r": "text_area::Redo" }
            }
        ]),
    );
    draw(&mut visual);
    let alt_u = shown(&mut visual, "alt-u");
    let alt_r = shown(&mut visual, "alt-r");

    let input_focus = handles.input.read_with(&visual, |i, cx| i.focus_handle(cx));
    focus(&mut visual, &input_focus);
    visual.simulate_input("abc");
    draw(&mut visual);
    let (undo, _) = edit_menu_rows(&mut visual);
    assert_eq!(
        (undo.1, undo.2.as_deref()),
        (true, Some(alt_u.as_str())),
        "TextInput: the Edit menu's Undo shows the user's old binding"
    );
    focus(&mut visual, &input_focus);
    press_key(&mut visual, "alt-u");
    draw(&mut visual);
    assert_eq!(input_text(&visual, &handles), "", "TextInput: alt-u undoes");
    let (_, redo) = edit_menu_rows(&mut visual);
    assert_eq!(
        (redo.1, redo.2.as_deref()),
        (true, Some(alt_r.as_str())),
        "TextInput: the Edit menu's Redo shows the user's old binding"
    );
    focus(&mut visual, &input_focus);
    press_key(&mut visual, "alt-r");
    draw(&mut visual);
    assert_eq!(
        input_text(&visual, &handles),
        "abc",
        "TextInput: alt-r redoes"
    );

    let area_focus = handles.area.read_with(&visual, |a, cx| a.focus_handle(cx));
    focus(&mut visual, &area_focus);
    visual.simulate_input("xyz");
    draw(&mut visual);
    let (undo, _) = edit_menu_rows(&mut visual);
    assert_eq!(
        (undo.1, undo.2.as_deref()),
        (true, Some(alt_u.as_str())),
        "TextArea: the Edit menu's Undo shows the user's old binding"
    );
    focus(&mut visual, &area_focus);
    press_key(&mut visual, "alt-u");
    draw(&mut visual);
    assert_eq!(area_text(&visual, &handles), "", "TextArea: alt-u undoes");
    let (_, redo) = edit_menu_rows(&mut visual);
    assert_eq!(
        (redo.1, redo.2.as_deref()),
        (true, Some(alt_r.as_str())),
        "TextArea: the Edit menu's Redo shows the user's old binding"
    );
    focus(&mut visual, &area_focus);
    press_key(&mut visual, "alt-r");
    draw(&mut visual);
    assert_eq!(
        area_text(&visual, &handles),
        "xyz",
        "TextArea: alt-r redoes"
    );
}

#[gpui::test]
fn rebinding_yard_undo_in_shell_while_a_text_input_is_focused_moves_the_hint(
    cx: &mut TestAppContext,
) {
    let (app, mut visual, handles) = boot(cx);
    let mut shell_bindings = serde_json::Map::new();
    shell_bindings.insert(UNDO_KEY.into(), serde_json::Value::Null);
    for &redo_key in REDO_KEYS {
        shell_bindings.insert(redo_key.into(), serde_json::Value::Null);
    }
    shell_bindings.insert("alt-u".into(), json!("yard::Undo"));
    shell_bindings.insert("alt-r".into(), json!("yard::Redo"));
    load_user_keymap(
        cx,
        &app,
        json!([{
            "context": "Shell",
            "bindings": shell_bindings
        }]),
    );
    draw(&mut visual);
    let alt_u = shown(&mut visual, "alt-u");
    let alt_r = shown(&mut visual, "alt-r");

    let input_focus = handles.input.read_with(&visual, |i, cx| i.focus_handle(cx));
    focus(&mut visual, &input_focus);
    visual.simulate_input("abc");
    draw(&mut visual);

    // The old default key no longer undoes: the user took it away.
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(input_text(&visual, &handles), "abc");

    let (undo, _) = edit_menu_rows(&mut visual);
    assert_eq!(
        undo.2.as_deref(),
        Some(alt_u.as_str()),
        "the drawn Edit menu's Undo follows the rebinding"
    );
    focus(&mut visual, &input_focus);
    right_click(&mut visual, "reg-input");
    let rows = open_menu_rows(&mut visual);
    assert_eq!(
        row_named(&rows, "Undo").2.as_deref(),
        Some(alt_u.as_str()),
        "the context menu's Undo follows the rebinding"
    );
    dismiss_menu(&mut visual);

    focus(&mut visual, &input_focus);
    press_key(&mut visual, "alt-u");
    draw(&mut visual);
    assert_eq!(input_text(&visual, &handles), "");
    let (_, redo) = edit_menu_rows(&mut visual);
    assert_eq!(redo.2.as_deref(), Some(alt_r.as_str()));
    focus(&mut visual, &input_focus);
    press_key(&mut visual, "alt-r");
    draw(&mut visual);
    assert_eq!(input_text(&visual, &handles), "abc");
}

// 6 (second half). A phrase present in English only, shown in a Vietnamese UI.

#[gpui::test]
fn an_english_only_phrase_is_shown_in_the_vietnamese_drawn_menu(cx: &mut TestAppContext) {
    let (app, mut visual, handles) = boot(cx);
    app.write_settings(cx, json!({ "language": { "locale": "vi" } }));
    draw(&mut visual);
    focus(&mut visual, &handles.scope_a);

    edit_keyed(&mut visual, &handles.stack_a, "list.add_item", 1, "a");
    let (undo, redo) = edit_menu_rows(&mut visual);
    assert_eq!(
        ((undo.0.as_str(), undo.1), (redo.0.as_str(), redo.1)),
        (("Hoàn tác Thêm mục", true), ("Làm lại", false)),
        "a phrase in both languages reads Vietnamese"
    );

    focus(&mut visual, &handles.scope_a);
    handles.clock.advance_ms(1_000);
    edit_keyed(&mut visual, &handles.stack_a, "list.english_only", 2, "b");
    let (undo, redo) = edit_menu_rows(&mut visual);
    assert_eq!(
        ((undo.0.as_str(), undo.1), (redo.0.as_str(), redo.1)),
        (("Undo English Only", true), ("Làm lại", false)),
        "a phrase in English only falls back to English, not to the plain Vietnamese Undo"
    );

    // Redo side of the same phrase.
    focus(&mut visual, &handles.scope_a);
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    let (_, redo) = edit_menu_rows(&mut visual);
    assert_eq!((redo.0.as_str(), redo.1), ("Redo English Only", true));
}

// 8. Focus-out and IME.

#[gpui::test]
fn the_binding_breaks_an_open_keyed_group_when_focus_leaves_its_scope(cx: &mut TestAppContext) {
    let (_app, mut visual, handles) = boot(cx);
    focus(&mut visual, &handles.scope_a);
    edit_keyed(&mut visual, &handles.stack_a, "list.add_item", 7, "first");
    handles.clock.advance_ms(100);

    focus(&mut visual, &handles.outside);
    focus(&mut visual, &handles.scope_a);
    handles.clock.advance_ms(100);
    edit_keyed(&mut visual, &handles.stack_a, "list.add_item", 7, "second");
    assert_eq!(stack_items(&visual, &handles.stack_a), ["first", "second"]);

    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(
        stack_items(&visual, &handles.stack_a),
        ["first"],
        "leaving the scope ended the group: one Undo removes only the second edit"
    );
}

#[gpui::test]
fn ime_composition_disables_undo_and_redo_without_falling_through_to_the_enclosing_stack(
    cx: &mut TestAppContext,
) {
    let (_app, mut visual, handles) = boot(cx);
    // The text input sits inside bound part A, whose stack can undo.
    edit_keyed(&mut visual, &handles.stack_a, "list.add_item", 1, "a1");
    let input_focus = handles.input.read_with(&visual, |i, cx| i.focus_handle(cx));
    focus(&mut visual, &input_focus);
    visual.simulate_input("ab");
    draw(&mut visual);
    assert_eq!(availability(cx, &mut visual), (true, false), "text history");

    visual.update(|window, cx| {
        handles.input.update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(None, "vie", None, window, cx);
        });
    });
    draw(&mut visual);
    assert_eq!(input_text(&visual, &handles), "abvie", "composing");
    assert_eq!(
        availability(cx, &mut visual),
        (false, false),
        "composition disables both"
    );

    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    press_key(&mut visual, REDO_KEYS[0]);
    draw(&mut visual);
    assert_eq!(input_text(&visual, &handles), "abvie");
    assert_eq!(
        stack_items(&visual, &handles.stack_a),
        ["a1"],
        "the enclosing bound stack is never reached"
    );
    let (undo, redo) = edit_menu_rows(&mut visual);
    assert_eq!(
        ((undo.0.as_str(), undo.1), (redo.0.as_str(), redo.1)),
        (("Undo", false), ("Redo", false)),
        "the drawn menu shows plain, disabled rows while composing"
    );

    // Finishing the composition gives the history back, still local to the text.
    focus(&mut visual, &input_focus);
    visual.update(|window, cx| {
        handles.input.update(cx, |input, cx| {
            input.replace_text_in_range(None, "việt", window, cx);
        });
    });
    draw(&mut visual);
    assert_eq!(availability(cx, &mut visual), (true, false));
    assert_eq!(stack_items(&visual, &handles.stack_a), ["a1"]);
}
