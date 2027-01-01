use gpui::{
    App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Render, Styled, TestAppContext,
    VisualTestContext, Window, div, point, px, size,
};
use std::{cell::Cell, rc::Rc};
use yard_shell::{Click, Extension, Item};
use yard_test::press_key;
use yard_ui::{Dropdown, TextInput};

const POPUP: &str = "yard-popup-options";
const MENU: &str = "menu-surface";

struct Options {
    input: Entity<TextInput>,
    dropdown: FocusHandle,
    selections: Vec<usize>,
}

impl EventEmitter<DismissEvent> for Options {}

impl Focusable for Options {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for Options {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let options = cx.entity();
        let selected = self.selections.last().copied().unwrap_or(0);
        div()
            .flex()
            .flex_col()
            .items_start()
            .w(px(360.))
            .h(px(180.))
            .child(
                div()
                    .debug_selector(|| "field".into())
                    .w(px(240.))
                    .child(self.input.clone()),
            )
            .child(
                Dropdown::new(
                    "sort",
                    "Sort by",
                    vec!["Name".into(), "Date".into()],
                    Some(selected),
                )
                .with_focus_handle(self.dropdown.clone())
                .on_select(move |index, _, cx| {
                    options.update(cx, |options, cx| {
                        options.selections.push(index);
                        cx.notify();
                    });
                }),
            )
    }
}

fn settle(visual: &mut VisualTestContext) {
    // Dropdown focus moves after the menu has mounted on a subsequent frame.
    for _ in 0..3 {
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    }
}

async fn open_popup(cx: &mut TestAppContext) -> (VisualTestContext, Entity<Options>, FocusHandle) {
    let opened = Rc::new(Cell::new(None));
    let slot = opened.clone();
    let window = cx
        .update(|cx| {
            yard_ui::init(cx);
            yard_ui::bind_text_input_keys(cx);
            yard_shell::bind_default_keys(cx);
            yard_shell::configure_bars(cx, yard_shell::Bars::default());
            let ext = Extension::new(cx, "options").unwrap();
            ext.place_root(cx, "root", "yard.row");
            ext.register_item(
                cx,
                Item::new("options")
                    .text("Options")
                    .on_click(Click::popup(move |window, cx| {
                        let item = window.focused(cx).expect("item focused on click");
                        let options = cx.new(|cx| Options {
                            input: cx.new(|cx| TextInput::new(window, cx)),
                            dropdown: cx.focus_handle().tab_stop(true),
                            selections: Vec::new(),
                        });
                        slot.set(Some((options.clone(), item)));
                        options.into()
                    })),
            );
            cx.open_window(Default::default(), yard_shell::new_shell)
        })
        .await
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(size(px(920.), px(640.)));
    settle(&mut visual);
    let item = visual
        .debug_bounds("yard-item-options")
        .expect("Options item");
    visual.simulate_click(item.center(), Default::default());
    settle(&mut visual);
    let (options, trigger) = opened.take().expect("Options popup opened");
    assert!(visual.debug_bounds(POPUP).is_some());
    (visual, options, trigger)
}

#[gpui::test]
async fn escape_returns_to_the_draft_then_to_the_bar_item(cx: &mut TestAppContext) {
    let (mut visual, options, item) = open_popup(cx).await;
    let input = options.read_with(cx, |options, _| options.input.clone());
    let field = cx.read(|cx| input.focus_handle(cx));
    assert!(visual.update(|window, _| field.is_focused(window)));
    visual.simulate_input("draft");
    settle(&mut visual);
    let draft = || input.read_with(cx, |input, _| input.text().to_owned());
    assert_eq!(draft(), "draft");

    press_key(&mut visual, "shift-f10");
    settle(&mut visual);
    assert!(visual.debug_bounds(MENU).is_some(), "text menu opened");
    assert!(
        visual.debug_bounds(POPUP).is_some(),
        "opening the text menu by keyboard must keep the bar popup drawn"
    );
    assert_eq!(draft(), "draft");

    press_key(&mut visual, "escape");
    settle(&mut visual);
    assert!(visual.debug_bounds(MENU).is_none());
    assert!(visual.debug_bounds(POPUP).is_some());
    assert!(visual.update(|window, _| field.is_focused(window)));
    assert_eq!(draft(), "draft");

    press_key(&mut visual, "escape");
    settle(&mut visual);
    assert!(visual.debug_bounds(POPUP).is_none());
    assert!(visual.update(|window, _| item.is_focused(window)));
}

#[gpui::test]
async fn a_press_inside_the_popup_closes_only_the_text_menu_and_an_outside_press_closes_both(
    cx: &mut TestAppContext,
) {
    let (mut visual, _, _) = open_popup(cx).await;
    let popup = visual.debug_bounds(POPUP).unwrap();
    let field = visual.debug_bounds("field").expect("text field").center();
    let inside = point(popup.left() + px(8.), popup.bottom() - px(8.));
    let outside = point(px(800.), px(320.));
    assert!(popup.contains(&inside));
    assert!(!popup.contains(&outside));

    for at in [inside, outside] {
        visual.simulate_mouse_down(field, MouseButton::Right, Default::default());
        visual.simulate_mouse_up(field, MouseButton::Right, Default::default());
        settle(&mut visual);
        let menu = visual
            .debug_bounds(MENU)
            .expect("right click opened the text menu");
        assert!(
            visual.debug_bounds(POPUP).is_some(),
            "right-clicking the field must keep the bar popup drawn"
        );
        assert!(!menu.contains(&at));

        visual.simulate_mouse_down(at, MouseButton::Left, Default::default());
        settle(&mut visual);
        assert!(visual.debug_bounds(MENU).is_none());
        assert_eq!(visual.debug_bounds(POPUP).is_some(), at == inside);
        visual.simulate_mouse_up(at, MouseButton::Left, Default::default());
        settle(&mut visual);
    }
}

#[gpui::test]
async fn dropdown_selection_changes_the_value_once_and_returns_focus_inside_the_popup(
    cx: &mut TestAppContext,
) {
    let (mut visual, options, _) = open_popup(cx).await;
    let dropdown = options.read_with(cx, |options, _| options.dropdown.clone());
    let trigger = visual.debug_bounds("sort").expect("dropdown trigger");
    visual.update(|window, cx| dropdown.focus(window, cx));
    visual.simulate_click(trigger.center(), Default::default());
    settle(&mut visual);
    assert!(
        visual.debug_bounds(POPUP).is_some(),
        "opening the dropdown must keep the bar popup drawn"
    );
    assert!(visual.debug_bounds(MENU).is_some());
    assert!(visual.update(|window, _| !dropdown.is_focused(window)));
    let date = visual.debug_bounds("MENU_ITEM-Date").expect("Date option");
    visual.simulate_click(date.center(), Default::default());
    settle(&mut visual);
    options.read_with(cx, |options, _| assert_eq!(options.selections, [1]));
    assert!(visual.debug_bounds(MENU).is_none());
    assert!(visual.debug_bounds(POPUP).is_some());
    assert!(visual.update(|window, _| dropdown.is_focused(window)));
}
