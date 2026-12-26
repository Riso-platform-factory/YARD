//! undo-stack (#73) part C: sample app Edit menu (`app/yard/src/menus.rs`) and `TextInput` /
//! `TextArea` regression tests.
//!
//! Assumed seams (same small surface as `crates/yard_shell/tests/undo_stack_menu.rs`):
//! - `app/yard/src/menus.rs` wires Edit's Undo and Redo items to `yard_shell::Undo`
//!   (`"yard::Undo"`, `OsAction::Undo`) and `yard_shell::Redo` (`"yard::Redo"`, `OsAction::Redo`),
//!   while keeping Cut, Copy, Paste, and Select All unchanged.
//! - `yard_shell::Extension::bind_undo_target(window, cx, &focus, &stack) -> Subscription` binds
//!   a focus scope to an `Entity<UndoStack<M>>`, syncing any linked `TrackedDocument` on undo/redo.
//! - Focused `TextInput` and `TextArea` continue to undo and redo their own text through the
//!   sample app's Edit menu and platform keys exactly as before.

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
use gpui::{
    Action, AnyWindowHandle, App, AppContext, ClipboardItem, Context, Entity, FocusHandle,
    Focusable, Global, InteractiveElement, IntoElement, Modifiers, OsAction, OwnedMenuItem,
    ParentElement, Render, Styled, Subscription, Task, TestAppContext, VisualTestContext, Window,
    WindowId, div, px, size,
};
use serde_json::json;
use std::{collections::HashMap, convert::Infallible};
use yard_shell::{Extension, Redo, SaveResult, Undo, UndoSize, UndoStack, is_window_edited};
use yard_test::{TestApp, capture_logs, press_key};
use yard_ui::{Menu, TextArea, TextInput};

yard_test::install_before_main!();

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

const SAMPLE_EXT_EN: &str = r#"{
  "list.add_item.undo": "Undo Add Item",
  "list.add_item.redo": "Redo Add Item"
}"#;

const SAMPLE_EXT_VI: &str = r#"{
  "list.add_item.undo": "Hoàn tác Thêm mục",
  "list.add_item.redo": "Làm lại Thêm mục"
}"#;

#[derive(Clone, Debug, Default, PartialEq)]
struct ListDoc {
    items: Vec<String>,
}

impl UndoSize for ListDoc {
    fn undo_size(&self) -> usize {
        self.items.iter().map(String::len).sum()
    }
}

struct RegressionView {
    scope_focus: FocusHandle,
    _binding: Subscription,
    input: Entity<TextInput>,
    area: Entity<TextArea>,
}

impl Render for RegressionView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("sample-undo-scope")
            .track_focus(&self.scope_focus)
            .size_full()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().w(px(240.)).child(self.input.clone()))
            .child(div().w(px(240.)).child(self.area.clone()))
    }
}

#[derive(Clone)]
struct RegressionHandles {
    scope_focus: FocusHandle,
    stack: Entity<UndoStack<ListDoc>>,
    input: Entity<TextInput>,
    area: Entity<TextArea>,
    ext: Extension,
}

#[derive(Default)]
struct RegressionState {
    windows: HashMap<WindowId, RegressionHandles>,
}

impl Global for RegressionState {}

fn regression_ext_init(cx: &mut App, ext: &Extension) {
    ext.register_strings(cx, "en", SAMPLE_EXT_EN).unwrap();
    ext.register_strings(cx, "vi", SAMPLE_EXT_VI).unwrap();

    let extension = ext.clone();
    ext.register(cx, "undo_regression.view", &[], move |_, _, window, cx| {
        let scope_focus = cx.focus_handle().tab_stop(true);
        let stack = cx.new(|_| UndoStack::new("document", ListDoc::default()));
        let binding = extension.bind_undo_target(window, cx, &scope_focus, &stack);
        let input = cx.new(|cx| TextInput::new(window, cx));
        let area = cx.new(|cx| TextArea::new(window, cx));

        let view = cx.new(|cx| {
            cx.observe(&stack, |_, _, cx| cx.notify()).detach();
            RegressionView {
                scope_focus: scope_focus.clone(),
                _binding: binding,
                input: input.clone(),
                area: area.clone(),
            }
        });
        cx.default_global::<RegressionState>().windows.insert(
            window.window_handle().window_id(),
            RegressionHandles {
                scope_focus,
                stack,
                input,
                area,
                ext: extension.clone(),
            },
        );
        view.into()
    });
    ext.place_root(cx, "undo-regression-root", "undo_regression.view");
}

fn boot_sample_app(
    cx: &mut TestAppContext,
    settings: serde_json::Value,
    with_regression_ext: bool,
) -> TestApp {
    let application = yard::startup::application();
    let mut builder = TestApp::builder()
        .application(application)
        .settings(settings);
    for &(name, init) in yard::startup::EXTENSIONS {
        builder = builder.extension(name, init);
    }
    if with_regression_ext {
        builder = builder.extension("undo_regression", regression_ext_init);
    }
    cx.update(yard::menus::register_catalogs);
    builder.menus(yard::menus::menus).boot(cx)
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

fn bound_keys(cx: &App, action: &dyn Action) -> Vec<String> {
    let os = cx.platform_info().os;
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let mut keys: Vec<String> = keymap
        .bindings_for_action(action)
        .filter(|binding| {
            !matches!(action.name(), "yard::Undo" | "yard::Redo")
                || binding
                    .predicate()
                    .is_some_and(|predicate| predicate.to_string() == "Shell")
        })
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

/// Opens the sample app's drawn Edit menu (`app-menu-2`) and returns `(label, enabled)` for
/// Undo and Redo.
fn open_sample_edit_menu(visual: &mut VisualTestContext) -> ((String, bool), (String, bool)) {
    click(visual, "app-menu-2");
    let (_, _, rows) = visual.update(|window, cx| {
        Menu::a11y_nodes(window, cx).expect("open sample Edit menu accessibility nodes")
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

fn close_menu(visual: &mut VisualTestContext) {
    if visual.debug_bounds("menu-surface").is_some() {
        press_key(visual, "escape");
        draw(visual);
        // The first Escape returns to the bar. The second returns to the editor.
        press_key(visual, "escape");
        draw(visual);
    }
    assert!(visual.debug_bounds("menu-surface").is_none());
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExpectedOsAction {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

impl From<OsAction> for ExpectedOsAction {
    fn from(action: OsAction) -> Self {
        match action {
            OsAction::Undo => Self::Undo,
            OsAction::Redo => Self::Redo,
            OsAction::Cut => Self::Cut,
            OsAction::Copy => Self::Copy,
            OsAction::Paste => Self::Paste,
            OsAction::SelectAll => Self::SelectAll,
        }
    }
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
fn edit_menu_entries(
    cx: &App,
) -> Vec<(String, &'static str, Option<ExpectedOsAction>, Vec<String>)> {
    let menus = cx.get_menus().expect("GPUI test platform exposes menus");
    menus[2]
        .items
        .iter()
        .filter_map(|item| match item {
            OwnedMenuItem::Action {
                name,
                action,
                os_action,
                ..
            } => Some((
                name.to_string(),
                action.name(),
                os_action.map(ExpectedOsAction::from),
                bound_keys(cx, action.as_ref()),
            )),
            OwnedMenuItem::Separator => None,
            _ => panic!("unexpected Edit menu item"),
        })
        .collect()
}

#[gpui::test]
fn sample_app_edit_menu_uses_yard_undo_and_redo_with_os_actions_keys_and_vietnamese(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        let app = boot_sample_app(cx, json!({}), false);

        let mut expected_redo: Vec<String> = REDO_KEYS.iter().map(|&k| k.to_owned()).collect();
        expected_redo.sort();

        cx.read(|cx| {
            let entries = edit_menu_entries(cx);
            assert_eq!(entries.len(), 6, "Undo, Redo, Cut, Copy, Paste, Select All");
            assert_eq!(
                entries[0],
                (
                    "Undo".to_owned(),
                    "yard::Undo",
                    Some(ExpectedOsAction::Undo),
                    vec![UNDO_KEY.to_owned()],
                )
            );
            assert_eq!(
                entries[1],
                (
                    "Redo".to_owned(),
                    "yard::Redo",
                    Some(ExpectedOsAction::Redo),
                    expected_redo.clone(),
                )
            );
            let rest: Vec<&'static str> = entries[2..].iter().map(|entry| entry.1).collect();
            assert_eq!(
                rest,
                [
                    "text_input::Cut",
                    "text_input::Copy",
                    "text_input::Paste",
                    "text_input::SelectAll",
                ]
            );
        });

        app.write_settings(cx, json!({ "language": { "locale": "vi" } }));
        cx.read(|cx| {
            let entries = edit_menu_entries(cx);
            assert_eq!(
                entries[0],
                (
                    "Hoàn tác".to_owned(),
                    "yard::Undo",
                    Some(ExpectedOsAction::Undo),
                    vec![UNDO_KEY.to_owned()],
                )
            );
            assert_eq!(
                entries[1],
                (
                    "Làm lại".to_owned(),
                    "yard::Redo",
                    Some(ExpectedOsAction::Redo),
                    expected_redo.clone(),
                )
            );
        });

        trace.assert_no_errors();
    });
}

#[gpui::test]
fn text_input_and_text_area_still_undo_and_redo_through_sample_app_edit_menu_and_keys(
    cx: &mut TestAppContext,
) {
    let app = boot_sample_app(cx, json!({}), true);
    #[cfg(target_os = "macos")]
    cx.update(|cx| yard_shell::force_menu_bar(cx, true));
    let handle: AnyWindowHandle = app.window().into();
    cx.simulate_window_resize(handle, size(px(1000.), px(640.)));
    let mut visual = app.visual(cx);
    visual.update(|window, _| window.activate_window());
    draw(&mut visual);

    let handles = cx.read(|cx| {
        cx.global::<RegressionState>()
            .windows
            .get(&handle.window_id())
            .cloned()
            .expect("regression view mounted")
    });

    // Populate the enclosing bound stack so any accidental fall-through from text controls is caught.
    visual.update(|_, cx| {
        handles.stack.update(cx, |stack, cx| {
            stack
                .edit("list.add_item", |doc| {
                    doc.items.push("keep-me".into());
                    Ok::<(), Infallible>(())
                })
                .unwrap();
            cx.notify();
        });
    });
    draw(&mut visual);

    // 1. TextInput regression: menu and keys undo/redo local text only, with plain labels.
    let input_focus = handles
        .input
        .read_with(&visual, |input, cx| input.focus_handle(cx));
    focus(&mut visual, &input_focus);
    assert_eq!(
        open_sample_edit_menu(&mut visual),
        (("Undo".into(), false), ("Redo".into(), false))
    );
    close_menu(&mut visual);

    visual.simulate_input("hello");
    draw(&mut visual);
    visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(" world".into())));
    press_key(&mut visual, PASTE_KEY);
    draw(&mut visual);
    assert_eq!(
        handles
            .input
            .read_with(&visual, |input, _| input.text().to_owned()),
        "hello world"
    );

    // Undo step 1 through the sample app's drawn Edit menu.
    assert_eq!(
        open_sample_edit_menu(&mut visual),
        (("Undo".into(), true), ("Redo".into(), false))
    );
    click(&mut visual, "menu-row-0");
    assert_eq!(
        handles
            .input
            .read_with(&visual, |input, _| input.text().to_owned()),
        "hello"
    );

    // Undo step 2 through keyboard.
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(
        handles
            .input
            .read_with(&visual, |input, _| input.text().to_owned()),
        ""
    );
    assert_eq!(
        visual.update(|window, cx| (
            window.is_action_available(&Undo, cx),
            window.is_action_available(&Redo, cx),
        )),
        (false, true)
    );

    // Redo step 1 through the sample app's drawn Edit menu.
    assert_eq!(
        open_sample_edit_menu(&mut visual),
        (("Undo".into(), false), ("Redo".into(), true))
    );
    click(&mut visual, "menu-row-1");
    assert_eq!(
        handles
            .input
            .read_with(&visual, |input, _| input.text().to_owned()),
        "hello"
    );

    // Redo step 2 through each platform redo key.
    for &redo_key in REDO_KEYS {
        press_key(&mut visual, redo_key);
        draw(&mut visual);
        assert_eq!(
            handles
                .input
                .read_with(&visual, |input, _| input.text().to_owned()),
            "hello world",
            "TextInput must redo on {redo_key}"
        );
        press_key(&mut visual, UNDO_KEY);
        draw(&mut visual);
        assert_eq!(
            handles
                .input
                .read_with(&visual, |input, _| input.text().to_owned()),
            "hello"
        );
    }

    // Enclosing bound stack stayed untouched throughout TextInput undo/redo.
    assert_eq!(
        handles
            .stack
            .read_with(&visual, |stack, _| stack.state().items.clone()),
        ["keep-me"]
    );

    // 2. TextArea regression: menu and keys undo/redo local text only, with plain labels.
    let area_focus = handles
        .area
        .read_with(&visual, |area, cx| area.focus_handle(cx));
    focus(&mut visual, &area_focus);
    assert_eq!(
        open_sample_edit_menu(&mut visual),
        (("Undo".into(), false), ("Redo".into(), false))
    );
    close_menu(&mut visual);

    // Paste one edit using the GPUI test platform's in-memory clipboard.
    visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("first line".into())));
    press_key(&mut visual, PASTE_KEY);
    draw(&mut visual);
    assert_eq!(
        open_sample_edit_menu(&mut visual),
        (("Undo".into(), true), ("Redo".into(), false))
    );
    click(&mut visual, "menu-row-0");
    assert_eq!(
        handles
            .area
            .read_with(&visual, |area, _| area.text().to_owned()),
        ""
    );

    press_key(&mut visual, REDO_KEYS[0]);
    draw(&mut visual);
    assert_eq!(
        handles
            .area
            .read_with(&visual, |area, _| area.text().to_owned()),
        "first line"
    );
    assert_eq!(
        handles
            .stack
            .read_with(&visual, |stack, _| stack.state().items.clone()),
        ["keep-me"]
    );
}

#[gpui::test]
fn bound_undo_stack_works_through_sample_app_edit_menu_in_english_and_vietnamese(
    cx: &mut TestAppContext,
) {
    let app = boot_sample_app(cx, json!({}), true);
    #[cfg(target_os = "macos")]
    cx.update(|cx| yard_shell::force_menu_bar(cx, true));
    let handle: AnyWindowHandle = app.window().into();
    cx.simulate_window_resize(handle, size(px(1000.), px(640.)));
    let mut visual = app.visual(cx);
    visual.update(|window, _| window.activate_window());
    draw(&mut visual);

    let handles = cx.read(|cx| {
        cx.global::<RegressionState>()
            .windows
            .get(&handle.window_id())
            .cloned()
            .expect("regression view mounted")
    });

    let doc = visual.update(|window, cx| {
        let doc = handles
            .ext
            .track_document(window, cx, "Sample.list", |_, _| {
                Task::ready(SaveResult::Saved)
            });
        handles.stack.update(cx, |stack, cx| {
            stack.track(doc.clone());
            stack
                .edit("list.add_item", |list| {
                    list.items.push("entry".into());
                    Ok::<(), Infallible>(())
                })
                .unwrap();
            stack.sync(cx);
            cx.notify();
        });
        doc
    });
    draw(&mut visual);

    focus(&mut visual, &handles.scope_focus);
    assert!(visual.read(|cx| doc.is_dirty(cx)));
    assert!(visual.update(|window, cx| is_window_edited(window, cx)));

    // English drawn Edit menu shows named Undo; clicking it undoes and syncs the document marker.
    assert_eq!(
        open_sample_edit_menu(&mut visual),
        (("Undo Add Item".into(), true), ("Redo".into(), false))
    );
    click(&mut visual, "menu-row-0");
    assert!(
        handles
            .stack
            .read_with(&visual, |stack, _| stack.state().items.is_empty())
    );
    assert!(!visual.read(|cx| doc.is_dirty(cx)));
    assert!(!visual.update(|window, cx| is_window_edited(window, cx)));

    // Switch to Vietnamese: drawn Edit menu shows Vietnamese named Redo; clicking it redoes and syncs.
    app.write_settings(cx, json!({ "language": { "locale": "vi" } }));
    draw(&mut visual);
    focus(&mut visual, &handles.scope_focus);
    assert_eq!(
        open_sample_edit_menu(&mut visual),
        (
            ("Hoàn tác".into(), false),
            ("Làm lại Thêm mục".into(), true)
        )
    );
    click(&mut visual, "menu-row-1");
    assert_eq!(
        handles
            .stack
            .read_with(&visual, |stack, _| stack.state().items.clone()),
        ["entry"]
    );
    assert!(visual.read(|cx| doc.is_dirty(cx)));
    assert!(visual.update(|window, cx| is_window_edited(window, cx)));
}
