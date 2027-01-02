#[allow(dead_code)]
#[path = "../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;

use gpui::{
    Action, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement, Modifiers,
    ParentElement, Render, Role, Styled, TestAppContext, VisualTestContext, Window, div, px,
};
use std::{cell::Cell, collections::BTreeSet, rc::Rc};
use yard_shell::Extension;
use yard_test::TestApp;
use yard_ui::{TextArea, TextInput};

#[cfg(target_os = "macos")]
const TOGGLE_KEY: &str = "cmd-shift-p";
#[cfg(not(target_os = "macos"))]
const TOGGLE_KEY: &str = "ctrl-shift-p";

#[cfg(target_os = "macos")]
const OWN_HIDDEN_KEY: &str = "cmd-alt-h";
#[cfg(not(target_os = "macos"))]
const OWN_HIDDEN_KEY: &str = "ctrl-alt-h";

#[cfg(target_os = "macos")]
const UNDO_KEY: &str = "cmd-z";
#[cfg(not(target_os = "macos"))]
const UNDO_KEY: &str = "ctrl-z";

gpui::actions!(hidden_ext_test, [OwnHidden, OwnVisible]);

fn draw(window: gpui::WindowHandle<yard_shell::Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    visual.simulate_click(bounds.center(), Modifiers::default());
}

fn has_modal(visual: &mut VisualTestContext) -> bool {
    visual.update(|window, cx| yard_shell::has_modal(window, cx))
}

fn shown_commands(
    window: gpui::WindowHandle<yard_shell::Shell>,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
) -> Vec<String> {
    visual.simulate_accessibility_activation();
    draw(window, cx);
    assert!(has_modal(visual));
    let tree = visual.update(|window, _| a11y::last_tree(window));
    let mut options: Vec<(usize, String)> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::ListBoxOption)
        .map(|(_, node)| {
            (
                node.position_in_set().expect("row position in the list"),
                node.label().expect("row label").to_owned(),
            )
        })
        .collect();
    options.sort();
    options.into_iter().map(|(_, label)| label).collect()
}

struct Card {
    node: String,
    hidden_runs: Rc<Cell<usize>>,
}

impl Render for Card {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut card = div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full();
        if let Some(handle) = yard_shell::focus_handle(window, cx, &self.node) {
            let runs = self.hidden_runs.clone();
            card = card
                .track_focus(&handle)
                .key_context("hidden_ext_test")
                .on_action(move |_: &OwnHidden, _, _| runs.set(runs.get() + 1))
                .on_action(|_: &OwnVisible, _, _| {});
        }
        card
    }
}

struct InputHost {
    input: Entity<TextInput>,
}

impl Render for InputHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            div()
                .debug_selector(|| "HOST-INPUT".into())
                .w(px(240.))
                .h(px(32.))
                .child(self.input.clone()),
        )
    }
}

fn open_cards_app(
    cx: &mut TestAppContext,
    hidden_runs: Rc<Cell<usize>>,
) -> gpui::WindowHandle<yard_shell::Shell> {
    cx.update(yard_ui::init);
    cx.update(|cx| {
        yard_shell::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);
        let palette = Extension::new(cx, "command_palette").unwrap();
        command_palette::init(cx, &palette);
        let ext = Extension::new(cx, "hidden_ext_test").unwrap();
        ext.bind_keys(
            cx,
            &[(OWN_HIDDEN_KEY, Box::new(OwnHidden), "hidden_ext_test")],
        );
        ext.hide_action::<OwnHidden>(cx);
        // Hiding twice is safe.
        ext.hide_action::<OwnHidden>(cx);
        ext.hide_action::<yard_shell::SplitLeft>(cx);
        ext.hide_action::<yard_shell::ToggleZoom>(cx);
        ext.register(cx, "hidden_ext_test.card", &[], move |node, _, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
                hidden_runs: hidden_runs.clone(),
            })
            .into()
        });
        ext.place_root(cx, "root", "yard.row");
        for node in ["a", "b"] {
            ext.place(cx, node, "hidden_ext_test.card", "root", "children");
        }
    });
    let window = {
        let open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(open.await);
            })
            .detach();
        });
        cx.run_until_parked();
        slot.borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), gpui::size(px(800.), px(600.)));
    draw(window, cx);
    window
}

#[gpui::test]
fn extension_hides_own_and_platform_actions_while_keys_still_run(cx: &mut TestAppContext) {
    let hidden_runs = Rc::new(Cell::new(0));
    let window = open_cards_app(cx, hidden_runs.clone());
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CARD-a");
    draw(window, cx);

    visual.update(|window, cx| {
        let available: Vec<&str> = window
            .available_actions(cx)
            .into_iter()
            .map(|action| action.name())
            .collect();
        for name in [
            OwnHidden::name_for_type(),
            OwnVisible::name_for_type(),
            "yard::SplitLeft",
            "yard::ToggleZoom",
            "command_palette::Toggle",
        ] {
            assert!(
                available.contains(&name),
                "{name} must be available where the focus is"
            );
        }
        assert!(yard_ui::is_action_hidden(cx, OwnHidden::name_for_type()));
        assert!(!yard_ui::is_action_hidden(cx, OwnVisible::name_for_type()));
        assert!(yard_ui::is_action_hidden(cx, "yard::SplitLeft"));
        assert!(yard_ui::is_action_hidden(cx, "yard::ToggleZoom"));
        assert!(yard_ui::is_action_hidden(cx, "command_palette::Toggle"));
        assert!(yard_ui::is_action_hidden(cx, "yard::CloseItemPopup"));
    });

    // Open the palette: hidden actions are omitted, visible sibling stays.
    visual.simulate_keystrokes(TOGGLE_KEY);
    draw(window, cx);
    assert!(has_modal(&mut visual));

    let all = shown_commands(window, cx, &mut visual);
    assert!(
        all.iter()
            .any(|label| label == "hidden ext test: own visible"),
        "visible action must be listed: {all:?}"
    );
    for forbidden in [
        "hidden ext test: own hidden",
        "yard: split left",
        "yard: toggle zoom",
        "command palette: toggle",
        "yard: close item popup",
    ] {
        assert!(
            all.iter().all(|label| label != forbidden),
            "hidden action {forbidden:?} must not be listed in palette: {all:?}"
        );
    }

    // Searching by exact action name still finds nothing for hidden actions.
    for query in [
        "hidden_ext_test::OwnHidden",
        "yard::SplitLeft",
        "yard::ToggleZoom",
        "command_palette::Toggle",
        "yard::CloseItemPopup",
    ] {
        #[cfg(target_os = "macos")]
        visual.simulate_keystrokes("cmd-a");
        #[cfg(not(target_os = "macos"))]
        visual.simulate_keystrokes("ctrl-a");
        visual.simulate_keystrokes("backspace");
        visual.simulate_input(query);
        draw(window, cx);
        assert!(
            shown_commands(window, cx, &mut visual).is_empty(),
            "hidden action query {query:?} must match nothing"
        );
    }

    visual.simulate_keystrokes("escape");
    draw(window, cx);
    assert!(!has_modal(&mut visual));

    // Hidden actions still run when invoked from their key bindings.
    visual.simulate_keystrokes(OWN_HIDDEN_KEY);
    draw(window, cx);
    assert_eq!(
        hidden_runs.get(),
        1,
        "hidden extension action must still run from its key"
    );

    visual.simulate_keystrokes("shift-escape");
    draw(window, cx);
    assert_eq!(
        visual
            .update(|window, cx| yard_shell::zoomed(window, cx))
            .as_deref(),
        Some("a"),
        "hidden yard::ToggleZoom must still run from its key"
    );
}

struct TestInputSlot(Entity<TextInput>);
impl gpui::Global for TestInputSlot {}

fn init_input_host(cx: &mut gpui::App, ext: &Extension) {
    ext.register(cx, "input_host.view", &[], |_, _, window, cx| {
        let input = cx.new(|cx| TextInput::new(window, cx).label("Host input"));
        cx.set_global(TestInputSlot(input.clone()));
        window.focus(&input.focus_handle(cx), cx);
        cx.new(|_| InputHost { input }).into()
    });
    ext.place_root(cx, "root", "input_host.view");
}

#[gpui::test]
fn focused_text_input_lists_copy_cut_paste_select_all_and_hides_movement_and_deletion(
    cx: &mut TestAppContext,
) {
    let app = TestApp::builder()
        .extension("command_palette", command_palette::init)
        .extension("input_host", init_input_host)
        .boot(cx);

    let mut visual = app.visual(cx);
    let bounds = visual
        .debug_bounds("HOST-INPUT")
        .expect("host text input bounds");
    visual.simulate_click(bounds.center(), Modifiers::default());
    visual.simulate_input("hello world");
    visual.simulate_keystrokes(UNDO_KEY);
    app.draw(cx);

    let available: Vec<String> = visual.update(|window, cx| {
        window
            .available_actions(cx)
            .into_iter()
            .map(|action| action.name().to_owned())
            .collect()
    });
    for required in [
        "text_input::Copy",
        "text_input::Cut",
        "text_input::Paste",
        "text_input::SelectAll",
        "text_input::Backspace",
        "text_input::Left",
        "yard::Undo",
        "yard::Redo",
    ] {
        assert!(
            available.iter().any(|name| name == required),
            "{required} must be available on focused TextInput"
        );
    }

    visual.simulate_keystrokes(TOGGLE_KEY);
    app.draw(cx);
    assert!(has_modal(&mut visual));

    let shown = shown_commands(app.window(), cx, &mut visual);
    let unique: BTreeSet<&str> = shown.iter().map(String::as_str).collect();
    assert_eq!(
        unique.len(),
        shown.len(),
        "palette must not show duplicate row labels for focused TextInput: {shown:?}"
    );
    for expected in [
        "text input: copy",
        "text input: cut",
        "text input: paste",
        "text input: select all",
        "Undo",
        "Redo",
    ] {
        assert!(
            shown.iter().any(|label| label == expected),
            "expected {expected:?} in palette for focused TextInput: {shown:?}"
        );
    }
    for forbidden in [
        "text input: backspace",
        "text input: left",
        "text input: right",
        "text input: delete",
        "text input: word left",
        "text input: line start",
        "text input: select left",
        "text input: enter",
        "text area: copy",
        "text area: cut",
        "text area: paste",
        "text area: select all",
        "text completion: accept",
        "text completion: close",
        "text completion: complete",
        "text completion: next",
        "text completion: previous",
    ] {
        assert!(
            shown.iter().all(|label| label != forbidden),
            "hidden action {forbidden:?} must not be listed in palette: {shown:?}"
        );
    }

    visual.simulate_keystrokes("escape");
    app.draw(cx);
    assert!(!has_modal(&mut visual));

    // Hidden keys still move the caret and delete text in the focused TextInput.
    let input = visual.read(|cx| cx.global::<TestInputSlot>().0.clone());
    visual.simulate_click(bounds.center(), Modifiers::default());
    #[cfg(target_os = "macos")]
    visual.simulate_keystrokes("cmd-a");
    #[cfg(not(target_os = "macos"))]
    visual.simulate_keystrokes("ctrl-a");
    visual.simulate_keystrokes("backspace");
    visual.simulate_input("abc");
    visual.simulate_keystrokes("left");
    visual.simulate_keystrokes("backspace");
    app.draw(cx);
    let value = visual.read(|cx| input.read(cx).text().to_owned());
    assert_eq!(
        value, "ac",
        "hidden Left and Backspace keys must still work"
    );
}

struct AreaHost {
    area: Entity<TextArea>,
}

impl Render for AreaHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            div()
                .debug_selector(|| "HOST-AREA".into())
                .w(px(320.))
                .h(px(120.))
                .child(self.area.clone()),
        )
    }
}

struct TestAreaSlot(Entity<TextArea>);
impl gpui::Global for TestAreaSlot {}

fn init_area_host(cx: &mut gpui::App, ext: &Extension) {
    ext.register(cx, "area_host.view", &[], |_, _, window, cx| {
        let area = cx.new(|cx| TextArea::new(window, cx).label("Host area"));
        cx.set_global(TestAreaSlot(area.clone()));
        window.focus(&area.focus_handle(cx), cx);
        cx.new(|_| AreaHost { area }).into()
    });
    ext.place_root(cx, "root", "area_host.view");
}

#[gpui::test]
fn focused_text_area_lists_only_its_four_edit_actions_and_hides_movement_and_deletion(
    cx: &mut TestAppContext,
) {
    let app = TestApp::builder()
        .extension("command_palette", command_palette::init)
        .extension("area_host", init_area_host)
        .boot(cx);

    let mut visual = app.visual(cx);
    let bounds = visual
        .debug_bounds("HOST-AREA")
        .expect("host text area bounds");
    visual.simulate_click(bounds.center(), Modifiers::default());
    visual.simulate_input("hello world");
    visual.simulate_keystrokes(UNDO_KEY);
    app.draw(cx);

    let available: Vec<String> = visual.update(|window, cx| {
        window
            .available_actions(cx)
            .into_iter()
            .map(|action| action.name().to_owned())
            .collect()
    });
    for required in [
        "text_area::Copy",
        "text_area::Cut",
        "text_area::Paste",
        "text_area::SelectAll",
        "text_area::Newline",
        "text_area::Up",
        "text_area::Backspace",
        "yard::Undo",
        "yard::Redo",
    ] {
        assert!(
            available.iter().any(|name| name == required),
            "{required} must be available on focused TextArea"
        );
    }

    visual.simulate_keystrokes(TOGGLE_KEY);
    app.draw(cx);
    assert!(has_modal(&mut visual));

    let shown = shown_commands(app.window(), cx, &mut visual);
    let unique: BTreeSet<&str> = shown.iter().map(String::as_str).collect();
    assert_eq!(
        unique.len(),
        shown.len(),
        "palette must not show duplicate row labels for focused TextArea: {shown:?}"
    );
    for expected in [
        "text area: copy",
        "text area: cut",
        "text area: paste",
        "text area: select all",
        "Undo",
        "Redo",
    ] {
        assert!(
            shown.iter().any(|label| label == expected),
            "expected {expected:?} in palette for focused TextArea: {shown:?}"
        );
    }
    for forbidden in [
        "text area: newline",
        "text area: up",
        "text area: backspace",
        "text input: copy",
        "text input: cut",
        "text input: paste",
        "text input: select all",
        "text completion: accept",
        "text completion: close",
        "text completion: complete",
        "text completion: next",
        "text completion: previous",
    ] {
        assert!(
            shown.iter().all(|label| label != forbidden),
            "action {forbidden:?} must not be listed in palette for focused TextArea: {shown:?}"
        );
    }

    visual.simulate_keystrokes("escape");
    app.draw(cx);
    assert!(!has_modal(&mut visual));

    // Hidden keys still insert a newline, move up, and delete text in the focused TextArea.
    let area = visual.read(|cx| cx.global::<TestAreaSlot>().0.clone());
    visual.simulate_click(bounds.center(), Modifiers::default());
    #[cfg(target_os = "macos")]
    visual.simulate_keystrokes("cmd-a");
    #[cfg(not(target_os = "macos"))]
    visual.simulate_keystrokes("ctrl-a");
    visual.simulate_keystrokes("backspace");
    visual.simulate_input("ab");
    visual.simulate_keystrokes("enter");
    visual.simulate_input("cd");
    visual.simulate_keystrokes("up");
    visual.simulate_keystrokes("backspace");
    app.draw(cx);
    let value = visual.read(|cx| area.read(cx).text().to_owned());
    assert_eq!(
        value, "a\ncd",
        "hidden Newline, Up, and Backspace keys must still work in TextArea"
    );
}
