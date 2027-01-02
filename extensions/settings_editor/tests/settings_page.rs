#[path = "support/contracts.rs"]
mod support;
// Exercise the real palette without adding a crate dependency to settings_editor.
#[allow(dead_code)]
#[allow(
    clippy::module_inception,
    reason = "the included crate root declares its own palette module"
)]
#[path = "../../command_palette/src/command_palette.rs"]
mod palette;

use gpui::TestAppContext;
use support::Fixture;

#[gpui::test]
fn action_key_and_palette_reuse_one_page_and_restore_the_previous_focus(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{}", |cx| {
        let ext = yard_shell::Extension::new(cx, "command_palette").unwrap();
        palette::init(cx, &ext);
    });
    // A second window must remain on its previous page.
    let other = {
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
    f.visual.update(|window, cx| {
        window.activate_window();
        window.focus(&f.previous, cx);
    });
    f.open();
    let page = f
        .visual
        .update(|window, cx| yard_shell::open_pages(window, cx));
    assert_eq!(page.len(), 1);
    assert!(
        !f.visual
            .update(|window, cx| yard_shell::has_modal(window, cx))
    );
    let tree = f.tree();
    let search_id = support::control_id(&tree, "Search settings", gpui::Role::TextInput);
    assert_eq!(tree.focus, search_id);
    assert!(f.visual.update(|window, cx| {
        settings_editor::debug_control_focus(window, cx, "settings-search")
            .unwrap()
            .is_focused(window)
    }));
    let search = &tree
        .nodes
        .iter()
        .find(|(id, _)| *id == search_id)
        .unwrap()
        .1;
    assert_eq!(search.role(), gpui::Role::TextInput);
    assert_eq!(search.label(), Some("Search settings"));
    assert_eq!(search.value(), Some(""));
    assert!(search.text_selection().is_some());
    assert!(search.supports_action(gpui::accesskit::Action::ReplaceSelectedText));
    f.search("folders");
    f.open();
    assert_eq!(
        f.visual
            .update(|window, cx| yard_shell::open_pages(window, cx)),
        page
    );
    assert_eq!(
        support::control_id(&f.tree(), "Search settings", gpui::Role::TextInput),
        search_id,
        "reuse the search control"
    );
    support::assert_native_focus(&mut f, "settings-search");
    f.visual.simulate_keystrokes("escape");
    f.draw();
    assert_eq!(
        f.visual
            .update(|window, cx| yard_shell::open_pages(window, cx)),
        page,
        "Escape keeps Settings open"
    );
    f.visual.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-w"
    } else {
        "ctrl-w"
    });
    f.draw();
    assert!(
        f.visual
            .update(|window, cx| yard_shell::open_pages(window, cx))
            .is_empty()
    );
    assert!(f.visual.update(|window, _| f.previous.is_focused(window)));
    f.visual.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-,"
    } else {
        "ctrl-,"
    });
    f.draw();
    assert_eq!(
        f.visual
            .update(|window, cx| yard_shell::open_pages(window, cx)),
        page
    );
    assert_eq!(
        support::control_id(&f.tree(), "Search settings", gpui::Role::TextInput),
        search_id
    );
    support::assert_native_focus(&mut f, "settings-search");
    let at = f
        .visual
        .debug_bounds("page-tab:settings_editor.settings")
        .expect("Settings tab")
        .center();
    f.visual
        .simulate_mouse_down(at, gpui::MouseButton::Middle, Default::default());
    f.visual
        .simulate_mouse_up(at, gpui::MouseButton::Middle, Default::default());
    f.draw();
    assert!(
        f.visual
            .update(|window, cx| yard_shell::open_pages(window, cx))
            .is_empty()
    );
    f.visual.dispatch_action(palette::Toggle);
    f.draw();
    f.visual.simulate_input("Settings");
    f.draw();
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert_eq!(
        f.visual
            .update(|window, cx| yard_shell::open_pages(window, cx)),
        page
    );
    assert_eq!(
        support::control_id(&f.tree(), "Search settings", gpui::Role::TextInput),
        search_id
    );
    support::assert_native_focus(&mut f, "settings-search");
    f.click("page-tab-close:settings_editor.settings");
    assert!(
        f.visual
            .update(|window, cx| yard_shell::open_pages(window, cx))
            .is_empty()
    );
    assert!(f.visual.update(|window, _| f.previous.is_focused(window)));
    let mut other = gpui::VisualTestContext::from_window(other.into(), cx);
    other.update(|window, _| window.activate_window());
    assert!(
        other
            .update(|window, cx| yard_shell::open_pages(window, cx))
            .is_empty()
    );
    let other_tree = support::a11y::draw_tree(&mut other);
    assert!(
        other_tree.nodes.iter().all(|(_, node)| {
            !(node.role() == gpui::Role::TextInput && node.label() == Some("Search settings"))
                && !(node.role() == gpui::Role::ListBox
                    && node.label() == Some("Settings sections"))
        }),
        "second window must not show the Settings page"
    );
    assert_eq!(
        cx.windows().len(),
        2,
        "Settings uses the active existing window"
    );
}
