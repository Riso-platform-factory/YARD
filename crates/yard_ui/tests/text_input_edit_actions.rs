//! Acceptance tests for `app-lifecycle` (#30), part B:
//! public `yard_ui::text_input` edit actions (`Undo`, `Redo`, `Cut`, `Copy`,
//! `Paste`, `SelectAll`) keeping their `text_input::*` names and reaching a
//! focused `TextInput` through the test clipboard and undo history.

use gpui::{
    Action, AppContext, ClipboardItem, Entity, EntityInputHandler, FocusHandle, Focusable,
    InteractiveElement, ParentElement, Styled, TestAppContext, VisualTestContext, div, px, size,
};
use std::ops::Range;
use yard_ui::text_input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use yard_ui::{TextInput, bind_text_input_keys, v_flex};

// Exposing `yard_ui::text_input::Copy` must not shadow `std::marker::Copy` at
// the `yard_ui` crate root.
mod root_does_not_shadow_std_copy {
    #[allow(unused_imports)]
    use yard_ui::*;

    #[derive(Clone, Copy)]
    struct StillCopy(u8);

    pub fn check() -> u8 {
        let value = StillCopy(7);
        let copied = value;
        value.0 + copied.0
    }
}

struct Host {
    other: FocusHandle,
    input: Entity<TextInput>,
}

impl gpui::Render for Host {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        v_flex()
            .size_full()
            .child(div().id("other-focus").track_focus(&self.other).h(px(24.)))
            .child(div().w(px(240.)).child(self.input.clone()))
    }
}

fn open_host(cx: &mut TestAppContext) -> (Entity<TextInput>, FocusHandle, VisualTestContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_text_input_keys(cx);
    });
    let window = cx.open_window(size(px(400.), px(200.)), |window, cx| Host {
        other: cx.focus_handle(),
        input: cx.new(|cx| TextInput::new(window, cx)),
    });
    let (input, other) = window
        .root(cx)
        .expect("window has root view")
        .read_with(cx, |host, _| (host.input.clone(), host.other.clone()));
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.activate_window();
        window.focus(&other, cx);
        window.refresh();
        let _ = window.draw(cx);
    });
    visual.run_until_parked();
    (input, other, visual)
}

fn draw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        let _ = window.draw(cx);
    });
    visual.run_until_parked();
}

fn text_of(input: &Entity<TextInput>, visual: &mut VisualTestContext) -> String {
    input.read_with(visual, |input, _| input.text().to_owned())
}

fn selection_of(input: &Entity<TextInput>, visual: &mut VisualTestContext) -> Range<usize> {
    visual.update(|window, cx| {
        input.update(cx, |input, cx| {
            input
                .selected_text_range(false, window, cx)
                .expect("input reports selection")
                .range
        })
    })
}

#[test]
fn edit_actions_are_public_and_use_shared_history_action_names() {
    assert_eq!(Undo.name(), "yard::Undo");
    assert_eq!(Redo.name(), "yard::Redo");
    assert_eq!(Cut.name(), "text_input::Cut");
    assert_eq!(Copy.name(), "text_input::Copy");
    assert_eq!(Paste.name(), "text_input::Paste");
    assert_eq!(SelectAll.name(), "text_input::SelectAll");
    assert_eq!(root_does_not_shadow_std_copy::check(), 14);
}

#[gpui::test]
fn edit_actions_reach_focused_text_input_through_clipboard_and_undo_history(
    cx: &mut TestAppContext,
) {
    let (input, other, mut visual) = open_host(cx);

    // 1. When focus is outside TextInput, menu validation disables all edit actions.
    cx.update(|cx| {
        assert!(!cx.is_action_available(&Undo));
        assert!(!cx.is_action_available(&Redo));
        assert!(!cx.is_action_available(&Cut));
        assert!(!cx.is_action_available(&Copy));
        assert!(!cx.is_action_available(&Paste));
        assert!(!cx.is_action_available(&SelectAll));
    });

    // 2. Focusing an empty TextInput enables the clipboard and selection actions.
    visual.update(|window, cx| {
        let focus = input.focus_handle(cx);
        window.focus(&focus, cx);
    });
    draw(&mut visual);
    cx.update(|cx| {
        assert!(!cx.is_action_available(&Undo));
        assert!(!cx.is_action_available(&Redo));
        assert!(cx.is_action_available(&Cut));
        assert!(cx.is_action_available(&Copy));
        assert!(cx.is_action_available(&Paste));
        assert!(cx.is_action_available(&SelectAll));
    });

    // Type initial text so undo history records the edit.
    visual.simulate_input("hello world");
    draw(&mut visual);
    assert_eq!(text_of(&input, &mut visual), "hello world");

    // 3. SelectAll selects the entire text.
    cx.update(|cx| cx.dispatch_action(&SelectAll));
    draw(&mut visual);
    assert_eq!(selection_of(&input, &mut visual), 0.."hello world".len());

    // 4. Copy writes the selection to the test clipboard without altering the text.
    cx.update(|cx| cx.dispatch_action(&Copy));
    draw(&mut visual);
    assert_eq!(text_of(&input, &mut visual), "hello world");
    assert_eq!(
        visual.read(|cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("hello world".to_owned()),
        "Copy must write the selected text to the clipboard"
    );

    // 5. Cut copies to the test clipboard and deletes the selected text.
    cx.update(|cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("stale".into()));
        cx.dispatch_action(&Cut);
    });
    draw(&mut visual);
    assert_eq!(text_of(&input, &mut visual), "");
    assert_eq!(
        visual.read(|cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("hello world".to_owned()),
        "Cut must write the removed selection to the clipboard"
    );

    // 6. Undo restores the cut text; Redo reapplies the cut.
    cx.update(|cx| assert!(cx.is_action_available(&Undo)));
    cx.update(|cx| cx.dispatch_action(&Undo));
    draw(&mut visual);
    assert_eq!(
        text_of(&input, &mut visual),
        "hello world",
        "Undo must restore text removed by Cut"
    );

    cx.update(|cx| {
        assert!(cx.is_action_available(&Redo));
        cx.dispatch_action(&Redo);
    });
    draw(&mut visual);
    assert_eq!(text_of(&input, &mut visual), "", "Redo must reapply Cut");

    // 7. Paste inserts text from the test clipboard, and Undo/Redo track it.
    cx.update(|cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("from clipboard".into()));
        cx.dispatch_action(&Paste);
    });
    draw(&mut visual);
    assert_eq!(
        text_of(&input, &mut visual),
        "from clipboard",
        "Paste must insert text from the clipboard"
    );

    cx.update(|cx| cx.dispatch_action(&Undo));
    draw(&mut visual);
    assert_eq!(text_of(&input, &mut visual), "", "Undo must revert Paste");

    cx.update(|cx| cx.dispatch_action(&Redo));
    draw(&mut visual);
    assert_eq!(
        text_of(&input, &mut visual),
        "from clipboard",
        "Redo must reapply Paste"
    );

    // 8. Moving focus away stops edit actions from mutating the unfocused TextInput.
    visual.update(|window, cx| window.focus(&other, cx));
    draw(&mut visual);
    cx.update(|cx| {
        cx.dispatch_action(&SelectAll);
        cx.dispatch_action(&Cut);
    });
    draw(&mut visual);
    assert_eq!(
        text_of(&input, &mut visual),
        "from clipboard",
        "edit actions must not mutate an unfocused TextInput"
    );
}
