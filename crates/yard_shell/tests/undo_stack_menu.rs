//! undo-stack (#73) part C: the Edit menu and keys.
//!
//! Assumed APIs and seams in `yard_shell`, kept small:
//! - Actions `yard_shell::Undo` (`"yard::Undo"`) and `yard_shell::Redo` (`"yard::Redo"`).
//! - `yard_shell::bind_default_keys(cx)` binds `cmd-z` / `cmd-shift-z` on macOS and
//!   `ctrl-z` / `ctrl-y` / `ctrl-shift-z` elsewhere to `yard::Undo` / `yard::Redo` in the
//!   `"Shell"` key context; a user's `keymap.json` wins over defaults.
//! - `Extension::bind_undo_target<M: Clone + PartialEq + UndoSize + 'static>(
//!       &self,
//!       window: &mut Window,
//!       cx: &mut App,
//!       focus: &FocusHandle,
//!       stack: &Entity<UndoStack<M>>,
//!   ) -> Subscription`:
//!   binds `focus` in `window` weakly to `stack` under this extension's namespace.
//!   - The binding ends when the returned `Subscription` is dropped (e.g. with its view),
//!     when `stack` is dropped, or when `window` closes.
//!   - Gives the stack's `can_undo`, `can_redo`, `undo_label`, `redo_label`, `undo`, and `redo`.
//!   - Running `yard::Undo` or `yard::Redo` on a bound stack calls `stack.sync(cx)` after a
//!     successful undo or redo (so a linked `TrackedDocument` and the window edited marker
//!     follow automatically), notifies the entity, and refreshes the window.
//! - Routing and action availability (which macOS native menu validation reads):
//!   - No global listener for `yard::Undo` / `yard::Redo`.
//!   - A focused `TextInput` or `TextArea` claims both commands first with its own local history,
//!     even when that history is empty, read-only, or composing (never falling through to an
//!     enclosing bound stack).
//!   - Otherwise the nearest (deepest enclosing) live bound stack in the same window whose
//!     `FocusHandle` contains the focused handle is selected; even if empty, it stays selected
//!     and disables the unavailable direction rather than falling through to an outer stack.
//!   - Otherwise no target: both `yard::Undo` and `yard::Redo` are unavailable/disabled.
//!   - `window.is_action_available(&Undo/&Redo, cx)` and `cx.is_action_available(&Undo/&Redo)`
//!     report `true` iff the resolved target can undo / redo.
//! - Menu names:
//!   - Native `OwnedMenu` (`cx.get_menus()`) keeps plain localized `"Undo"` / `"Redo"`
//!     (`TODO(undo-menu-titles)`).
//!     https://github.com/Riso-platform-factory/YARD/issues/76
//!   - The drawn menu bar reads the pre-menu `origin` focus when opening and re-checks the target
//!     when an item is chosen (a target gone or emptied by then does nothing).
//!   - For an enabled bound stack entry with label key `label`, the drawn menu looks up
//!     `<label>.undo` / `<label>.redo` in the binding extension's `yard_i18n` catalog
//!     (full key `<ext>.<label>.undo` / `<ext>.<label>.redo`) and falls back to the item's plain
//!     localized `"Undo"` / `"Redo"` when missing. Text controls and unavailable/empty targets
//!     always show plain `"Undo"` / `"Redo"`.

mod undo_stack_support;

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
use gpui::{
    Action, AnyWindowHandle, App, AppContext, ClipboardItem, Context, Entity, FocusHandle,
    Focusable, Global, InteractiveElement, IntoElement, KeyBindingContextPredicate, Modifiers,
    OsAction, OwnedMenuItem, ParentElement, Render, Styled, Subscription, Task, TestAppContext,
    VisualTestContext, WeakEntity, Window, WindowId, div, px, size,
};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs,
    rc::Rc,
};
use undo_stack_support::{Doc, add, items};
use yard_shell::{
    Extension, NewWindow, Redo, SaveResult, TrackedDocument, Undo, UndoStack, bind_default_keys,
    is_window_edited,
};
use yard_test::{TestApp, press_key};
use yard_ui::{Menu, TextArea, TextInput};

gpui::actions!(notes, [CustomShortcut]);

#[cfg(target_os = "macos")]
const UNDO_KEY: &str = "cmd-z";
#[cfg(not(target_os = "macos"))]
const UNDO_KEY: &str = "ctrl-z";

#[cfg(target_os = "macos")]
const REDO_KEYS: &[&str] = &["cmd-shift-z"];
#[cfg(not(target_os = "macos"))]
const REDO_KEYS: &[&str] = &["ctrl-y", "ctrl-shift-z"];

#[cfg(target_os = "macos")]
const PASTE_KEY: &str = "cmd-v";
#[cfg(not(target_os = "macos"))]
const PASTE_KEY: &str = "ctrl-v";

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
  "list.move_item.undo": "Undo Move Item",
  "list.move_item.redo": "Redo Move Item",
  "list.only_undo.undo": "Undo Only"
}"#;

const NOTES_VI: &str = r#"{
  "list.add_item.undo": "Hoàn tác Thêm mục",
  "list.add_item.redo": "Làm lại Thêm mục",
  "list.move_item.undo": "Hoàn tác Di chuyển mục",
  "list.move_item.redo": "Làm lại Di chuyển mục",
  "list.only_undo.undo": "Hoàn tác Chỉ hoàn tác"
}"#;

fn register_app_catalogs(cx: &mut App) {
    yard_i18n::register(cx, "app", "en", APP_EN).unwrap();
    yard_i18n::register(cx, "app", "vi", APP_VI).unwrap();
}

fn test_menus(_product: &yard_product::Product, cx: &App) -> Vec<gpui::Menu> {
    vec![
        gpui::Menu::new(yard_i18n::t(cx, "app.menu.edit")).items(vec![
            gpui::MenuItem::os_action(yard_i18n::t(cx, "app.menu.undo"), Undo, OsAction::Undo),
            gpui::MenuItem::os_action(yard_i18n::t(cx, "app.menu.redo"), Redo, OsAction::Redo),
        ]),
        gpui::Menu::new("View").items(vec![gpui::MenuItem::action("New Window", NewWindow)]),
        gpui::Menu::new("Window").items(vec![gpui::MenuItem::action("New Window", NewWindow)]),
        gpui::Menu::new("Help").items(vec![gpui::MenuItem::action("New Window", NewWindow)]),
    ]
}

struct RemovablePanel {
    focus: FocusHandle,
    stack: Entity<UndoStack<Doc>>,
    _binding: Subscription,
}

impl RemovablePanel {
    fn new(ext: &Extension, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        let stack = cx.new(|_| UndoStack::new("removable", Doc::default()));
        let binding = ext.bind_undo_target(window, cx, &focus, &stack);
        cx.observe(&stack, |_, _, cx| cx.notify()).detach();
        Self {
            focus,
            stack,
            _binding: binding,
        }
    }
}

impl Render for RemovablePanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("notes-removable")
            .track_focus(&self.focus)
            .h(px(24.))
            .w(px(120.))
            .child("Removable")
    }
}

struct EditorView {
    outer_focus: FocusHandle,
    outer_child_focus: FocusHandle,
    _outer_stack: Entity<UndoStack<Doc>>,
    _outer_binding: Rc<RefCell<Option<Subscription>>>,
    inner_focus: FocusHandle,
    _inner_stack: Entity<UndoStack<Doc>>,
    _inner_binding: Subscription,
    detached_focus: FocusHandle,
    detached_stack: Option<Entity<UndoStack<Doc>>>,
    removable: Option<Entity<RemovablePanel>>,
    input: Entity<TextInput>,
    area: Entity<TextArea>,
    outside_focus: FocusHandle,
}

impl Render for EditorView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut outer = div()
            .id("notes-outer")
            .track_focus(&self.outer_focus)
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("notes-outer-child")
                    .track_focus(&self.outer_child_focus)
                    .h(px(24.))
                    .w(px(120.))
                    .child("Outer child"),
            )
            .child(
                div()
                    .id("notes-inner")
                    .track_focus(&self.inner_focus)
                    .h(px(24.))
                    .w(px(120.))
                    .child("Inner"),
            )
            .child(
                div()
                    .id("notes-detached")
                    .track_focus(&self.detached_focus)
                    .h(px(24.))
                    .w(px(120.))
                    .child("Detached"),
            )
            .child(div().w(px(240.)).child(self.input.clone()))
            .child(div().w(px(240.)).child(self.area.clone()));
        if let Some(removable) = &self.removable {
            outer = outer.child(removable.clone());
        }
        div()
            .size_full()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(outer)
            .child(
                div()
                    .id("notes-outside")
                    .track_focus(&self.outside_focus)
                    .h(px(24.))
                    .w(px(120.))
                    .child("Outside"),
            )
    }
}

#[derive(Clone)]
struct WindowEditors {
    view: Entity<EditorView>,
    outer_focus: FocusHandle,
    outer_child_focus: FocusHandle,
    outer_stack: Entity<UndoStack<Doc>>,
    outer_binding: Rc<RefCell<Option<Subscription>>>,
    inner_focus: FocusHandle,
    inner_stack: Entity<UndoStack<Doc>>,
    detached_focus: FocusHandle,
    detached_stack_weak: WeakEntity<UndoStack<Doc>>,
    removable_focus: FocusHandle,
    removable_stack: Entity<UndoStack<Doc>>,
    input: Entity<TextInput>,
    area: Entity<TextArea>,
    outside_focus: FocusHandle,
    ext: Extension,
}

#[derive(Default)]
struct TestEditors {
    windows: HashMap<WindowId, WindowEditors>,
    custom_hits: Rc<Cell<usize>>,
}

impl Global for TestEditors {}

fn notes_init(cx: &mut App, ext: &Extension) {
    ext.register_strings(cx, "en", NOTES_EN).unwrap();
    ext.register_strings(cx, "vi", NOTES_VI).unwrap();

    let hits = cx.default_global::<TestEditors>().custom_hits.clone();
    ext.on_action(cx, move |_: &CustomShortcut, _, _| {
        hits.set(hits.get() + 1);
    });

    let extension = ext.clone();
    ext.register(cx, "notes.editor", &[], move |_, _, window, cx| {
        let outer_focus = cx.focus_handle().tab_stop(true);
        let outer_child_focus = cx.focus_handle().tab_stop(true);
        let inner_focus = cx.focus_handle().tab_stop(true);
        let detached_focus = cx.focus_handle().tab_stop(true);
        let outside_focus = cx.focus_handle().tab_stop(true);

        let outer_stack = cx.new(|_| UndoStack::new("document", Doc::default()));
        let inner_stack = cx.new(|_| UndoStack::new("panel", Doc::default()));
        let detached_stack = cx.new(|_| UndoStack::new("detached", Doc::default()));
        let detached_stack_weak = detached_stack.downgrade();

        let outer_binding = Rc::new(RefCell::new(Some(extension.bind_undo_target(
            window,
            cx,
            &outer_focus,
            &outer_stack,
        ))));
        let inner_binding = extension.bind_undo_target(window, cx, &inner_focus, &inner_stack);
        // Detached subscription: ends only when the stack entity or the window drops.
        extension
            .bind_undo_target(window, cx, &detached_focus, &detached_stack)
            .detach();

        let removable = cx.new(|cx| RemovablePanel::new(&extension, window, cx));
        let (removable_focus, removable_stack) =
            removable.read_with(cx, |panel, _| (panel.focus.clone(), panel.stack.clone()));

        let input = cx.new(|cx| TextInput::new(window, cx));
        let area = cx.new(|cx| TextArea::new(window, cx));

        let view = cx.new(|cx| {
            cx.observe(&outer_stack, |_, _, cx| cx.notify()).detach();
            cx.observe(&inner_stack, |_, _, cx| cx.notify()).detach();
            EditorView {
                outer_focus: outer_focus.clone(),
                outer_child_focus: outer_child_focus.clone(),
                _outer_stack: outer_stack.clone(),
                _outer_binding: outer_binding.clone(),
                inner_focus: inner_focus.clone(),
                _inner_stack: inner_stack.clone(),
                _inner_binding: inner_binding,
                detached_focus: detached_focus.clone(),
                detached_stack: Some(detached_stack),
                removable: Some(removable),
                input: input.clone(),
                area: area.clone(),
                outside_focus: outside_focus.clone(),
            }
        });

        cx.default_global::<TestEditors>().windows.insert(
            window.window_handle().window_id(),
            WindowEditors {
                view: view.clone(),
                outer_focus,
                outer_child_focus,
                outer_stack,
                outer_binding,
                inner_focus,
                inner_stack,
                detached_focus,
                detached_stack_weak,
                removable_focus,
                removable_stack,
                input,
                area,
                outside_focus,
                ext: extension.clone(),
            },
        );
        view.into()
    });
    ext.place_root(cx, "notes-root", "notes.editor");
}

fn boot(cx: &mut TestAppContext) -> (TestApp, VisualTestContext, WindowEditors) {
    cx.update(register_app_catalogs);
    let app = TestApp::builder()
        .extension("notes", notes_init)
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
    let editors = cx.read(|cx| {
        cx.global::<TestEditors>()
            .windows
            .get(&handle.window_id())
            .cloned()
            .expect("notes editor mounted")
    });
    (app, visual, editors)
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

fn focus(visual: &mut VisualTestContext, handle: &FocusHandle) {
    visual.update(|window, cx| handle.focus(window, cx));
    draw(visual);
}

fn blur(visual: &mut VisualTestContext) {
    visual.update(|window, cx| window.blur(cx));
    draw(visual);
}

fn edit_stack(
    visual: &mut VisualTestContext,
    stack: &Entity<UndoStack<Doc>>,
    label: &'static str,
    item: &str,
) {
    visual.update(|_, cx| {
        stack.update(cx, |stack, cx| {
            add(stack, label, item);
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

fn availability(cx: &TestAppContext, visual: &mut VisualTestContext) -> (bool, bool) {
    let window_availability = visual.update(|window, cx| {
        (
            window.is_action_available(&Undo, cx),
            window.is_action_available(&Redo, cx),
        )
    });
    // The platform needs its active window back in App for native menu validation.
    let app_availability =
        cx.update(|cx| (cx.is_action_available(&Undo), cx.is_action_available(&Redo)));
    assert_eq!(
        window_availability, app_availability,
        "window and active-app action availability must agree"
    );
    window_availability
}

/// Opens the Edit menu in the drawn menu bar and returns `(label, enabled)` for Undo and Redo.
fn open_edit_menu(visual: &mut VisualTestContext) -> ((String, bool), (String, bool)) {
    click(visual, "app-menu-0");
    let (_, _, rows) = visual.update(|window, cx| {
        Menu::a11y_nodes(window, cx).expect("open Edit menu accessibility nodes")
    });
    assert!(rows.len() >= 2, "Edit menu must have Undo and Redo rows");
    (
        (
            rows[0].1.label().unwrap_or_default().to_owned(),
            !rows[0].1.is_disabled(),
        ),
        (
            rows[1].1.label().unwrap_or_default().to_owned(),
            !rows[1].1.is_disabled(),
        ),
    )
}

fn close_edit_menu(visual: &mut VisualTestContext) {
    if visual.debug_bounds("menu-surface").is_some() {
        press_key(visual, "escape");
        draw(visual);
        // The first Escape returns to the bar. The second returns to the editor.
        press_key(visual, "escape");
        draw(visual);
    }
    assert!(visual.debug_bounds("menu-surface").is_none());
}

fn bound_keys(cx: &App, action: &dyn Action) -> Vec<String> {
    let os = cx.platform_info().os;
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let mut keys: Vec<String> = keymap
        .bindings_for_action(action)
        .map(|binding| {
            binding
                .keystrokes()
                .iter()
                .map(|keystroke| keystroke.unparse(os))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    keys.sort();
    keys
}

#[gpui::test]
fn undo_and_redo_actions_and_default_keys_match_platform(cx: &mut TestAppContext) {
    assert_eq!(Undo.name(), "yard::Undo");
    assert_eq!(Redo.name(), "yard::Redo");

    cx.update(|cx| {
        bind_default_keys(cx);
        let shell = KeyBindingContextPredicate::parse("Shell").unwrap();
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        for binding in keymap
            .bindings_for_action(&Undo)
            .chain(keymap.bindings_for_action(&Redo))
        {
            assert_eq!(
                binding.predicate().as_deref(),
                Some(&shell),
                "default undo/redo bindings belong to the Shell context"
            );
        }
        drop(keymap);

        assert_eq!(bound_keys(cx, &Undo), vec![UNDO_KEY.to_owned()]);
        let mut expected_redo: Vec<String> = REDO_KEYS.iter().map(|&k| k.to_owned()).collect();
        expected_redo.sort();
        assert_eq!(bound_keys(cx, &Redo), expected_redo);
    });
}

#[gpui::test]
fn routing_on_each_key_across_text_input_text_area_bound_stack_and_nothing(
    cx: &mut TestAppContext,
) {
    let (_app, mut visual, editors) = boot(cx);
    edit_stack(
        &mut visual,
        &editors.outer_stack,
        "list.add_item",
        "outer-1",
    );
    edit_stack(
        &mut visual,
        &editors.outer_stack,
        "list.move_item",
        "outer-2",
    );

    // 1. Nothing focused / outside bound scope: keys do nothing.
    blur(&mut visual);
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(
        stack_items(&visual, &editors.outer_stack),
        ["outer-1", "outer-2"]
    );

    focus(&mut visual, &editors.outside_focus);
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(
        stack_items(&visual, &editors.outer_stack),
        ["outer-1", "outer-2"]
    );

    // 2. Bound stack (including an unbound focusable descendant inside its scope) gets all keys.
    focus(&mut visual, &editors.outer_child_focus);
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(stack_items(&visual, &editors.outer_stack), ["outer-1"]);

    for &redo_key in REDO_KEYS {
        press_key(&mut visual, redo_key);
        draw(&mut visual);
        assert_eq!(
            stack_items(&visual, &editors.outer_stack),
            ["outer-1", "outer-2"],
            "bound stack must redo on {redo_key}"
        );
        press_key(&mut visual, UNDO_KEY);
        draw(&mut visual);
        assert_eq!(stack_items(&visual, &editors.outer_stack), ["outer-1"]);
    }
    press_key(&mut visual, REDO_KEYS[0]);
    draw(&mut visual);
    assert_eq!(
        stack_items(&visual, &editors.outer_stack),
        ["outer-1", "outer-2"]
    );

    // 3. Nearest bound stack wins: empty inner stack stays selected and does not fall through.
    focus(&mut visual, &editors.inner_focus);
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(
        stack_items(&visual, &editors.outer_stack),
        ["outer-1", "outer-2"],
        "empty inner bound stack must not fall through to outer bound stack"
    );

    edit_stack(
        &mut visual,
        &editors.inner_stack,
        "list.add_item",
        "inner-1",
    );
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert!(stack_items(&visual, &editors.inner_stack).is_empty());
    assert_eq!(
        stack_items(&visual, &editors.outer_stack),
        ["outer-1", "outer-2"]
    );
    press_key(&mut visual, REDO_KEYS[0]);
    draw(&mut visual);
    assert_eq!(stack_items(&visual, &editors.inner_stack), ["inner-1"]);

    // 4. Focused TextInput inside the bound stack claims undo/redo first, even when empty.
    let input_focus = editors
        .input
        .read_with(&visual, |input, cx| input.focus_handle(cx));
    focus(&mut visual, &input_focus);
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(
        stack_items(&visual, &editors.outer_stack),
        ["outer-1", "outer-2"],
        "empty TextInput must claim Undo and never touch enclosing bound stack"
    );

    visual.simulate_input("typed");
    draw(&mut visual);
    visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(" pasted".into())));
    press_key(&mut visual, PASTE_KEY);
    draw(&mut visual);
    assert_eq!(
        editors
            .input
            .read_with(&visual, |input, _| input.text().to_owned()),
        "typed pasted"
    );

    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(
        editors
            .input
            .read_with(&visual, |input, _| input.text().to_owned()),
        "typed"
    );
    assert_eq!(
        stack_items(&visual, &editors.outer_stack),
        ["outer-1", "outer-2"]
    );

    for &redo_key in REDO_KEYS {
        press_key(&mut visual, redo_key);
        draw(&mut visual);
        assert_eq!(
            editors
                .input
                .read_with(&visual, |input, _| input.text().to_owned()),
            "typed pasted",
            "TextInput must redo on {redo_key}"
        );
        press_key(&mut visual, UNDO_KEY);
        draw(&mut visual);
        assert_eq!(
            editors
                .input
                .read_with(&visual, |input, _| input.text().to_owned()),
            "typed"
        );
    }

    // Undo TextInput down to empty, then press Undo one more time: still does not touch outer stack.
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(
        editors
            .input
            .read_with(&visual, |input, _| input.text().to_owned()),
        ""
    );
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(
        stack_items(&visual, &editors.outer_stack),
        ["outer-1", "outer-2"]
    );

    // Read-only TextInput also blocks fall-through to outer stack.
    visual.update(|_, cx| {
        editors
            .input
            .update(cx, |input, cx| input.set_read_only(true, cx));
    });
    draw(&mut visual);
    press_key(&mut visual, REDO_KEYS[0]);
    draw(&mut visual);
    assert_eq!(
        editors
            .input
            .read_with(&visual, |input, _| input.text().to_owned()),
        ""
    );
    assert_eq!(
        stack_items(&visual, &editors.outer_stack),
        ["outer-1", "outer-2"]
    );

    // 5. Focused TextArea inside the bound stack claims undo/redo first, even when empty.
    let area_focus = editors
        .area
        .read_with(&visual, |area, cx| area.focus_handle(cx));
    focus(&mut visual, &area_focus);
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(
        stack_items(&visual, &editors.outer_stack),
        ["outer-1", "outer-2"],
        "empty TextArea must claim Undo and never touch enclosing bound stack"
    );

    visual.simulate_input("line one");
    draw(&mut visual);
    visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("\nline two".into())));
    press_key(&mut visual, PASTE_KEY);
    draw(&mut visual);
    assert_eq!(
        editors
            .area
            .read_with(&visual, |area, _| area.text().to_owned()),
        "line one\nline two"
    );

    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(
        editors
            .area
            .read_with(&visual, |area, _| area.text().to_owned()),
        "line one"
    );
    assert_eq!(
        stack_items(&visual, &editors.outer_stack),
        ["outer-1", "outer-2"]
    );

    for &redo_key in REDO_KEYS {
        press_key(&mut visual, redo_key);
        draw(&mut visual);
        assert_eq!(
            editors
                .area
                .read_with(&visual, |area, _| area.text().to_owned()),
            "line one\nline two",
            "TextArea must redo on {redo_key}"
        );
        press_key(&mut visual, UNDO_KEY);
        draw(&mut visual);
        assert_eq!(
            editors
                .area
                .read_with(&visual, |area, _| area.text().to_owned()),
            "line one"
        );
    }

    // Read-only TextArea blocks both local redo and outer fall-through.
    visual.update(|_, cx| {
        editors
            .area
            .update(cx, |area, cx| area.set_read_only(true, cx));
    });
    draw(&mut visual);
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(
        editors
            .area
            .read_with(&visual, |area, _| area.text().to_owned()),
        "line one"
    );
    assert_eq!(
        stack_items(&visual, &editors.outer_stack),
        ["outer-1", "outer-2"]
    );
}

#[gpui::test]
fn action_availability_matches_macos_native_menu_enabled_state(cx: &mut TestAppContext) {
    let (_app, mut visual, editors) = boot(cx);

    // Nothing focused / unbound sibling: disabled.
    blur(&mut visual);
    assert_eq!(availability(cx, &mut visual), (false, false));
    focus(&mut visual, &editors.outside_focus);
    assert_eq!(availability(cx, &mut visual), (false, false));

    // Empty bound stack: disabled.
    focus(&mut visual, &editors.outer_focus);
    assert_eq!(availability(cx, &mut visual), (false, false));

    // 1 edit -> Undo only; undo -> Redo only; 2 edits + 1 undo -> both.
    edit_stack(&mut visual, &editors.outer_stack, "list.add_item", "a");
    assert_eq!(availability(cx, &mut visual), (true, false));

    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(availability(cx, &mut visual), (false, true));

    press_key(&mut visual, REDO_KEYS[0]);
    draw(&mut visual);
    edit_stack(&mut visual, &editors.outer_stack, "list.move_item", "b");
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(availability(cx, &mut visual), (true, true));

    // Empty inner bound stack inside non-empty outer stack: disabled.
    focus(&mut visual, &editors.inner_focus);
    assert_eq!(availability(cx, &mut visual), (false, false));

    // Empty TextInput inside non-empty outer stack: disabled; after typing -> Undo only; after undo -> Redo only.
    let input_focus = editors
        .input
        .read_with(&visual, |input, cx| input.focus_handle(cx));
    focus(&mut visual, &input_focus);
    assert_eq!(availability(cx, &mut visual), (false, false));
    visual.simulate_input("abc");
    draw(&mut visual);
    assert_eq!(availability(cx, &mut visual), (true, false));
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(availability(cx, &mut visual), (false, true));

    // Read-only TextInput disables Undo/Redo.
    visual.update(|_, cx| {
        editors
            .input
            .update(cx, |input, cx| input.set_read_only(true, cx));
    });
    draw(&mut visual);
    assert_eq!(availability(cx, &mut visual), (false, false));

    // Empty TextArea inside non-empty outer stack: disabled; after typing -> Undo only; after undo -> Redo only.
    let area_focus = editors
        .area
        .read_with(&visual, |area, cx| area.focus_handle(cx));
    focus(&mut visual, &area_focus);
    assert_eq!(availability(cx, &mut visual), (false, false));
    visual.simulate_input("xyz");
    draw(&mut visual);
    assert_eq!(availability(cx, &mut visual), (true, false));
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(availability(cx, &mut visual), (false, true));

    // Closing the only window leaves Undo/Redo unavailable globally.
    visual.update(|window, _| window.remove_window());
    visual.run_until_parked();
    cx.update(|cx| {
        assert!(!cx.is_action_available(&Undo));
        assert!(!cx.is_action_available(&Redo));
    });
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
#[gpui::test]
fn drawn_edit_menu_names_in_english_and_vietnamese_with_fallbacks_and_plain_native_menu(
    cx: &mut TestAppContext,
) {
    let (app, mut visual, editors) = boot(cx);

    // Nothing focused: plain disabled Undo/Redo.
    focus(&mut visual, &editors.outside_focus);
    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo".into(), false), ("Redo".into(), false))
    );
    close_edit_menu(&mut visual);

    // Bound stack with 2 edits + 1 undo -> named Undo and named Redo in English.
    focus(&mut visual, &editors.outer_focus);
    edit_stack(&mut visual, &editors.outer_stack, "list.add_item", "a");
    edit_stack(&mut visual, &editors.outer_stack, "list.move_item", "b");
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);

    assert_eq!(
        open_edit_menu(&mut visual),
        (
            ("Undo Add Item".into(), true),
            ("Redo Move Item".into(), true)
        )
    );
    close_edit_menu(&mut visual);

    // Native OwnedMenu always keeps plain "Undo" and "Redo" (TODO(undo-menu-titles)).
    // https://github.com/Riso-platform-factory/YARD/issues/76
    cx.read(|cx| {
        let menus = cx.get_menus().expect("GPUI test platform exposes menus");
        let labels: Vec<String> = menus[0]
            .items
            .iter()
            .filter_map(|item| match item {
                OwnedMenuItem::Action { name, .. } => Some(name.to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(labels, ["Undo", "Redo"]);
    });

    // Switch to Vietnamese: drawn Edit menu shows Vietnamese whole phrases; native keeps plain Vietnamese.
    app.write_settings(cx, json!({ "language": { "locale": "vi" } }));
    draw(&mut visual);
    focus(&mut visual, &editors.outer_focus);
    assert_eq!(
        open_edit_menu(&mut visual),
        (
            ("Hoàn tác Thêm mục".into(), true),
            ("Làm lại Di chuyển mục".into(), true)
        )
    );
    close_edit_menu(&mut visual);

    cx.read(|cx| {
        let menus = cx.get_menus().expect("GPUI test platform exposes menus");
        let labels: Vec<String> = menus[0]
            .items
            .iter()
            .filter_map(|item| match item {
                OwnedMenuItem::Action { name, .. } => Some(name.to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(labels, ["Hoàn tác", "Làm lại"]);
    });

    // Missing phrase falls back to plain Vietnamese "Hoàn tác" / "Làm lại" while remaining enabled.
    edit_stack(&mut visual, &editors.outer_stack, "list.untranslated", "c");
    assert_eq!(
        open_edit_menu(&mut visual),
        (("Hoàn tác".into(), true), ("Làm lại".into(), false))
    );
    close_edit_menu(&mut visual);

    // Back to English: missing phrase falls back to plain "Undo" / "Redo".
    app.write_settings(cx, json!({ "language": { "locale": "en" } }));
    draw(&mut visual);
    focus(&mut visual, &editors.outer_focus);
    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo".into(), true), ("Redo".into(), false))
    );
    close_edit_menu(&mut visual);
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo Add Item".into(), true), ("Redo".into(), true))
    );
    close_edit_menu(&mut visual);

    // Partial catalog (only `.undo` registered, no `.redo`): Undo uses phrase, Redo falls back to plain.
    edit_stack(&mut visual, &editors.outer_stack, "list.only_undo", "d");
    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo Only".into(), true), ("Redo".into(), false))
    );
    close_edit_menu(&mut visual);
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo Add Item".into(), true), ("Redo".into(), true))
    );
    close_edit_menu(&mut visual);

    // TextInput and TextArea always show plain "Undo" / "Redo", never the enclosing stack's label.
    let input_focus = editors
        .input
        .read_with(&visual, |input, cx| input.focus_handle(cx));
    focus(&mut visual, &input_focus);
    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo".into(), false), ("Redo".into(), false))
    );
    close_edit_menu(&mut visual);
    visual.simulate_input("text");
    draw(&mut visual);
    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo".into(), true), ("Redo".into(), false))
    );
    close_edit_menu(&mut visual);

    let area_focus = editors
        .area
        .read_with(&visual, |area, cx| area.focus_handle(cx));
    focus(&mut visual, &area_focus);
    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo".into(), false), ("Redo".into(), false))
    );
    close_edit_menu(&mut visual);
    visual.simulate_input("area");
    draw(&mut visual);
    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo".into(), true), ("Redo".into(), false))
    );
    close_edit_menu(&mut visual);
}

#[gpui::test]
fn bound_stack_syncs_tracked_document_and_edited_marker_after_undo_and_redo(
    cx: &mut TestAppContext,
) {
    let (_app, mut visual, editors) = boot(cx);

    let document: TrackedDocument = visual.update(|window, cx| {
        let doc = editors
            .ext
            .track_document(window, cx, "Groceries.list", |_, _| {
                Task::ready(SaveResult::Saved)
            });
        editors.outer_stack.update(cx, |stack, cx| {
            stack.track(doc.clone());
            stack.sync(cx);
        });
        doc
    });
    draw(&mut visual);
    focus(&mut visual, &editors.outer_focus);

    edit_stack(&mut visual, &editors.outer_stack, "list.add_item", "milk");
    assert_eq!(visual.read(|cx| document.revision(cx)), 1);
    assert!(visual.read(|cx| document.is_dirty(cx)));
    assert!(visual.update(|window, cx| is_window_edited(window, cx)));

    // Undo via keyboard: syncs document revision and edited marker automatically (no manual sync).
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(visual.read(|cx| document.revision(cx)), 0);
    assert!(!visual.read(|cx| document.is_dirty(cx)));
    assert!(!visual.update(|window, cx| is_window_edited(window, cx)));

    // Redo via drawn Edit menu: syncs document revision and edited marker automatically.
    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo".into(), false), ("Redo Add Item".into(), true))
    );
    click(&mut visual, "menu-row-1");
    assert_eq!(stack_items(&visual, &editors.outer_stack), ["milk"]);
    assert_eq!(visual.read(|cx| document.revision(cx)), 1);
    assert!(visual.read(|cx| document.is_dirty(cx)));
    assert!(visual.update(|window, cx| is_window_edited(window, cx)));

    // Save at revision 1, then undo via drawn Edit menu (becomes dirty) and redo via keyboard (becomes clean).
    visual.update(|_, cx| {
        editors.outer_stack.update(cx, |stack, cx| {
            let token = stack.begin_save();
            stack.saved(token);
            stack.sync(cx);
        });
    });
    draw(&mut visual);
    assert!(!visual.read(|cx| document.is_dirty(cx)));
    assert!(!visual.update(|window, cx| is_window_edited(window, cx)));

    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo Add Item".into(), true), ("Redo".into(), false))
    );
    click(&mut visual, "menu-row-0");
    assert_eq!(visual.read(|cx| document.revision(cx)), 0);
    assert!(visual.read(|cx| document.is_dirty(cx)));
    assert!(visual.update(|window, cx| is_window_edited(window, cx)));

    press_key(&mut visual, REDO_KEYS[0]);
    draw(&mut visual);
    assert_eq!(visual.read(|cx| document.revision(cx)), 1);
    assert!(!visual.read(|cx| document.is_dirty(cx)));
    assert!(!visual.update(|window, cx| is_window_edited(window, cx)));
}

#[gpui::test]
fn drawn_menu_reads_pre_menu_focus_and_rechecks_when_target_is_gone_or_emptied(
    cx: &mut TestAppContext,
) {
    let (app, mut visual, editors) = boot(cx);

    // 1. Pre-menu focus is read while menu holds focus; choosing Undo runs on it and restores focus.
    focus(&mut visual, &editors.outer_focus);
    edit_stack(&mut visual, &editors.outer_stack, "list.add_item", "first");
    edit_stack(
        &mut visual,
        &editors.outer_stack,
        "list.move_item",
        "second",
    );

    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo Move Item".into(), true), ("Redo".into(), false))
    );
    // Focus is inside the open menu, not the editor, yet clicking Undo runs on the pre-menu target.
    assert!(
        !visual.update(|window, _| editors.outer_focus.is_focused(window)),
        "open menu holds focus before activation"
    );
    click(&mut visual, "menu-row-0");
    assert!(visual.debug_bounds("menu-surface").is_none());
    assert_eq!(stack_items(&visual, &editors.outer_stack), ["first"]);
    assert!(
        visual.update(|window, _| editors.outer_focus.is_focused(window)),
        "focus returns to origin after running Edit -> Undo"
    );

    // 2. Target gone before chosen (binding Subscription dropped while menu is open).
    assert_eq!(
        open_edit_menu(&mut visual),
        (
            ("Undo Add Item".into(), true),
            ("Redo Move Item".into(), true)
        )
    );
    editors.outer_binding.borrow_mut().take();
    visual.run_until_parked();
    click(&mut visual, "menu-row-0");
    assert_eq!(
        stack_items(&visual, &editors.outer_stack),
        ["first"],
        "choosing Undo after its binding dropped must do nothing"
    );

    // 3. Target gone before chosen (owning view dropped while menu is open).
    focus(&mut visual, &editors.removable_focus);
    edit_stack(
        &mut visual,
        &editors.removable_stack,
        "list.add_item",
        "temp",
    );
    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo Add Item".into(), true), ("Redo".into(), false))
    );
    visual.update(|_, cx| {
        editors.view.update(cx, |view, _| {
            view.removable = None;
        });
    });
    visual.run_until_parked();
    click(&mut visual, "menu-row-0");
    assert_eq!(
        stack_items(&visual, &editors.removable_stack),
        ["temp"],
        "choosing Undo after its view dropped must do nothing"
    );

    // 4. Target gone before chosen (detached stack entity dropped while menu is open).
    focus(&mut visual, &editors.detached_focus);
    visual.update(|_, cx| {
        let stack = editors
            .detached_stack_weak
            .upgrade()
            .expect("detached stack alive");
        stack.update(cx, |stack, cx| {
            add(stack, "list.add_item", "ephemeral");
            cx.notify();
        });
    });
    draw(&mut visual);
    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo Add Item".into(), true), ("Redo".into(), false))
    );
    visual.update(|_, cx| {
        editors.view.update(cx, |view, _| {
            view.detached_stack = None;
        });
    });
    visual.run_until_parked();
    assert!(
        editors.detached_stack_weak.upgrade().is_none(),
        "detached stack entity was dropped"
    );
    click(&mut visual, "menu-row-0");
    assert!(visual.debug_bounds("menu-surface").is_none());

    // 5. Target emptied before chosen (`reset()` while menu is open).
    focus(&mut visual, &editors.inner_focus);
    edit_stack(&mut visual, &editors.inner_stack, "list.add_item", "keep");
    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo Add Item".into(), true), ("Redo".into(), false))
    );
    visual.update(|_, cx| {
        editors.inner_stack.update(cx, |stack, _| stack.reset());
    });
    click(&mut visual, "menu-row-0");
    assert_eq!(stack_items(&visual, &editors.inner_stack), ["keep"]);

    // 6. Collapsed drawn menu bar (narrow window) reads pre-menu focus, shows named item, and runs undo.
    edit_stack(&mut visual, &editors.inner_stack, "list.move_item", "moved");
    cx.simulate_window_resize(app.window().into(), size(px(220.), px(600.)));
    draw(&mut visual);
    assert!(
        visual.debug_bounds("yard-menu-bar-overflow").is_some(),
        "narrow window must collapse the drawn menu bar into overflow"
    );
    assert!(
        visual.debug_bounds("app-menu-0").is_none(),
        "collapsed menu bar must hide individual top-level menu buttons"
    );
    click(&mut visual, "yard-menu-bar-overflow");
    press_key(&mut visual, "right");
    draw(&mut visual);
    let (_, _, sub_rows) = visual.update(|window, cx| {
        Menu::submenu_a11y_nodes(window, cx).expect("collapsed Edit submenu nodes")
    });
    assert_eq!(sub_rows[0].1.label(), Some("Undo Move Item"));
    assert!(!sub_rows[0].1.is_disabled());
    press_key(&mut visual, "enter");
    draw(&mut visual);
    assert_eq!(stack_items(&visual, &editors.inner_stack), ["keep"]);
}

#[gpui::test]
fn two_windows_keep_their_undo_stacks_menus_and_availability_isolated(cx: &mut TestAppContext) {
    let (app, mut first_visual, first_editors) = boot(cx);
    let first_handle: AnyWindowHandle = app.window().into();

    first_visual.update(|window, cx| window.dispatch_action(Box::new(NewWindow), cx));
    first_visual.run_until_parked();
    let second_handle = cx
        .windows()
        .into_iter()
        .find(|&window| window != first_handle)
        .expect("second window opened");
    cx.simulate_window_resize(second_handle, size(px(1000.), px(640.)));
    let mut second_visual = VisualTestContext::from_window(second_handle, cx);
    draw(&mut first_visual);
    draw(&mut second_visual);

    let second_editors = cx.read(|cx| {
        cx.global::<TestEditors>()
            .windows
            .get(&second_handle.window_id())
            .cloned()
            .expect("second window mounted its own editor")
    });

    // Different histories in each window.
    first_visual.update(|window, _| window.activate_window());
    focus(&mut first_visual, &first_editors.outer_focus);
    edit_stack(
        &mut first_visual,
        &first_editors.outer_stack,
        "list.add_item",
        "w1",
    );

    second_visual.update(|window, _| window.activate_window());
    focus(&mut second_visual, &second_editors.outer_focus);
    edit_stack(
        &mut second_visual,
        &second_editors.outer_stack,
        "list.move_item",
        "w2",
    );

    // Window 2 active: shows Window 2's label and undoes only Window 2.
    assert_eq!(
        open_edit_menu(&mut second_visual),
        (("Undo Move Item".into(), true), ("Redo".into(), false))
    );
    close_edit_menu(&mut second_visual);
    press_key(&mut second_visual, UNDO_KEY);
    draw(&mut second_visual);
    assert!(stack_items(&second_visual, &second_editors.outer_stack).is_empty());
    assert_eq!(
        stack_items(&first_visual, &first_editors.outer_stack),
        ["w1"]
    );
    assert_eq!(availability(cx, &mut second_visual), (false, true));

    // Window 1 active: shows Window 1's label, availability, and undoes only Window 1.
    first_visual.update(|window, _| window.activate_window());
    draw(&mut first_visual);
    assert_eq!(availability(cx, &mut first_visual), (true, false));
    assert_eq!(
        open_edit_menu(&mut first_visual),
        (("Undo Add Item".into(), true), ("Redo".into(), false))
    );
    click(&mut first_visual, "menu-row-0");
    assert!(stack_items(&first_visual, &first_editors.outer_stack).is_empty());
    assert!(stack_items(&second_visual, &second_editors.outer_stack).is_empty());

    // Closing Window 2 leaves Window 1's binding working.
    second_visual.update(|window, _| window.remove_window());
    second_visual.run_until_parked();
    first_visual.update(|window, _| window.activate_window());
    draw(&mut first_visual);
    press_key(&mut first_visual, REDO_KEYS[0]);
    draw(&mut first_visual);
    assert_eq!(
        stack_items(&first_visual, &first_editors.outer_stack),
        ["w1"]
    );
}

#[gpui::test]
fn user_keymap_override_wins_over_default_undo_and_redo_keys(cx: &mut TestAppContext) {
    let (app, mut visual, editors) = boot(cx);
    focus(&mut visual, &editors.outer_focus);
    edit_stack(&mut visual, &editors.outer_stack, "list.add_item", "item");

    let keymap_path = app.paths().keymap_file();
    let user_keymap = json!([
        {
            "context": "Shell",
            "bindings": {
                UNDO_KEY: "notes::CustomShortcut",
                "alt-u": "yard::Undo",
                "alt-r": "yard::Redo"
            }
        }
    ]);
    fs::write(
        &keymap_path,
        serde_json::to_vec_pretty(&user_keymap).unwrap(),
    )
    .unwrap();
    let loaded = cx.update(|cx| yard_keymap::load_user_keymap(cx, &keymap_path));
    assert_eq!(loaded, 3);
    draw(&mut visual);

    // Default Undo key now runs the user's overridden action, not Undo.
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(
        cx.read(|cx| cx.global::<TestEditors>().custom_hits.get()),
        1,
        "user keymap override on {UNDO_KEY} must win"
    );
    assert_eq!(stack_items(&visual, &editors.outer_stack), ["item"]);

    // User's custom keys run yard::Undo and yard::Redo on the bound stack.
    press_key(&mut visual, "alt-u");
    draw(&mut visual);
    assert!(stack_items(&visual, &editors.outer_stack).is_empty());

    press_key(&mut visual, "alt-r");
    draw(&mut visual);
    assert_eq!(stack_items(&visual, &editors.outer_stack), ["item"]);

    // User's custom yard::Undo / yard::Redo keys also route to a focused TextInput.
    let input_focus = editors
        .input
        .read_with(&visual, |input, cx| input.focus_handle(cx));
    focus(&mut visual, &input_focus);
    visual.simulate_input("override");
    draw(&mut visual);
    press_key(&mut visual, "alt-u");
    draw(&mut visual);
    assert_eq!(
        editors
            .input
            .read_with(&visual, |input, _| input.text().to_owned()),
        ""
    );
    assert_eq!(stack_items(&visual, &editors.outer_stack), ["item"]);

    press_key(&mut visual, "alt-r");
    draw(&mut visual);
    assert_eq!(
        editors
            .input
            .read_with(&visual, |input, _| input.text().to_owned()),
        "override"
    );
}
