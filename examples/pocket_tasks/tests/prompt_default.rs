//! #81 A exercises the real tasks extension through the existing headless app harness.
#[allow(dead_code)]
mod support;

use gpui::PromptButton;
use std::{cell::RefCell, rc::Rc};
use support::RunningApp;

#[test]
fn draft_prompt_sends_keep_draft_first_with_a_non_cancel_role() {
    let mut app = RunningApp::boot();
    app.type_input("Unsubmitted draft");
    let recorded = Rc::new(RefCell::new(Vec::new()));
    let output = recorded.clone();
    app.cx.update(move |cx| {
        cx.set_prompt_builder(move |level, message, detail, buttons, handle, window, cx| {
            output.borrow_mut().push(buttons.to_vec());
            gpui::fallback_prompt_renderer(level, message, detail, buttons, handle, window, cx)
        })
    });
    app.request_close();
    let shown = recorded.borrow();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].len(), 2);
    assert!(
        matches!(&shown[0][0], PromptButton::Ok(label) | PromptButton::Other(label) if label.as_ref() == "Keep Draft"),
        "Keep Draft must be the non-cancel default at GPUI: {:?}",
        shown[0]
    );
    assert_eq!(shown[0][1].label().as_ref(), "Discard");
    drop(shown);
    app.quit_cleanly();
}

#[test]
fn return_keeps_the_draft_and_discard_still_closes_without_saving_it() {
    let mut app = RunningApp::boot();
    app.cx.update(yard_shell::install_prompt_renderer);
    app.type_input("Unsubmitted draft");
    app.request_close();
    assert!(app.has_active_prompt());
    app.draw();
    app.press_key_in(app.window, "enter");
    assert!(!app.has_active_prompt());
    assert_eq!(app.cx.windows().len(), 1);
    assert!(app.is_edited());
    assert!(
        app.rendered_lines()
            .iter()
            .any(|line| line == "Unsubmitted draft")
    );
    assert!(
        app.db_tasks().is_empty(),
        "Return must not submit the draft either"
    );

    app.request_close();
    assert!(app.has_active_prompt());
    app.draw();
    // Default first, Discard second: navigate to it, then activate it.
    let mut visual = app.visual();
    visual.simulate_keystrokes("tab enter");
    app.cx.run_until_parked();
    assert!(app.cx.windows().is_empty(), "Discard still allows close");
    assert!(
        app.db_tasks().is_empty(),
        "discarded draft was never persisted"
    );
    app.quit_cleanly();
}
