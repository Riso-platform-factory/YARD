use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, DismissEvent, Entity, EventEmitter,
    FocusHandle, Focusable, Hsla, InteractiveElement, IntoElement, KeyDownEvent, KeyUpEvent,
    Keystroke, Modifiers, OsAction, ParentElement, Pixels, Render, ScrollDelta, ScrollEvent,
    ScrollSource, Size, Styled, TestAppContext, TouchPhase, VisualTestContext, Window,
    accesskit::{Node, NodeId},
    div, point, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};
use yard_shell::{Bar, Bars, Click, Extension, Item, Side};
use yard_ui::{Menu, TextColor, TextInput};

gpui::actions!(
    menu_bar_keyboard_tests,
    [
        FirstAction,
        SecondAction,
        ThirdAction,
        FourthAction,
        FifthAction,
        BlockedAction,
        DisabledMenuAction,
        CustomF10,
        CustomAltE,
        CustomAlt,
        TitleBarAction,
        StatusBarAction,
    ]
);

struct Modal {
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for Modal {}
impl Focusable for Modal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl yard_ui::ModalView for Modal {
    fn dims_background(&self) -> bool {
        true
    }
}
impl Render for Modal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("menu-bar-modal")
            .debug_selector(|| "menu-bar-modal".into())
            .track_focus(&self.focus)
            .w(px(300.))
            .h(px(120.))
            .child("Modal")
    }
}

struct Body {
    other: FocusHandle,
    input: Entity<TextInput>,
}

impl Render for Body {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("non-text-control")
                    .debug_selector(|| "non-text-control".into())
                    .track_focus(&self.other)
                    .h(px(28.))
                    .w(px(140.))
                    .child("Non-text"),
            )
            .child(
                div()
                    .debug_selector(|| "text-input-host".into())
                    .w(px(240.))
                    .child(self.input.clone()),
            )
    }
}

struct Harness {
    ext: Extension,
    visual: VisualTestContext,
    body: Entity<Body>,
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

fn setup_with(
    cx: &mut TestAppContext,
    bars: Bars,
    viewport: Size<Pixels>,
    configure: impl FnOnce(&mut App, &Extension),
) -> Harness {
    let body_slot: Rc<RefCell<Option<Entity<Body>>>> = Rc::default();
    let capture_body = body_slot.clone();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::bind_text_input_keys(cx);
        yard_shell::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::force_menu_bar(cx, true);
        yard_shell::configure_bars(cx, bars);
        let ext = Extension::new(cx, "menu_bar_keyboard_tests").unwrap();
        ext.register(
            cx,
            "menu_bar_keyboard_tests.body",
            &[],
            move |_, _, window, cx| {
                let entity = cx.new(|cx| Body {
                    other: cx.focus_handle().tab_stop(true),
                    input: cx.new(|cx| TextInput::new(window, cx)),
                });
                *capture_body.borrow_mut() = Some(entity.clone());
                entity.into()
            },
        );
        ext.place_root(cx, "menu-bar-root", "yard.row");
        ext.place(
            cx,
            "menu-bar-body",
            "menu_bar_keyboard_tests.body",
            "menu-bar-root",
            "children",
        );
        configure(cx, &ext);
        ext
    });
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), viewport);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, _| window.activate_window());
    draw(&mut visual);
    cx.executor().advance_clock(Duration::from_millis(250));
    let body = body_slot
        .borrow()
        .clone()
        .expect("body view was mounted in shell");
    Harness { ext, visual, body }
}

fn setup(cx: &mut TestAppContext, configure: impl FnOnce(&mut App, &Extension)) -> Harness {
    setup_with(cx, Bars::default(), size(px(1000.), px(600.)), configure)
}

fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} was not drawn"))
}

fn focus_other(harness: &mut Harness) -> FocusHandle {
    let other = harness
        .body
        .read_with(&harness.visual, |body, _| body.other.clone());
    harness.visual.update(|window, cx| other.focus(window, cx));
    draw(&mut harness.visual);
    assert!(
        harness.visual.update(|window, _| other.is_focused(window)),
        "precondition: non-text control should be focused"
    );
    other
}

fn is_focused(visual: &mut VisualTestContext, handle: &FocusHandle) -> bool {
    visual.update(|window, _| handle.is_focused(window))
}

fn dispatch_stroke(visual: &mut VisualTestContext, keystroke: Keystroke) {
    visual.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    visual.simulate_event(KeyUpEvent { keystroke });
    draw(visual);
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    dispatch_stroke(visual, keystroke);
}

fn press_char(visual: &mut VisualTestContext, key: &str, ch: &str) {
    dispatch_stroke(
        visual,
        Keystroke {
            modifiers: Modifiers::default(),
            key: key.to_owned(),
            key_char: Some(ch.to_owned()),
        },
    );
}

fn press_alt_char(visual: &mut VisualTestContext, key: &str, ch: &str) {
    visual.simulate_modifiers_change(Modifiers::alt());
    draw(visual);
    let keystroke = Keystroke {
        modifiers: Modifiers::alt(),
        key: key.to_owned(),
        key_char: Some(ch.to_owned()),
    };
    visual.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    visual.simulate_event(KeyUpEvent { keystroke });
    visual.simulate_modifiers_change(Modifiers::default());
    draw(visual);
}

fn press_alt_char_with_preference(
    visual: &mut VisualTestContext,
    key: &str,
    ch: &str,
    prefer_character_input: bool,
) -> bool {
    visual.simulate_modifiers_change(Modifiers::alt());
    draw(visual);
    let keystroke = Keystroke {
        modifiers: Modifiers::alt(),
        key: key.to_owned(),
        key_char: Some(ch.to_owned()),
    };
    let result = visual.update(|window, cx| {
        window.dispatch_event(
            gpui::PlatformInput::KeyDown(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input,
            }),
            cx,
        )
    });
    visual.run_until_parked();
    if result.propagate {
        // Platforms forward unconsumed KeyDown events to the focused input handler.
        visual.simulate_input(ch);
    }
    visual.simulate_event(KeyUpEvent { keystroke });
    visual.simulate_modifiers_change(Modifiers::default());
    draw(visual);
    result.propagate
}

fn tap_alt(visual: &mut VisualTestContext) {
    visual.simulate_modifiers_change(Modifiers::alt());
    draw(visual);
    visual.simulate_modifiers_change(Modifiers::default());
    draw(visual);
}

fn bar_a11y(visual: &mut VisualTestContext) -> (NodeId, Node, Vec<(NodeId, Node)>) {
    visual.update(|window, cx| {
        yard_shell::menu_bar_a11y_nodes(window, cx).expect("drawn menu bar accessibility nodes")
    })
}

fn menu_a11y(visual: &mut VisualTestContext) -> (NodeId, Node, Vec<(NodeId, Node)>) {
    visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("open menu accessibility nodes"))
}

fn underlines_in(
    visual: &mut VisualTestContext,
    area: Bounds<Pixels>,
) -> Vec<(Bounds<Pixels>, Hsla, bool)> {
    visual.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_underlines()
            .into_iter()
            .filter_map(|underline| {
                let rect = underline.bounds.map(|pixel| px(pixel.as_f32() / scale));
                let intersects = rect.left() < area.right()
                    && rect.right() > area.left()
                    && rect.top() < area.bottom()
                    && rect.bottom() > area.top();
                intersects.then_some((rect, underline.color, underline.wavy != false.into()))
            })
            .collect()
    })
}

fn assert_no_bar_underlines(visual: &mut VisualTestContext, context: &str) {
    let bar = bounds(visual, "yard-menu-bar");
    let found = underlines_in(visual, bar);
    assert!(
        found.is_empty(),
        "{context}: expected no underlines in menu bar {bar:?}, found {found:?}"
    );
}

fn assert_single_letter_underline_in(
    visual: &mut VisualTestContext,
    selector: &'static str,
    expected_color: Hsla,
    context: &str,
) -> Bounds<Pixels> {
    let area = bounds(visual, selector);
    let found = underlines_in(visual, area);
    assert_eq!(
        found.len(),
        1,
        "{context}: expected exactly one access-key underline inside {selector} ({area:?}), found {found:?}"
    );
    let (rect, color, wavy) = found[0];
    assert_eq!(
        color, expected_color,
        "{context}: underline inside {selector} must use the text color"
    );
    assert!(!wavy, "{context}: access-key underline must not be wavy");
    assert!(
        rect.size.width > px(0.) && rect.size.width < area.size.width * 0.65,
        "{context}: underline {rect:?} inside {selector} ({area:?}) should cover only one letter"
    );
    rect
}

#[gpui::test]
fn f10_and_lone_alt_tap_enter_bar_focus_first_menu_and_show_underlines(cx: &mut TestAppContext) {
    let mut harness = setup(cx, |cx, _| {
        cx.on_action(|_: &FirstAction, _| {});
        cx.on_action(|_: &SecondAction, _| {});
        cx.on_action(|_: &ThirdAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("&New", FirstAction)]),
                gpui::Menu::new("E&dit").items(vec![gpui::MenuItem::action("&Undo", SecondAction)]),
                gpui::Menu::new("&View").items(vec![gpui::MenuItem::action("&Zoom", ThirdAction)]),
            ],
        );
    });
    let other = focus_other(&mut harness);
    let text_color = harness.visual.read(|cx| TextColor::Default.hsla(cx));

    // Resting state: no menu open, no AccessKit focus on bar, no underlines.
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    let (_, root, items) = bar_a11y(&mut harness.visual);
    assert_eq!(root.active_descendant(), None);
    assert!(items.iter().all(|(_, n)| n.is_expanded() == Some(false)));
    assert_no_bar_underlines(&mut harness.visual, "at rest");

    // Holding Alt shows underlines on each top-level menu's access-key letter, without entering yet.
    harness.visual.simulate_modifiers_change(Modifiers::alt());
    draw(&mut harness.visual);
    assert!(is_focused(&mut harness.visual, &other));
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    let file_btn = bounds(&mut harness.visual, "app-menu-0");
    let edit_btn = bounds(&mut harness.visual, "app-menu-1");
    let file_ul = assert_single_letter_underline_in(
        &mut harness.visual,
        "app-menu-0",
        text_color,
        "alt held",
    );
    let edit_ul = assert_single_letter_underline_in(
        &mut harness.visual,
        "app-menu-1",
        text_color,
        "alt held",
    );
    assert_single_letter_underline_in(&mut harness.visual, "app-menu-2", text_color, "alt held");
    assert!(
        edit_ul.left() - edit_btn.left() > file_ul.left() - file_btn.left(),
        "E&dit should underline 'd' (offset {:?}) further right than &File underlines 'F' (offset {:?})",
        edit_ul.left() - edit_btn.left(),
        file_ul.left() - file_btn.left(),
    );

    // Releasing Alt with nothing between enters the bar on the first top-level menu without opening it.
    harness
        .visual
        .simulate_modifiers_change(Modifiers::default());
    draw(&mut harness.visual);
    assert!(
        !is_focused(&mut harness.visual, &other),
        "lone Alt tap must move focus into the menu bar"
    );
    assert!(
        harness.visual.debug_bounds("menu-surface").is_none(),
        "lone Alt tap must focus the first top-level menu without opening it"
    );
    let (_, root, items) = bar_a11y(&mut harness.visual);
    assert_eq!(root.active_descendant(), Some(items[0].0));
    assert_eq!(items[0].1.is_expanded(), Some(false));
    assert_single_letter_underline_in(
        &mut harness.visual,
        "app-menu-0",
        text_color,
        "bar entered via alt tap",
    );

    // A second lone Alt tap leaves the bar, clears underlines, and restores focus.
    tap_alt(&mut harness.visual);
    assert!(
        is_focused(&mut harness.visual, &other),
        "second Alt tap must leave the bar and return focus"
    );
    let (_, root, _) = bar_a11y(&mut harness.visual);
    assert_eq!(root.active_descendant(), None);
    assert_no_bar_underlines(&mut harness.visual, "after second alt tap");

    // F10 also enters the bar on the first menu without opening it, showing underlines.
    press_key(&mut harness.visual, "f10");
    assert!(
        !is_focused(&mut harness.visual, &other),
        "F10 must move focus into the menu bar"
    );
    assert!(
        harness.visual.debug_bounds("menu-surface").is_none(),
        "F10 must not open the menu immediately"
    );
    let (_, root, items) = bar_a11y(&mut harness.visual);
    assert_eq!(root.active_descendant(), Some(items[0].0));
    assert_single_letter_underline_in(
        &mut harness.visual,
        "app-menu-0",
        text_color,
        "bar entered via f10",
    );

    // F10 again leaves the bar, clears underlines, and restores focus.
    press_key(&mut harness.visual, "f10");
    assert!(
        is_focused(&mut harness.visual, &other),
        "second F10 must leave the bar and return focus"
    );
    let (_, root, _) = bar_a11y(&mut harness.visual);
    assert_eq!(root.active_descendant(), None);
    assert_no_bar_underlines(&mut harness.visual, "after second f10");
}

#[gpui::test]
fn alt_tap_with_click_or_scroll_does_not_enter_bar(cx: &mut TestAppContext) {
    let mut harness = setup(cx, |cx, _| {
        cx.on_action(|_: &FirstAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("&New", FirstAction)])],
        );
    });
    let _ = focus_other(&mut harness);
    let text_color = harness.visual.read(|cx| TextColor::Default.hsla(cx));
    let body_point = bounds(&mut harness.visual, "non-text-control").center();

    // Alt + click + Alt release: does not enter the bar.
    harness.visual.simulate_modifiers_change(Modifiers::alt());
    draw(&mut harness.visual);
    assert_single_letter_underline_in(&mut harness.visual, "app-menu-0", text_color, "alt held");
    harness.visual.simulate_click(body_point, Modifiers::alt());
    draw(&mut harness.visual);
    harness
        .visual
        .simulate_modifiers_change(Modifiers::default());
    draw(&mut harness.visual);

    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    let (_, root, _) = bar_a11y(&mut harness.visual);
    assert_eq!(
        root.active_descendant(),
        None,
        "Alt tap with a click must not enter the menu bar"
    );
    assert_no_bar_underlines(&mut harness.visual, "after alt+click release");
    press_key(&mut harness.visual, "down");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());

    // Alt + scroll + Alt release: does not enter the bar.
    let other = focus_other(&mut harness);
    harness.visual.simulate_modifiers_change(Modifiers::alt());
    draw(&mut harness.visual);
    harness.visual.simulate_event(ScrollEvent {
        position: body_point,
        delta: ScrollDelta::Lines(point(0., -1.)),
        modifiers: Modifiers::alt(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    draw(&mut harness.visual);
    harness
        .visual
        .simulate_modifiers_change(Modifiers::default());
    draw(&mut harness.visual);

    assert!(
        is_focused(&mut harness.visual, &other),
        "Alt tap with a scroll must keep focus where it was"
    );
    let (_, root, _) = bar_a11y(&mut harness.visual);
    assert_eq!(
        root.active_descendant(),
        None,
        "Alt tap with a scroll must not enter the menu bar"
    );
    assert_no_bar_underlines(&mut harness.visual, "after alt+scroll release");

    // Suppression resets cleanly so a subsequent lone Alt tap does enter the bar.
    tap_alt(&mut harness.visual);
    let (_, root, items) = bar_a11y(&mut harness.visual);
    assert_eq!(
        root.active_descendant(),
        Some(items[0].0),
        "a clean lone Alt tap after suppressed taps must still enter the menu bar"
    );
}

#[gpui::test]
fn alt_letter_opens_matching_top_level_menu_and_ignores_unmatched_or_disabled(
    cx: &mut TestAppContext,
) {
    let mut harness = setup(cx, |cx, _| {
        cx.on_action(|_: &FirstAction, _| {});
        cx.on_action(|_: &SecondAction, _| {});
        cx.on_action(|_: &ThirdAction, _| {});
        cx.on_action(|_: &DisabledMenuAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("&New", FirstAction)]),
                gpui::Menu::new("E&dit").items(vec![gpui::MenuItem::action("&Undo", SecondAction)]),
                gpui::Menu::new("&Tools")
                    .disabled(true)
                    .items(vec![gpui::MenuItem::action("&Build", DisabledMenuAction)]),
                gpui::Menu::new("Find && &Replace")
                    .items(vec![gpui::MenuItem::action("&Find", ThirdAction)]),
            ],
        );
    });
    let other = focus_other(&mut harness);
    let text_color = harness.visual.read(|cx| TextColor::Default.hsla(cx));

    // Alt-D opens E&dit (explicit '&' on 'd', not 'e').
    press_alt_char(&mut harness.visual, "d", "d");
    bounds(&mut harness.visual, "menu-surface");
    let (_, _, bar_items) = bar_a11y(&mut harness.visual);
    assert_eq!(bar_items[1].1.is_expanded(), Some(true));
    let (_, _, rows) = menu_a11y(&mut harness.visual);
    assert_eq!(rows[0].1.label(), Some("Undo"));
    assert_single_letter_underline_in(
        &mut harness.visual,
        "app-menu-1",
        text_color,
        "open menu via alt-d",
    );
    assert_single_letter_underline_in(
        &mut harness.visual,
        "menu-row-0-label",
        text_color,
        "open menu row underline",
    );

    // Leave bar (two escapes).
    press_key(&mut harness.visual, "escape");
    press_key(&mut harness.visual, "escape");
    assert!(is_focused(&mut harness.visual, &other));

    // Alt-R opens "Find && &Replace".
    press_alt_char(&mut harness.visual, "r", "r");
    bounds(&mut harness.visual, "menu-surface");
    let (_, _, bar_items) = bar_a11y(&mut harness.visual);
    assert_eq!(bar_items[3].1.label(), Some("Find & Replace"));
    assert_eq!(bar_items[3].1.is_expanded(), Some(true));
    press_key(&mut harness.visual, "escape");
    press_key(&mut harness.visual, "escape");

    // Disabled top-level menu (&Tools) does not open on Alt-T.
    press_alt_char(&mut harness.visual, "t", "t");
    assert!(
        harness.visual.debug_bounds("menu-surface").is_none(),
        "Alt-<letter> for a disabled top-level menu must not open it"
    );

    // Unmatched Alt-Z does nothing and leaves focus where it was.
    press_alt_char(&mut harness.visual, "z", "z");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    let (_, root, _) = bar_a11y(&mut harness.visual);
    assert_eq!(root.active_descendant(), None);
    assert!(is_focused(&mut harness.visual, &other));
}

#[gpui::test]
fn modal_blocks_f10_alt_tap_and_alt_letter(cx: &mut TestAppContext) {
    let mut harness = setup(cx, |cx, _| {
        cx.on_action(|_: &FirstAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("&New", FirstAction)])],
        );
    });
    let other = focus_other(&mut harness);
    let modal_focus: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
    let capture_modal = modal_focus.clone();
    let ext = harness.ext.clone();
    harness.visual.update(|window, cx| {
        ext.toggle_modal::<Modal>(window, cx, move |_, cx| {
            let focus = cx.focus_handle().tab_stop(true);
            *capture_modal.borrow_mut() = Some(focus.clone());
            Modal { focus }
        });
    });
    draw(&mut harness.visual);
    bounds(&mut harness.visual, "menu-bar-modal");
    let modal_handle = modal_focus.borrow().clone().unwrap();

    // Holding Alt, lone Alt tap, F10, and Alt-F must not reach the bar while a modal is open.
    harness.visual.simulate_modifiers_change(Modifiers::alt());
    draw(&mut harness.visual);
    assert_no_bar_underlines(&mut harness.visual, "alt held while modal open");
    harness
        .visual
        .simulate_modifiers_change(Modifiers::default());
    draw(&mut harness.visual);
    press_key(&mut harness.visual, "f10");
    press_alt_char(&mut harness.visual, "f", "f");

    bounds(&mut harness.visual, "menu-bar-modal");
    assert!(
        harness.visual.debug_bounds("menu-surface").is_none(),
        "menu bar must not open while a modal is open"
    );
    let (_, root, items) = bar_a11y(&mut harness.visual);
    assert_eq!(root.active_descendant(), None);
    assert_eq!(items[0].1.is_expanded(), Some(false));
    assert!(
        is_focused(&mut harness.visual, &modal_handle),
        "modal must keep focus when menu bar keys are pressed"
    );

    // Once the modal closes, F10 and Alt-F reach the menu bar again.
    press_key(&mut harness.visual, "escape");
    assert!(harness.visual.debug_bounds("menu-bar-modal").is_none());
    assert!(is_focused(&mut harness.visual, &other));

    press_key(&mut harness.visual, "f10");
    let (_, root, items) = bar_a11y(&mut harness.visual);
    assert_eq!(
        root.active_descendant(),
        Some(items[0].0),
        "F10 should enter the bar after the modal closes"
    );
    press_key(&mut harness.visual, "escape");

    press_alt_char(&mut harness.visual, "f", "f");
    let (_, _, items) = bar_a11y(&mut harness.visual);
    assert_eq!(
        items[0].1.is_expanded(),
        Some(true),
        "Alt-F should open File after the modal closes"
    );
}

#[gpui::test]
fn user_and_extension_bindings_for_f10_and_alt_letter_win_over_menu_bar(cx: &mut TestAppContext) {
    let f10_hits = Rc::new(Cell::new(0usize));
    let alt_e_hits = Rc::new(Cell::new(0usize));
    let f10_counter = f10_hits.clone();
    let alt_e_counter = alt_e_hits.clone();
    let dir = tempfile::tempdir().unwrap();
    let keymap_path = dir.path().join("keymap.json");
    std::fs::write(
        &keymap_path,
        r#"[{"context": "Shell", "bindings": {"alt-e": "menu_bar_keyboard_tests::CustomAltE"}}]"#,
    )
    .unwrap();

    let mut harness = setup(cx, move |cx, ext| {
        cx.on_action(|_: &FirstAction, _| {});
        cx.on_action(|_: &SecondAction, _| {});
        ext.on_action(cx, move |_: &CustomF10, _, _| {
            f10_counter.set(f10_counter.get() + 1)
        });
        ext.on_action(cx, move |_: &CustomAltE, _, _| {
            alt_e_counter.set(alt_e_counter.get() + 1)
        });
        ext.bind_keys(cx, &[("f10", Box::new(CustomF10), "Shell")]);
        assert_eq!(yard_keymap::load_user_keymap(cx, &keymap_path), 1);
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("&New", FirstAction)]),
                gpui::Menu::new("&Edit").items(vec![gpui::MenuItem::action("&Undo", SecondAction)]),
            ],
        );
    });
    let other = focus_other(&mut harness);

    // Extension binding for F10 wins; bar is not entered.
    press_key(&mut harness.visual, "f10");
    assert_eq!(f10_hits.get(), 1);
    let (_, root, _) = bar_a11y(&mut harness.visual);
    assert_eq!(
        root.active_descendant(),
        None,
        "bound F10 must not enter the menu bar"
    );
    assert_no_bar_underlines(&mut harness.visual, "after bound f10");
    assert!(is_focused(&mut harness.visual, &other));

    // User binding for Alt-E wins; Edit menu does not open.
    press_alt_char(&mut harness.visual, "e", "e");
    assert_eq!(alt_e_hits.get(), 1);
    assert!(
        harness.visual.debug_bounds("menu-surface").is_none(),
        "user-bound Alt-E must not open Edit"
    );
    let (_, root, items) = bar_a11y(&mut harness.visual);
    assert_eq!(root.active_descendant(), None);
    assert_eq!(items[1].1.is_expanded(), Some(false));

    // Unbound Alt-F still opens File.
    press_alt_char(&mut harness.visual, "f", "f");
    bounds(&mut harness.visual, "menu-surface");
    let (_, _, items) = bar_a11y(&mut harness.visual);
    assert_eq!(
        items[0].1.is_expanded(),
        Some(true),
        "unbound Alt-F must still open File"
    );
}

#[gpui::test]
fn altgr_never_enters_bar_or_opens_menu_or_shows_underlines(cx: &mut TestAppContext) {
    let mut harness = setup(cx, |cx, _| {
        cx.on_action(|_: &FirstAction, _| {});
        cx.on_action(|_: &SecondAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("&New", FirstAction)]),
                gpui::Menu::new("&Edit").items(vec![gpui::MenuItem::action("&Undo", SecondAction)]),
            ],
        );
    });
    let other = focus_other(&mut harness);
    let text_color = harness.visual.read(|cx| TextColor::Default.hsla(cx));
    let ctrl_alt = Modifiers {
        control: true,
        alt: true,
        ..Default::default()
    };

    // Windows AltGr hold (ctrl+alt): never shows underlines or enters bar.
    harness.visual.simulate_modifiers_change(ctrl_alt);
    draw(&mut harness.visual);
    assert_no_bar_underlines(&mut harness.visual, "Windows AltGr (ctrl+alt) held");
    harness
        .visual
        .simulate_modifiers_change(Modifiers::default());
    draw(&mut harness.visual);
    let (_, root, _) = bar_a11y(&mut harness.visual);
    assert_eq!(root.active_descendant(), None);
    assert!(is_focused(&mut harness.visual, &other));

    // Staggered Windows AltGr sequences (ctrl down -> ctrl+alt -> ctrl up -> alt up, and reverse).
    for sequence in [
        [
            Modifiers::control(),
            ctrl_alt,
            Modifiers::alt(),
            Modifiers::default(),
        ],
        [
            Modifiers::alt(),
            ctrl_alt,
            Modifiers::control(),
            Modifiers::default(),
        ],
    ] {
        for mods in sequence {
            harness.visual.simulate_modifiers_change(mods);
            draw(&mut harness.visual);
        }
        let (_, root, _) = bar_a11y(&mut harness.visual);
        assert_eq!(
            root.active_descendant(),
            None,
            "staggered ctrl+alt (AltGr) tap must never enter the bar"
        );
    }

    // Windows AltGr + letter (ctrl+alt+f / ctrl+alt+e -> '€'): never opens a menu.
    for stroke in [
        Keystroke {
            modifiers: ctrl_alt,
            key: "f".into(),
            key_char: Some("f".into()),
        },
        Keystroke {
            modifiers: ctrl_alt,
            key: "e".into(),
            key_char: Some("€".into()),
        },
        // Linux AltGr (not alt; produces alternate character without alt modifier).
        Keystroke {
            modifiers: Modifiers::default(),
            key: "e".into(),
            key_char: Some("€".into()),
        },
    ] {
        dispatch_stroke(&mut harness.visual, stroke);
        assert!(harness.visual.debug_bounds("menu-surface").is_none());
        let (_, root, _) = bar_a11y(&mut harness.visual);
        assert_eq!(root.active_descendant(), None);
        assert!(is_focused(&mut harness.visual, &other));
    }

    // Contrast: genuine Alt hold shows underlines and genuine Alt-F opens File.
    harness.visual.simulate_modifiers_change(Modifiers::alt());
    draw(&mut harness.visual);
    assert_single_letter_underline_in(&mut harness.visual, "app-menu-0", text_color, "plain alt");
    harness
        .visual
        .simulate_modifiers_change(Modifiers::default());
    draw(&mut harness.visual);
    press_key(&mut harness.visual, "escape");

    press_alt_char(&mut harness.visual, "f", "f");
    let (_, _, items) = bar_a11y(&mut harness.visual);
    assert_eq!(items[0].1.is_expanded(), Some(true));
}

#[gpui::test]
fn in_bar_movement_wraps_home_end_opens_with_down_enter_space_and_access_key_and_escape_leaves(
    cx: &mut TestAppContext,
) {
    let mut harness = setup(cx, |cx, _| {
        cx.on_action(|_: &FirstAction, _| {});
        cx.on_action(|_: &SecondAction, _| {});
        cx.on_action(|_: &ThirdAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File")
                    .items(vec![gpui::MenuItem::action("From File", FirstAction)]),
                gpui::Menu::new("&Edit")
                    .items(vec![gpui::MenuItem::action("From Edit", SecondAction)]),
                gpui::Menu::new("&View")
                    .items(vec![gpui::MenuItem::action("From View", ThirdAction)]),
            ],
        );
    });
    let other = focus_other(&mut harness);
    let focused_index = |visual: &mut VisualTestContext| {
        let (_, root, items) = bar_a11y(visual);
        let active = root.active_descendant()?;
        items.iter().position(|(id, _)| *id == active)
    };

    // Enter bar via F10 -> index 0.
    press_key(&mut harness.visual, "f10");
    assert_eq!(focused_index(&mut harness.visual), Some(0));

    // Right moves and wraps: 0 -> 1 -> 2 -> 0.
    press_key(&mut harness.visual, "right");
    assert_eq!(focused_index(&mut harness.visual), Some(1));
    press_key(&mut harness.visual, "right");
    assert_eq!(focused_index(&mut harness.visual), Some(2));
    press_key(&mut harness.visual, "right");
    assert_eq!(focused_index(&mut harness.visual), Some(0));

    // Left wraps and moves: 0 -> 2 -> 1.
    press_key(&mut harness.visual, "left");
    assert_eq!(focused_index(&mut harness.visual), Some(2));
    press_key(&mut harness.visual, "left");
    assert_eq!(focused_index(&mut harness.visual), Some(1));

    // Home -> 0, End -> 2.
    press_key(&mut harness.visual, "home");
    assert_eq!(focused_index(&mut harness.visual), Some(0));
    press_key(&mut harness.visual, "end");
    assert_eq!(focused_index(&mut harness.visual), Some(2));

    // Down opens the focused menu (View).
    press_key(&mut harness.visual, "down");
    bounds(&mut harness.visual, "menu-surface");
    assert_eq!(
        menu_a11y(&mut harness.visual).2[0].1.label(),
        Some("From View")
    );
    assert_eq!(
        bar_a11y(&mut harness.visual).2[2].1.is_expanded(),
        Some(true)
    );

    // Escape closes View and keeps focus on View in the bar.
    press_key(&mut harness.visual, "escape");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    assert_eq!(focused_index(&mut harness.visual), Some(2));

    // Home + Enter opens File.
    press_key(&mut harness.visual, "home");
    press_key(&mut harness.visual, "enter");
    bounds(&mut harness.visual, "menu-surface");
    assert_eq!(
        menu_a11y(&mut harness.visual).2[0].1.label(),
        Some("From File")
    );

    // Escape back to File, Right to Edit, Space opens Edit.
    press_key(&mut harness.visual, "escape");
    press_key(&mut harness.visual, "right");
    press_key(&mut harness.visual, "space");
    bounds(&mut harness.visual, "menu-surface");
    assert_eq!(
        menu_a11y(&mut harness.visual).2[0].1.label(),
        Some("From Edit")
    );

    // Escape back to Edit, then an access-key letter ('v') in the bar opens View.
    press_key(&mut harness.visual, "escape");
    assert_eq!(focused_index(&mut harness.visual), Some(1));
    press_char(&mut harness.visual, "v", "v");
    bounds(&mut harness.visual, "menu-surface");
    assert_eq!(
        menu_a11y(&mut harness.visual).2[0].1.label(),
        Some("From View")
    );
    assert_eq!(
        bar_a11y(&mut harness.visual).2[2].1.is_expanded(),
        Some(true)
    );

    // Two-step Escape: first closes View and focuses it in the bar; second leaves the bar to prior focus.
    press_key(&mut harness.visual, "escape");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    assert_eq!(focused_index(&mut harness.visual), Some(2));
    assert!(!is_focused(&mut harness.visual, &other));

    press_key(&mut harness.visual, "escape");
    assert_eq!(focused_index(&mut harness.visual), None);
    assert_no_bar_underlines(&mut harness.visual, "after leaving bar with second escape");
    assert!(
        is_focused(&mut harness.visual, &other),
        "second Escape must return focus to where it was before entering the bar"
    );
}

#[gpui::test]
fn open_menu_left_right_switches_top_level_menus_and_preserves_submenus_and_two_step_escape(
    cx: &mut TestAppContext,
) {
    let mut harness = setup(cx, |cx, _| {
        cx.on_action(|_: &FirstAction, _| {});
        cx.on_action(|_: &SecondAction, _| {});
        cx.on_action(|_: &ThirdAction, _| {});
        cx.on_action(|_: &FourthAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![
                    gpui::MenuItem::action("&New", FirstAction),
                    gpui::MenuItem::submenu(
                        gpui::Menu::new("&Recent")
                            .items(vec![gpui::MenuItem::action("&Report", FourthAction)]),
                    ),
                ]),
                gpui::Menu::new("&Edit").items(vec![gpui::MenuItem::action("&Undo", SecondAction)]),
                gpui::Menu::new("&View").items(vec![gpui::MenuItem::action("&Zoom", ThirdAction)]),
            ],
        );
    });
    let other = focus_other(&mut harness);

    // Open File via Alt-F (row 0 "New", no submenu, is selected).
    press_alt_char(&mut harness.visual, "f", "f");
    assert_eq!(menu_a11y(&mut harness.visual).2[0].1.label(), Some("New"));
    assert_eq!(
        bar_a11y(&mut harness.visual).2[0].1.is_expanded(),
        Some(true)
    );

    // Right on a row without a submenu opens Edit, then View, then wraps to File.
    press_key(&mut harness.visual, "right");
    assert_eq!(menu_a11y(&mut harness.visual).2[0].1.label(), Some("Undo"));
    assert_eq!(
        bar_a11y(&mut harness.visual).2[1].1.is_expanded(),
        Some(true)
    );

    press_key(&mut harness.visual, "right");
    assert_eq!(menu_a11y(&mut harness.visual).2[0].1.label(), Some("Zoom"));
    assert_eq!(
        bar_a11y(&mut harness.visual).2[2].1.is_expanded(),
        Some(true)
    );

    press_key(&mut harness.visual, "right");
    assert_eq!(menu_a11y(&mut harness.visual).2[0].1.label(), Some("New"));
    assert_eq!(
        bar_a11y(&mut harness.visual).2[0].1.is_expanded(),
        Some(true)
    );

    // Left on a row without a submenu wraps back to View.
    press_key(&mut harness.visual, "left");
    assert_eq!(menu_a11y(&mut harness.visual).2[0].1.label(), Some("Zoom"));
    assert_eq!(
        bar_a11y(&mut harness.visual).2[2].1.is_expanded(),
        Some(true)
    );

    // Move back to File, select the Recent submenu row, and confirm Right opens the submenu.
    press_key(&mut harness.visual, "right");
    press_key(&mut harness.visual, "down");
    press_key(&mut harness.visual, "right");
    bounds(&mut harness.visual, "menu-submenu");
    assert_eq!(
        bar_a11y(&mut harness.visual).2[0].1.is_expanded(),
        Some(true),
        "Right on a submenu row must open its submenu, not switch top-level menus"
    );

    // Left closes the submenu back to File rather than switching top-level menus.
    press_key(&mut harness.visual, "left");
    assert!(harness.visual.debug_bounds("menu-submenu").is_none());
    bounds(&mut harness.visual, "menu-surface");
    assert_eq!(
        bar_a11y(&mut harness.visual).2[0].1.is_expanded(),
        Some(true)
    );

    // Submenu -> Escape (closes submenu) -> Escape (closes menu to bar) -> Escape (leaves bar).
    press_key(&mut harness.visual, "right");
    bounds(&mut harness.visual, "menu-submenu");
    press_key(&mut harness.visual, "escape");
    assert!(harness.visual.debug_bounds("menu-submenu").is_none());
    bounds(&mut harness.visual, "menu-surface");

    press_key(&mut harness.visual, "escape");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    let (_, root, items) = bar_a11y(&mut harness.visual);
    assert_eq!(root.active_descendant(), Some(items[0].0));

    press_key(&mut harness.visual, "escape");
    assert_eq!(bar_a11y(&mut harness.visual).1.active_descendant(), None);
    assert!(is_focused(&mut harness.visual, &other));
}

#[gpui::test]
fn open_menu_access_key_runs_unique_cycles_duplicates_and_falls_back_to_type_ahead(
    cx: &mut TestAppContext,
) {
    let hits: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let new_hits = hits.clone();
    let save_hits = hits.clone();
    let split_hits = hits.clone();
    let banana_hits = hits.clone();
    let exit_hits = hits.clone();
    let blocked_hits = hits.clone();

    let mut harness = setup(cx, move |cx, _| {
        cx.on_action(move |_: &FirstAction, _| new_hits.borrow_mut().push("new"));
        cx.on_action(move |_: &SecondAction, _| save_hits.borrow_mut().push("save"));
        cx.on_action(move |_: &ThirdAction, _| split_hits.borrow_mut().push("split"));
        cx.on_action(move |_: &FourthAction, _| banana_hits.borrow_mut().push("banana"));
        cx.on_action(move |_: &FifthAction, _| exit_hits.borrow_mut().push("exit"));
        cx.on_action(move |_: &BlockedAction, _| blocked_hits.borrow_mut().push("blocked"));
        yard_shell::set_menus(
            cx,
            vec![gpui::Menu::new("&File").items(vec![
                gpui::MenuItem::action("&New", FirstAction),
                gpui::MenuItem::action("&Save", SecondAction),
                gpui::MenuItem::action("&Split", ThirdAction),
                gpui::MenuItem::action("B&anana", FourthAction),
                gpui::MenuItem::action("E&xit", FifthAction),
                gpui::MenuItem::action("&Locked", BlockedAction).disabled(true),
            ])],
        );
    });
    focus_other(&mut harness);

    press_alt_char(&mut harness.visual, "f", "f");
    bounds(&mut harness.visual, "menu-surface");

    // Disabled item's access key ('l') does not run.
    press_char(&mut harness.visual, "l", "l");
    assert!(hits.borrow().is_empty());
    bounds(&mut harness.visual, "menu-surface");
    cx.executor().advance_clock(Duration::from_millis(700));

    // No item has access key 'b' (B&anana has explicit key 'a'), so 'b' falls back to type-ahead.
    press_char(&mut harness.visual, "b", "b");
    assert!(
        hits.borrow().is_empty(),
        "type-ahead fallback must select without running"
    );
    bounds(&mut harness.visual, "menu-surface");
    let (_, menu_root, rows) = menu_a11y(&mut harness.visual);
    assert_eq!(menu_root.active_descendant(), Some(rows[3].0));

    // Shared access key 's' cycles among &Save (row 1) and &Split (row 2) without running.
    press_char(&mut harness.visual, "s", "s");
    assert!(hits.borrow().is_empty());
    let (_, menu_root, rows) = menu_a11y(&mut harness.visual);
    assert_eq!(menu_root.active_descendant(), Some(rows[1].0));

    press_char(&mut harness.visual, "s", "s");
    assert!(hits.borrow().is_empty());
    let (_, menu_root, rows) = menu_a11y(&mut harness.visual);
    assert_eq!(menu_root.active_descendant(), Some(rows[2].0));

    press_char(&mut harness.visual, "s", "s");
    assert!(hits.borrow().is_empty());
    let (_, menu_root, rows) = menu_a11y(&mut harness.visual);
    assert_eq!(menu_root.active_descendant(), Some(rows[1].0));

    // Enter runs the cycled selection (&Save).
    press_key(&mut harness.visual, "enter");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    assert_eq!(hits.borrow().as_slice(), ["save"]);

    // Unique access key 'x' (E&xit) runs immediately.
    press_alt_char(&mut harness.visual, "f", "f");
    press_char(&mut harness.visual, "x", "x");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    assert_eq!(hits.borrow().as_slice(), ["save", "exit"]);

    // Unique access key 'a' (B&anana) runs immediately.
    press_alt_char(&mut harness.visual, "f", "f");
    press_char(&mut harness.visual, "a", "a");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    assert_eq!(hits.borrow().as_slice(), ["save", "exit", "banana"]);
}

#[gpui::test]
fn running_item_from_keyboard_returns_focus_to_prior_control_and_runs_action_there(
    cx: &mut TestAppContext,
) {
    let mut harness = setup(cx, |cx, _| {
        cx.on_action(|_: &FirstAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("&New", FirstAction)]),
                gpui::Menu::new("&Edit").items(vec![gpui::MenuItem::os_action(
                    "&Copy",
                    yard_shell::text_input::Copy,
                    OsAction::Copy,
                )]),
            ],
        );
    });
    let input = harness
        .body
        .read_with(&harness.visual, |body, _| body.input.clone());
    let input_focus = harness.visual.read(|cx| input.focus_handle(cx));

    // Focus text input, type and select text, poison clipboard.
    harness
        .visual
        .update(|window, cx| input_focus.focus(window, cx));
    draw(&mut harness.visual);
    harness.visual.simulate_input("keyboard menu bar");
    draw(&mut harness.visual);
    harness.visual.update(|window, cx| {
        window.dispatch_action(Box::new(yard_shell::text_input::SelectAll), cx);
        cx.write_to_clipboard(ClipboardItem::new_string("stale".into()));
    });
    draw(&mut harness.visual);

    // F10 -> Right to Edit -> Down to open -> Enter to run Copy.
    press_key(&mut harness.visual, "f10");
    press_key(&mut harness.visual, "right");
    press_key(&mut harness.visual, "down");
    press_key(&mut harness.visual, "enter");

    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    assert_no_bar_underlines(&mut harness.visual, "after running item via keyboard");
    assert_eq!(bar_a11y(&mut harness.visual).1.active_descendant(), None);
    assert!(
        is_focused(&mut harness.visual, &input_focus),
        "running an item must return focus to the text input that had focus before the bar was entered"
    );
    assert_eq!(
        harness
            .visual
            .read(|cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("keyboard menu bar".to_owned()),
        "Edit -> Copy must run in the restored text input focus"
    );

    // Also via Alt-E then 'c' access key.
    harness.visual.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("stale-again".into()));
    });
    press_alt_char(&mut harness.visual, "e", "e");
    press_char(&mut harness.visual, "c", "c");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    assert!(is_focused(&mut harness.visual, &input_focus));
    assert_eq!(
        harness
            .visual
            .read(|cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("keyboard menu bar".to_owned())
    );
}

#[gpui::test]
fn access_keys_automatic_letters_case_insensitive_typed_char_and_other_layout(
    cx: &mut TestAppContext,
) {
    let hits: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let save_hits = hits.clone();
    let split_hits = hits.clone();

    let mut harness = setup(cx, move |cx, _| {
        cx.on_action(move |_: &FirstAction, _| save_hits.borrow_mut().push("save"));
        cx.on_action(move |_: &SecondAction, _| split_hits.borrow_mut().push("split"));
        cx.on_action(|_: &ThirdAction, _| {});
        cx.on_action(|_: &FourthAction, _| {});
        cx.on_action(|_: &FifthAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("File").items(vec![
                    gpui::MenuItem::action("Save", FirstAction),
                    gpui::MenuItem::action("Split", SecondAction),
                ]),
                gpui::Menu::new("Format")
                    .items(vec![gpui::MenuItem::action("Indent", ThirdAction)]),
                gpui::Menu::new("Find").items(vec![gpui::MenuItem::action("Search", FourthAction)]),
                gpui::Menu::new("&Kiểm tra")
                    .items(vec![gpui::MenuItem::action("Chạy", FifthAction)]),
                gpui::Menu::new("&Đóng").items(vec![gpui::MenuItem::action("Thoát", FifthAction)]),
                gpui::Menu::new("Find && &Replace")
                    .items(vec![gpui::MenuItem::action("Replace", FifthAction)]),
            ],
        );
    });
    focus_other(&mut harness);

    let (_, _, bar_items) = bar_a11y(&mut harness.visual);
    let names: Vec<Option<&str>> = bar_items.iter().map(|(_, n)| n.label()).collect();
    assert_eq!(
        names,
        [
            Some("File"),
            Some("Format"),
            Some("Find"),
            Some("Kiểm tra"),
            Some("Đóng"),
            Some("Find & Replace"),
        ]
    );

    // Automatic access keys without duplicates among siblings: File -> f, Format -> o, Find -> i.
    press_alt_char(&mut harness.visual, "o", "o");
    assert_eq!(
        bar_a11y(&mut harness.visual).2[1].1.is_expanded(),
        Some(true),
        "Format should receive automatic access key 'o' because 'f' is used by File"
    );
    press_key(&mut harness.visual, "escape");
    press_key(&mut harness.visual, "escape");

    press_alt_char(&mut harness.visual, "i", "i");
    assert_eq!(
        bar_a11y(&mut harness.visual).2[2].1.is_expanded(),
        Some(true),
        "Find should receive automatic access key 'i' because 'f' is used by File"
    );
    press_key(&mut harness.visual, "escape");
    press_key(&mut harness.visual, "escape");

    // Translated label "&Kiểm tra" matches lowercase 'k' and uppercase 'K' case-insensitively.
    press_alt_char(&mut harness.visual, "k", "k");
    assert_eq!(
        bar_a11y(&mut harness.visual).2[3].1.is_expanded(),
        Some(true),
        "&Kiểm tra must open on lowercase alt-k"
    );
    press_key(&mut harness.visual, "escape");
    press_key(&mut harness.visual, "escape");

    harness.visual.simulate_modifiers_change(Modifiers {
        alt: true,
        shift: true,
        ..Default::default()
    });
    draw(&mut harness.visual);
    dispatch_stroke(
        &mut harness.visual,
        Keystroke {
            modifiers: Modifiers {
                alt: true,
                shift: true,
                ..Default::default()
            },
            key: "k".into(),
            key_char: Some("K".into()),
        },
    );
    harness
        .visual
        .simulate_modifiers_change(Modifiers::default());
    draw(&mut harness.visual);
    assert_eq!(
        bar_a11y(&mut harness.visual).2[3].1.is_expanded(),
        Some(true),
        "&Kiểm tra must match uppercase K case-insensitively"
    );
    press_key(&mut harness.visual, "escape");
    press_key(&mut harness.visual, "escape");

    // Another keyboard layout: physical key is 'q' while typed character is 'o' -> opens Format.
    press_alt_char(&mut harness.visual, "q", "o");
    assert_eq!(
        bar_a11y(&mut harness.visual).2[1].1.is_expanded(),
        Some(true),
        "access-key matching must use the typed character (key_char), not physical key"
    );
    press_key(&mut harness.visual, "escape");
    press_key(&mut harness.visual, "escape");

    // Non-ASCII translated label "&Đóng" matches lowercase typed 'đ'.
    press_alt_char(&mut harness.visual, "d", "đ");
    assert_eq!(
        bar_a11y(&mut harness.visual).2[4].1.is_expanded(),
        Some(true),
        "&Đóng must match lowercase typed 'đ'"
    );
    press_key(&mut harness.visual, "escape");
    press_key(&mut harness.visual, "escape");

    // Automatic access keys inside a menu: Save -> 's', Split -> 'p'.
    press_alt_char(&mut harness.visual, "f", "f");
    press_char(&mut harness.visual, "p", "p");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    assert_eq!(
        hits.borrow().as_slice(),
        ["split"],
        "Split should receive automatic access key 'p' because 's' is taken by Save"
    );
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn macos_set_menus_strips_access_key_marks_before_gpui(cx: &mut TestAppContext) {
    let mut harness = setup(cx, |cx, _| {
        cx.on_action(|_: &FirstAction, _| {});
        cx.on_action(|_: &SecondAction, _| {});
        cx.on_action(|_: &ThirdAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![
                    gpui::MenuItem::action("E&xit", FirstAction),
                    gpui::MenuItem::action("Save && &Close", SecondAction),
                    gpui::MenuItem::submenu(gpui::Menu::new("&Recent").items(vec![
                        gpui::MenuItem::action("&Quarterly && Annual", ThirdAction),
                    ])),
                ]),
                gpui::Menu::new("E&dit").items(vec![gpui::MenuItem::action("&Undo", SecondAction)]),
            ],
        );
    });

    // GPUI's native macOS menu store sees clean names without '&' marks.
    cx.update(|cx| {
        let menus = cx.get_menus().expect("GPUI App stores the menus");
        let top_names: Vec<&str> = menus.iter().map(|m| m.name.as_ref()).collect();
        assert_eq!(top_names, ["File", "Edit"]);

        let file_items: Vec<&str> = menus[0]
            .items
            .iter()
            .map(|item| match item {
                gpui::MenuItem::Action { name, .. } => name.as_str(),
                gpui::MenuItem::Submenu(sub) => sub.name.as_ref(),
                _ => panic!("unexpected menu item kind"),
            })
            .collect();
        assert_eq!(file_items, ["Exit", "Save & Close", "Recent"]);

        let gpui::MenuItem::Submenu(recent) = &menus[0].items[2] else {
            panic!("expected Recent submenu");
        };
        let gpui::MenuItem::Action { name, .. } = &recent.items[0] else {
            panic!("expected submenu action");
        };
        assert_eq!(name.as_str(), "Quarterly & Annual");
    });

    // The forced drawn bar on macOS still honors the original '&' marks ("E&dit" -> 'd').
    focus_other(&mut harness);
    press_alt_char(&mut harness.visual, "d", "d");
    let (_, _, items) = bar_a11y(&mut harness.visual);
    assert_eq!(
        items[1].1.is_expanded(),
        Some(true),
        "forced drawn bar on macOS must still honor E&dit's explicit 'd' access key"
    );
}

#[gpui::test]
fn menu_bar_is_not_in_tab_or_f6_order_but_entered_by_f10(cx: &mut TestAppContext) {
    let tb_hits = Rc::new(Cell::new(0usize));
    let sb_hits = Rc::new(Cell::new(0usize));
    let tb_counter = tb_hits.clone();
    let sb_counter = sb_hits.clone();

    let mut harness = setup(cx, move |cx, ext| {
        cx.on_action(|_: &FirstAction, _| {});
        cx.on_action(|_: &SecondAction, _| {});
        ext.on_action(cx, move |_: &TitleBarAction, _, _| {
            tb_counter.set(tb_counter.get() + 1)
        });
        ext.on_action(cx, move |_: &StatusBarAction, _, _| {
            sb_counter.set(sb_counter.get() + 1)
        });
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("&New", FirstAction)]),
                gpui::Menu::new("&Edit").items(vec![gpui::MenuItem::action("&Undo", SecondAction)]),
            ],
        );
        ext.register_item(
            cx,
            Item::new("tb-action")
                .at(Bar::Title(Side::Left))
                .text("TB")
                .on_click(Click::action(TitleBarAction)),
        );
        ext.register_item(
            cx,
            Item::new("sb-action")
                .at(Bar::Status(Side::Left))
                .text("SB")
                .on_click(Click::action(StatusBarAction)),
        );
    });

    let other = focus_other(&mut harness);
    let input_focus = harness
        .body
        .read_with(&harness.visual, |body, cx| body.input.focus_handle(cx));

    // Walk full forward and reverse Tab cycles: menu bar is never visited.
    for key in ["tab", "shift-tab"] {
        let mut seen = Vec::new();
        for _ in 0..8 {
            press_key(&mut harness.visual, key);
            assert_eq!(
                bar_a11y(&mut harness.visual).1.active_descendant(),
                None,
                "{key} must never focus the menu bar"
            );
            assert_no_bar_underlines(&mut harness.visual, key);
            if let Some(handle) = harness.visual.update(|window, cx| window.focused(cx)) {
                seen.push(handle);
            }
        }
        assert!(seen.contains(&other));
        assert!(seen.contains(&input_focus));
    }

    // Walk F6 and Shift-F6 across every region: visits title-bar item, body, status-bar item, never menu bar.
    harness.visual.update(|window, cx| other.focus(window, cx));
    draw(&mut harness.visual);
    for key in ["f6", "shift-f6"] {
        for _ in 0..6 {
            press_key(&mut harness.visual, key);
            assert_eq!(
                bar_a11y(&mut harness.visual).1.active_descendant(),
                None,
                "{key} must never focus the menu bar"
            );
            assert_no_bar_underlines(&mut harness.visual, key);
        }
    }
    // Verify F6 does land on the non-menu-bar title bar item and status bar item (not blocked).
    let mut visited_tb = false;
    let mut visited_sb = false;
    for _ in 0..4 {
        press_key(&mut harness.visual, "f6");
        let before_tb = tb_hits.get();
        let before_sb = sb_hits.get();
        press_key(&mut harness.visual, "space");
        assert!(
            harness.visual.debug_bounds("menu-surface").is_none(),
            "Space after F6 must never open a menu bar menu"
        );
        visited_tb |= tb_hits.get() > before_tb;
        visited_sb |= sb_hits.get() > before_sb;
    }
    assert!(visited_tb, "F6 should visit the title bar extension item");
    assert!(visited_sb, "F6 should visit the status bar extension item");

    // In contrast, F10 does enter the menu bar, and Escape returns focus cleanly.
    let prior = focus_other(&mut harness);
    press_key(&mut harness.visual, "f10");
    let (_, root, items) = bar_a11y(&mut harness.visual);
    assert_eq!(root.active_descendant(), Some(items[0].0));
    press_key(&mut harness.visual, "escape");
    assert_eq!(bar_a11y(&mut harness.visual).1.active_descendant(), None);
    assert!(is_focused(&mut harness.visual, &prior));
}

#[gpui::test]
fn accessibility_tracks_expanded_state_and_focused_item_while_bar_is_entered(
    cx: &mut TestAppContext,
) {
    let mut harness = setup(cx, |cx, _| {
        cx.on_action(|_: &FirstAction, _| {});
        cx.on_action(|_: &SecondAction, _| {});
        cx.on_action(|_: &ThirdAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("&New", FirstAction)]),
                gpui::Menu::new("&Edit").items(vec![gpui::MenuItem::action("&Undo", SecondAction)]),
                gpui::Menu::new("&View").items(vec![gpui::MenuItem::action("&Zoom", ThirdAction)]),
            ],
        );
    });
    focus_other(&mut harness);

    // Before entering: no active_descendant, all collapsed.
    let (_, root, items) = bar_a11y(&mut harness.visual);
    assert_eq!(root.active_descendant(), None);
    assert_eq!(
        items
            .iter()
            .map(|(_, n)| n.is_expanded())
            .collect::<Vec<_>>(),
        [Some(false), Some(false), Some(false)]
    );

    // Enter bar: File is AccessKit focus, all collapsed.
    press_key(&mut harness.visual, "f10");
    let (_, root, items) = bar_a11y(&mut harness.visual);
    assert_eq!(root.active_descendant(), Some(items[0].0));
    assert_eq!(
        items
            .iter()
            .map(|(_, n)| n.is_expanded())
            .collect::<Vec<_>>(),
        [Some(false), Some(false), Some(false)]
    );

    // Move right: Edit becomes AccessKit focus.
    press_key(&mut harness.visual, "right");
    let (_, root, items) = bar_a11y(&mut harness.visual);
    assert_eq!(root.active_descendant(), Some(items[1].0));

    // Open Edit: Edit is expanded.
    press_key(&mut harness.visual, "down");
    let (_, _, items) = bar_a11y(&mut harness.visual);
    assert_eq!(
        items
            .iter()
            .map(|(_, n)| n.is_expanded())
            .collect::<Vec<_>>(),
        [Some(false), Some(true), Some(false)]
    );

    // Move right across open menus: View becomes expanded, Edit collapses.
    press_key(&mut harness.visual, "right");
    let (_, _, items) = bar_a11y(&mut harness.visual);
    assert_eq!(
        items
            .iter()
            .map(|(_, n)| n.is_expanded())
            .collect::<Vec<_>>(),
        [Some(false), Some(false), Some(true)]
    );

    // First Escape: View collapses and becomes the bar's AccessKit focus.
    press_key(&mut harness.visual, "escape");
    let (_, root, items) = bar_a11y(&mut harness.visual);
    assert_eq!(
        items
            .iter()
            .map(|(_, n)| n.is_expanded())
            .collect::<Vec<_>>(),
        [Some(false), Some(false), Some(false)]
    );
    assert_eq!(root.active_descendant(), Some(items[2].0));

    // Second Escape: leaves bar, AccessKit focus clears from bar.
    press_key(&mut harness.visual, "escape");
    let (_, root, _) = bar_a11y(&mut harness.visual);
    assert_eq!(root.active_descendant(), None);
}

#[gpui::test]
fn alt_letter_prefers_character_input_over_access_key_when_text_input_focused(
    cx: &mut TestAppContext,
) {
    let mut harness = setup(cx, |cx, _| {
        cx.on_action(|_: &FirstAction, _| {});
        cx.on_action(|_: &SecondAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("&New", FirstAction)]),
                gpui::Menu::new("E&dit").items(vec![gpui::MenuItem::action("&Undo", SecondAction)]),
            ],
        );
    });
    let input = harness
        .body
        .read_with(&harness.visual, |body, _| body.input.clone());
    let input_focus = harness.visual.read(|cx| input.focus_handle(cx));
    harness
        .visual
        .update(|window, cx| input_focus.focus(window, cx));
    draw(&mut harness.visual);
    assert!(
        is_focused(&mut harness.visual, &input_focus),
        "precondition: text input should be focused"
    );

    // With prefer_character_input: true, Alt-F (matching &File) inserts the character
    // into the focused text input and does not open the menu or enter the bar.
    let propagated = press_alt_char_with_preference(&mut harness.visual, "f", "f", true);
    assert!(
        propagated,
        "Alt-F with prefer_character_input: true must leave the key event unconsumed for character input"
    );
    assert_eq!(
        input.read_with(&harness.visual, |input, _| input.text().to_owned()),
        "f",
        "Alt-F with prefer_character_input: true must insert the character into the focused text input"
    );
    assert!(
        harness.visual.debug_bounds("menu-surface").is_none(),
        "Alt-F with prefer_character_input: true must not open the File menu"
    );
    let (_, root, items) = bar_a11y(&mut harness.visual);
    assert_eq!(
        root.active_descendant(),
        None,
        "Alt-F with prefer_character_input: true must not enter the menu bar"
    );
    assert_eq!(items[0].1.is_expanded(), Some(false));
    assert_no_bar_underlines(&mut harness.visual, "after alt-f character input");
    assert!(
        is_focused(&mut harness.visual, &input_focus),
        "text input must keep focus after character input"
    );

    // With prefer_character_input: false, Alt-F still opens the File menu as before.
    let propagated = press_alt_char_with_preference(&mut harness.visual, "f", "f", false);
    assert!(
        !propagated,
        "Alt-F with prefer_character_input: false must be consumed by the menu bar"
    );
    assert_eq!(
        input.read_with(&harness.visual, |input, _| input.text().to_owned()),
        "f",
        "Alt-F with prefer_character_input: false must not insert another character"
    );
    bounds(&mut harness.visual, "menu-surface");
    let (_, _, items) = bar_a11y(&mut harness.visual);
    assert_eq!(
        items[0].1.is_expanded(),
        Some(true),
        "Alt-F with prefer_character_input: false must open the File menu"
    );
    assert_eq!(menu_a11y(&mut harness.visual).2[0].1.label(), Some("New"));
}

#[gpui::test]
fn handled_standalone_alt_release_runs_action_without_entering_bar_or_leaving_underlines(
    cx: &mut TestAppContext,
) {
    let alt_hits = Rc::new(Cell::new(0usize));
    let alt_counter = alt_hits.clone();
    let mut harness = setup(cx, move |cx, ext| {
        cx.on_action(|_: &FirstAction, _| {});
        cx.on_action(|_: &SecondAction, _| {});
        ext.on_action(cx, move |_: &CustomAlt, _, _| {
            alt_counter.set(alt_counter.get() + 1);
        });
        ext.bind_keys(cx, &[("alt", Box::new(CustomAlt), "Shell")]);
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("&New", FirstAction)]),
                gpui::Menu::new("&Edit").items(vec![gpui::MenuItem::action("&Undo", SecondAction)]),
            ],
        );
    });
    let other = focus_other(&mut harness);
    let text_color = harness.visual.read(|cx| TextColor::Default.hsla(cx));

    assert_no_bar_underlines(&mut harness.visual, "at rest before alt tap");

    // Holding Alt shows underlines; action runs on release.
    harness.visual.simulate_modifiers_change(Modifiers::alt());
    draw(&mut harness.visual);
    assert_eq!(
        alt_hits.get(),
        0,
        "standalone alt binding must not fire before release"
    );
    assert_single_letter_underline_in(&mut harness.visual, "app-menu-0", text_color, "alt held");
    assert_single_letter_underline_in(&mut harness.visual, "app-menu-1", text_color, "alt held");

    // Releasing Alt runs the bound consuming action, does not enter the bar,
    // and clears underlines even though the keymap consumed the release.
    harness
        .visual
        .simulate_modifiers_change(Modifiers::default());
    draw(&mut harness.visual);

    assert_eq!(
        alt_hits.get(),
        1,
        "bound standalone alt action must run on Alt release"
    );
    assert!(
        is_focused(&mut harness.visual, &other),
        "handled standalone alt release must keep focus on the prior control"
    );
    assert!(
        harness.visual.debug_bounds("menu-surface").is_none(),
        "handled standalone alt release must not open a menu"
    );
    let (_, root, _) = bar_a11y(&mut harness.visual);
    assert_eq!(
        root.active_descendant(),
        None,
        "handled standalone alt release must not enter the menu bar"
    );
    assert_no_bar_underlines(&mut harness.visual, "after handled standalone alt release");

    // A second Alt tap confirms modifier tracking stayed in sync.
    harness.visual.simulate_modifiers_change(Modifiers::alt());
    draw(&mut harness.visual);
    assert_single_letter_underline_in(
        &mut harness.visual,
        "app-menu-0",
        text_color,
        "second alt hold",
    );
    harness
        .visual
        .simulate_modifiers_change(Modifiers::default());
    draw(&mut harness.visual);
    assert_eq!(alt_hits.get(), 2);
    assert_eq!(bar_a11y(&mut harness.visual).1.active_descendant(), None);
    assert_no_bar_underlines(
        &mut harness.visual,
        "after second handled standalone alt release",
    );
}

#[gpui::test]
fn app_menu_opening_selection_follows_pointer_vs_keyboard_rules(cx: &mut TestAppContext) {
    let hits: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let first_hits = hits.clone();
    let second_hits = hits.clone();
    let edit_hits = hits.clone();

    let mut harness = setup(cx, move |cx, _| {
        cx.on_action(move |_: &FirstAction, _| first_hits.borrow_mut().push("first"));
        cx.on_action(move |_: &SecondAction, _| second_hits.borrow_mut().push("second"));
        cx.on_action(move |_: &ThirdAction, _| edit_hits.borrow_mut().push("edit"));
        cx.on_action(|_: &BlockedAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![
                    gpui::MenuItem::action("&Locked", BlockedAction).disabled(true),
                    gpui::MenuItem::action("&First", FirstAction),
                    gpui::MenuItem::action("&Last", SecondAction),
                ]),
                gpui::Menu::new("&Edit").items(vec![gpui::MenuItem::action("&Other", ThirdAction)]),
            ],
        );
    });
    focus_other(&mut harness);

    let active_label = |visual: &mut VisualTestContext| -> Option<String> {
        let (_, root, rows) = menu_a11y(visual);
        let id = root.active_descendant()?;
        rows.iter()
            .find(|(row_id, _)| *row_id == id)
            .and_then(|(_, node)| node.label())
            .map(str::to_owned)
    };
    let click_selector = |visual: &mut VisualTestContext, selector: &'static str| {
        let at = bounds(visual, selector).center();
        visual.simulate_click(at, Modifiers::default());
        draw(visual);
    };

    // Pointer click on an application menu button opens with no selection.
    click_selector(&mut harness.visual, "app-menu-0");
    bounds(&mut harness.visual, "menu-surface");
    assert_eq!(
        active_label(&mut harness.visual),
        None,
        "pointer click on app-menu-0 must open with no active descendant"
    );

    // Enter and Space leave the menu open and run nothing when unselected.
    for key in ["enter", "space"] {
        press_key(&mut harness.visual, key);
        bounds(&mut harness.visual, "menu-surface");
        assert_eq!(active_label(&mut harness.visual), None);
        assert!(hits.borrow().is_empty(), "{key} must run nothing");
    }

    // Down selects the first selectable row (skipping the leading disabled row).
    press_key(&mut harness.visual, "down");
    assert_eq!(active_label(&mut harness.visual).as_deref(), Some("First"));

    // Close and reopen by pointer: Up selects the last selectable row.
    click_selector(&mut harness.visual, "app-menu-0");
    click_selector(&mut harness.visual, "app-menu-0");
    assert_eq!(active_label(&mut harness.visual), None);
    press_key(&mut harness.visual, "up");
    assert_eq!(active_label(&mut harness.visual).as_deref(), Some("Last"));

    // Close and reopen by pointer: Right still moves along the application menu bar.
    click_selector(&mut harness.visual, "app-menu-0");
    click_selector(&mut harness.visual, "app-menu-0");
    assert_eq!(active_label(&mut harness.visual), None);
    press_key(&mut harness.visual, "right");
    assert_eq!(
        bar_a11y(&mut harness.visual).2[1].1.is_expanded(),
        Some(true),
        "right from an unselected app menu must move along the menu bar to Edit"
    );
    assert_eq!(
        active_label(&mut harness.visual).as_deref(),
        Some("Other"),
        "switching along the menu bar with right selects the first selectable row"
    );
    press_key(&mut harness.visual, "escape");
    press_key(&mut harness.visual, "escape");

    // Keyboard openings select the first selectable row as before.
    for (name, open_seq) in [
        ("f10+down", vec!["f10", "down"]),
        ("f10+enter", vec!["f10", "enter"]),
        ("f10+space", vec!["f10", "space"]),
    ] {
        for key in open_seq {
            press_key(&mut harness.visual, key);
        }
        assert_eq!(
            active_label(&mut harness.visual).as_deref(),
            Some("First"),
            "{name} must select the first selectable row"
        );
        press_key(&mut harness.visual, "escape");
        press_key(&mut harness.visual, "escape");
    }

    press_alt_char(&mut harness.visual, "f", "f");
    assert_eq!(
        active_label(&mut harness.visual).as_deref(),
        Some("First"),
        "alt-f access key must select the first selectable row"
    );
    press_key(&mut harness.visual, "escape");
    press_key(&mut harness.visual, "escape");
}

struct CountingBody {
    renders: Rc<Cell<usize>>,
    focus: FocusHandle,
}

impl Render for CountingBody {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.renders.set(self.renders.get() + 1);
        div()
            .id("counting-body")
            .track_focus(&self.focus)
            .size_full()
    }
}

fn draw_if_refreshed(visual: &mut VisualTestContext) {
    visual.run_until_parked();
}

#[gpui::test]
fn only_alt_access_key_changes_refresh_the_window_for_modifiers(cx: &mut TestAppContext) {
    let renders = Rc::new(Cell::new(0usize));
    let capture = renders.clone();
    let focus_slot: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
    let capture_focus = focus_slot.clone();
    let mut harness = setup(cx, move |cx, ext| {
        cx.on_action(|_: &FirstAction, _| {});
        cx.on_action(|_: &SecondAction, _| {});
        ext.register(
            cx,
            "menu_bar_keyboard_tests.counter",
            &[],
            move |_, _, _, cx| {
                let focus = cx.focus_handle().tab_stop(true);
                *capture_focus.borrow_mut() = Some(focus.clone());
                cx.new(|_| CountingBody {
                    renders: capture.clone(),
                    focus,
                })
                .into()
            },
        );
        ext.place(
            cx,
            "menu-bar-counter",
            "menu_bar_keyboard_tests.counter",
            "menu-bar-root",
            "children",
        );
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("&New", FirstAction)]),
                gpui::Menu::new("&Edit").items(vec![gpui::MenuItem::action("&Undo", SecondAction)]),
            ],
        );
    });
    let focus = focus_slot.borrow().clone().unwrap();
    harness.visual.update(|window, cx| focus.focus(window, cx));
    draw(&mut harness.visual);
    let text_color = harness.visual.read(|cx| TextColor::Default.hsla(cx));

    // GPUI itself redraws once when the input changes from the mouse to the keyboard.
    harness.visual.simulate_modifiers_change(Modifiers::shift());
    harness
        .visual
        .simulate_modifiers_change(Modifiers::default());
    draw_if_refreshed(&mut harness.visual);

    let baseline = renders.get();
    for modifiers in [
        Modifiers::shift(),
        Modifiers::default(),
        Modifiers::control(),
        Modifiers::default(),
    ] {
        harness.visual.simulate_modifiers_change(modifiers);
        draw_if_refreshed(&mut harness.visual);
        assert_eq!(
            renders.get(),
            baseline,
            "modifier {modifiers:?} must not refresh the window"
        );
    }

    // Pressing Alt shows access-key underlines and refreshes once.
    harness.visual.simulate_modifiers_change(Modifiers::alt());
    draw_if_refreshed(&mut harness.visual);
    let after_alt_press = renders.get();
    assert!(
        after_alt_press > baseline,
        "pressing Alt must refresh the window to show access-key underlines"
    );
    assert_single_letter_underline_in(&mut harness.visual, "app-menu-0", text_color, "alt pressed");

    // Click inside the body while Alt is held so releasing Alt hides underlines again.
    let point_in_body = bounds(&mut harness.visual, "non-text-control").center();
    harness
        .visual
        .simulate_click(point_in_body, Modifiers::alt());
    draw_if_refreshed(&mut harness.visual);
    let before_alt_release = renders.get();

    harness
        .visual
        .simulate_modifiers_change(Modifiers::default());
    draw_if_refreshed(&mut harness.visual);
    assert!(
        renders.get() > before_alt_release,
        "releasing Alt must refresh the window to hide access-key underlines"
    );
    assert_no_bar_underlines(&mut harness.visual, "after alt released");
}

#[gpui::test]
fn left_on_collapsed_submenu_row_stays_in_current_menu(cx: &mut TestAppContext) {
    let mut harness = setup(cx, |cx, _| {
        cx.on_action(|_: &FirstAction, _| {});
        cx.on_action(|_: &SecondAction, _| {});
        cx.on_action(|_: &ThirdAction, _| {});
        cx.on_action(|_: &FourthAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![
                    gpui::MenuItem::action("&New", FirstAction),
                    gpui::MenuItem::submenu(
                        gpui::Menu::new("&Recent")
                            .items(vec![gpui::MenuItem::action("&Report", FourthAction)]),
                    ),
                ]),
                gpui::Menu::new("&Edit").items(vec![gpui::MenuItem::action("&Undo", SecondAction)]),
                gpui::Menu::new("&View").items(vec![gpui::MenuItem::action("&Zoom", ThirdAction)]),
            ],
        );
    });
    focus_other(&mut harness);

    let active_label = |visual: &mut VisualTestContext| -> Option<String> {
        let (_, root, rows) = menu_a11y(visual);
        let id = root.active_descendant()?;
        rows.iter()
            .find(|(row_id, _)| *row_id == id)
            .and_then(|(_, node)| node.label())
            .map(str::to_owned)
    };

    press_alt_char(&mut harness.visual, "f", "f");
    press_key(&mut harness.visual, "down");
    assert_eq!(active_label(&mut harness.visual).as_deref(), Some("Recent"));
    assert!(harness.visual.debug_bounds("menu-submenu").is_none());

    press_key(&mut harness.visual, "left");
    assert_eq!(
        bar_a11y(&mut harness.visual).2[0].1.is_expanded(),
        Some(true),
        "left on a collapsed submenu row must keep File open"
    );
    assert_eq!(
        active_label(&mut harness.visual).as_deref(),
        Some("Recent"),
        "left on a collapsed submenu row must keep Recent selected"
    );
    assert!(harness.visual.debug_bounds("menu-submenu").is_none());
}
