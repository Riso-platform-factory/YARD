#![cfg(target_os = "macos")]

use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext};
use yard_shell::{
    DecreaseInterfaceSize, FocusDown, FocusLeft, FocusRight, FocusUp, Hide, IncreaseInterfaceSize,
    Redo, ResetInterfaceSize, SelectNextTab, SelectPreviousTab, ToggleThemeMode, ToggleZoom, Undo,
};

struct Card {
    node: String,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
    }
}

fn draw(window: gpui::WindowHandle<yard_shell::Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

/// Binds the default keys, then opens a window over the layout that `place` builds.
fn open_cards_app(
    cx: &mut TestAppContext,
    place: impl FnOnce(&mut gpui::App, &yard_shell::Extension),
) -> gpui::WindowHandle<yard_shell::Shell> {
    cx.update(|cx| {
        // The startup binds the default keys in `app-init`, before extensions run.
        yard_shell::bind_default_keys(cx);
        let ext = yard_shell::Extension::new(cx, "tour").unwrap();
        ext.register(cx, "tour.card", &[], |node, _, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
            })
            .into()
        });
        place(cx, &ext);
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
    cx.simulate_window_resize(window.into(), gpui::size(gpui::px(640.), gpui::px(480.)));
    draw(window, cx);
    window
}

fn row_of_three(cx: &mut gpui::App, ext: &yard_shell::Extension) {
    ext.place_root(cx, "root", "yard.row");
    for node in ["a", "b", "c"] {
        ext.place(cx, node, "tour.card", "root", "children");
    }
}

/// The node the dev shell says has the focus, if any.
fn focused(visual: &mut gpui::VisualTestContext) -> Option<String> {
    visual.update(|window, cx| yard_shell::focused_node(window, cx).map(|node| node.to_string()))
}

/// The node shown by the `tabs` container, if any.
fn selected(visual: &mut gpui::VisualTestContext, tabs: &str) -> Option<String> {
    visual.update(|window, cx| {
        yard_shell::selected_tab(window, cx, tabs).map(|node| node.to_string())
    })
}

/// Clicks the center of the element with `selector`.
fn click(visual: &mut gpui::VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
}

#[gpui::test]
fn shift_escape_zooms_the_focused_card_and_zooms_out(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let window = open_cards_app(cx, row_of_three);
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CARD-b");
    draw(window, cx);
    assert_eq!(focused(&mut visual).as_deref(), Some("b"));
    visual.simulate_keystrokes("shift-escape");
    draw(window, cx);
    assert_eq!(
        visual
            .update(|window, cx| yard_shell::zoomed(window, cx))
            .as_deref(),
        Some("b")
    );
    visual.simulate_keystrokes("shift-escape");
    draw(window, cx);
    assert_eq!(
        visual.update(|window, cx| yard_shell::zoomed(window, cx)),
        None
    );
}

#[gpui::test]
fn the_tab_keys_select_the_next_and_previous_tab(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let window = open_cards_app(cx, |cx, ext| {
        ext.place_root(cx, "tabs", "yard.tabs");
        for node in ["a", "b", "c"] {
            ext.place(cx, node, "tour.card", "tabs", "children");
        }
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CARD-a");
    draw(window, cx);
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
    for (keystrokes, expected) in [
        ("cmd-}", "b"),
        ("alt-cmd-right", "c"),
        ("cmd-{", "b"),
        ("alt-cmd-left", "a"),
    ] {
        visual.simulate_keystrokes(keystrokes);
        draw(window, cx);
        assert_eq!(selected(&mut visual, "tabs").as_deref(), Some(expected));
        assert_eq!(focused(&mut visual).as_deref(), Some("tabs"));
    }
}

#[gpui::test]
fn shift_escape_with_no_node_focused_changes_nothing(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let window = open_cards_app(cx, row_of_three);
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    assert_eq!(focused(&mut visual), None);
    visual.simulate_keystrokes("shift-escape");
    draw(window, cx);
    assert_eq!(
        visual.update(|window, cx| yard_shell::zoomed(window, cx)),
        None
    );
    assert_eq!(focused(&mut visual), None);
}

#[gpui::test]
fn bind_default_keys_binds_the_macos_keys_of_each_action_in_the_shell_context(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        yard_shell::bind_default_keys(cx);
        let os = cx.platform_info().os;
        let shell = gpui::KeyBindingContextPredicate::parse("Shell").unwrap();
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        let table: [(&dyn gpui::Action, &[&str]); 17] = [
            (&yard_shell::SelectNextPage, &["ctrl-tab"]),
            (&yard_shell::SelectPreviousPage, &["ctrl-shift-tab"]),
            (&yard_shell::ClosePage, &[]),
            (&ToggleZoom, &["shift-escape"]),
            (&SelectNextTab, &["cmd-}", "alt-cmd-right"]),
            (&SelectPreviousTab, &["cmd-{", "alt-cmd-left"]),
            (&Hide, &[]),
            (&FocusLeft, &["cmd-k cmd-left"]),
            (&FocusRight, &["cmd-k cmd-right"]),
            (&FocusUp, &["cmd-k cmd-up"]),
            (&FocusDown, &["cmd-k cmd-down"]),
            (&IncreaseInterfaceSize, &["cmd-=", "cmd-+"]),
            (&DecreaseInterfaceSize, &["cmd--"]),
            (&ResetInterfaceSize, &["cmd-0"]),
            (&ToggleThemeMode, &[]),
            (&Undo, &["cmd-z"]),
            (&Redo, &["cmd-shift-z"]),
        ];
        for (action, expected) in table {
            let bindings: Vec<_> = keymap.bindings_for_action(action).collect();
            let mut keys: Vec<String> = bindings
                .iter()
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
            let mut expected = expected.to_vec();
            expected.sort_unstable();
            assert_eq!(keys, expected, "keys bound for {}", action.name());
            for binding in &bindings {
                assert_eq!(
                    binding.predicate().as_deref(),
                    Some(&shell),
                    "context of a {} binding",
                    action.name()
                );
            }
        }
        for (name, expected) in [
            ("yard::CloseTab", &["cmd-w"][..]),
            ("yard::ReopenClosedTab", &["cmd-shift-t"][..]),
            ("yard::SplitLeft", &["cmd-k left"][..]),
            ("yard::SplitRight", &["cmd-k right"][..]),
            ("yard::SplitUp", &["cmd-k up"][..]),
            ("yard::SplitDown", &["cmd-k down"][..]),
            ("yard::MoveTabLeft", &["cmd-k shift-left"][..]),
            ("yard::MoveTabRight", &["cmd-k shift-right"][..]),
            ("yard::MoveTabUp", &["cmd-k shift-up"][..]),
            ("yard::MoveTabDown", &["cmd-k shift-down"][..]),
            ("yard::GrowPaneWidth", &["ctrl-alt-="][..]),
            ("yard::ShrinkPaneWidth", &["ctrl-alt--"][..]),
            ("yard::GrowPaneHeight", &["ctrl-alt-+"][..]),
            ("yard::ShrinkPaneHeight", &["ctrl-alt-_"][..]),
            ("yard::ResetPaneSizes", &["ctrl-alt-0"][..]),
        ] {
            let action = cx
                .build_action(name, None)
                .unwrap_or_else(|_| panic!("missing action {name}"));
            let bindings: Vec<_> = keymap.bindings_for_action(action.as_ref()).collect();
            let mut keys: Vec<String> = bindings
                .iter()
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
            assert_eq!(keys, expected, "keys bound for {name}");
            for binding in &bindings {
                assert_eq!(
                    binding.predicate().as_deref(),
                    Some(&shell),
                    "context of a {name} binding"
                );
            }
        }
        let modal_layer = gpui::KeyBindingContextPredicate::parse("ModalLayer").unwrap();
        let bindings: Vec<_> = keymap.bindings_for_action(&yard_shell::Dismiss).collect();
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].keystrokes()[0].unparse(os), "escape");
        assert_eq!(bindings[0].predicate().as_deref(), Some(&modal_layer));
        assert_eq!(keymap.bindings().len(), 42, "every bound key");
    });
}
