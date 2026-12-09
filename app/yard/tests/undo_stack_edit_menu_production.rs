//! undo-stack (#73) part C, production mode: no stage gate, so `--no-default-features` runs it.
//!
//! `bind_undo_target` is a dev part, so nothing here installs an undo binding. A focused
//! `TextInput` and `TextArea` still undo and redo their own text through the sample app's drawn
//! Edit menu and the platform keys.

use gpui::{
    AnyWindowHandle, App, AppContext, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    Global, InteractiveElement, IntoElement, Modifiers, ParentElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, WindowId, div, px, size,
};
use serde_json::json;
use std::collections::HashMap;
use yard_shell::{Extension, Redo, Undo};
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

#[cfg(target_os = "macos")]
const PASTE_KEY: &str = "cmd-v";
#[cfg(not(target_os = "macos"))]
const PASTE_KEY: &str = "ctrl-v";

struct TextView {
    input: Entity<TextInput>,
    area: Entity<TextArea>,
}

impl Render for TextView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("production-text-view")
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
struct Controls {
    input: Entity<TextInput>,
    area: Entity<TextArea>,
}

#[derive(Default)]
struct Mounted(HashMap<WindowId, Controls>);

impl Global for Mounted {}

fn text_extension(cx: &mut App, ext: &Extension) {
    ext.register(cx, "production_text.view", &[], |_, _, window, cx| {
        let input = cx.new(|cx| TextInput::new(window, cx));
        let area = cx.new(|cx| TextArea::new(window, cx));
        cx.default_global::<Mounted>().0.insert(
            window.window_handle().window_id(),
            Controls {
                input: input.clone(),
                area: area.clone(),
            },
        );
        cx.new(|_| TextView { input, area }).into()
    });
    ext.place_root(cx, "production-text-root", "production_text.view");
}

fn boot(cx: &mut TestAppContext) -> (TestApp, VisualTestContext, Controls) {
    let mut builder = TestApp::builder()
        .application(yard::startup::application())
        .settings(json!({}));
    for &(name, init) in yard::startup::EXTENSIONS {
        builder = builder.extension(name, init);
    }
    builder = builder.extension("production_text", text_extension);
    cx.update(yard::menus::register_catalogs);
    let app = builder.menus(yard::menus::menus).boot(cx);
    #[cfg(target_os = "macos")]
    cx.update(|cx| yard_shell::force_menu_bar(cx, true));
    let handle: AnyWindowHandle = app.window().into();
    cx.simulate_window_resize(handle, size(px(1000.), px(640.)));
    let mut visual = app.visual(cx);
    visual.update(|window, _| window.activate_window());
    draw(&mut visual);
    let controls = cx.read(|cx| {
        cx.global::<Mounted>()
            .0
            .get(&handle.window_id())
            .cloned()
            .expect("text view mounted")
    });
    (app, visual, controls)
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

/// Opens the sample app's drawn Edit menu and returns `(label, enabled)` for Undo and Redo.
fn open_edit_menu(visual: &mut VisualTestContext) -> ((String, bool), (String, bool)) {
    click(visual, "app-menu-2");
    let (_, _, rows) =
        visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("open Edit menu nodes"));
    assert!(rows.len() >= 2, "Edit menu must have Undo and Redo rows");
    let row = |index: usize| {
        (
            rows[index].1.label().unwrap_or_default().to_owned(),
            !rows[index].1.is_disabled(),
        )
    };
    (row(0), row(1))
}

fn close_menu(visual: &mut VisualTestContext) {
    if visual.debug_bounds("menu-surface").is_some() {
        press_key(visual, "escape");
        draw(visual);
        press_key(visual, "escape");
        draw(visual);
    }
    assert!(visual.debug_bounds("menu-surface").is_none());
}

fn input_text(visual: &VisualTestContext, controls: &Controls) -> String {
    controls
        .input
        .read_with(visual, |input, _| input.text().to_owned())
}

fn area_text(visual: &VisualTestContext, controls: &Controls) -> String {
    controls
        .area
        .read_with(visual, |area, _| area.text().to_owned())
}

fn availability(visual: &mut VisualTestContext) -> (bool, bool) {
    visual.update(|window, cx| {
        (
            window.is_action_available(&Undo, cx),
            window.is_action_available(&Redo, cx),
        )
    })
}

#[gpui::test]
fn text_input_undoes_and_redoes_through_the_edit_menu_and_keys_with_no_undo_binding(
    cx: &mut TestAppContext,
) {
    let (_app, mut visual, controls) = boot(cx);
    let input_focus = controls
        .input
        .read_with(&visual, |i, cx| i.focus_handle(cx));
    focus(&mut visual, &input_focus);

    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo".into(), false), ("Redo".into(), false))
    );
    close_menu(&mut visual);

    visual.simulate_input("hello");
    draw(&mut visual);
    visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(" world".into())));
    press_key(&mut visual, PASTE_KEY);
    draw(&mut visual);
    assert_eq!(input_text(&visual, &controls), "hello world");
    assert_eq!(availability(&mut visual), (true, false));

    // Undo through the drawn Edit menu.
    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo".into(), true), ("Redo".into(), false))
    );
    click(&mut visual, "menu-row-0");
    assert_eq!(input_text(&visual, &controls), "hello");

    // Undo through the key.
    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(input_text(&visual, &controls), "");
    assert_eq!(availability(&mut visual), (false, true));

    // Redo through the drawn Edit menu, then through every redo key.
    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo".into(), false), ("Redo".into(), true))
    );
    click(&mut visual, "menu-row-1");
    assert_eq!(input_text(&visual, &controls), "hello");
    for &redo_key in REDO_KEYS {
        press_key(&mut visual, redo_key);
        draw(&mut visual);
        assert_eq!(input_text(&visual, &controls), "hello world", "{redo_key}");
        press_key(&mut visual, UNDO_KEY);
        draw(&mut visual);
        assert_eq!(input_text(&visual, &controls), "hello");
    }
}

#[gpui::test]
fn text_area_undoes_and_redoes_through_the_edit_menu_and_keys_with_no_undo_binding(
    cx: &mut TestAppContext,
) {
    let (_app, mut visual, controls) = boot(cx);
    let area_focus = controls.area.read_with(&visual, |a, cx| a.focus_handle(cx));
    focus(&mut visual, &area_focus);

    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo".into(), false), ("Redo".into(), false))
    );
    close_menu(&mut visual);

    visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("first line".into())));
    press_key(&mut visual, PASTE_KEY);
    draw(&mut visual);
    visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("\nsecond".into())));
    press_key(&mut visual, PASTE_KEY);
    draw(&mut visual);
    assert_eq!(area_text(&visual, &controls), "first line\nsecond");

    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo".into(), true), ("Redo".into(), false))
    );
    click(&mut visual, "menu-row-0");
    assert_eq!(area_text(&visual, &controls), "first line");

    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    assert_eq!(area_text(&visual, &controls), "");
    assert_eq!(availability(&mut visual), (false, true));

    assert_eq!(
        open_edit_menu(&mut visual),
        (("Undo".into(), false), ("Redo".into(), true))
    );
    click(&mut visual, "menu-row-1");
    assert_eq!(area_text(&visual, &controls), "first line");
    for &redo_key in REDO_KEYS {
        press_key(&mut visual, redo_key);
        draw(&mut visual);
        assert_eq!(
            area_text(&visual, &controls),
            "first line\nsecond",
            "{redo_key}"
        );
        press_key(&mut visual, UNDO_KEY);
        draw(&mut visual);
        assert_eq!(area_text(&visual, &controls), "first line");
    }
}
