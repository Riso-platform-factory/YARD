use gpui::{
    AppContext, Bounds, ClipboardItem, Context, Entity, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, InteractiveElement, IntoElement, KeyBinding, Keystroke, Modifiers,
    MouseButton, ParentElement, Pixels, Point, Render, StatefulInteractiveElement, Styled,
    TestAppContext, VisualTestContext, Window, accesskit::Role, div, point, px, size,
};
use serde_json::{Map, Value};
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};
use unicode_segmentation::UnicodeSegmentation;
use yard_ui::{
    Menu, NumberField, NumberFieldEvent, TextArea, TextField, TextInput, TextInputEvent,
    bind_number_field_keys, bind_text_area_keys, bind_text_input_keys,
};

const EXPECTED_EN_LABELS: [&str; 6] = ["Undo", "Redo", "Cut", "Copy", "Paste", "Select All"];
const MENU_ROW_SELECTORS: [&str; 16] = [
    "menu-row-0",
    "menu-row-1",
    "menu-row-2",
    "menu-row-3",
    "menu-row-4",
    "menu-row-5",
    "menu-row-6",
    "menu-row-7",
    "menu-row-8",
    "menu-row-9",
    "menu-row-10",
    "menu-row-11",
    "menu-row-12",
    "menu-row-13",
    "menu-row-14",
    "menu-row-15",
];

#[cfg(target_os = "macos")]
const PRIMARY: &str = "cmd";
#[cfg(not(target_os = "macos"))]
const PRIMARY: &str = "ctrl";

gpui::actions!(text_menu_tests, [NextFocus]);

struct AppInitialized;
impl gpui::Global for AppInitialized {}

struct Host<E> {
    root: FocusHandle,
    editor: Entity<E>,
    outside: FocusHandle,
    outside_clicks: Rc<Cell<u32>>,
}

impl<E: Render> Render for Host<E> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let outside = self.outside.clone();
        let clicks = self.outside_clicks.clone();
        div()
            .size_full()
            .relative()
            .key_context("TextMenuTestHost")
            .track_focus(&self.root)
            .on_action(|_: &NextFocus, window, cx| window.focus_next(cx))
            .p_4()
            .child(
                div()
                    .w(px(280.))
                    .debug_selector(|| "editor-host".into())
                    .child(self.editor.clone()),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(12.))
                    .right(px(12.))
                    .w(px(82.))
                    .h(px(28.))
                    .id("outside")
                    .debug_selector(|| "outside".into())
                    .track_focus(&outside)
                    .on_click(move |_, window, cx| {
                        outside.focus(window, cx);
                        clicks.set(clicks.get() + 1);
                    })
                    .child("Outside"),
            )
            .child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

struct Harness<E, R = ()> {
    visual: VisualTestContext,
    entity: Entity<E>,
    outside: FocusHandle,
    events: Rc<RefCell<Vec<R>>>,
}

impl<E: Render + Focusable> Harness<E, ()> {
    fn open(
        cx: &mut TestAppContext,
        build: impl FnOnce(&mut Window, &mut Context<E>) -> E,
    ) -> Self {
        Self::open_inner(cx, build, None::<fn(&mut VisualTestContext, &Entity<E>)>)
    }
}

impl<E: Render + Focusable, R: Clone + 'static> Harness<E, R> {
    fn open_with_events<Ev: 'static>(
        cx: &mut TestAppContext,
        build: impl FnOnce(&mut Window, &mut Context<E>) -> E,
        record: impl Fn(&Ev) -> R + 'static,
    ) -> Self
    where
        E: EventEmitter<Ev>,
    {
        let events = Rc::new(RefCell::new(Vec::new()));
        let seen = events.clone();
        let mut harness = Self::open_inner(
            cx,
            build,
            Some(move |visual: &mut VisualTestContext, entity: &Entity<E>| {
                visual.update(|_, cx| {
                    cx.subscribe(entity, move |_, event: &Ev, _| {
                        seen.borrow_mut().push(record(event));
                    })
                    .detach();
                });
            }),
        );
        harness.events = events;
        harness
    }

    fn open_inner(
        cx: &mut TestAppContext,
        build: impl FnOnce(&mut Window, &mut Context<E>) -> E,
        subscribe: Option<impl FnOnce(&mut VisualTestContext, &Entity<E>)>,
    ) -> Self {
        cx.update(|cx| {
            if !cx.has_global::<AppInitialized>() {
                cx.set_global(AppInitialized);
                yard_settings::init(cx);
                yard_i18n::init(cx);
                yard_ui::init(cx);
                yard_ui::register_text_menu_provider(cx);
                bind_text_input_keys(cx);
                bind_text_area_keys(cx);
                bind_number_field_keys(cx);
                cx.bind_keys([KeyBinding::new("tab", NextFocus, Some("TextMenuTestHost"))]);
            }
            yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        });
        let window = cx.open_window(size(px(640.), px(420.)), |window, cx| Host {
            root: cx.focus_handle(),
            editor: cx.new(|cx| build(window, cx)),
            outside: cx.focus_handle().tab_stop(true),
            outside_clicks: Rc::default(),
        });
        let (entity, outside) = window
            .read_with(cx, |host, _| (host.editor.clone(), host.outside.clone()))
            .unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        if let Some(subscribe) = subscribe {
            subscribe(&mut visual, &entity);
        }
        visual.update(|window, _| window.activate_window());
        let mut harness = Self {
            visual,
            entity,
            outside,
            events: Rc::default(),
        };
        harness.draw();
        harness
    }

    fn draw(&mut self) {
        self.visual.run_until_parked();
        self.visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.visual.run_until_parked();
    }

    fn focus_editor(&mut self) {
        let focus = self.editor_focus();
        self.visual.update(|window, cx| focus.focus(window, cx));
        self.draw();
    }

    fn focus_outside(&mut self) {
        let outside = self.outside.clone();
        self.visual.update(|window, cx| outside.focus(window, cx));
        self.draw();
    }

    fn editor_focus(&self) -> FocusHandle {
        self.visual.read(|cx| self.entity.focus_handle(cx))
    }

    fn focused(&mut self) -> Option<FocusHandle> {
        self.visual.update(|window, cx| window.focused(cx))
    }

    fn update<T>(&mut self, update: impl FnOnce(&mut E, &mut Window, &mut Context<E>) -> T) -> T {
        self.visual.update(|window, cx| {
            self.entity
                .update(cx, |editor, cx| update(editor, window, cx))
        })
    }

    fn read<T>(&self, read: impl FnOnce(&E) -> T) -> T {
        self.entity
            .read_with(&self.visual, |editor, _| read(editor))
    }

    fn key(&mut self, key: &str) {
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .unwrap()
            .with_simulated_ime();
        self.visual
            .update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
        self.visual.simulate_event(gpui::KeyUpEvent { keystroke });
        self.draw();
    }

    fn shortcut(&mut self, key: &str) {
        self.key(&format!("{PRIMARY}-{key}"));
    }

    fn type_text(&mut self, text: &str) {
        self.visual.simulate_input(text);
        self.draw();
    }

    fn bounds(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} was not drawn"))
    }

    fn right_click(&mut self, at: Point<Pixels>) {
        self.visual
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        self.visual
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        self.draw();
    }

    fn click(&mut self, selector: &'static str) {
        let at = self.bounds(selector).center();
        self.visual.simulate_click(at, Modifiers::default());
        self.draw();
    }

    fn clipboard(&self) -> Option<String> {
        self.visual
            .read_from_clipboard()
            .and_then(|item| item.text())
    }

    fn write_clipboard(&self, text: &str) {
        self.visual
            .write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
    }

    fn events(&self) -> Vec<R> {
        self.events.borrow().clone()
    }

    fn open_via_right_click(&mut self, selector: &'static str) {
        let at = self.bounds(selector).center();
        self.right_click(at);
    }

    fn open_via_keyboard(&mut self) {
        self.key("shift-f10");
    }

    fn close_menu(&mut self) {
        self.key("escape");
        self.assert_menu_closed();
    }

    fn assert_menu_closed(&mut self) {
        assert!(
            self.visual.debug_bounds("menu-surface").is_none(),
            "expected menu surface to be closed"
        );
        assert!(
            self.visual
                .update(|window, cx| Menu::a11y_nodes(window, cx))
                .is_none(),
            "expected Menu::a11y_nodes to be None"
        );
    }

    fn menu_items(&mut self) -> Vec<MenuItemRow> {
        menu_items(&mut self.visual)
    }

    fn assert_default_states(&mut self, expected: [bool; 6], context: &str) {
        assert_default_menu_states(&mut self.visual, expected, context);
    }

    fn click_menu_item(&mut self, label: &str) {
        let items = self.menu_items();
        let row = items
            .iter()
            .find(|item| item.label == label)
            .unwrap_or_else(|| panic!("menu item {label:?} not found in {items:?}"));
        self.click(MENU_ROW_SELECTORS[row.index]);
    }

    fn run_menu_item_by_keyboard(&mut self, label: &str) {
        let items = self.menu_items();
        let target = items
            .iter()
            .find(|item| item.label == label)
            .unwrap_or_else(|| panic!("menu item {label:?} not found in {items:?}"));
        assert!(
            target.enabled,
            "cannot activate disabled item {label:?} by keyboard"
        );
        self.key("home");
        for _ in 0..items.len() {
            if selected_menu_label(&mut self.visual).as_deref() == Some(label) {
                self.key("enter");
                return;
            }
            self.key("down");
        }
        panic!("could not reach menu item {label:?} with keyboard navigation");
    }
}

#[derive(Debug, PartialEq, Eq)]
struct MenuItemRow {
    index: usize,
    label: String,
    enabled: bool,
    shortcut: Option<String>,
}

fn menu_items(visual: &mut VisualTestContext) -> Vec<MenuItemRow> {
    let (_, root, rows) = visual
        .update(|window, cx| Menu::a11y_nodes(window, cx))
        .expect("expected a menu to be open");
    assert_eq!(root.role(), Role::Menu);
    let mut items = Vec::new();
    for (index, (_, node)) in rows.into_iter().enumerate() {
        match node.role() {
            Role::Splitter => continue,
            Role::MenuItem => items.push(MenuItemRow {
                index,
                label: node.label().expect("menu item has a label").to_owned(),
                enabled: !node.is_disabled(),
                shortcut: node.keyboard_shortcut().map(str::to_owned),
            }),
            other => panic!("unexpected menu row role {other:?} at index {index}"),
        }
    }
    items
}

fn selected_menu_label(visual: &mut VisualTestContext) -> Option<String> {
    let (_, root, rows) = visual.update(|window, cx| Menu::a11y_nodes(window, cx))?;
    let active = root.active_descendant()?;
    rows.into_iter()
        .find(|(id, _)| *id == active)
        .and_then(|(_, node)| node.label().map(str::to_owned))
}

fn assert_default_menu_states(visual: &mut VisualTestContext, expected: [bool; 6], context: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let items = menu_items(visual);
    let labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(
        labels, EXPECTED_EN_LABELS,
        "{context}: default menu labels and order"
    );
    let enabled: Vec<bool> = items.iter().map(|item| item.enabled).collect();
    assert_eq!(
        enabled,
        expected.to_vec(),
        "{context}: enabled states [Undo, Redo, Cut, Copy, Paste, Select All]"
    );
    for item in &items {
        assert!(
            item.shortcut.is_some(),
            "{context}: expected keyboard shortcut hint on {:?}",
            item.label
        );
    }
    for (label, key) in [("Cut", "x"), ("Copy", "c"), ("Paste", "v")] {
        let hint = Keystroke::parse_with_os(&format!("{PRIMARY}-{key}"), os)
            .unwrap()
            .display(os)
            .to_string();
        let item = items
            .iter()
            .find(|item| item.label == label)
            .unwrap_or_else(|| panic!("{context}: missing {label}"));
        assert_eq!(
            item.shortcut.as_deref(),
            Some(hint.as_str()),
            "{context}: {label} hint must stay {PRIMARY}-{key}"
        );
    }
}

fn input_selection(visual: &mut VisualTestContext, input: &Entity<TextInput>) -> Range<usize> {
    visual.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.selected_text_range(false, window, cx).unwrap().range
        })
    })
}

fn set_input_selection(
    visual: &mut VisualTestContext,
    input: &Entity<TextInput>,
    range: Range<usize>,
) {
    visual.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.set_selected_text_range(range, window, cx);
        });
    });
}

fn input_text(visual: &VisualTestContext, input: &Entity<TextInput>) -> String {
    input.read_with(visual, |input, _| input.text().to_owned())
}

fn input_ime_mark(
    visual: &mut VisualTestContext,
    input: &Entity<TextInput>,
    text: &str,
    selected: Option<Range<usize>>,
) {
    visual.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(None, text, selected, window, cx);
        });
    });
}

fn input_ime_commit(visual: &mut VisualTestContext, input: &Entity<TextInput>, text: &str) {
    visual.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_text_in_range(None, text, window, cx);
        });
    });
}

/// Gives a `TextInput` both an undo step and a redo step:
/// value becomes `"basea"`, undo restores `"base"`, redo restores `"baseab"`.
fn populate_input_undo_and_redo<E: Render + Focusable>(
    harness: &mut Harness<E>,
    input: &Entity<TextInput>,
) {
    harness.focus_editor();
    harness
        .visual
        .update(|_, cx| input.update(cx, |input, cx| input.set_text("base", cx)));
    harness.draw();
    harness.type_text("a");
    harness.key("left");
    harness.key("right");
    harness.type_text("b");
    harness.shortcut("z");
    assert_eq!(input_text(&harness.visual, input), "basea");
}

#[gpui::test]
fn normal_mode_menu_items_and_enabled_states_across_all_four_inputs(cx: &mut TestAppContext) {
    // 1. TextInput
    {
        let mut h = Harness::open(cx, TextInput::new);
        let input = h.entity.clone();
        h.focus_editor();
        assert!(
            h.clipboard().is_none(),
            "clipboard starts empty to prove Paste does not read it"
        );

        // Empty: only Paste enabled (both right-click and shift-f10).
        h.open_via_right_click("editor-host");
        h.assert_default_states(
            [false, false, false, false, true, false],
            "TextInput empty rc",
        );
        h.close_menu();
        h.open_via_keyboard();
        h.assert_default_states(
            [false, false, false, false, true, false],
            "TextInput empty kb",
        );
        h.close_menu();

        // Non-empty without history or selection: Paste + Select All.
        h.update(|input, _, cx| input.set_text("hello", cx));
        h.draw();
        h.open_via_keyboard();
        h.assert_default_states([false, false, false, false, true, true], "TextInput text");
        h.close_menu();

        // Undo available (no redo) + selection: all except Redo.
        h.type_text("!");
        set_input_selection(&mut h.visual, &input, 0..5);
        h.draw();
        h.open_via_keyboard();
        h.assert_default_states([true, false, true, true, true, true], "TextInput undo+sel");
        h.close_menu();

        // Undo + Redo + selection: all six enabled.
        populate_input_undo_and_redo(&mut h, &input);
        set_input_selection(&mut h.visual, &input, 0..4);
        h.draw();
        h.open_via_keyboard();
        h.assert_default_states(
            [true, true, true, true, true, true],
            "TextInput undo+redo+sel",
        );
        h.close_menu();

        // Only redo available (undid all the way to base), no selection.
        h.shortcut("z");
        set_input_selection(&mut h.visual, &input, 4..4);
        h.draw();
        h.open_via_keyboard();
        h.assert_default_states(
            [false, true, false, false, true, true],
            "TextInput redo only",
        );
        h.close_menu();
    }

    // 2. TextArea
    {
        let mut h = Harness::open(cx, TextArea::new);
        h.focus_editor();
        assert!(h.clipboard().is_none());

        h.open_via_right_click("yard-text-area-viewport");
        h.assert_default_states(
            [false, false, false, false, true, false],
            "TextArea empty rc",
        );
        h.close_menu();
        h.open_via_keyboard();
        h.assert_default_states(
            [false, false, false, false, true, false],
            "TextArea empty kb",
        );
        h.close_menu();

        h.update(|area, _, cx| area.set_text("one\ntwo", cx));
        h.draw();
        h.open_via_keyboard();
        h.assert_default_states([false, false, false, false, true, true], "TextArea text");
        h.close_menu();

        h.type_text("a");
        h.key("left");
        h.key("right");
        h.type_text("b");
        h.shortcut("z");
        h.update(|area, window, cx| area.set_selected_text_range(0..3, window, cx));
        h.draw();
        h.open_via_keyboard();
        h.assert_default_states(
            [true, true, true, true, true, true],
            "TextArea undo+redo+sel",
        );
        h.close_menu();

        h.shortcut("z");
        h.update(|area, window, cx| area.set_selected_text_range(0..0, window, cx));
        h.draw();
        h.open_via_keyboard();
        h.assert_default_states(
            [false, true, false, false, true, true],
            "TextArea redo only",
        );
        h.close_menu();
    }

    // 3. TextField
    {
        let mut h = Harness::open(cx, |window, cx| TextField::new(window, cx).label("Name"));
        let input = h.read(|field| field.input().clone());
        h.focus_editor();
        assert!(h.clipboard().is_none());

        h.open_via_right_click("text-field-box");
        h.assert_default_states([false, false, false, false, true, false], "TextField empty");
        h.close_menu();

        populate_input_undo_and_redo(&mut h, &input);
        set_input_selection(&mut h.visual, &input, 1..4);
        h.draw();
        h.open_via_keyboard();
        h.assert_default_states(
            [true, true, true, true, true, true],
            "TextField undo+redo+sel",
        );
        h.close_menu();
    }

    // 4. NumberField
    {
        let mut h = Harness::open(cx, |window, cx| NumberField::new(window, cx).value(12.));
        let input = h.read(|field| field.input().clone());
        h.focus_editor();
        assert!(h.clipboard().is_none());

        // Initial "12": non-empty, no history, no selection.
        h.open_via_right_click("text-field-box");
        h.assert_default_states(
            [false, false, false, false, true, true],
            "NumberField initial",
        );
        h.close_menu();

        // Empty draft: Select All becomes disabled.
        h.shortcut("a");
        h.key("backspace");
        h.open_via_keyboard();
        h.assert_default_states(
            [true, false, false, false, true, false],
            "NumberField empty draft",
        );
        h.close_menu();

        // Undo + Redo + selection.
        h.type_text("3");
        h.key("left");
        h.key("right");
        h.type_text("4");
        h.shortcut("z");
        set_input_selection(&mut h.visual, &input, 0..1);
        h.draw();
        h.open_via_keyboard();
        h.assert_default_states(
            [true, true, true, true, true, true],
            "NumberField undo+redo+sel",
        );
        h.close_menu();
    }
}

#[gpui::test]
fn read_only_mode_disables_edits_but_allows_copy_and_select_all(cx: &mut TestAppContext) {
    // TextInput
    {
        let mut h = Harness::open(cx, TextInput::new);
        let input = h.entity.clone();
        populate_input_undo_and_redo(&mut h, &input);
        h.update(|input, _, cx| input.set_read_only(true, cx));
        set_input_selection(&mut h.visual, &input, 0..4);
        h.draw();

        h.open_via_keyboard();
        h.assert_default_states(
            [false, false, false, true, false, true],
            "TextInput read-only with selection",
        );
        h.click_menu_item("Copy");
        assert_eq!(h.clipboard().as_deref(), Some("base"));

        set_input_selection(&mut h.visual, &input, 0..0);
        h.draw();
        h.open_via_keyboard();
        h.assert_default_states(
            [false, false, false, false, false, true],
            "TextInput read-only without selection",
        );
        h.click_menu_item("Select All");
        assert_eq!(input_selection(&mut h.visual, &input), 0..5);

        h.update(|input, _, cx| input.set_text("", cx));
        h.draw();
        h.open_via_keyboard();
        h.assert_default_states(
            [false, false, false, false, false, false],
            "TextInput read-only empty",
        );
        h.close_menu();
    }

    // TextArea
    {
        let mut h = Harness::open(cx, TextArea::new);
        h.focus_editor();
        h.update(|area, _, cx| area.set_text("line1", cx));
        h.draw();
        h.type_text("a");
        h.key("left");
        h.key("right");
        h.type_text("b");
        h.shortcut("z");
        h.update(|area, _, cx| area.set_read_only(true, cx));
        h.update(|area, window, cx| area.set_selected_text_range(0..5, window, cx));
        h.draw();

        h.open_via_keyboard();
        h.assert_default_states(
            [false, false, false, true, false, true],
            "TextArea read-only with selection",
        );
        h.click_menu_item("Copy");
        assert_eq!(h.clipboard().as_deref(), Some("line1"));

        h.update(|area, _, cx| area.set_text("", cx));
        h.draw();
        h.open_via_keyboard();
        h.assert_default_states(
            [false, false, false, false, false, false],
            "TextArea read-only empty",
        );
        h.close_menu();
    }

    // TextField
    {
        let mut h = Harness::open(cx, |window, cx| TextField::new(window, cx).label("Read"));
        let input = h.read(|field| field.input().clone());
        populate_input_undo_and_redo(&mut h, &input);
        h.update(|field, _, cx| field.set_read_only(true, cx));
        set_input_selection(&mut h.visual, &input, 0..4);
        h.draw();

        h.open_via_keyboard();
        h.assert_default_states(
            [false, false, false, true, false, true],
            "TextField read-only with selection",
        );
        h.close_menu();
    }

    // NumberField
    {
        let mut h = Harness::open(cx, |window, cx| {
            NumberField::new(window, cx).read_only(true).value(42.)
        });
        let input = h.read(|field| field.input().clone());
        h.focus_editor();
        set_input_selection(&mut h.visual, &input, 0..2);
        h.draw();

        h.open_via_keyboard();
        h.assert_default_states(
            [false, false, false, true, false, true],
            "NumberField read-only with selection",
        );
        h.click_menu_item("Copy");
        assert_eq!(h.clipboard().as_deref(), Some("42"));
    }
}

#[gpui::test]
fn masked_mode_disables_cut_and_copy_but_keeps_undo_redo_paste_and_select_all(
    cx: &mut TestAppContext,
) {
    // Masked TextInput
    {
        let mut h = Harness::open(cx, |window, cx| TextInput::new(window, cx).masked(true));
        let input = h.entity.clone();
        populate_input_undo_and_redo(&mut h, &input);
        set_input_selection(&mut h.visual, &input, 0..5);
        h.write_clipboard("untouched");
        h.draw();

        h.open_via_keyboard();
        h.assert_default_states(
            [true, true, false, false, true, true],
            "TextInput masked with selection and history",
        );
        // Clicking disabled Copy or Cut leaves the clipboard and value alone.
        h.click_menu_item("Copy");
        h.click_menu_item("Cut");
        assert_eq!(h.clipboard().as_deref(), Some("untouched"));
        assert_eq!(input_text(&h.visual, &input), "basea");

        // Enabled Paste, Undo, Redo, Select All work on masked input.
        h.click_menu_item("Paste");
        assert_eq!(input_text(&h.visual, &input), "untouched");
        h.open_via_keyboard();
        h.click_menu_item("Undo");
        assert_eq!(input_text(&h.visual, &input), "basea");
        h.open_via_keyboard();
        h.click_menu_item("Redo");
        assert_eq!(input_text(&h.visual, &input), "untouched");
        h.open_via_keyboard();
        h.click_menu_item("Select All");
        assert_eq!(input_selection(&mut h.visual, &input), 0..9);

        // Masked + read-only: only Select All enabled.
        h.update(|input, _, cx| input.set_read_only(true, cx));
        h.draw();
        h.open_via_keyboard();
        h.assert_default_states(
            [false, false, false, false, false, true],
            "TextInput masked + read-only",
        );
        h.close_menu();
    }

    // Masked TextField
    {
        let mut h = Harness::open(cx, |window, cx| {
            TextField::new(window, cx).label("Password").masked(true)
        });
        let input = h.read(|field| field.input().clone());
        populate_input_undo_and_redo(&mut h, &input);
        set_input_selection(&mut h.visual, &input, 0..5);
        h.draw();

        h.open_via_keyboard();
        h.assert_default_states(
            [true, true, false, false, true, true],
            "TextField masked with selection and history",
        );
        h.close_menu();
    }
}

#[gpui::test]
fn disabled_inputs_open_no_menu(cx: &mut TestAppContext) {
    // TextInput constructed disabled
    {
        let mut h = Harness::open(cx, |window, cx| TextInput::new(window, cx).disabled(true));
        h.update(|input, _, cx| input.set_text("locked", cx));
        h.draw();
        h.open_via_right_click("editor-host");
        h.assert_menu_closed();
        let focus = h.editor_focus();
        h.visual
            .update(|window, cx| yard_ui::show_context_menu_for_element(&focus, window, cx));
        h.draw();
        h.assert_menu_closed();
    }

    // TextInput disabled dynamically while focused
    {
        let mut h = Harness::open(cx, TextInput::new);
        h.focus_editor();
        h.update(|input, _, cx| {
            input.set_text("locked", cx);
            input.set_disabled(true, cx);
        });
        h.draw();
        h.open_via_right_click("editor-host");
        h.assert_menu_closed();
        h.open_via_keyboard();
        h.assert_menu_closed();
    }

    // TextField disabled (input and padding)
    {
        let mut h = Harness::open(cx, |window, cx| {
            TextField::new(window, cx).label("Name").disabled(true)
        });
        h.update(|field, _, cx| field.set_text("locked", cx));
        h.draw();
        let box_bounds = h.bounds("text-field-box");
        h.right_click(box_bounds.center());
        h.assert_menu_closed();
        h.right_click(point(box_bounds.left() + px(3.), box_bounds.center().y));
        h.assert_menu_closed();
        let focus = h.editor_focus();
        h.visual
            .update(|window, cx| yard_ui::show_context_menu_for_element(&focus, window, cx));
        h.draw();
        h.assert_menu_closed();
    }

    // NumberField disabled
    {
        let mut h = Harness::open(cx, |window, cx| {
            NumberField::new(window, cx).disabled(true).value(10.)
        });
        h.open_via_right_click("text-field-box");
        h.assert_menu_closed();
        let focus = h.editor_focus();
        h.visual
            .update(|window, cx| yard_ui::show_context_menu_for_element(&focus, window, cx));
        h.draw();
        h.assert_menu_closed();
    }
}

#[gpui::test]
fn composing_mode_disables_undo_and_redo_until_composition_ends(cx: &mut TestAppContext) {
    // TextInput composing
    {
        let mut h = Harness::open(cx, TextInput::new);
        let input = h.entity.clone();
        populate_input_undo_and_redo(&mut h, &input);

        // Start composition with collapsed selection while undo & redo stacks are non-empty.
        input_ime_mark(&mut h.visual, &input, "kan", None);
        h.draw();
        assert!(
            h.update(|input, window, cx| input.marked_text_range(window, cx))
                .is_some()
        );
        h.open_via_keyboard();
        h.assert_default_states(
            [false, false, false, false, true, true],
            "TextInput composing without selection",
        );
        h.close_menu();

        // Composing with an active selection inside the marked text: Undo/Redo stay disabled.
        input_ime_mark(&mut h.visual, &input, "kan", Some(0..3));
        h.draw();
        h.open_via_keyboard();
        h.assert_default_states(
            [false, false, true, true, true, true],
            "TextInput composing with selection",
        );
        h.close_menu();

        // Commit composition: Undo re-enables.
        input_ime_commit(&mut h.visual, &input, "漢");
        h.draw();
        assert!(
            h.update(|input, window, cx| input.marked_text_range(window, cx))
                .is_none()
        );
        h.open_via_keyboard();
        h.assert_default_states(
            [true, false, false, false, true, true],
            "TextInput after composition commit",
        );
        h.close_menu();
    }

    // TextArea composing
    {
        let mut h = Harness::open(cx, TextArea::new);
        h.focus_editor();
        h.update(|area, _, cx| area.set_text("base", cx));
        h.draw();
        h.type_text("a");
        h.key("left");
        h.key("right");
        h.type_text("b");
        h.shortcut("z");
        assert_eq!(h.read(|area| area.text().to_owned()), "basea");

        h.update(|area, window, cx| {
            area.replace_and_mark_text_in_range(None, "kan", Some(3..3), window, cx);
        });
        h.draw();
        assert!(
            h.update(|area, window, cx| area.marked_text_range(window, cx))
                .is_some()
        );
        h.open_via_keyboard();
        h.assert_default_states(
            [false, false, false, false, true, true],
            "TextArea composing without selection",
        );
        h.close_menu();

        // Composing with an active selection inside the marked text: Undo/Redo stay disabled.
        h.update(|area, window, cx| {
            area.replace_and_mark_text_in_range(None, "kan", Some(0..3), window, cx);
        });
        h.draw();
        h.open_via_keyboard();
        h.assert_default_states(
            [false, false, true, true, true, true],
            "TextArea composing with selection",
        );
        h.close_menu();

        h.update(|area, window, cx| area.replace_text_in_range(None, "漢", window, cx));
        h.draw();
        h.open_via_keyboard();
        h.assert_default_states(
            [true, false, false, false, true, true],
            "TextArea after composition commit",
        );
        h.close_menu();
    }

    // TextField composing
    {
        let mut h = Harness::open(cx, |window, cx| TextField::new(window, cx).label("IME"));
        let input = h.read(|field| field.input().clone());
        populate_input_undo_and_redo(&mut h, &input);
        input_ime_mark(&mut h.visual, &input, "vie", None);
        h.draw();
        h.open_via_keyboard();
        h.assert_default_states(
            [false, false, false, false, true, true],
            "TextField composing",
        );
        h.close_menu();
    }

    // NumberField composing
    {
        let mut h = Harness::open(cx, |window, cx| NumberField::new(window, cx).value(1.));
        let input = h.read(|field| field.input().clone());
        populate_input_undo_and_redo(&mut h, &input);
        input_ime_mark(&mut h.visual, &input, "2", None);
        h.draw();
        h.open_via_keyboard();
        h.assert_default_states(
            [false, false, false, false, true, true],
            "NumberField composing",
        );
        h.close_menu();
    }
}

#[gpui::test]
fn menu_items_run_input_actions_in_focus_context_matching_keys(cx: &mut TestAppContext) {
    // TextInput: pointer clicks + keyboard activation, clipboard, undo stack, focus return
    {
        let mut h = Harness::open(cx, TextInput::new);
        let input = h.entity.clone();
        let focus = h.editor_focus();
        h.focus_editor();
        h.type_text("hello world");
        set_input_selection(&mut h.visual, &input, 6..11);
        h.draw();

        // Copy via pointer click
        let wrapper = h.bounds("editor-host");
        let inside = h
            .update(|input, window, cx| input.bounds_for_range(6..11, wrapper, window, cx))
            .expect("selection bounds")
            .center();
        h.right_click(inside);
        h.click_menu_item("Copy");
        h.assert_menu_closed();
        assert_eq!(h.focused(), Some(focus.clone()));
        assert_eq!(h.clipboard().as_deref(), Some("world"));
        assert_eq!(input_text(&h.visual, &input), "hello world");

        // Cut via keyboard activation
        set_input_selection(&mut h.visual, &input, 6..11);
        h.draw();
        h.open_via_keyboard();
        h.run_menu_item_by_keyboard("Cut");
        h.assert_menu_closed();
        assert_eq!(h.focused(), Some(focus.clone()));
        assert_eq!(h.clipboard().as_deref(), Some("world"));
        assert_eq!(input_text(&h.visual, &input), "hello ");

        // Undo -> Redo
        h.open_via_keyboard();
        h.click_menu_item("Undo");
        assert_eq!(input_text(&h.visual, &input), "hello world");
        assert_eq!(h.focused(), Some(focus.clone()));

        h.open_via_keyboard();
        h.click_menu_item("Redo");
        assert_eq!(input_text(&h.visual, &input), "hello ");
        assert_eq!(h.focused(), Some(focus.clone()));

        // Paste normalizes newlines to spaces just like TextInput's key action
        h.write_clipboard("one\ntwo");
        h.open_via_keyboard();
        h.click_menu_item("Paste");
        assert_eq!(input_text(&h.visual, &input), "hello one two");

        // Select All
        h.open_via_keyboard();
        h.click_menu_item("Select All");
        assert_eq!(input_selection(&mut h.visual, &input), 0..13);
        assert_eq!(h.focused(), Some(focus));
    }

    // TextArea: preserves newlines on Paste and updates undo_len identically
    {
        let mut h = Harness::open(cx, TextArea::new);
        let focus = h.editor_focus();
        h.focus_editor();
        h.type_text("alpha");
        h.key("enter");
        h.type_text("beta");
        assert_eq!(h.read(|area| area.text().to_owned()), "alpha\nbeta");

        h.open_via_keyboard();
        h.click_menu_item("Select All");
        assert_eq!(h.read(TextArea::selection), 0..10);

        h.open_via_keyboard();
        h.click_menu_item("Copy");
        assert_eq!(h.clipboard().as_deref(), Some("alpha\nbeta"));

        h.open_via_keyboard();
        h.click_menu_item("Cut");
        assert_eq!(h.read(|area| area.text().to_owned()), "");
        assert!(h.read(TextArea::undo_len) >= 1);

        h.write_clipboard("first\nsecond");
        h.open_via_keyboard();
        h.click_menu_item("Paste");
        assert_eq!(h.read(|area| area.text().to_owned()), "first\nsecond");

        h.open_via_keyboard();
        h.click_menu_item("Undo");
        assert_eq!(h.read(|area| area.text().to_owned()), "");

        h.open_via_keyboard();
        h.click_menu_item("Redo");
        assert_eq!(h.read(|area| area.text().to_owned()), "first\nsecond");
        assert_eq!(h.focused(), Some(focus));
    }

    // TextField: respects max_length on Paste and relays TextInputEvent::Changed
    {
        let mut h = Harness::open_with_events(
            cx,
            |window, cx| TextField::new(window, cx).label("Code").max_length(4),
            |event: &TextInputEvent| match event {
                TextInputEvent::Changed => "changed",
                TextInputEvent::Confirmed => "confirmed",
            },
        );
        h.focus_editor();
        h.write_clipboard("abcdef");
        h.open_via_keyboard();
        h.click_menu_item("Paste");
        assert_eq!(h.read(|field| field.text().to_owned()), "abcd");
        assert_eq!(h.events(), ["changed"]);

        h.open_via_keyboard();
        h.click_menu_item("Select All");
        h.open_via_keyboard();
        h.click_menu_item("Cut");
        assert_eq!(h.read(|field| field.text().to_owned()), "");
        assert_eq!(h.clipboard().as_deref(), Some("abcd"));

        h.open_via_keyboard();
        h.click_menu_item("Undo");
        assert_eq!(h.read(|field| field.text().to_owned()), "abcd");

        h.open_via_keyboard();
        h.click_menu_item("Redo");
        assert_eq!(h.read(|field| field.text().to_owned()), "");
    }
}

#[gpui::test]
fn right_click_inside_selection_keeps_it_and_outside_moves_caret_first(cx: &mut TestAppContext) {
    // TextInput
    {
        let mut h = Harness::open(cx, TextInput::new);
        let input = h.entity.clone();
        h.focus_editor();
        h.update(|input, _, cx| input.set_text("hello world", cx));
        set_input_selection(&mut h.visual, &input, 6..11);
        h.draw();

        let wrapper = h.bounds("editor-host");
        let inside = h
            .update(|input, window, cx| input.bounds_for_range(6..11, wrapper, window, cx))
            .expect("selection bounds")
            .center();
        let inside_index = h
            .update(|input, window, cx| input.character_index_for_point(inside, window, cx))
            .expect("index inside selection");
        assert!(
            (6..=11).contains(&inside_index),
            "inside point maps into 6..=11, got {inside_index}"
        );

        // Right-click inside the selection keeps it and enables Cut/Copy.
        h.right_click(inside);
        assert_eq!(input_selection(&mut h.visual, &input), 6..11);
        h.assert_default_states(
            [false, false, true, true, true, true],
            "TextInput right-click inside selection",
        );
        h.click_menu_item("Copy");
        assert_eq!(h.clipboard().as_deref(), Some("world"));
        assert_eq!(input_selection(&mut h.visual, &input), 6..11);

        // Right-click outside the selection moves the caret there first and disables Cut/Copy.
        let outside = h
            .update(|input, window, cx| input.bounds_for_range(1..2, wrapper, window, cx))
            .expect("outside char bounds")
            .center();
        let outside_index = h
            .update(|input, window, cx| input.character_index_for_point(outside, window, cx))
            .expect("index outside selection");
        assert!(
            outside_index < 6,
            "outside point must land before selection, got {outside_index}"
        );

        h.right_click(outside);
        assert_eq!(
            input_selection(&mut h.visual, &input),
            outside_index..outside_index
        );
        h.assert_default_states(
            [false, false, false, false, true, true],
            "TextInput right-click outside selection",
        );
        h.write_clipboard("X");
        h.click_menu_item("Paste");
        let mut expected = "hello world".to_owned();
        expected.insert(outside_index, 'X');
        assert_eq!(input_text(&h.visual, &input), expected);
    }

    // TextArea
    {
        let mut h = Harness::open(cx, TextArea::new);
        h.focus_editor();
        h.update(|area, _, cx| area.set_text("alpha beta\ngamma delta", cx));
        h.update(|area, window, cx| area.set_selected_text_range(6..10, window, cx));
        h.draw();

        let viewport = h.bounds("yard-text-area-viewport");
        let inside = h
            .update(|area, window, cx| area.bounds_for_range(6..10, viewport, window, cx))
            .expect("TextArea selection bounds")
            .center();
        h.right_click(inside);
        assert_eq!(h.read(TextArea::selection), 6..10);
        h.assert_default_states(
            [false, false, true, true, true, true],
            "TextArea right-click inside selection",
        );
        h.click_menu_item("Copy");
        assert_eq!(h.clipboard().as_deref(), Some("beta"));

        let outside = h
            .update(|area, window, cx| area.bounds_for_range(12..14, viewport, window, cx))
            .expect("TextArea second-line bounds")
            .center();
        let outside_index = h
            .update(|area, window, cx| area.character_index_for_point(outside, window, cx))
            .expect("TextArea outside index");
        assert!(
            outside_index >= 11,
            "expected click on second line, got {outside_index}"
        );

        h.right_click(outside);
        assert_eq!(h.read(TextArea::selection), outside_index..outside_index);
        h.assert_default_states(
            [false, false, false, false, true, true],
            "TextArea right-click outside selection",
        );
        h.close_menu();
    }
}

#[gpui::test]
fn text_field_padding_opens_the_same_menu_as_its_input(cx: &mut TestAppContext) {
    let mut h = Harness::open(cx, |window, cx| TextField::new(window, cx).label("Email"));
    let input = h.read(|field| field.input().clone());
    let focus = h.editor_focus();
    populate_input_undo_and_redo(&mut h, &input);
    set_input_selection(&mut h.visual, &input, 0..4);
    h.draw();

    let box_bounds = h.bounds("text-field-box");
    // TextField chrome uses border_1 (1px) + px_2 (8px) + py_1 (4px), so 3px from left/right
    // and 2px from top/bottom land inside the padding around the inner TextInput.
    let padding_points = [
        (
            "left padding",
            point(box_bounds.left() + px(3.), box_bounds.center().y),
        ),
        (
            "right padding",
            point(box_bounds.right() - px(3.), box_bounds.center().y),
        ),
        (
            "top padding",
            point(box_bounds.center().x, box_bounds.top() + px(2.)),
        ),
        (
            "bottom padding",
            point(box_bounds.center().x, box_bounds.bottom() - px(2.)),
        ),
    ];
    for (edge, at) in padding_points {
        set_input_selection(&mut h.visual, &input, 0..4);
        h.draw();
        h.right_click(at);
        let items = h.menu_items();
        let labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(labels, EXPECTED_EN_LABELS, "TextField {edge}");
        assert!(items[0].enabled, "Undo enabled on {edge}");
        assert!(items[1].enabled, "Redo enabled on {edge}");
        assert!(items[4].enabled, "Paste enabled on {edge}");
        assert!(items[5].enabled, "Select All enabled on {edge}");
        h.close_menu();
    }

    // Running an item from a padding-opened menu operates on the TextField and returns focus.
    h.write_clipboard("hi");
    h.right_click(point(box_bounds.left() + px(3.), box_bounds.center().y));
    h.click_menu_item("Select All");
    assert_eq!(input_selection(&mut h.visual, &input), 0..5);
    assert_eq!(h.focused(), Some(focus.clone()));

    h.right_click(point(box_bounds.right() - px(3.), box_bounds.center().y));
    h.click_menu_item("Paste");
    assert_eq!(h.read(|field| field.text().to_owned()), "baseahi");
    assert_eq!(h.focused(), Some(focus));
}

#[gpui::test]
fn number_field_menu_keeps_draft_until_focus_leaves_field_and_menu(cx: &mut TestAppContext) {
    let mut h = Harness::open_with_events(
        cx,
        |window, cx| {
            NumberField::new(window, cx)
                .label("Opacity")
                .range(0., 100.)
                .precision(1)
                .value(12.)
        },
        |event: &NumberFieldEvent| match event {
            NumberFieldEvent::Changed(value) => ("changed", *value),
            NumberFieldEvent::Confirmed(value) => ("confirmed", *value),
        },
    );
    let input = h.read(|field| field.input().clone());
    let focus = h.editor_focus();
    h.focus_editor();

    // Enter a partial/invalid draft "-" that would revert to "12.0" if blur committed it.
    h.shortcut("a");
    h.key("backspace");
    h.type_text("-");
    assert_eq!(input_text(&h.visual, &input), "-");
    assert_eq!(h.read(NumberField::value), 12.);
    assert!(h.events().is_empty());

    // Opening via right-click or shift-f10 and closing with escape must not commit the draft.
    h.open_via_right_click("text-field-box");
    assert_eq!(input_text(&h.visual, &input), "-");
    assert_eq!(h.read(NumberField::value), 12.);
    assert!(h.events().is_empty());
    h.close_menu();
    assert_eq!(h.focused(), Some(focus.clone()));
    assert_eq!(input_text(&h.visual, &input), "-");
    assert_eq!(h.read(NumberField::value), 12.);
    assert!(h.events().is_empty());

    h.open_via_keyboard();
    assert_eq!(input_text(&h.visual, &input), "-");
    assert_eq!(h.read(NumberField::value), 12.);
    h.close_menu();

    // Running every menu action keeps the draft uncommitted.
    h.write_clipboard("5");
    h.open_via_keyboard();
    h.click_menu_item("Paste");
    assert_eq!(input_text(&h.visual, &input), "-5");
    assert_eq!(h.read(NumberField::value), 12.);
    assert!(h.events().is_empty());

    h.open_via_keyboard();
    h.click_menu_item("Select All");
    assert_eq!(input_selection(&mut h.visual, &input), 0..2);
    assert_eq!(h.read(NumberField::value), 12.);

    h.open_via_keyboard();
    h.click_menu_item("Copy");
    assert_eq!(h.clipboard().as_deref(), Some("-5"));
    assert_eq!(h.read(NumberField::value), 12.);

    h.open_via_keyboard();
    h.click_menu_item("Cut");
    assert_eq!(input_text(&h.visual, &input), "");
    assert_eq!(h.read(NumberField::value), 12.);

    h.open_via_keyboard();
    h.click_menu_item("Undo");
    assert_eq!(input_text(&h.visual, &input), "-5");
    assert_eq!(h.read(NumberField::value), 12.);

    h.open_via_keyboard();
    h.click_menu_item("Redo");
    assert_eq!(input_text(&h.visual, &input), "");
    assert_eq!(h.read(NumberField::value), 12.);

    h.write_clipboard("42.5");
    h.open_via_keyboard();
    h.click_menu_item("Paste");
    assert_eq!(input_text(&h.visual, &input), "42.5");
    assert_eq!(h.read(NumberField::value), 12.);
    assert!(h.events().is_empty());

    // Leaving the field after the menu closed commits the draft.
    h.click("outside");
    h.draw();
    assert_eq!(h.focused(), Some(h.outside.clone()));
    assert_eq!(h.read(NumberField::value), 42.5);
    assert_eq!(input_text(&h.visual, &input), "42.5");
    assert_eq!(h.events(), [("changed", 42.5)]);

    // Leaving directly from an OPEN menu by clicking outside closes the menu and commits the draft.
    h.focus_editor();
    h.shortcut("a");
    h.key("backspace");
    h.type_text("75");
    assert_eq!(input_text(&h.visual, &input), "75");
    assert_eq!(h.read(NumberField::value), 42.5);

    h.open_via_keyboard();
    assert_eq!(input_text(&h.visual, &input), "75");
    assert_eq!(h.read(NumberField::value), 42.5);
    h.click("outside");
    h.draw();
    h.assert_menu_closed();
    assert_eq!(h.focused(), Some(h.outside.clone()));
    assert_eq!(h.read(NumberField::value), 75.);
    assert_eq!(input_text(&h.visual, &input), "75.0");
    assert_eq!(h.events(), [("changed", 42.5), ("changed", 75.)]);

    // Leaving directly from an open menu with an invalid draft reverts to the committed value.
    h.focus_editor();
    h.shortcut("a");
    h.key("backspace");
    h.type_text("oops");
    h.open_via_keyboard();
    h.focus_outside();
    h.draw();
    h.assert_menu_closed();
    assert_eq!(h.read(NumberField::value), 75.);
    assert_eq!(input_text(&h.visual, &input), "75.0");
    assert_eq!(h.events(), [("changed", 42.5), ("changed", 75.)]);
}

#[gpui::test]
fn context_menu_false_turns_menu_off_and_extend_context_menu_appends_items(
    cx: &mut TestAppContext,
) {
    // --- Opt-out: .context_menu(false) ---
    {
        let mut h = Harness::open(cx, |window, cx| {
            TextInput::new(window, cx).context_menu(false)
        });
        h.focus_editor();
        h.open_via_right_click("editor-host");
        h.assert_menu_closed();
        h.open_via_keyboard();
        h.assert_menu_closed();
        let focus = h.editor_focus();
        h.visual
            .update(|window, cx| yard_ui::show_context_menu_for_element(&focus, window, cx));
        h.draw();
        h.assert_menu_closed();
    }
    {
        let mut h = Harness::open(cx, |window, cx| {
            TextArea::new(window, cx).context_menu(false)
        });
        h.focus_editor();
        h.open_via_right_click("yard-text-area-viewport");
        h.assert_menu_closed();
        h.open_via_keyboard();
        h.assert_menu_closed();
    }
    {
        let mut h = Harness::open(cx, |window, cx| {
            TextField::new(window, cx)
                .label("No menu")
                .context_menu(false)
        });
        h.focus_editor();
        let box_bounds = h.bounds("text-field-box");
        h.right_click(box_bounds.center());
        h.assert_menu_closed();
        h.right_click(point(box_bounds.left() + px(3.), box_bounds.center().y));
        h.assert_menu_closed();
        h.open_via_keyboard();
        h.assert_menu_closed();
    }
    {
        let mut h = Harness::open(cx, |window, cx| {
            NumberField::new(window, cx).context_menu(false).value(5.)
        });
        h.focus_editor();
        h.open_via_right_click("text-field-box");
        h.assert_menu_closed();
        h.open_via_keyboard();
        h.assert_menu_closed();
    }

    // --- Extension: .extend_context_menu(|menu, window, cx| ...) ---
    // TextInput
    {
        let hits = Rc::new(Cell::new(0u32));
        let hit_counter = hits.clone();
        let mut h = Harness::open(cx, move |window, cx| {
            let hit_counter = hit_counter.clone();
            TextInput::new(window, cx).extend_context_menu(move |menu, _, _| {
                let hit_counter = hit_counter.clone();
                menu.separator().entry("Insert stamp", move |_, _| {
                    hit_counter.set(hit_counter.get() + 1);
                })
            })
        });
        let focus = h.editor_focus();
        h.focus_editor();
        h.open_via_keyboard();
        let labels: Vec<String> = h.menu_items().into_iter().map(|i| i.label).collect();
        assert_eq!(
            labels,
            [
                "Undo",
                "Redo",
                "Cut",
                "Copy",
                "Paste",
                "Select All",
                "Insert stamp"
            ]
        );
        h.click_menu_item("Insert stamp");
        h.assert_menu_closed();
        assert_eq!(hits.get(), 1);
        assert_eq!(h.focused(), Some(focus));
    }

    // TextArea
    {
        let hits = Rc::new(Cell::new(0u32));
        let hit_counter = hits.clone();
        let mut h = Harness::open(cx, move |window, cx| {
            let hit_counter = hit_counter.clone();
            TextArea::new(window, cx).extend_context_menu(move |menu, _, _| {
                let hit_counter = hit_counter.clone();
                menu.separator().entry("Wrap lines", move |_, _| {
                    hit_counter.set(hit_counter.get() + 1);
                })
            })
        });
        h.focus_editor();
        h.open_via_keyboard();
        let labels: Vec<String> = h.menu_items().into_iter().map(|i| i.label).collect();
        assert_eq!(
            labels,
            [
                "Undo",
                "Redo",
                "Cut",
                "Copy",
                "Paste",
                "Select All",
                "Wrap lines"
            ]
        );
        h.click_menu_item("Wrap lines");
        assert_eq!(hits.get(), 1);
    }

    // TextField (including right-click on padding)
    {
        let hits = Rc::new(Cell::new(0u32));
        let hit_counter = hits.clone();
        let mut h = Harness::open(cx, move |window, cx| {
            let hit_counter = hit_counter.clone();
            TextField::new(window, cx)
                .label("Slug")
                .extend_context_menu(move |menu, _, _| {
                    let hit_counter = hit_counter.clone();
                    menu.separator().entry("Slugify", move |_, _| {
                        hit_counter.set(hit_counter.get() + 1);
                    })
                })
        });
        h.focus_editor();
        let box_bounds = h.bounds("text-field-box");
        h.right_click(point(box_bounds.left() + px(3.), box_bounds.center().y));
        let labels: Vec<String> = h.menu_items().into_iter().map(|i| i.label).collect();
        assert_eq!(
            labels,
            [
                "Undo",
                "Redo",
                "Cut",
                "Copy",
                "Paste",
                "Select All",
                "Slugify"
            ]
        );
        h.click_menu_item("Slugify");
        assert_eq!(hits.get(), 1);
    }

    // NumberField
    {
        let hits = Rc::new(Cell::new(0u32));
        let hit_counter = hits.clone();
        let mut h = Harness::open(cx, move |window, cx| {
            let hit_counter = hit_counter.clone();
            NumberField::new(window, cx)
                .extend_context_menu(move |menu, _, _| {
                    let hit_counter = hit_counter.clone();
                    menu.separator().entry("Reset default", move |_, _| {
                        hit_counter.set(hit_counter.get() + 1);
                    })
                })
                .value(8.)
        });
        h.focus_editor();
        h.open_via_keyboard();
        let labels: Vec<String> = h.menu_items().into_iter().map(|i| i.label).collect();
        assert_eq!(
            labels,
            [
                "Undo",
                "Redo",
                "Cut",
                "Copy",
                "Paste",
                "Select All",
                "Reset default"
            ]
        );
        h.click_menu_item("Reset default");
        assert_eq!(hits.get(), 1);
    }

    // Disabled input with extend_context_menu still opens no menu.
    {
        let mut h = Harness::open(cx, |window, cx| {
            TextInput::new(window, cx)
                .disabled(true)
                .extend_context_menu(|menu, _, _| menu.entry("Never shown", |_, _| {}))
        });
        h.open_via_right_click("editor-host");
        h.assert_menu_closed();
    }
}

#[gpui::test]
fn default_menu_labels_follow_yard_ui_english_and_vietnamese_locales(cx: &mut TestAppContext) {
    fn catalog(source: &str) -> Map<String, Value> {
        serde_json::from_str(source).expect("valid locale json")
    }

    let en = catalog(include_str!("../locales/en.json"));
    let vi = catalog(include_str!("../locales/vi.json"));
    assert_eq!(
        en.len(),
        vi.len(),
        "en.json and vi.json must match in key count"
    );
    assert!(
        en.keys().all(|key| vi.contains_key(key)),
        "vi.json must contain every key in en.json"
    );

    let expected_vi: Vec<String> = EXPECTED_EN_LABELS
        .iter()
        .map(|english| {
            let key = en
                .iter()
                .find_map(|(key, value)| (value.as_str() == Some(*english)).then_some(key))
                .unwrap_or_else(|| {
                    panic!("crates/yard_ui/locales/en.json is missing a key with value {english:?}")
                });
            let vietnamese = vi
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_else(|| panic!("vi.json missing translation for {key:?}"));
            assert_ne!(
                vietnamese, *english,
                "yard_ui.{key} must have a distinct Vietnamese translation"
            );
            vietnamese.to_owned()
        })
        .collect();
    let expected_en: Vec<String> = EXPECTED_EN_LABELS.iter().map(|s| (*s).to_owned()).collect();

    fn check_locales<E: Render + Focusable>(
        harness: &mut Harness<E>,
        expected_en: &[String],
        expected_vi: &[String],
        name: &str,
    ) {
        harness.focus_editor();
        for (locale, expected) in [("en", expected_en), ("vi", expected_vi)] {
            harness
                .visual
                .update(|_, cx| yard_i18n::set_system_locale_for_tests(cx, Some(locale)));
            harness.draw();
            harness
                .visual
                .read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), locale));
            harness.open_via_keyboard();
            let actual: Vec<String> = harness
                .menu_items()
                .into_iter()
                .map(|item| item.label)
                .collect();
            assert_eq!(actual, expected, "{name} menu labels in locale {locale}");
            harness.close_menu();
        }
    }

    let mut input = Harness::open(cx, TextInput::new);
    check_locales(&mut input, &expected_en, &expected_vi, "TextInput");

    let mut area = Harness::open(cx, TextArea::new);
    check_locales(&mut area, &expected_en, &expected_vi, "TextArea");

    let mut field = Harness::open(cx, |window, cx| TextField::new(window, cx).label("Field"));
    check_locales(&mut field, &expected_en, &expected_vi, "TextField");

    let mut number = Harness::open(cx, |window, cx| NumberField::new(window, cx).value(1.));
    check_locales(&mut number, &expected_en, &expected_vi, "NumberField");
}

struct PopoverInputCard {
    focus: FocusHandle,
    input: Entity<TextInput>,
}

impl EventEmitter<gpui::DismissEvent> for PopoverInputCard {}

impl Focusable for PopoverInputCard {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PopoverInputCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("popover-input-card")
            .debug_selector(|| "popover-input-card".into())
            .track_focus(&self.focus)
            .p_2()
            .child(
                div()
                    .w(px(220.))
                    .debug_selector(|| "popover-text-input".into())
                    .child(self.input.clone()),
            )
    }
}

struct PopoverTriggerView {
    focus: FocusHandle,
    input: Rc<RefCell<Option<Entity<TextInput>>>>,
}

impl Focusable for PopoverTriggerView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PopoverTriggerView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let slot = self.input.clone();
        div()
            .debug_selector(|| "popover-trigger-host".into())
            .track_focus(&self.focus)
            .child(yard_ui::Popover::new(
                "input-menu-popover",
                yard_ui::Button::new("input-menu-popover-trigger", "Open"),
                move |window, cx| {
                    let slot = slot.clone();
                    cx.new(|cx| {
                        let input = cx.new(|cx| TextInput::new(window, cx));
                        input.read(cx).focus_handle(cx).focus(window, cx);
                        *slot.borrow_mut() = Some(input.clone());
                        PopoverInputCard {
                            focus: cx.focus_handle(),
                            input,
                        }
                    })
                },
            ))
    }
}

#[gpui::test]
fn menu_opened_from_text_input_inside_popover_stays_above_popover(cx: &mut TestAppContext) {
    let input_slot = Rc::new(RefCell::new(None));
    let capture = input_slot.clone();
    let mut h = Harness::open(cx, move |_, cx| PopoverTriggerView {
        focus: cx.focus_handle(),
        input: capture.clone(),
    });

    h.click("popover-trigger-host");
    let input = input_slot
        .borrow()
        .clone()
        .expect("popover input should be mounted");
    let input_focus = h.visual.read(|cx| input.focus_handle(cx));
    assert_eq!(h.focused(), Some(input_focus.clone()));
    h.bounds("popover-input-card");

    // Type and select text in the popover's TextInput.
    h.type_text("hello world");
    set_input_selection(&mut h.visual, &input, 6..11);
    h.draw();

    // Open its menu and ensure it has drawn before running Copy.
    let wrapper = h.bounds("popover-text-input");
    let inside = h
        .visual
        .update(|window, cx| {
            input.update(cx, |input, cx| {
                input.bounds_for_range(6..11, wrapper, window, cx)
            })
        })
        .expect("selection bounds inside popover")
        .center();
    h.right_click(inside);
    h.bounds("menu-surface");
    h.click_menu_item("Copy");
    h.assert_menu_closed();
    assert_eq!(
        h.clipboard().as_deref(),
        Some("world"),
        "Copy from menu inside popover must copy the selected text"
    );
    assert!(
        h.visual.debug_bounds("popover-input-card").is_some(),
        "popover must remain open when running an action from its input's menu"
    );
    assert_eq!(
        input_text(&h.visual, &input),
        "hello world",
        "draft inside popover input must not be lost"
    );
    assert_eq!(h.focused(), Some(input_focus.clone()));

    // Escape closes the menu first and returns focus into the input inside the popover.
    h.open_via_keyboard();
    h.bounds("menu-surface");
    h.bounds("popover-input-card");
    h.key("escape");
    h.assert_menu_closed();
    assert!(
        h.visual.debug_bounds("popover-input-card").is_some(),
        "escape must close the menu before the popover"
    );
    assert_eq!(
        h.focused(),
        Some(input_focus.clone()),
        "escape must return focus to the TextInput inside the popover"
    );
    assert_eq!(input_text(&h.visual, &input), "hello world");

    // Clicking outside both closes both the menu and the popover.
    h.open_via_keyboard();
    let menu = h.bounds("menu-surface");
    let popover = h.bounds("popover-input-card");
    let outside = h.bounds("outside");
    assert!(!menu.contains(&outside.center()));
    assert!(!popover.contains(&outside.center()));
    h.click("outside");
    h.assert_menu_closed();
    assert!(
        h.visual.debug_bounds("popover-input-card").is_none(),
        "clicking outside both must close the popover as well as the menu"
    );
    assert_eq!(h.focused(), Some(h.outside.clone()));
}

fn assert_text_input_partial_marked_cut(cx: &mut TestAppContext, by_menu: bool) {
    let path = if by_menu { "menu" } else { "key" };
    let mut h = Harness::open(cx, TextInput::new);
    let input = h.entity.clone();
    h.focus_editor();

    input_ime_mark(&mut h.visual, &input, "abc", Some(1..2));
    h.draw();
    assert_eq!(input_text(&h.visual, &input), "abc");
    assert_eq!(
        h.update(|input, window, cx| input.marked_text_range(window, cx)),
        Some(0..3)
    );
    assert_eq!(input_selection(&mut h.visual, &input), 1..2);

    if by_menu {
        h.open_via_keyboard();
        h.click_menu_item("Cut");
    } else {
        h.shortcut("x");
    }
    assert_eq!(
        h.clipboard().as_deref(),
        Some("b"),
        "TextInput ({path}): clipboard holds only the selected slice"
    );
    assert_eq!(
        input_text(&h.visual, &input),
        "ac",
        "TextInput ({path}): unselected marked text must remain"
    );
    assert_eq!(
        h.update(|input, window, cx| input.marked_text_range(window, cx)),
        None,
        "TextInput ({path}): composition ends after Cut"
    );

    if by_menu {
        h.open_via_keyboard();
        h.click_menu_item("Undo");
    } else {
        h.shortcut("z");
    }
    assert_eq!(
        input_text(&h.visual, &input),
        "abc",
        "TextInput ({path}): undo restores the text before Cut"
    );
}

fn assert_text_area_partial_marked_cut(cx: &mut TestAppContext, by_menu: bool) {
    let path = if by_menu { "menu" } else { "key" };
    let mut h = Harness::open(cx, TextArea::new);
    h.focus_editor();

    h.update(|area, window, cx| {
        area.replace_and_mark_text_in_range(None, "abc", Some(1..2), window, cx);
    });
    h.draw();
    assert_eq!(h.read(|area| area.text().to_owned()), "abc");
    assert_eq!(
        h.update(|area, window, cx| area.marked_text_range(window, cx)),
        Some(0..3)
    );
    assert_eq!(h.read(TextArea::selection), 1..2);

    if by_menu {
        h.open_via_keyboard();
        h.click_menu_item("Cut");
    } else {
        h.shortcut("x");
    }
    assert_eq!(
        h.clipboard().as_deref(),
        Some("b"),
        "TextArea ({path}): clipboard holds only the selected slice"
    );
    assert_eq!(
        h.read(|area| area.text().to_owned()),
        "ac",
        "TextArea ({path}): unselected marked text must remain"
    );
    assert_eq!(
        h.update(|area, window, cx| area.marked_text_range(window, cx)),
        None,
        "TextArea ({path}): composition ends after Cut"
    );

    if by_menu {
        h.open_via_keyboard();
        h.click_menu_item("Undo");
    } else {
        h.shortcut("z");
    }
    assert_eq!(
        h.read(|area| area.text().to_owned()),
        "abc",
        "TextArea ({path}): undo restores the text before Cut"
    );
}

#[gpui::test]
fn text_input_cut_with_partial_selection_of_marked_text_by_key(cx: &mut TestAppContext) {
    assert_text_input_partial_marked_cut(cx, false);
}

#[gpui::test]
fn text_input_cut_with_partial_selection_of_marked_text_by_menu(cx: &mut TestAppContext) {
    assert_text_input_partial_marked_cut(cx, true);
}

#[gpui::test]
fn text_area_cut_with_partial_selection_of_marked_text_by_key(cx: &mut TestAppContext) {
    assert_text_area_partial_marked_cut(cx, false);
}

#[gpui::test]
fn text_area_cut_with_partial_selection_of_marked_text_by_menu(cx: &mut TestAppContext) {
    assert_text_area_partial_marked_cut(cx, true);
}

#[gpui::test]
fn keyboard_opened_menu_opens_at_caret_in_single_line_text_input(cx: &mut TestAppContext) {
    let mut h = Harness::open(cx, TextInput::new);
    let input = h.entity.clone();
    h.focus_editor();
    let line = "abcdefghijklmnopqrstuvwxyz";
    h.update(|input, _, cx| input.set_text(line, cx));
    set_input_selection(&mut h.visual, &input, line.len()..line.len());
    h.draw();

    let widget = h.bounds("editor-host");
    let caret = h
        .update(|input, window, cx| {
            input.bounds_for_range(line.len()..line.len(), widget, window, cx)
        })
        .expect("TextInput caret bounds");
    assert!(
        caret.left() > widget.left() + px(80.),
        "caret should be far along the line: caret={caret:?}, widget={widget:?}"
    );

    h.open_via_keyboard();
    let menu = h.bounds("menu-surface");
    assert!(
        (menu.left() - caret.left()).abs() <= px(8.),
        "TextInput shift-f10 menu left ({:?}) should be next to caret ({:?}), not widget corner ({:?})",
        menu.left(),
        caret.left(),
        widget.left(),
    );
    assert!(
        (menu.top() - caret.bottom()).abs() <= px(8.),
        "TextInput shift-f10 menu top ({:?}) should be next to caret bottom ({:?})",
        menu.top(),
        caret.bottom(),
    );
    assert!(
        menu.left() > widget.left() + px(60.),
        "TextInput shift-f10 menu should not open at widget left corner: menu={menu:?}, widget={widget:?}"
    );
    h.close_menu();
}

#[gpui::test]
fn keyboard_opened_menu_opens_at_caret_in_scrolled_text_area(cx: &mut TestAppContext) {
    let mut h = Harness::open(cx, |window, cx| TextArea::new(window, cx).rows(6));
    h.focus_editor();
    let text = (0..14)
        .map(|i| format!("row {i:02} caret anchor text"))
        .collect::<Vec<_>>()
        .join("\n");
    h.update(|area, _, cx| area.set_text(text, cx));
    h.update(|area, window, cx| area.set_selected_text_range(0..0, window, cx));
    h.draw();

    for _ in 0..11 {
        h.key("down");
    }
    for _ in 0..3 {
        h.key("up");
    }
    for _ in 0..18 {
        h.key("right");
    }
    assert!(
        h.read(TextArea::scroll_y) > Pixels::ZERO,
        "TextArea should be scrolled before opening menu"
    );

    let viewport = h.bounds("yard-text-area-viewport");
    let pos = h.read(TextArea::selection).end;
    let caret = h
        .update(|area, window, cx| area.bounds_for_range(pos..pos, viewport, window, cx))
        .expect("TextArea caret bounds");
    assert!(
        caret.left() > viewport.left() + px(40.)
            && caret.top() > viewport.top() + px(25.)
            && caret.bottom() < viewport.bottom() - px(25.),
        "caret should be partway across and partway down the scrolled viewport: caret={caret:?}, viewport={viewport:?}"
    );

    h.open_via_keyboard();
    let menu = h.bounds("menu-surface");
    assert!(
        (menu.left() - caret.left()).abs() <= px(8.),
        "TextArea shift-f10 menu left ({:?}) should be next to caret ({:?}), not viewport corner ({:?})",
        menu.left(),
        caret.left(),
        viewport.left(),
    );
    assert!(
        (menu.top() - caret.bottom()).abs() <= px(8.),
        "TextArea shift-f10 menu top ({:?}) should be next to caret bottom ({:?}), not viewport edge ({:?}..{:?})",
        menu.top(),
        caret.bottom(),
        viewport.top(),
        viewport.bottom(),
    );
    assert!(
        menu.left() > viewport.left() + px(30.)
            && menu.top() > viewport.top() + px(25.)
            && menu.top() < viewport.bottom() - px(10.),
        "TextArea shift-f10 menu should open next to caret rather than viewport corner: menu={menu:?}, caret={caret:?}, viewport={viewport:?}"
    );
    h.close_menu();
}

#[gpui::test]
fn text_field_padding_right_click_moves_caret_to_edge_and_clears_selection(
    cx: &mut TestAppContext,
) {
    let mut h = Harness::open(cx, |window, cx| TextField::new(window, cx).label("Name"));
    let input = h.read(|field| field.input().clone());
    h.focus_editor();
    h.update(|field, _, cx| field.set_text("one two three", cx));
    set_input_selection(&mut h.visual, &input, 4..7);
    h.draw();

    let box_bounds = h.bounds("text-field-box");
    let left_padding = point(box_bounds.left() + px(3.), box_bounds.center().y);
    let right_padding = point(box_bounds.right() - px(3.), box_bounds.center().y);

    // Left padding moves caret to start, clears selection, Paste inserts at start.
    h.right_click(left_padding);
    assert_eq!(
        input_selection(&mut h.visual, &input),
        0..0,
        "TextField left padding right-click should move caret to start and clear selection"
    );
    h.assert_default_states(
        [false, false, false, false, true, true],
        "TextField left padding clears selection",
    );
    h.write_clipboard("A ");
    h.click_menu_item("Paste");
    assert_eq!(
        h.read(|field| field.text().to_owned()),
        "A one two three",
        "TextField Paste after left padding right-click should insert at start"
    );

    // Right padding moves caret to end, clears selection, Paste inserts at end.
    h.update(|field, _, cx| field.set_text("one two three", cx));
    set_input_selection(&mut h.visual, &input, 4..7);
    h.draw();
    h.right_click(right_padding);
    assert_eq!(
        input_selection(&mut h.visual, &input),
        13..13,
        "TextField right padding right-click should move caret to end and clear selection"
    );
    h.assert_default_states(
        [false, false, false, false, true, true],
        "TextField right padding clears selection",
    );
    h.write_clipboard(" Z");
    h.click_menu_item("Paste");
    assert_eq!(
        h.read(|field| field.text().to_owned()),
        "one two three Z",
        "TextField Paste after right padding right-click should insert at end"
    );
}

#[gpui::test]
fn number_field_padding_right_click_moves_caret_to_edge_and_clears_selection(
    cx: &mut TestAppContext,
) {
    let mut h = Harness::open(cx, |window, cx| {
        NumberField::new(window, cx).label("Count").value(12345.)
    });
    let input = h.read(|field| field.input().clone());
    h.focus_editor();
    assert_eq!(input_text(&h.visual, &input), "12345");
    set_input_selection(&mut h.visual, &input, 1..4);
    h.draw();

    let box_bounds = h.bounds("text-field-box");
    let left_padding = point(box_bounds.left() + px(3.), box_bounds.center().y);
    let right_padding = point(box_bounds.right() - px(3.), box_bounds.center().y);

    // Left padding moves caret to start, clears selection, Paste inserts at start.
    h.right_click(left_padding);
    assert_eq!(
        input_selection(&mut h.visual, &input),
        0..0,
        "NumberField left padding right-click should move caret to start and clear selection"
    );
    h.assert_default_states(
        [false, false, false, false, true, true],
        "NumberField left padding clears selection",
    );
    h.write_clipboard("9");
    h.click_menu_item("Paste");
    assert_eq!(
        input_text(&h.visual, &input),
        "912345",
        "NumberField Paste after left padding right-click should insert at start"
    );

    // Right padding moves caret to end, clears selection, Paste inserts at end.
    h.visual
        .update(|_, cx| input.update(cx, |input, cx| input.set_text("12345", cx)));
    set_input_selection(&mut h.visual, &input, 1..4);
    h.draw();
    h.right_click(right_padding);
    assert_eq!(
        input_selection(&mut h.visual, &input),
        5..5,
        "NumberField right padding right-click should move caret to end and clear selection"
    );
    h.assert_default_states(
        [false, false, false, false, true, true],
        "NumberField right padding clears selection",
    );
    h.write_clipboard("0");
    h.click_menu_item("Paste");
    assert_eq!(
        input_text(&h.visual, &input),
        "123450",
        "NumberField Paste after right padding right-click should insert at end"
    );
}

fn caret_bounds(
    visual: &mut VisualTestContext,
    input: &Entity<TextInput>,
    offset: usize,
    reference: Bounds<Pixels>,
) -> Bounds<Pixels> {
    visual
        .update(|window, cx| {
            input.update(cx, |input, cx| {
                input.bounds_for_range(offset..offset, reference, window, cx)
            })
        })
        .expect("caret bounds")
}

#[gpui::test]
fn text_field_left_padding_right_click_moves_caret_to_start_when_scrolled(cx: &mut TestAppContext) {
    let mut h = Harness::open(cx, |window, cx| TextField::new(window, cx).label("Path"));
    let input = h.read(|field| field.input().clone());
    h.focus_editor();

    let long = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    h.update(|field, _, cx| field.set_text(long, cx));
    set_input_selection(&mut h.visual, &input, (long.len() - 6)..(long.len() - 1));
    h.draw();

    let box_bounds = h.bounds("text-field-box");
    let start_caret = caret_bounds(&mut h.visual, &input, 0, box_bounds);
    assert!(
        start_caret.left() < box_bounds.left() - px(40.),
        "TextField value must be horizontally scrolled so index 0 is off-screen left: start={start_caret:?}, box={box_bounds:?}"
    );

    let left_padding = point(box_bounds.left() + px(3.), box_bounds.center().y);
    h.right_click(left_padding);
    assert_eq!(
        input_selection(&mut h.visual, &input),
        0..0,
        "TextField left padding right-click on a horizontally scrolled value must put caret at start (0..0)"
    );
    h.assert_default_states(
        [false, false, false, false, true, true],
        "TextField left padding on scrolled value clears selection",
    );
    h.write_clipboard("START:");
    h.click_menu_item("Paste");
    assert_eq!(
        h.read(|field| field.text().to_owned()),
        format!("START:{long}"),
        "TextField Paste after left padding right-click on scrolled value must insert at start"
    );
}

#[gpui::test]
fn text_field_right_padding_right_click_moves_caret_to_end_when_clipped(cx: &mut TestAppContext) {
    let mut h = Harness::open(cx, |window, cx| TextField::new(window, cx).label("Path"));
    let input = h.read(|field| field.input().clone());
    h.focus_editor();

    let long = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    h.update(|field, _, cx| field.set_text(long, cx));
    set_input_selection(&mut h.visual, &input, 0..0);
    h.draw();
    set_input_selection(&mut h.visual, &input, 2..6);
    h.draw();

    let box_bounds = h.bounds("text-field-box");
    let start_caret = caret_bounds(&mut h.visual, &input, 0, box_bounds);
    let end_caret = caret_bounds(&mut h.visual, &input, long.len(), box_bounds);
    assert_eq!(
        start_caret.left(),
        box_bounds.left(),
        "TextField start should be in view (unscrolled): start={start_caret:?}, box={box_bounds:?}"
    );
    assert!(
        end_caret.left() > box_bounds.right() + px(40.),
        "TextField value must overflow past the right edge of the box: end={end_caret:?}, box={box_bounds:?}"
    );

    let right_padding = point(box_bounds.right() - px(3.), box_bounds.center().y);
    h.right_click(right_padding);
    assert_eq!(
        input_selection(&mut h.visual, &input),
        long.len()..long.len(),
        "TextField right padding right-click on a clipped value must put caret at end"
    );
    h.assert_default_states(
        [false, false, false, false, true, true],
        "TextField right padding on clipped value clears selection",
    );
    h.write_clipboard(":END");
    h.click_menu_item("Paste");
    assert_eq!(
        h.read(|field| field.text().to_owned()),
        format!("{long}:END"),
        "TextField Paste after right padding right-click on clipped value must insert at end"
    );
}

#[gpui::test]
fn number_field_left_padding_right_click_moves_caret_to_start_when_scrolled(
    cx: &mut TestAppContext,
) {
    let mut h = Harness::open(cx, |window, cx| {
        NumberField::new(window, cx)
            .label("Precise")
            .precision(70)
            .value(1.)
    });
    let input = h.read(|field| field.input().clone());
    h.focus_editor();

    let long = input_text(&h.visual, &input);
    assert!(
        long.len() >= 70,
        "NumberField formatted value should be long enough to clip, got len {}",
        long.len()
    );
    set_input_selection(&mut h.visual, &input, (long.len() - 6)..(long.len() - 1));
    h.draw();

    let box_bounds = h.bounds("text-field-box");
    let start_caret = caret_bounds(&mut h.visual, &input, 0, box_bounds);
    assert!(
        start_caret.left() < box_bounds.left() - px(40.),
        "NumberField value must be horizontally scrolled so index 0 is off-screen left: start={start_caret:?}, box={box_bounds:?}"
    );

    let left_padding = point(box_bounds.left() + px(3.), box_bounds.center().y);
    h.right_click(left_padding);
    assert_eq!(
        input_selection(&mut h.visual, &input),
        0..0,
        "NumberField left padding right-click on a horizontally scrolled value must put caret at start (0..0)"
    );
    h.assert_default_states(
        [false, false, false, false, true, true],
        "NumberField left padding on scrolled value clears selection",
    );
    h.write_clipboard("9");
    h.click_menu_item("Paste");
    assert_eq!(
        input_text(&h.visual, &input),
        format!("9{long}"),
        "NumberField Paste after left padding right-click on scrolled value must insert at start"
    );
}

#[gpui::test]
fn number_field_right_padding_right_click_moves_caret_to_end_when_clipped(cx: &mut TestAppContext) {
    let mut h = Harness::open(cx, |window, cx| {
        NumberField::new(window, cx)
            .label("Precise")
            .precision(70)
            .value(1.)
    });
    let input = h.read(|field| field.input().clone());
    h.focus_editor();

    let long = input_text(&h.visual, &input);
    assert!(
        long.len() >= 70,
        "NumberField formatted value should be long enough to clip, got len {}",
        long.len()
    );
    set_input_selection(&mut h.visual, &input, 0..0);
    h.draw();
    set_input_selection(&mut h.visual, &input, 2..6);
    h.draw();

    let box_bounds = h.bounds("text-field-box");
    let start_caret = caret_bounds(&mut h.visual, &input, 0, box_bounds);
    let end_caret = caret_bounds(&mut h.visual, &input, long.len(), box_bounds);
    assert_eq!(
        start_caret.left(),
        box_bounds.left(),
        "NumberField start should be in view (unscrolled): start={start_caret:?}, box={box_bounds:?}"
    );
    assert!(
        end_caret.left() > box_bounds.right() + px(40.),
        "NumberField value must overflow past the right edge of the box: end={end_caret:?}, box={box_bounds:?}"
    );

    let right_padding = point(box_bounds.right() - px(3.), box_bounds.center().y);
    h.right_click(right_padding);
    assert_eq!(
        input_selection(&mut h.visual, &input),
        long.len()..long.len(),
        "NumberField right padding right-click on a clipped value must put caret at end"
    );
    h.assert_default_states(
        [false, false, false, false, true, true],
        "NumberField right padding on clipped value clears selection",
    );
    h.write_clipboard("7");
    h.click_menu_item("Paste");
    assert_eq!(
        input_text(&h.visual, &input),
        format!("{long}7"),
        "NumberField Paste after right padding right-click on clipped value must insert at end"
    );
}

fn assert_cut_while_composing_respects_max_length<E: Render + Focusable>(
    h: &mut Harness<E>,
    input: &Entity<TextInput>,
    name: &str,
    by_menu: bool,
    read_value: impl Fn(&Harness<E>) -> String,
) {
    let path = if by_menu { "menu" } else { "key" };
    let limit = 3usize;
    h.focus_editor();

    h.type_text("x");
    assert_eq!(input_text(&h.visual, input), "x");
    assert_eq!(read_value(h), "x");

    input_ime_mark(&mut h.visual, input, "abcdef", Some(1..2));
    h.draw();
    assert_eq!(input_text(&h.visual, input), "xabcdef");
    assert_eq!(
        h.visual.update(|window, cx| {
            input.update(cx, |input, cx| input.marked_text_range(window, cx))
        }),
        Some(1..7)
    );
    assert_eq!(input_selection(&mut h.visual, input), 2..3);

    if by_menu {
        h.open_via_keyboard();
        h.click_menu_item("Cut");
    } else {
        h.shortcut("x");
    }

    assert_eq!(
        h.clipboard().as_deref(),
        Some("b"),
        "{name} ({path}): clipboard holds the cut slice"
    );
    assert_eq!(
        h.visual.update(|window, cx| {
            input.update(cx, |input, cx| input.marked_text_range(window, cx))
        }),
        None,
        "{name} ({path}): composition ends after Cut"
    );

    let after_cut = input_text(&h.visual, input);
    assert_eq!(
        read_value(h),
        after_cut,
        "{name} ({path}): outer value matches inner TextInput after Cut"
    );
    assert!(
        after_cut.graphemes(true).count() <= limit,
        "{name} ({path}): value after Cut must not exceed max_length({limit}), got {after_cut:?}"
    );
    assert!(
        !after_cut.contains('b'),
        "{name} ({path}): cut slice 'b' must be removed, got {after_cut:?}"
    );
    assert!(
        after_cut.starts_with("xa"),
        "{name} ({path}): committed prefix 'xa' should remain after Cut, got {after_cut:?}"
    );

    let mut seen_undo = Vec::new();
    for step in 1..=8 {
        if by_menu {
            h.open_via_keyboard();
            let undo_enabled = h.menu_items()[0].enabled;
            if !undo_enabled {
                h.close_menu();
                break;
            }
            h.click_menu_item("Undo");
        } else {
            let prev = input_text(&h.visual, input);
            h.shortcut("z");
            if input_text(&h.visual, input) == prev {
                break;
            }
        }
        let current = input_text(&h.visual, input);
        assert_eq!(
            read_value(h),
            current,
            "{name} ({path}): outer value matches inner TextInput on Undo step {step}"
        );
        assert!(
            current.graphemes(true).count() <= limit,
            "{name} ({path}): Undo step {step} restored over-limit value {current:?} (max_length={limit})"
        );
        seen_undo.push(current);
    }
    assert!(
        !seen_undo.is_empty(),
        "{name} ({path}): expected at least one Undo step after Cut"
    );
    assert!(
        seen_undo.iter().any(|value| value == "x"),
        "{name} ({path}): Undo should reach pre-composition value \"x\", saw {seen_undo:?}"
    );

    for step in 1..=8 {
        if by_menu {
            h.open_via_keyboard();
            let redo_enabled = h.menu_items()[1].enabled;
            if !redo_enabled {
                h.close_menu();
                break;
            }
            h.click_menu_item("Redo");
        } else {
            let prev = input_text(&h.visual, input);
            h.key(&format!("{PRIMARY}-shift-z"));
            if input_text(&h.visual, input) == prev {
                break;
            }
        }
        let current = input_text(&h.visual, input);
        assert_eq!(
            read_value(h),
            current,
            "{name} ({path}): outer value matches inner TextInput on Redo step {step}"
        );
        assert!(
            current.graphemes(true).count() <= limit,
            "{name} ({path}): Redo step {step} restored over-limit value {current:?} (max_length={limit})"
        );
    }
    assert_eq!(
        input_text(&h.visual, input),
        after_cut,
        "{name} ({path}): Redo should return to the post-Cut value"
    );
}

#[gpui::test]
fn text_input_cut_while_composing_respects_max_length_by_key(cx: &mut TestAppContext) {
    let mut h = Harness::open(cx, |window, cx| TextInput::new(window, cx).max_length(3));
    let input = h.entity.clone();
    assert_cut_while_composing_respects_max_length(&mut h, &input, "TextInput", false, |h| {
        h.read(|input| input.text().to_owned())
    });
}

#[gpui::test]
fn text_input_cut_while_composing_respects_max_length_by_menu(cx: &mut TestAppContext) {
    let mut h = Harness::open(cx, |window, cx| TextInput::new(window, cx).max_length(3));
    let input = h.entity.clone();
    assert_cut_while_composing_respects_max_length(&mut h, &input, "TextInput", true, |h| {
        h.read(|input| input.text().to_owned())
    });
}

#[gpui::test]
fn text_field_cut_while_composing_respects_max_length_by_key(cx: &mut TestAppContext) {
    let mut h = Harness::open(cx, |window, cx| {
        TextField::new(window, cx).label("Code").max_length(3)
    });
    let input = h.read(|field| field.input().clone());
    assert_cut_while_composing_respects_max_length(&mut h, &input, "TextField", false, |h| {
        h.read(|field| field.text().to_owned())
    });
}

#[gpui::test]
fn text_field_cut_while_composing_respects_max_length_by_menu(cx: &mut TestAppContext) {
    let mut h = Harness::open(cx, |window, cx| {
        TextField::new(window, cx).label("Code").max_length(3)
    });
    let input = h.read(|field| field.input().clone());
    assert_cut_while_composing_respects_max_length(&mut h, &input, "TextField", true, |h| {
        h.read(|field| field.text().to_owned())
    });
}
