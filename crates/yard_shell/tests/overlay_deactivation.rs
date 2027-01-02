use gpui::{
    App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, ParentElement, PlatformInput, Render, StatefulInteractiveElement, Styled,
    TestAppContext, VisualTestContext, Window,
    accesskit::{Node, NodeId},
    div, point, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};
use yard_shell::{Bar, Bars, Click, Extension, Item, Page, PageBars, Shell, Side};
use yard_ui::{Menu, TextInput};

gpui::actions!(
    shell_overlay_deactivation_tests,
    [BodyAction, FileNewAction, RecentReportAction]
);

struct Body {
    other: FocusHandle,
    body_hits: Rc<Cell<usize>>,
}

impl Render for Body {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let hits = self.body_hits.clone();
        div()
            .id("shell-body-host")
            .size_full()
            .p_4()
            .key_context("OverlayDeactBody")
            .on_action(move |_: &BodyAction, _, _| hits.set(hits.get() + 1))
            .child(
                div()
                    .id("body-focus-target")
                    .debug_selector(|| "body-focus-target".into())
                    .track_focus(&self.other)
                    .w(px(140.))
                    .h(px(28.))
                    .child("Target"),
            )
    }
}

struct InputPopup {
    focus: FocusHandle,
    input: Entity<TextInput>,
}

impl EventEmitter<DismissEvent> for InputPopup {}

impl Focusable for InputPopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for InputPopup {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("input-popup-surface")
            .debug_selector(|| "input-popup-surface".into())
            .track_focus(&self.focus)
            .p(px(8.))
            .w(px(220.))
            .child(self.input.clone())
    }
}

struct SimplePopup {
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for SimplePopup {}

impl Focusable for SimplePopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SimplePopup {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("simple-popup-surface")
            .debug_selector(|| "simple-popup-surface".into())
            .track_focus(&self.focus)
            .w(px(180.))
            .h(px(80.))
            .child("Popup")
    }
}

struct SimplePage {
    label: &'static str,
}

impl Render for SimplePage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.label)
    }
}

struct Harness {
    ext: Extension,
    window: gpui::WindowHandle<Shell>,
    visual: VisualTestContext,
    body: Entity<Body>,
}

fn next_frame(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
}

fn settle_frames(visual: &mut VisualTestContext, count: usize) {
    for _ in 0..count {
        next_frame(visual);
    }
}

fn draw_only(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn is_active(visual: &mut VisualTestContext) -> bool {
    visual.update(|window, _| window.is_window_active())
}

fn focused(visual: &mut VisualTestContext) -> Option<FocusHandle> {
    visual.update(|window, cx| window.focused(cx))
}

fn activate(visual: &mut VisualTestContext) {
    visual.update(|window, _| window.activate_window());
    next_frame(visual);
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} was not drawn"));
    visual.simulate_click(bounds.center(), Modifiers::default());
    settle_frames(visual, 2);
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    settle_frames(visual, 2);
}

fn bar_a11y(visual: &mut VisualTestContext) -> (NodeId, Node, Vec<(NodeId, Node)>) {
    visual.update(|window, cx| {
        yard_shell::menu_bar_a11y_nodes(window, cx).expect("drawn menu bar accessibility nodes")
    })
}

fn open_shell_window(cx: &mut TestAppContext) -> (gpui::WindowHandle<Shell>, VisualTestContext) {
    let window = {
        let open_task =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let slot = Rc::new(RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(open_task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        slot.borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(900.), px(600.)));
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    settle_frames(&mut visual, 2);
    (window, visual)
}

fn setup(cx: &mut TestAppContext, configure: impl FnOnce(&mut App, &Extension)) -> Harness {
    let body_slot: Rc<RefCell<Option<Entity<Body>>>> = Rc::default();
    let capture_body = body_slot.clone();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::bind_text_input_keys(cx);
        yard_shell::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::force_menu_bar(cx, true);
        yard_shell::configure_bars(cx, Bars::default());
        cx.bind_keys([gpui::KeyBinding::new(
            "f2",
            BodyAction,
            Some("OverlayDeactBody"),
        )]);
        let ext = Extension::new(cx, "shell-overlay-deactivation-test").unwrap();
        ext.register(
            cx,
            "shell-overlay-deactivation-test.body",
            &[],
            move |_, _, _, cx| {
                let entity = cx.new(|cx| Body {
                    other: cx.focus_handle().tab_stop(true),
                    body_hits: Rc::new(Cell::new(0)),
                });
                *capture_body.borrow_mut() = Some(entity.clone());
                entity.into()
            },
        );
        ext.place_root(cx, "deact-root", "yard.row");
        ext.place(
            cx,
            "deact-body",
            "shell-overlay-deactivation-test.body",
            "deact-root",
            "children",
        );
        configure(cx, &ext);
        ext
    });
    let (window, mut visual) = open_shell_window(cx);
    activate(&mut visual);
    cx.executor().advance_clock(Duration::from_millis(250));
    let body = body_slot
        .borrow()
        .clone()
        .expect("body view was mounted in shell");
    Harness {
        ext,
        window,
        visual,
        body,
    }
}

#[gpui::test]
fn inactive_window_closes_open_application_menu_leaves_bar_and_restores_focus(
    cx: &mut TestAppContext,
) {
    let menu_hits = Rc::new(Cell::new(0usize));
    let file_hits = menu_hits.clone();
    let report_hits = menu_hits.clone();
    let mut harness = setup(cx, move |cx, _| {
        cx.on_action(move |_: &FileNewAction, _| file_hits.set(file_hits.get() + 1));
        cx.on_action(move |_: &RecentReportAction, _| report_hits.set(report_hits.get() + 1));
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![
                    gpui::MenuItem::action("&New", FileNewAction),
                    gpui::MenuItem::submenu(
                        gpui::Menu::new("&Recent")
                            .items(vec![gpui::MenuItem::action("&Report", RecentReportAction)]),
                    ),
                ]),
                gpui::Menu::new("&Edit")
                    .items(vec![gpui::MenuItem::action("&Undo", FileNewAction)]),
            ],
        );
    });
    let (other, body_hits) = harness.body.read_with(&harness.visual, |body, _| {
        (body.other.clone(), body.body_hits.clone())
    });
    harness.visual.update(|window, cx| other.focus(window, cx));
    next_frame(&mut harness.visual);
    assert_eq!(focused(&mut harness.visual), Some(other.clone()));

    press_key(&mut harness.visual, "f10");
    press_key(&mut harness.visual, "down");
    press_key(&mut harness.visual, "down");
    press_key(&mut harness.visual, "right");
    harness
        .visual
        .debug_bounds("menu-surface")
        .expect("app menu open");
    harness
        .visual
        .debug_bounds("menu-submenu")
        .expect("app submenu open");
    let (_, root, _) = bar_a11y(&mut harness.visual);
    assert!(root.active_descendant().is_some(), "bar should be entered");

    harness.visual.deactivate_window();
    next_frame(&mut harness.visual);

    assert!(
        !is_active(&mut harness.visual),
        "closing the application menu must not activate the window"
    );
    assert!(
        harness.visual.debug_bounds("menu-surface").is_none(),
        "application menu must close when window becomes inactive"
    );
    assert!(
        harness.visual.debug_bounds("menu-submenu").is_none(),
        "application submenu must close when window becomes inactive"
    );
    let (_, root, _) = bar_a11y(&mut harness.visual);
    assert_eq!(
        root.active_descendant(),
        None,
        "menu bar must be left when window becomes inactive"
    );
    assert_eq!(menu_hits.get(), 0, "no menu action may run on deactivation");
    assert_eq!(
        focused(&mut harness.visual),
        Some(other),
        "focus must return to where it was before the menu bar was entered"
    );

    activate(&mut harness.visual);
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    let (_, root, _) = bar_a11y(&mut harness.visual);
    assert_eq!(root.active_descendant(), None);
    press_key(&mut harness.visual, "f2");
    assert_eq!(
        body_hits.get(),
        1,
        "key after reactivation must reach the restored body control"
    );
}

#[gpui::test]
fn inactive_window_leaves_second_shell_window_menu_untouched(cx: &mut TestAppContext) {
    let mut harness = setup(cx, |cx, _| {
        cx.on_action(|_: &FileNewAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("&New", FileNewAction)]),
            ],
        );
    });
    let (_, mut second) = open_shell_window(cx);
    // Keep the first window active and open a menu in the second (inactive) window.
    activate(&mut harness.visual);
    assert!(is_active(&mut harness.visual));
    assert!(!is_active(&mut second));

    let ext = harness.ext.clone();
    second.update(|window, cx| {
        ext.show_context_menu(
            window,
            cx,
            point(px(200.), px(200.)),
            Menu::new("second-shell-menu").entry("Keep open", |_, _| {}),
        );
    });
    next_frame(&mut second);
    second
        .debug_bounds("menu-surface")
        .expect("second shell window menu open");

    click(&mut harness.visual, "app-menu-0");
    harness
        .visual
        .debug_bounds("menu-surface")
        .expect("first shell window app menu open");

    harness.visual.deactivate_window();
    next_frame(&mut harness.visual);
    next_frame(&mut second);

    assert!(
        harness.visual.debug_bounds("menu-surface").is_none(),
        "first window app menu must close on deactivation"
    );
    assert!(
        second.debug_bounds("menu-surface").is_some(),
        "second window menu must stay untouched"
    );
}

#[gpui::test]
fn inactive_window_keeps_bar_popup_with_typed_text_and_focus(cx: &mut TestAppContext) {
    let popup_slot: Rc<RefCell<Option<Entity<InputPopup>>>> = Rc::default();
    let captured = popup_slot.clone();
    let mut harness = setup(cx, move |cx, ext| {
        ext.register_item(
            cx,
            Item::new("note-popup")
                .at(Bar::Status(Side::Left))
                .text("Notes")
                .on_click(Click::popup(move |window, cx| {
                    let entity = cx.new(|cx| {
                        let input = cx.new(|cx| TextInput::new(window, cx));
                        let focus = input.focus_handle(cx);
                        focus.focus(window, cx);
                        InputPopup {
                            focus: cx.focus_handle(),
                            input,
                        }
                    });
                    *captured.borrow_mut() = Some(entity.clone());
                    entity.into()
                })),
        );
    });

    click(&mut harness.visual, "yard-item-note-popup");
    press_key(&mut harness.visual, "escape");
    let item_focus = focused(&mut harness.visual).expect("bar item focused after escape");

    click(&mut harness.visual, "yard-item-note-popup");
    harness
        .visual
        .debug_bounds("input-popup-surface")
        .expect("bar popup drawn");
    let popup = popup_slot.borrow().clone().expect("popup entity built");
    let input = popup.read_with(&harness.visual, |popup, _| popup.input.clone());
    let input_focus = input.read_with(&harness.visual, |input, cx| input.focus_handle(cx));
    assert_eq!(focused(&mut harness.visual), Some(input_focus.clone()));

    harness.visual.simulate_input("draft");
    next_frame(&mut harness.visual);
    assert_eq!(
        input.read_with(&harness.visual, |input, _| input.text().to_owned()),
        "draft"
    );

    harness.visual.deactivate_window();
    next_frame(&mut harness.visual);

    assert!(!is_active(&mut harness.visual));
    assert!(
        harness.visual.debug_bounds("input-popup-surface").is_some(),
        "bar popup must stay open and drawn when window becomes inactive"
    );
    assert_eq!(
        input.read_with(&harness.visual, |input, _| input.text().to_owned()),
        "draft",
        "bar popup text field must keep its typed text while inactive"
    );
    assert_eq!(
        focused(&mut harness.visual),
        Some(input_focus),
        "bar popup text field must keep its focus while inactive"
    );

    activate(&mut harness.visual);
    harness.visual.simulate_input(" saved");
    next_frame(&mut harness.visual);
    assert_eq!(
        input.read_with(&harness.visual, |input, _| input.text().to_owned()),
        "draft saved",
        "typing after reactivation must continue in the same bar popup field"
    );

    press_key(&mut harness.visual, "escape");
    assert!(
        harness.visual.debug_bounds("input-popup-surface").is_none(),
        "escape must close the bar popup"
    );
    assert_eq!(
        focused(&mut harness.visual),
        Some(item_focus),
        "escape must return focus to the bar item"
    );
}

#[gpui::test]
fn focus_moving_elsewhere_closes_bar_popup_and_app_menu_and_keeps_new_focus(
    cx: &mut TestAppContext,
) {
    let mut harness = setup(cx, |cx, ext| {
        cx.on_action(|_: &FileNewAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("&New", FileNewAction)]),
            ],
        );
        ext.register_item(
            cx,
            Item::new("focus-popup")
                .at(Bar::Status(Side::Left))
                .text("Popup")
                .on_click(Click::popup(|_, cx| {
                    cx.new(|cx| SimplePopup {
                        focus: cx.focus_handle(),
                    })
                    .into()
                })),
        );
    });
    let other = harness
        .body
        .read_with(&harness.visual, |body, _| body.other.clone());

    // Bar popup
    click(&mut harness.visual, "yard-item-focus-popup");
    harness
        .visual
        .debug_bounds("simple-popup-surface")
        .expect("bar popup open");
    harness.visual.update(|window, cx| other.focus(window, cx));
    next_frame(&mut harness.visual);
    assert!(
        harness
            .visual
            .debug_bounds("simple-popup-surface")
            .is_none(),
        "bar popup must close when focus moves elsewhere"
    );
    assert_eq!(focused(&mut harness.visual), Some(other.clone()));

    // Application menu
    click(&mut harness.visual, "app-menu-0");
    harness
        .visual
        .debug_bounds("menu-surface")
        .expect("app menu open");
    harness.visual.update(|window, cx| other.focus(window, cx));
    next_frame(&mut harness.visual);
    assert!(
        harness.visual.debug_bounds("menu-surface").is_none(),
        "app menu must close when focus moves elsewhere"
    );
    let (_, root, _) = bar_a11y(&mut harness.visual);
    assert_eq!(root.active_descendant(), None);
    assert_eq!(focused(&mut harness.visual), Some(other));
}

#[gpui::test]
fn bar_popup_stays_while_its_item_has_focus(cx: &mut TestAppContext) {
    let item_focus_slot: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
    let captured = item_focus_slot.clone();
    let mut harness = setup(cx, move |cx, ext| {
        ext.register_item(
            cx,
            Item::new("item-focus-popup")
                .at(Bar::Status(Side::Left))
                .text("Popup")
                .on_click(Click::popup(move |window, cx| {
                    *captured.borrow_mut() = window.focused(cx);
                    cx.new(|cx| SimplePopup {
                        focus: cx.focus_handle(),
                    })
                    .into()
                })),
        );
    });

    click(&mut harness.visual, "yard-item-item-focus-popup");
    harness
        .visual
        .debug_bounds("simple-popup-surface")
        .expect("bar popup open");
    let item_focus = item_focus_slot
        .borrow()
        .clone()
        .expect("bar item focus captured");
    harness
        .visual
        .update(|window, cx| item_focus.focus(window, cx));
    settle_frames(&mut harness.visual, 3);
    assert_eq!(focused(&mut harness.visual), Some(item_focus));
    assert!(
        harness
            .visual
            .debug_bounds("simple-popup-surface")
            .is_some(),
        "bar popup must stay open while its item has focus"
    );
}

#[gpui::test]
fn bar_popup_stays_on_non_moving_key_while_item_has_focus_and_closes_on_tab(
    cx: &mut TestAppContext,
) {
    let item_focus_slot: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
    let captured = item_focus_slot.clone();
    let mut harness = setup(cx, move |cx, ext| {
        ext.register_item(
            cx,
            Item::new("item-key-popup")
                .at(Bar::Status(Side::Left))
                .text("Popup")
                .on_click(Click::popup(move |window, cx| {
                    *captured.borrow_mut() = window.focused(cx);
                    cx.new(|cx| SimplePopup {
                        focus: cx.focus_handle(),
                    })
                    .into()
                })),
        );
    });
    click(&mut harness.visual, "yard-item-item-key-popup");
    harness
        .visual
        .debug_bounds("simple-popup-surface")
        .expect("bar popup open");
    let item_focus = item_focus_slot
        .borrow()
        .clone()
        .expect("bar item focus captured");
    harness
        .visual
        .update(|window, cx| item_focus.focus(window, cx));
    settle_frames(&mut harness.visual, 2);
    assert_eq!(focused(&mut harness.visual), Some(item_focus.clone()));

    press_key(&mut harness.visual, "a");
    assert_eq!(focused(&mut harness.visual), Some(item_focus.clone()));
    assert!(
        harness
            .visual
            .debug_bounds("simple-popup-surface")
            .is_some(),
        "bar popup must stay open after a key that does not move focus off its item"
    );

    press_key(&mut harness.visual, "tab");
    assert_ne!(
        focused(&mut harness.visual),
        Some(item_focus),
        "Tab must move focus off the bar item"
    );
    assert!(
        harness
            .visual
            .debug_bounds("simple-popup-surface")
            .is_none(),
        "bar popup must close when Tab moves focus to another control"
    );
}

#[gpui::test]
fn keyboard_opened_bar_popup_keeping_item_focus_stays_on_non_moving_key_and_closes_on_tab(
    cx: &mut TestAppContext,
) {
    struct ItemFocusPopup {
        item_focus: FocusHandle,
    }
    impl EventEmitter<DismissEvent> for ItemFocusPopup {}
    impl Focusable for ItemFocusPopup {
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.item_focus.clone()
        }
    }
    impl Render for ItemFocusPopup {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("item-focus-kept-popup")
                .debug_selector(|| "item-focus-kept-popup".into())
                .w(px(180.))
                .h(px(80.))
                .child("Popup")
        }
    }

    let kb_item_focus: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
    let kb_captured = kb_item_focus.clone();
    let mut kb = setup(cx, move |cx, ext| {
        ext.register_item(
            cx,
            Item::new("kb-item-popup")
                .at(Bar::Status(Side::Left))
                .text("KbPopup")
                .on_click(Click::popup(move |window, cx| {
                    let item = window.focused(cx).expect("bar item focused on open");
                    *kb_captured.borrow_mut() = Some(item.clone());
                    cx.new(|_| ItemFocusPopup { item_focus: item }).into()
                })),
        );
    });
    let kb_other = kb.body.read_with(&kb.visual, |body, _| body.other.clone());
    kb.visual.update(|window, cx| kb_other.focus(window, cx));
    next_frame(&mut kb.visual);
    for _ in 0..8 {
        press_key(&mut kb.visual, "tab");
        if kb_item_focus.borrow().is_some() {
            break;
        }
        press_key(&mut kb.visual, "enter");
        if kb_item_focus.borrow().is_some() {
            break;
        }
    }
    let kb_focus = kb_item_focus
        .borrow()
        .clone()
        .expect("keyboard activation opened the bar popup");
    assert_eq!(focused(&mut kb.visual), Some(kb_focus.clone()));
    assert!(
        kb.visual.debug_bounds("item-focus-kept-popup").is_some(),
        "keyboard-opened bar popup must stay open while its factory left focus on the item"
    );

    press_key(&mut kb.visual, "a");
    assert_eq!(focused(&mut kb.visual), Some(kb_focus.clone()));
    assert!(
        kb.visual.debug_bounds("item-focus-kept-popup").is_some(),
        "keyboard-opened bar popup must stay open after a key that moves nothing"
    );

    press_key(&mut kb.visual, "tab");
    assert_ne!(
        focused(&mut kb.visual),
        Some(kb_focus),
        "Tab must move focus off the keyboard-opened popup item"
    );
    assert!(
        kb.visual.debug_bounds("item-focus-kept-popup").is_none(),
        "keyboard-opened bar popup must close when Tab moves focus to another control"
    );
}

#[gpui::test]
fn bar_popup_same_update_focus_move_closes_after_first_frames(cx: &mut TestAppContext) {
    let mut harness = setup(cx, |cx, ext| {
        ext.register_item(
            cx,
            Item::new("steal-bar-popup")
                .at(Bar::Status(Side::Left))
                .text("Popup")
                .on_click(Click::popup(|_, cx| {
                    cx.new(|cx| SimplePopup {
                        focus: cx.focus_handle(),
                    })
                    .into()
                })),
        );
    });
    let other = harness
        .body
        .read_with(&harness.visual, |body, _| body.other.clone());
    let item_bounds = harness
        .visual
        .debug_bounds("yard-item-steal-bar-popup")
        .expect("bar item drawn");
    let steal = other.clone();
    harness.visual.update(|window, cx| {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: item_bounds.center(),
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: item_bounds.center(),
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
            cx,
        );
        steal.focus(window, cx);
    });
    settle_frames(&mut harness.visual, 2);
    assert!(
        harness
            .visual
            .debug_bounds("simple-popup-surface")
            .is_none(),
        "bar popup must close after its first frames when focus was taken in the same update"
    );
    assert_eq!(
        focused(&mut harness.visual),
        Some(other),
        "focus must stay with the element that took it"
    );
}

#[gpui::test]
fn bar_popup_stays_on_item_update_and_closes_when_hidden_removed_or_page_left_while_inactive(
    cx: &mut TestAppContext,
) {
    let mut harness = setup(cx, |cx, ext| {
        ext.register_item(
            cx,
            Item::new("mutable-popup")
                .at(Bar::Status(Side::Left))
                .text("Initial")
                .on_click(Click::popup(|_, cx| {
                    cx.new(|cx| SimplePopup {
                        focus: cx.focus_handle(),
                    })
                    .into()
                })),
        );
        ext.register_item(
            cx,
            Item::new("hideable-popup")
                .at(Bar::Status(Side::Left))
                .text("Hideable")
                .on_click(Click::popup(|_, cx| {
                    cx.new(|cx| SimplePopup {
                        focus: cx.focus_handle(),
                    })
                    .into()
                })),
        );
        ext.register_page(cx, Page::new("p1").title("Page 1"), |_, cx| {
            cx.new(|_| SimplePage { label: "One" }).into()
        });
        ext.register_page(cx, Page::new("p2").title("Page 2"), |_, cx| {
            cx.new(|_| SimplePage { label: "Two" }).into()
        });
    });

    // 1. Item updated while window is inactive.
    click(&mut harness.visual, "yard-item-mutable-popup");
    harness
        .visual
        .debug_bounds("simple-popup-surface")
        .expect("mutable popup open");
    harness.visual.deactivate_window();
    next_frame(&mut harness.visual);
    assert!(!is_active(&mut harness.visual));
    assert!(
        harness
            .visual
            .debug_bounds("simple-popup-surface")
            .is_some()
    );
    cx.update(|cx| {
        harness
            .ext
            .update_item(cx, "mutable-popup", |item| item.text("Updated"));
    });
    settle_frames(&mut harness.visual, 2);
    assert!(
        harness
            .visual
            .debug_bounds("simple-popup-surface")
            .is_some(),
        "bar popup must stay open when its item text is updated while inactive"
    );
    activate(&mut harness.visual);
    click(&mut harness.visual, "yard-item-mutable-popup");
    settle_frames(&mut harness.visual, 2);
    assert!(
        harness
            .visual
            .debug_bounds("simple-popup-surface")
            .is_none(),
        "clicking the trigger closes the popup before the next check"
    );

    // 2. Item hidden while window is inactive.
    activate(&mut harness.visual);
    click(&mut harness.visual, "yard-item-hideable-popup");
    harness
        .visual
        .debug_bounds("simple-popup-surface")
        .expect("hideable popup open");
    harness.visual.deactivate_window();
    next_frame(&mut harness.visual);
    assert!(!is_active(&mut harness.visual));
    assert!(
        harness
            .visual
            .debug_bounds("simple-popup-surface")
            .is_some()
    );
    cx.update(|cx| {
        harness.ext.set_item_hidden(cx, "hideable-popup", true);
    });
    settle_frames(&mut harness.visual, 2);
    assert!(
        harness
            .visual
            .debug_bounds("simple-popup-surface")
            .is_none(),
        "bar popup must close when its item is hidden while inactive"
    );

    // 3. Page item removed via PageBars::new() while window is inactive.
    activate(&mut harness.visual);
    let ext = harness.ext.clone();
    harness.visual.update(|window, cx| {
        ext.open_page(window, cx, "p1");
        ext.set_page_bars(
            window,
            cx,
            "p1",
            PageBars::new().status_bar([Item::new("page-popup").text("Page item").on_click(
                Click::popup(|_, cx| {
                    cx.new(|cx| SimplePopup {
                        focus: cx.focus_handle(),
                    })
                    .into()
                }),
            )]),
        );
    });
    settle_frames(&mut harness.visual, 2);
    click(&mut harness.visual, "yard-item-page-popup");
    harness
        .visual
        .debug_bounds("simple-popup-surface")
        .expect("page popup open");
    harness.visual.deactivate_window();
    next_frame(&mut harness.visual);
    assert!(!is_active(&mut harness.visual));
    harness.visual.update(|window, cx| {
        ext.set_page_bars(window, cx, "p1", PageBars::new());
    });
    settle_frames(&mut harness.visual, 2);
    assert!(
        harness
            .visual
            .debug_bounds("simple-popup-surface")
            .is_none(),
        "bar popup must close when its page item is removed while inactive"
    );

    // 4. Page showing the item is left while window is inactive.
    activate(&mut harness.visual);
    harness.visual.update(|window, cx| {
        ext.set_page_bars(
            window,
            cx,
            "p1",
            PageBars::new().status_bar([Item::new("page-leave-popup")
                .text("Leave page item")
                .on_click(Click::popup(|_, cx| {
                    cx.new(|cx| SimplePopup {
                        focus: cx.focus_handle(),
                    })
                    .into()
                }))]),
        );
    });
    settle_frames(&mut harness.visual, 2);
    click(&mut harness.visual, "yard-item-page-leave-popup");
    harness
        .visual
        .debug_bounds("simple-popup-surface")
        .expect("page-leave popup open");
    harness.visual.deactivate_window();
    next_frame(&mut harness.visual);
    assert!(!is_active(&mut harness.visual));
    harness.visual.update(|window, cx| {
        ext.open_page(window, cx, "p2");
    });
    settle_frames(&mut harness.visual, 2);
    assert!(
        harness
            .visual
            .debug_bounds("simple-popup-surface")
            .is_none(),
        "bar popup must close when the page showing its item is left while inactive"
    );
    let _ = harness.window;
}

#[gpui::test]
fn rendering_bar_popup_and_app_menu_repeatedly_keeps_them_open(cx: &mut TestAppContext) {
    let mut harness = setup(cx, |cx, ext| {
        cx.on_action(|_: &FileNewAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("&New", FileNewAction)]),
            ],
        );
        ext.register_item(
            cx,
            Item::new("redraw-popup")
                .at(Bar::Status(Side::Left))
                .text("Popup")
                .on_click(Click::popup(|_, cx| {
                    cx.new(|cx| SimplePopup {
                        focus: cx.focus_handle(),
                    })
                    .into()
                })),
        );
    });

    click(&mut harness.visual, "yard-item-redraw-popup");
    for _ in 0..5 {
        draw_only(&mut harness.visual);
    }
    harness
        .visual
        .debug_bounds("simple-popup-surface")
        .expect("bar popup stayed open across redraws");

    click(&mut harness.visual, "app-menu-0");
    for _ in 0..5 {
        draw_only(&mut harness.visual);
    }
    harness
        .visual
        .debug_bounds("menu-surface")
        .expect("app menu stayed open across redraws");
}

struct ActionPopup {
    focus: FocusHandle,
    button_focus: FocusHandle,
    outside: FocusHandle,
    ran: Rc<Cell<usize>>,
}

impl EventEmitter<DismissEvent> for ActionPopup {}

impl Focusable for ActionPopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ActionPopup {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let outside = self.outside.clone();
        let ran = self.ran.clone();
        div()
            .id("action-popup-surface")
            .debug_selector(|| "action-popup-surface".into())
            .track_focus(&self.focus)
            .w(px(200.))
            .h(px(80.))
            .p(px(8.))
            .child(
                div()
                    .id("popup-move-focus-btn")
                    .debug_selector(|| "popup-move-focus-btn".into())
                    .role(gpui::accesskit::Role::Button)
                    .track_focus(&self.button_focus)
                    .on_click(move |_, window, cx| {
                        ran.set(ran.get() + 1);
                        outside.focus(window, cx);
                    })
                    .on_action({
                        let outside = self.outside.clone();
                        let ran = self.ran.clone();
                        move |_: &BodyAction, window, cx| {
                            ran.set(ran.get() + 1);
                            outside.focus(window, cx);
                        }
                    })
                    .child("Move focus"),
            )
    }
}

struct FocusablePage {
    label: &'static str,
    focus: FocusHandle,
}

impl Render for FocusablePage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(self.label)
            .debug_selector({
                let label = self.label;
                move || format!("page-{label}")
            })
            .track_focus(&self.focus)
            .size_full()
            .child(self.label)
    }
}

#[gpui::test]
fn bar_popup_control_moving_focus_outside_closes_popup_and_keeps_focus(cx: &mut TestAppContext) {
    let ran = Rc::new(Cell::new(0));
    let ran_for_popup = ran.clone();
    let outside_slot: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
    let outside_for_popup = outside_slot.clone();
    let mut harness = setup(cx, move |cx, ext| {
        ext.register_item(
            cx,
            Item::new("action-popup")
                .at(Bar::Status(Side::Left))
                .text("ActionPopup")
                .on_click(Click::popup(move |window, cx| {
                    let outside = outside_for_popup
                        .borrow()
                        .clone()
                        .expect("outside focus captured");
                    let ran = ran_for_popup.clone();
                    cx.new(|cx| {
                        let button_focus = cx.focus_handle().tab_stop(true);
                        button_focus.focus(window, cx);
                        ActionPopup {
                            focus: cx.focus_handle(),
                            button_focus,
                            outside,
                            ran,
                        }
                    })
                    .into()
                })),
        );
    });
    let other = harness
        .body
        .read_with(&harness.visual, |body, _| body.other.clone());
    *outside_slot.borrow_mut() = Some(other.clone());

    click(&mut harness.visual, "yard-item-action-popup");
    harness
        .visual
        .debug_bounds("action-popup-surface")
        .expect("action popup open");

    click(&mut harness.visual, "popup-move-focus-btn");
    assert_eq!(ran.get(), 1, "popup control action should have run");
    assert!(
        harness
            .visual
            .debug_bounds("action-popup-surface")
            .is_none(),
        "bar popup must close when its control moves focus outside"
    );
    assert_eq!(
        focused(&mut harness.visual),
        Some(other),
        "focus must remain on the outside control"
    );
}

#[gpui::test]
fn bar_popup_page_change_removing_item_closes_popup_and_focuses_drawn_element(
    cx: &mut TestAppContext,
) {
    let p2_focus_slot: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
    let p2_slot = p2_focus_slot.clone();
    let mut harness = setup(cx, move |cx, ext| {
        ext.register_page(cx, Page::new("fp1").title("FocusPage1"), |_, cx| {
            cx.new(|cx| FocusablePage {
                label: "fp1",
                focus: cx.focus_handle().tab_stop(true),
            })
            .into()
        });
        ext.register_page(cx, Page::new("fp2").title("FocusPage2"), move |_, cx| {
            let slot = p2_slot.clone();
            cx.new(|cx| {
                let focus = cx.focus_handle().tab_stop(true);
                *slot.borrow_mut() = Some(focus.clone());
                FocusablePage {
                    label: "fp2",
                    focus,
                }
            })
            .into()
        });
    });

    let ext = harness.ext.clone();
    let popup_focus_slot: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
    let pf_slot = popup_focus_slot.clone();
    harness.visual.update(|window, cx| {
        ext.open_page(window, cx, "fp1");
        ext.set_page_bars(
            window,
            cx,
            "fp1",
            PageBars::new().status_bar([Item::new("fp1-popup").text("Page1Popup").on_click(
                Click::popup(move |_, cx| {
                    let slot = pf_slot.clone();
                    cx.new(|cx| {
                        let focus = cx.focus_handle();
                        *slot.borrow_mut() = Some(focus.clone());
                        SimplePopup { focus }
                    })
                    .into()
                }),
            )]),
        );
    });
    settle_frames(&mut harness.visual, 2);
    click(&mut harness.visual, "yard-item-fp1-popup");
    harness
        .visual
        .debug_bounds("simple-popup-surface")
        .expect("page popup open");
    let popup_focus = popup_focus_slot.borrow().clone().expect("popup focus");

    harness.visual.update(|window, cx| {
        ext.open_page(window, cx, "fp2");
    });
    settle_frames(&mut harness.visual, 3);
    assert!(
        harness
            .visual
            .debug_bounds("simple-popup-surface")
            .is_none(),
        "bar popup must close when a page change removes its item"
    );
    harness.visual.debug_bounds("page-fp2").expect("fp2 drawn");
    let after = focused(&mut harness.visual).expect("focus must land on a drawn element");
    assert_ne!(after, popup_focus, "focus must not stay on removed popup");
    let rendered = harness.visual.update(|window, _| after.is_rendered(window));
    assert!(
        rendered,
        "focused handle after page change removing popup item must be rendered (drawn)"
    );
    let _ = p2_focus_slot;
}

#[gpui::test]
fn bar_popup_page_change_to_unfocusable_page_drops_dead_focus_and_tab_reaches_control(
    cx: &mut TestAppContext,
) {
    let mut harness = setup(cx, |cx, ext| {
        ext.register_page(cx, Page::new("p1").title("Page1"), |_, cx| {
            cx.new(|cx| FocusablePage {
                label: "p1",
                focus: cx.focus_handle().tab_stop(true),
            })
            .into()
        });
        ext.register_page(cx, Page::new("p2").title("Page2"), |_, cx| {
            cx.new(|_| SimplePage { label: "p2" }).into()
        });
    });

    let ext = harness.ext.clone();
    let popup_focus_slot: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
    let pf_slot = popup_focus_slot.clone();
    harness.visual.update(|window, cx| {
        ext.open_page(window, cx, "p1");
        ext.set_page_bars(
            window,
            cx,
            "p1",
            PageBars::new().status_bar([Item::new("p1-popup").text("Page1Popup").on_click(
                Click::popup(move |_, cx| {
                    let slot = pf_slot.clone();
                    cx.new(|cx| {
                        let focus = cx.focus_handle();
                        *slot.borrow_mut() = Some(focus.clone());
                        SimplePopup { focus }
                    })
                    .into()
                }),
            )]),
        );
    });
    settle_frames(&mut harness.visual, 2);
    click(&mut harness.visual, "yard-item-p1-popup");
    harness
        .visual
        .debug_bounds("simple-popup-surface")
        .expect("page popup open");
    let popup_focus = popup_focus_slot.borrow().clone().expect("popup focus");

    harness.visual.update(|window, cx| {
        ext.open_page(window, cx, "p2");
    });
    settle_frames(&mut harness.visual, 3);
    assert!(
        harness
            .visual
            .debug_bounds("simple-popup-surface")
            .is_none(),
        "bar popup must close when changing to a page without its item"
    );
    if let Some(after) = focused(&mut harness.visual) {
        assert_ne!(
            after, popup_focus,
            "focus must not remain on the closed popup surface"
        );
        let rendered = harness.visual.update(|window, _| after.is_rendered(window));
        assert!(
            rendered,
            "focused handle after page change must be rendered, not unmounted"
        );
    }

    press_key(&mut harness.visual, "tab");
    let after_tab = focused(&mut harness.visual).expect("Tab must reach a control of the window");
    let rendered = harness
        .visual
        .update(|window, _| after_tab.is_rendered(window));
    assert!(
        rendered,
        "Tab after closing page popup must focus a rendered control"
    );
    assert_ne!(after_tab, popup_focus);
}

#[gpui::test]
fn menu_bar_escape_after_origin_removed_drops_dead_focus_and_tab_reaches_control(
    cx: &mut TestAppContext,
) {
    let origin_slot: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
    let capture_origin = origin_slot.clone();
    let mut harness = setup(cx, move |cx, ext| {
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("&New", FileNewAction)]),
            ],
        );
        ext.register_page(cx, Page::new("orig").title("OriginPage"), move |_, cx| {
            let capture = capture_origin.clone();
            cx.new(|cx| {
                let focus = cx.focus_handle().tab_stop(true);
                *capture.borrow_mut() = Some(focus.clone());
                FocusablePage {
                    label: "orig",
                    focus,
                }
            })
            .into()
        });
        ext.register_page(cx, Page::new("empty").title("EmptyPage"), |_, cx| {
            cx.new(|_| SimplePage { label: "empty" }).into()
        });
    });

    let ext = harness.ext.clone();
    harness.visual.update(|window, cx| {
        ext.open_page(window, cx, "orig");
    });
    settle_frames(&mut harness.visual, 2);
    let origin = origin_slot.borrow().clone().expect("origin control built");
    harness.visual.update(|window, cx| origin.focus(window, cx));
    next_frame(&mut harness.visual);
    assert_eq!(focused(&mut harness.visual), Some(origin.clone()));

    press_key(&mut harness.visual, "f10");
    let (_, root, _) = bar_a11y(&mut harness.visual);
    assert!(
        root.active_descendant().is_some(),
        "F10 must enter the menu bar"
    );

    harness.visual.update(|window, cx| {
        ext.open_page(window, cx, "empty");
    });
    settle_frames(&mut harness.visual, 2);
    assert!(
        !harness
            .visual
            .update(|window, _| origin.is_rendered(window)),
        "precondition: origin control is no longer rendered"
    );

    press_key(&mut harness.visual, "escape");
    let (_, root, _) = bar_a11y(&mut harness.visual);
    assert_eq!(root.active_descendant(), None, "Escape must leave menu bar");
    if let Some(after) = focused(&mut harness.visual) {
        assert_ne!(
            after, origin,
            "Escape from menu bar must not focus removed origin"
        );
        let rendered = harness.visual.update(|window, _| after.is_rendered(window));
        assert!(
            rendered,
            "focused handle after leaving menu bar must be rendered"
        );
    }

    press_key(&mut harness.visual, "tab");
    let after_tab = focused(&mut harness.visual).expect("Tab must reach a control of the window");
    let rendered = harness
        .visual
        .update(|window, _| after_tab.is_rendered(window));
    assert!(
        rendered,
        "Tab after leaving menu bar must focus a rendered control"
    );
    assert_ne!(after_tab, origin);
}

// Moving focus to another drawn control while shrinking the window below any
// room (or alongside an item update / hide in the same update) must keep focus on
// that control instead of stealing it back to the bar item.
#[gpui::test]
fn bar_popup_unrendered_close_does_not_steal_focus_from_outside_control(cx: &mut TestAppContext) {
    for mode in ["shrink", "update", "hide"] {
        let mut app = cx.new_app();
        let mut harness = setup(&mut app, move |cx, ext| {
            let id = format!("unrendered-popup-{mode}");
            ext.register_item(
                cx,
                Item::new(id)
                    .at(Bar::Status(Side::Left))
                    .text("Popup")
                    .on_click(Click::popup(|_, cx| {
                        cx.new(|cx| SimplePopup {
                            focus: cx.focus_handle(),
                        })
                        .into()
                    })),
            );
        });
        let other = harness
            .body
            .read_with(&harness.visual, |body, _| body.other.clone());
        let selector: &'static str = format!("yard-item-unrendered-popup-{mode}").leak();
        click(&mut harness.visual, selector);
        harness
            .visual
            .debug_bounds("simple-popup-surface")
            .expect("unrendered popup open");

        let ext = harness.ext.clone();
        let id = format!("unrendered-popup-{mode}");
        let target = other.clone();
        harness.visual.simulate_resize(size(px(16.), px(16.)));
        harness.visual.update(|window, cx| {
            target.focus(window, cx);
            match mode {
                "update" => ext.update_item(cx, &id, |item| item.text("Changed")),
                "hide" => ext.set_item_hidden(cx, &id, true),
                _ => {}
            }
        });
        settle_frames(&mut harness.visual, 3);
        assert!(
            harness
                .visual
                .debug_bounds("simple-popup-surface")
                .is_none(),
            "bar popup must be closed ({mode})"
        );
        assert_eq!(
            focused(&mut harness.visual),
            Some(other),
            "bar popup close must not steal focus back from outside control ({mode})"
        );
    }
}

fn check_ui_font_size_growth_closes_bar_popup(cx: &mut TestAppContext, inactive: bool) {
    let settings_file = tempfile::NamedTempFile::new().unwrap();
    let settings_path = settings_file.path().to_path_buf();
    std::fs::write(&settings_path, r#"{"theme":{"ui_font_size":16}}"#).unwrap();
    let mut app = cx.new_app();
    let init_path = settings_path.clone();
    let mut harness = setup(&mut app, move |cx, ext| {
        yard_settings::init(cx);
        yard_settings::load(cx, init_path);
        yard_settings::watch(cx);
        yard_ui::apply_theme_setting(cx);
        ext.register_item(
            cx,
            Item::new("font-size-bar-popup")
                .at(Bar::Status(Side::Left))
                .text("F")
                .on_click(Click::popup(|_, cx| {
                    cx.new(|cx| SimplePopup {
                        focus: cx.focus_handle(),
                    })
                    .into()
                })),
        );
    });
    app.simulate_window_resize(harness.window.into(), size(px(90.), px(90.)));
    settle_frames(&mut harness.visual, 2);

    let item_focus_slot: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
    let captured = item_focus_slot.clone();
    let ext = harness.ext.clone();
    app.update(|cx| {
        ext.update_item(cx, "font-size-bar-popup", move |item| {
            item.on_click(Click::popup(move |window, cx| {
                *captured.borrow_mut() = window.focused(cx);
                cx.new(|cx| SimplePopup {
                    focus: cx.focus_handle(),
                })
                .into()
            }))
        });
    });
    settle_frames(&mut harness.visual, 2);
    click(&mut harness.visual, "yard-item-font-size-bar-popup");
    harness
        .visual
        .debug_bounds("simple-popup-surface")
        .expect("bar popup open");
    if inactive {
        harness.visual.deactivate_window();
        next_frame(&mut harness.visual);
    } else {
        let item_focus = item_focus_slot
            .borrow()
            .clone()
            .expect("item focus captured");
        harness
            .visual
            .update(|window, cx| item_focus.focus(window, cx));
        next_frame(&mut harness.visual);
    }
    harness
        .visual
        .debug_bounds("simple-popup-surface")
        .expect("bar popup still open before font growth");

    std::fs::write(&settings_path, r#"{"theme":{"ui_font_size":100}}"#).unwrap();
    app.executor().advance_clock(Duration::from_secs(1));
    app.run_until_parked();
    assert_eq!(
        app.read(yard_ui::ui_font_size),
        px(100.),
        "precondition: UI font size updated to 100"
    );
    settle_frames(&mut harness.visual, 4);
    assert!(
        harness
            .visual
            .debug_bounds("simple-popup-surface")
            .is_none(),
        "bar popup must close when UI font size leaves no room (inactive={inactive})"
    );
    std::fs::write(&settings_path, r#"{"theme":{"ui_font_size":16}}"#).unwrap();
    app.executor().advance_clock(Duration::from_secs(1));
    app.run_until_parked();
    assert_eq!(
        app.read(yard_ui::ui_font_size),
        px(16.),
        "precondition: UI font size restored to 16"
    );
    settle_frames(&mut harness.visual, 3);
    assert!(
        harness
            .visual
            .debug_bounds("simple-popup-surface")
            .is_none(),
        "shrinking UI font size back must not reopen bar popup (inactive={inactive})"
    );
}

#[gpui::test]
fn ui_font_size_growth_closes_active_bar_popup_with_no_room(cx: &mut TestAppContext) {
    check_ui_font_size_growth_closes_bar_popup(cx, false);
}

#[gpui::test]
fn ui_font_size_growth_closes_inactive_bar_popup_with_no_room(cx: &mut TestAppContext) {
    check_ui_font_size_growth_closes_bar_popup(cx, true);
}

// Zooming another node while a Bar::tabs item's popup is open closes the popup
// in both active and inactive windows.
#[gpui::test]
fn zooming_other_node_closes_tabs_item_popup_active_and_inactive(cx: &mut TestAppContext) {
    struct Pane(String);
    impl Render for Pane {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    for inactive in [false, true] {
        let mut app = cx.new_app();
        let ext = app.update(|cx| {
            yard_ui::init(cx);
            yard_shell::init(cx);
            yard_shell::bind_default_keys(cx);
            yard_shell::configure_bars(cx, Bars::default());
            let ext = Extension::new(cx, "zoom-tabs-test").unwrap();
            ext.register(cx, "zoom-tabs-test.pane", &[], |node, _, _, cx| {
                let label = node.to_string();
                cx.new(|_| Pane(label)).into()
            });
            ext.place_root(cx, "zoom-root", "yard.row");
            ext.place(cx, "zoom-tabs", "yard.tabs", "zoom-root", "children");
            ext.place(
                cx,
                "zoom-tab-a",
                "zoom-tabs-test.pane",
                "zoom-tabs",
                "children",
            );
            ext.place(
                cx,
                "zoom-other",
                "zoom-tabs-test.pane",
                "zoom-root",
                "children",
            );
            ext.register_item(
                cx,
                Item::new("zoom-tabs-popup")
                    .at(Bar::tabs("zoom-tabs"))
                    .text("TabPopup")
                    .on_click(Click::popup(|_, cx| {
                        cx.new(|cx| SimplePopup {
                            focus: cx.focus_handle(),
                        })
                        .into()
                    })),
            );
            ext
        });
        let (_window, mut visual) = open_shell_window(&mut app);
        activate(&mut visual);
        click(&mut visual, "yard-item-zoom-tabs-popup");
        visual
            .debug_bounds("simple-popup-surface")
            .expect("tabs popup open");
        if inactive {
            visual.deactivate_window();
            next_frame(&mut visual);
            visual
                .debug_bounds("simple-popup-surface")
                .expect("tabs popup stays open on deactivation");
        }
        visual.update(|window, cx| ext.set_zoomed(window, cx, "zoom-other"));
        settle_frames(&mut visual, 3);
        assert!(
            visual.debug_bounds("simple-popup-surface").is_none(),
            "tabs item popup must close when another node is zoomed (inactive={inactive})"
        );
    }
}
