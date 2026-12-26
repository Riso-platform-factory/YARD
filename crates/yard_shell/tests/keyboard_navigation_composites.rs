use yard_shell::{Bar, Click, Item, Side};

gpui::actions!(shell_sb_nav, [FirstStatus, SecondStatus, ThirdStatus]);
use gpui::{
    AppContext, Bounds, Entity, FocusHandle, Focusable, Hsla, InteractiveElement, IntoElement,
    KeyUpEvent, Keystroke, Modifiers, ParentElement, Pixels, Quad, SharedString, Styled,
    TestAppContext, VisualTestContext, div, px, size,
};
use std::{cell::RefCell, rc::Rc};
use yard_shell::{Extension, Titled};
use yard_ui::{Button, ButtonSize, IconName, TextInput, h_flex, v_flex};

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .expect("valid keystroke")
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
}

fn draw(window: gpui::WindowHandle<yard_shell::Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    visual.simulate_click(bounds.center(), Modifiers::default());
}

fn focused_handle(visual: &mut VisualTestContext) -> Option<FocusHandle> {
    visual.update(|window, cx| window.focused(cx))
}

fn has_border(quad: &Quad) -> bool {
    quad.border_widths.top.as_f32() > 0.
        || quad.border_widths.right.as_f32() > 0.
        || quad.border_widths.bottom.as_f32() > 0.
        || quad.border_widths.left.as_f32() > 0.
}

fn has_focus_ring_in(
    quads: &[Quad],
    bounds: Bounds<Pixels>,
    scale_factor: f32,
    border_focused: Hsla,
) -> bool {
    const TOLERANCE: f32 = 4.0;
    quads.iter().any(|quad| {
        if quad.border_color != border_focused || !has_border(quad) {
            return false;
        }
        let in_pixels = quad.bounds.map(|edge| px(edge.as_f32() / scale_factor));
        f32::from(in_pixels.left()) >= f32::from(bounds.left()) - TOLERANCE
            && f32::from(in_pixels.top()) >= f32::from(bounds.top()) - TOLERANCE
            && f32::from(in_pixels.right()) <= f32::from(bounds.right()) + TOLERANCE
            && f32::from(in_pixels.bottom()) <= f32::from(bounds.bottom()) + TOLERANCE
    })
}

fn ring_visible_on(visual: &mut VisualTestContext, selector: &'static str) -> bool {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    let (quads, scale, border_focused) = visual.update(|window, cx| {
        (
            window.painted_quads(),
            window.scale_factor(),
            yard_ui::palette(cx).border_focused,
        )
    });
    has_focus_ring_in(&quads, bounds, scale, border_focused)
}

struct TabPane {
    node: String,
    activated: Rc<RefCell<Vec<String>>>,
}

impl Titled for TabPane {
    fn title(&self, _: &gpui::App) -> SharedString {
        SharedString::from(self.node.clone())
    }
}

impl gpui::Render for TabPane {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        let click_node = self.node.clone();
        let activated = self.activated.clone();
        v_flex()
            .debug_selector(move || format!("PANE-{node}"))
            .size_full()
            .p_4()
            .items_start()
            .child(
                Button::new(
                    format!("btn-{}", self.node),
                    format!("Action {}", self.node),
                )
                .on_click(move |_, _| {
                    activated.borrow_mut().push(format!("pane:{click_node}"));
                }),
            )
    }
}

struct SingleButton {
    id: &'static str,
    label: &'static str,
    selector: &'static str,
    activated: Rc<RefCell<Vec<String>>>,
}

impl gpui::Render for SingleButton {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let id = self.id;
        let selector = self.selector;
        let activated = self.activated.clone();
        h_flex().debug_selector(move || selector.into()).child(
            Button::new(id, self.label)
                .size(ButtonSize::Compact)
                .on_click(move |_, _| activated.borrow_mut().push(id.to_owned())),
        )
    }
}

#[gpui::test]
fn shell_tabs_enter_on_selected_arrows_select_home_end_and_tab_leaves(cx: &mut TestAppContext) {
    let activated: Rc<RefCell<Vec<String>>> = Rc::default();
    let act_pane = activated.clone();

    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        let ext = Extension::new(cx, "shell_tabs_nav").unwrap();
        ext.register(cx, "shell_tabs_nav.pane", &[], move |node, _, _, cx| {
            let activated = act_pane.clone();
            cx.new(|_| TabPane {
                node: node.to_string(),
                activated,
            })
            .into()
        });
        ext.register_title::<TabPane>(cx, "shell_tabs_nav.pane");

        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "tabs", "yard.tabs", "root", "children");
        ext.place(cx, "pane_a", "shell_tabs_nav.pane", "tabs", "children");
        ext.place(cx, "pane_b", "shell_tabs_nav.pane", "tabs", "children");
        ext.place(cx, "pane_c", "shell_tabs_nav.pane", "tabs", "children");
        ext.register_item(
            cx,
            Item::new("tb-btn").at(Bar::Title(Side::Left)).text("Title"),
        );
        ext.register_item(
            cx,
            Item::new("sb-btn")
                .at(Bar::Status(Side::Left))
                .text("Status"),
        );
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
    cx.simulate_window_resize(window.into(), size(px(900.), px(600.)));
    draw(window, cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    // Select the middle tab (`pane_b`) before entering the tab bar via Tab.
    click(&mut visual, "TAB-pane_b");
    draw(window, cx);
    assert!(
        visual.debug_bounds("PANE-pane_b").is_some(),
        "pane_b must be the selected tab before Tab entry"
    );

    // Tab around to the title bar button so the next Tab enters the shell's tab bar.
    let mut reached_title = false;
    for _ in 0..10 {
        visual.simulate_keystrokes("tab");
        draw(window, cx);
        if ring_visible_on(&mut visual, "yard-item-tb-btn") {
            reached_title = true;
            break;
        }
    }
    assert!(reached_title, "Tab reaches the title bar button (TB-BTN)");

    // Tab 2 -> enters the shell's tab bar on the selected tab (`pane_b`), as one stop.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    assert!(
        ring_visible_on(&mut visual, "TAB-pane_b"),
        "Tab must enter the shell's tab bar on the selected tab (pane_b)"
    );
    assert!(!ring_visible_on(&mut visual, "TAB-pane_a"));
    assert!(!ring_visible_on(&mut visual, "TAB-pane_c"));
    let tab_b_handle = focused_handle(&mut visual).expect("tab pane_b focused");

    // Tab 3 -> leaves the tab bar directly to the next region (pane_b's body button).
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(
        *activated.borrow(),
        vec!["pane:pane_b"],
        "Tab from the shell's tab bar must leave directly to the next region"
    );

    // Shift+Tab re-enters the tab bar on the selected tab (`pane_b`).
    visual.simulate_keystrokes("shift-tab");
    draw(window, cx);
    assert_eq!(focused_handle(&mut visual), Some(tab_b_handle));
    assert!(ring_visible_on(&mut visual, "TAB-pane_b"));

    // Left moves to `pane_a` and selects it.
    visual.simulate_keystrokes("left");
    draw(window, cx);
    assert!(ring_visible_on(&mut visual, "TAB-pane_a"));
    assert!(
        visual.debug_bounds("PANE-pane_a").is_some()
            && visual.debug_bounds("PANE-pane_b").is_none(),
        "Left in the shell's tab bar must select pane_a"
    );

    // Right moves to `pane_b`, then `pane_c`, selecting each as it moves.
    visual.simulate_keystrokes("right");
    draw(window, cx);
    assert!(ring_visible_on(&mut visual, "TAB-pane_b"));
    assert!(visual.debug_bounds("PANE-pane_b").is_some());

    visual.simulate_keystrokes("right");
    draw(window, cx);
    assert!(ring_visible_on(&mut visual, "TAB-pane_c"));
    assert!(
        visual.debug_bounds("PANE-pane_c").is_some()
            && visual.debug_bounds("PANE-pane_b").is_none(),
        "Right in the shell's tab bar must select pane_c"
    );

    // Home goes to the first tab (`pane_a`), End goes to the last (`pane_c`).
    visual.simulate_keystrokes("home");
    draw(window, cx);
    assert!(ring_visible_on(&mut visual, "TAB-pane_a"));
    assert!(
        visual.debug_bounds("PANE-pane_a").is_some(),
        "Home in the shell's tab bar must select the first tab"
    );

    visual.simulate_keystrokes("end");
    draw(window, cx);
    assert!(ring_visible_on(&mut visual, "TAB-pane_c"));
    assert!(
        visual.debug_bounds("PANE-pane_c").is_some(),
        "End in the shell's tab bar must select the last tab"
    );

    // Tab leaves the tab bar to pane_c's body button.
    activated.borrow_mut().clear();
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(
        *activated.borrow(),
        vec!["pane:pane_c"],
        "Tab must leave the shell's tab bar to the selected pane's content"
    );
}

#[gpui::test]
fn shell_status_bar_visits_each_control_with_tab_and_arrows_move_across_views(
    cx: &mut TestAppContext,
) {
    let activated: Rc<RefCell<Vec<String>>> = Rc::default();
    let act_body = activated.clone();
    let act_sb1 = activated.clone();
    let act_sb2 = activated.clone();
    let act_sb3 = activated.clone();

    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        let ext = Extension::new(cx, "shell_sb_nav").unwrap();
        ext.register(cx, "shell_sb_nav.body", &[], move |_, _, _, cx| {
            let activated = act_body.clone();
            cx.new(|_| SingleButton {
                id: "body-btn",
                label: "Body",
                selector: "BODY-BTN",
                activated,
            })
            .into()
        });

        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "body_pane", "shell_sb_nav.body", "root", "children");
        ext.on_action(cx, move |_: &FirstStatus, _, _| {
            act_sb1.borrow_mut().push("sb-1".into())
        });
        ext.on_action(cx, move |_: &SecondStatus, _, _| {
            act_sb2.borrow_mut().push("sb-2".into())
        });
        ext.on_action(cx, move |_: &ThirdStatus, _, _| {
            act_sb3.borrow_mut().push("sb-3".into())
        });
        ext.register_item(
            cx,
            Item::new("sb-1")
                .at(Bar::Status(Side::Left))
                .text("One")
                .on_click(Click::action(FirstStatus)),
        );
        ext.register_item(
            cx,
            Item::new("sb-2")
                .at(Bar::Status(Side::Left))
                .icon(IconName::Plus.into())
                .tooltip("Add")
                .on_click(Click::action(SecondStatus)),
        );
        ext.register_item(
            cx,
            Item::new("sb-3")
                .at(Bar::Status(Side::Right))
                .text("Three")
                .on_click(Click::action(ThirdStatus)),
        );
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
    cx.simulate_window_resize(window.into(), size(px(900.), px(600.)));
    draw(window, cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    // Tab walks BODY-BTN -> SB-1 -> SB-2 -> SB-3 -> wraps back to BODY-BTN.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    assert!(ring_visible_on(&mut visual, "BODY-BTN"));
    let body_handle = focused_handle(&mut visual).expect("body button focused");

    visual.simulate_keystrokes("tab");
    draw(window, cx);
    assert!(
        ring_visible_on(&mut visual, "yard-item-sb-1"),
        "Tab visits shell status bar's first control (SB-1)"
    );
    let sb1 = focused_handle(&mut visual).expect("sb-1 focused");

    visual.simulate_keystrokes("tab");
    draw(window, cx);
    assert!(
        ring_visible_on(&mut visual, "yard-item-sb-2"),
        "Tab visits shell status bar's second control (SB-2)"
    );
    let sb2 = focused_handle(&mut visual).expect("sb-2 focused");
    assert_ne!(sb2, sb1);

    visual.simulate_keystrokes("tab");
    draw(window, cx);
    assert!(
        ring_visible_on(&mut visual, "yard-item-sb-3"),
        "Tab visits shell status bar's right-side control (SB-3)"
    );
    let sb3 = focused_handle(&mut visual).expect("sb-3 focused");
    assert_ne!(sb3, sb2);
    assert_ne!(sb3, sb1);

    visual.simulate_keystrokes("tab");
    draw(window, cx);
    assert_eq!(
        focused_handle(&mut visual),
        Some(body_handle.clone()),
        "Tab past the last status bar control wraps back to BODY-BTN"
    );

    // Shift+Tab walks in reverse: BODY-BTN -> SB-3 -> SB-2 -> SB-1 -> BODY-BTN.
    for expected in [&sb3, &sb2, &sb1, &body_handle] {
        visual.simulate_keystrokes("shift-tab");
        draw(window, cx);
        assert_eq!(focused_handle(&mut visual), Some(expected.clone()));
    }

    // Enter status bar on SB-1 and test Left clamping and Right across left -> right views.
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    assert_eq!(focused_handle(&mut visual), Some(sb1.clone()));

    visual.simulate_keystrokes("left");
    draw(window, cx);
    assert_eq!(
        focused_handle(&mut visual),
        Some(sb1.clone()),
        "Left stops at the first status bar control"
    );

    visual.simulate_keystrokes("right");
    draw(window, cx);
    assert_eq!(focused_handle(&mut visual), Some(sb2.clone()));
    assert!(ring_visible_on(&mut visual, "yard-item-sb-2"));

    visual.simulate_keystrokes("right");
    draw(window, cx);
    assert_eq!(focused_handle(&mut visual), Some(sb3.clone()));
    assert!(ring_visible_on(&mut visual, "yard-item-sb-3"));

    visual.simulate_keystrokes("right");
    draw(window, cx);
    assert_eq!(
        focused_handle(&mut visual),
        Some(sb3.clone()),
        "Right stops at the last status bar control"
    );

    // Move back to SB-2 with Left, activate with Space, and verify Tab continues to SB-3.
    visual.simulate_keystrokes("left");
    draw(window, cx);
    assert_eq!(focused_handle(&mut visual), Some(sb2));
    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(*activated.borrow(), vec!["sb-2"]);

    visual.simulate_keystrokes("tab");
    draw(window, cx);
    assert_eq!(
        focused_handle(&mut visual),
        Some(sb3),
        "Tab from SB-2 moves to SB-3 in drawing order"
    );

    visual.simulate_keystrokes("tab");
    draw(window, cx);
    assert_eq!(focused_handle(&mut visual), Some(body_handle));
}

struct InputTabPane {
    node: String,
    input: Entity<TextInput>,
}

impl Titled for InputTabPane {
    fn title(&self, _: &gpui::App) -> SharedString {
        SharedString::from(self.node.clone())
    }
}

impl gpui::Render for InputTabPane {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        v_flex()
            .debug_selector(move || format!("PANE-{node}"))
            .size_full()
            .p_4()
            .child(div().w(px(220.)).child(self.input.clone()))
    }
}

#[gpui::test]
fn shell_text_input_inside_tab_pane_does_not_leak_arrows_to_tabs(cx: &mut TestAppContext) {
    let input_slot: Rc<RefCell<Option<Entity<TextInput>>>> = Rc::default();
    let input_for_reg = input_slot.clone();

    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);
        let ext = Extension::new(cx, "shell_no_leak").unwrap();
        ext.register(
            cx,
            "shell_no_leak.input",
            &[],
            move |node, _, window, cx| {
                let input_slot = input_for_reg.clone();
                cx.new(|cx| {
                    let input = cx.new(|cx| {
                        let mut input = TextInput::new(window, cx).label("Query");
                        input.set_text("abcd", cx);
                        input
                    });
                    if node.as_str() == "pane_a" {
                        *input_slot.borrow_mut() = Some(input.clone());
                    }
                    InputTabPane {
                        node: node.to_string(),
                        input,
                    }
                })
                .into()
            },
        );
        ext.register_title::<InputTabPane>(cx, "shell_no_leak.input");
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "tabs", "yard.tabs", "root", "children");
        ext.place(cx, "pane_a", "shell_no_leak.input", "tabs", "children");
        ext.place(cx, "pane_b", "shell_no_leak.input", "tabs", "children");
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
    cx.simulate_window_resize(window.into(), size(px(900.), px(600.)));
    draw(window, cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    let input = input_slot.borrow().clone().expect("pane_a input created");
    let input_focus = visual.read(|cx| input.focus_handle(cx));
    visual.update(|window, cx| window.focus(&input_focus, cx));
    draw(window, cx);

    visual.simulate_keystrokes("end");
    visual.simulate_keystrokes("left");
    visual.simulate_keystrokes("left");
    visual.simulate_input("X");
    visual.simulate_keystrokes("right");
    visual.simulate_input("Y");
    visual.simulate_keystrokes("home");
    visual.simulate_input("^");
    visual.simulate_keystrokes("end");
    visual.simulate_input("$");
    draw(window, cx);

    assert_eq!(
        input.read_with(&visual, |i, _| i.text().to_owned()),
        "^abXcYd$",
        "arrows and Home/End must edit the TextInput caret"
    );
    assert_eq!(
        focused_handle(&mut visual),
        Some(input_focus),
        "focus must remain in the TextInput"
    );
    assert!(
        visual.debug_bounds("PANE-pane_a").is_some()
            && visual.debug_bounds("PANE-pane_b").is_none(),
        "arrows in a tab pane's TextInput must never switch shell tabs"
    );
}
