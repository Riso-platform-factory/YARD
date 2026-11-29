use gpui::{
    AppContext, FocusHandle, InteractiveElement, IntoElement, KeyUpEvent, Keystroke, ParentElement,
    SharedString, Styled, TestAppContext, VisualTestContext, px, size,
};
use std::{cell::RefCell, rc::Rc};
use yard_shell::{Extension, ItemTabs, Items};
use yard_ui::{Button, ButtonSize, h_flex, v_flex};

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

fn focused_handle(visual: &mut VisualTestContext) -> Option<FocusHandle> {
    visual.update(|window, cx| window.focused(cx))
}

struct RegionItems {
    names: Vec<SharedString>,
    activated: Rc<RefCell<Vec<&'static str>>>,
}

impl Items for RegionItems {
    fn items(&self) -> Vec<SharedString> {
        self.names.clone()
    }
}

impl ItemTabs for RegionItems {
    fn close_item(
        &mut self,
        key: &SharedString,
        _: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.names.retain(|name| name != key);
        cx.notify();
    }

    fn new_item(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) {
        self.activated.borrow_mut().push("tab-bar-new");
    }
}

struct TitleBarControls {
    activated: Rc<RefCell<Vec<&'static str>>>,
}

impl gpui::Render for TitleBarControls {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let plain = self.activated.clone();
        let group_1 = self.activated.clone();
        let group_2 = self.activated.clone();
        h_flex()
            .gap_1()
            .child(
                Button::new("tb-plain", "Title Plain")
                    .size(ButtonSize::Compact)
                    .on_click(move |_, _| plain.borrow_mut().push("tb-plain")),
            )
            .child(
                h_flex()
                    .id("tb-nested-group")
                    .tab_group()
                    .gap_1()
                    .child(
                        Button::new("tb-group-1", "Title Group 1")
                            .size(ButtonSize::Compact)
                            .on_click(move |_, _| group_1.borrow_mut().push("tb-group-1")),
                    )
                    .child(
                        Button::new("tb-group-2", "Title Group 2")
                            .size(ButtonSize::Compact)
                            .on_click(move |_, _| group_2.borrow_mut().push("tb-group-2")),
                    ),
            )
    }
}

struct BodyControls {
    activated: Rc<RefCell<Vec<&'static str>>>,
}

impl gpui::Render for BodyControls {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let plain = self.activated.clone();
        let group_1 = self.activated.clone();
        let group_2 = self.activated.clone();
        v_flex()
            .size_full()
            .gap_2()
            .p_2()
            .child(
                Button::new("body-plain", "Body Plain")
                    .on_click(move |_, _| plain.borrow_mut().push("body-plain")),
            )
            .child(
                h_flex()
                    .id("body-nested-group")
                    .tab_group()
                    .gap_2()
                    .child(
                        Button::new("body-group-1", "Body Group 1")
                            .on_click(move |_, _| group_1.borrow_mut().push("body-group-1")),
                    )
                    .child(
                        Button::new("body-group-2", "Body Group 2")
                            .on_click(move |_, _| group_2.borrow_mut().push("body-group-2")),
                    ),
            )
    }
}

struct StatusBarControls {
    activated: Rc<RefCell<Vec<&'static str>>>,
}

impl gpui::Render for StatusBarControls {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let status = self.activated.clone();
        h_flex().child(
            Button::new("status-btn", "Status")
                .size(ButtonSize::Compact)
                .on_click(move |_, _| status.borrow_mut().push("status-btn")),
        )
    }
}

#[gpui::test]
fn tab_and_shift_tab_visit_shell_regions_in_screen_order_with_nested_groups(
    cx: &mut TestAppContext,
) {
    let activated: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let activated_items = activated.clone();
    let activated_title = activated.clone();
    let activated_body = activated.clone();
    let activated_status = activated.clone();

    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        let ext = Extension::new(cx, "region_nav").unwrap();
        let model = cx.new(|_| RegionItems {
            names: vec!["one".into(), "two".into()],
            activated: activated_items,
        });
        ext.provide_window(cx, model);
        ext.register(cx, "region_nav.title", &[], move |_, _, _, cx| {
            let activated = activated_title.clone();
            cx.new(|_| TitleBarControls { activated }).into()
        });
        ext.register(cx, "region_nav.body", &[], move |_, _, _, cx| {
            let activated = activated_body.clone();
            cx.new(|_| BodyControls { activated }).into()
        });
        ext.register(cx, "region_nav.status", &[], move |_, _, _, cx| {
            let activated = activated_status.clone();
            cx.new(|_| StatusBarControls { activated }).into()
        });

        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "tabs", "yard.tabs", "root", "children");
        ext.item_tabs::<RegionItems>(cx, "tabs");
        ext.place(cx, "pane", "region_nav.body", "tabs", "children");
        ext.place(cx, "tb", "region_nav.title", "title_bar", "left");
        ext.place(cx, "sb", "region_nav.status", "status_bar", "left");
    });

    let window = cx.update(|cx| {
        cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell)
            .unwrap()
    });
    cx.simulate_window_resize(window.into(), size(px(900.), px(600.)));
    draw(window, cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    assert!(
        visual.debug_bounds("NEW-tabs").is_some(),
        "tab bar new-item button must be rendered"
    );

    // Expected screen order:
    // 1. Title bar (plain control, then nested group controls in their place)
    // 2. Tab bar (new-item button)
    // 3. Body (plain control, then nested group controls)
    // 4. Status bar
    let expected = [
        "tb-plain",
        "tb-group-1",
        "tb-group-2",
        "tab-bar-new",
        "body-plain",
        "body-group-1",
        "body-group-2",
        "status-btn",
    ];

    // Tab from the shell's initial focus visits every stop in screen order.
    let mut visited_handles = Vec::with_capacity(expected.len());
    for step in 0..expected.len() {
        visual.simulate_keystrokes("tab");
        draw(window, cx);
        let handle = focused_handle(&mut visual)
            .unwrap_or_else(|| panic!("expected focus at forward Tab step {step}"));
        visited_handles.push(handle);
        press_key(&mut visual, "space");
        draw(window, cx);
    }
    assert_eq!(
        *activated.borrow(),
        expected,
        "Tab must visit shell regions in screen order: title bar (with nested group), tab bar, body (plain and grouped), status bar"
    );
    for i in 0..visited_handles.len() {
        for j in (i + 1)..visited_handles.len() {
            assert_ne!(
                visited_handles[i], visited_handles[j],
                "every visited control must have a distinct FocusHandle"
            );
        }
    }

    // One more Tab wraps back to the first control in the title bar.
    activated.borrow_mut().clear();
    visual.simulate_keystrokes("tab");
    draw(window, cx);
    assert_eq!(
        focused_handle(&mut visual),
        Some(visited_handles[0].clone()),
        "Tab past the status bar must wrap back to the first title bar control"
    );
    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(*activated.borrow(), ["tb-plain"]);

    // Shift+Tab from the first control wraps to the status bar and walks in reverse screen order.
    activated.borrow_mut().clear();
    let expected_reverse: Vec<&'static str> = expected.iter().copied().rev().collect();
    for (step, expected_handle) in visited_handles.iter().rev().enumerate() {
        visual.simulate_keystrokes("shift-tab");
        draw(window, cx);
        assert_eq!(
            focused_handle(&mut visual),
            Some(expected_handle.clone()),
            "Shift+Tab step {step} must move in reverse screen order"
        );
        press_key(&mut visual, "space");
        draw(window, cx);
    }
    assert_eq!(
        *activated.borrow(),
        expected_reverse,
        "Shift+Tab must visit shell regions in reverse screen order"
    );
}
