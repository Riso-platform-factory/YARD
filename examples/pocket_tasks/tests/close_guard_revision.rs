//! #81 B acceptance tests for Pocket Tasks (`TODO(close-guard-revalidate)`):
//! quitting with two windows and typing into an allowed window's draft while the
//! other window's prompt is open must ask that window again.

#[allow(dead_code)]
mod support;

use gpui::{AnyWindowHandle, VisualTestContext, WindowHandle};
use support::{RunningApp, SEL_INPUT};
use yard_shell::{Shell, is_window_edited};
use yard_test::{Trace, capture_logs};

fn completed_quit_count(trace: &Trace) -> usize {
    trace
        .groups()
        .iter()
        .filter(|group| {
            group.name == "app-quit"
                && trace.lines_in(group).last().is_some_and(|line| {
                    line.level == tracing::Level::DEBUG && line.message == "quitting"
                })
        })
        .count()
}

fn is_edited_in(app: &mut RunningApp, window: WindowHandle<Shell>) -> bool {
    AnyWindowHandle::from(window)
        .update(&mut app.cx, |_, window, cx| is_window_edited(window, cx))
        .expect("query window edited flag")
}

fn rendered_lines_in(app: &mut RunningApp, window: WindowHandle<Shell>) -> Vec<String> {
    app.recorder.clear(&app.cx);
    app.draw_window(window);
    app.recorder.snapshot()
}

fn type_input_in(app: &mut RunningApp, window: WindowHandle<Shell>, text: &str) {
    app.click_in(window, SEL_INPUT);
    let mut visual = VisualTestContext::from_window(window.into(), &app.cx);
    visual.simulate_input(text);
    app.cx.run_until_parked();
    app.draw_window(window);
}

#[test]
fn quit_asks_allowed_window_again_when_draft_is_typed_during_other_prompt() {
    capture_logs(|trace| {
        let mut app = RunningApp::boot();
        let window_a = app.window;
        let window_b = app.open_second_window();

        // Window A starts clean; window B has an unsaved draft.
        assert!(!is_edited_in(&mut app, window_a));
        type_input_in(&mut app, window_b, "Window B unsaved draft");
        assert!(is_edited_in(&mut app, window_b));

        // Activate A so Quit checks A first (allowed) and then prompts on B.
        app.activate_window(window_a);
        assert_eq!(
            app.cx.read(|cx| cx.active_window()),
            Some(AnyWindowHandle::from(window_a))
        );

        let previous_quits = completed_quit_count(trace);
        app.dispatch_quit();
        assert!(
            app.cx.has_pending_prompt(),
            "quitting with a draft in window B must open a prompt"
        );
        assert_eq!(completed_quit_count(trace), previous_quits);

        // While B's prompt is open, type a new draft into the already-allowed window A.
        type_input_in(&mut app, window_a, "Late draft in window A");
        assert!(
            is_edited_in(&mut app, window_a),
            "typing into window A while B's prompt is open must mark window A edited"
        );

        // Allow B to discard: quit must NOT commit yet, and A must be asked.
        app.answer_prompt("Discard");
        assert_eq!(
            completed_quit_count(trace),
            previous_quits,
            "quit must not commit after B discards when A gained a draft while B was prompting"
        );
        assert!(
            app.cx.has_pending_prompt(),
            "window A must be asked again because its draft revision changed"
        );
        assert_eq!(app.cx.windows().len(), 2);

        // Keeping A's draft cancels the quit and preserves both windows.
        app.answer_prompt("Keep Draft");
        assert!(!app.cx.has_pending_prompt());
        assert_eq!(completed_quit_count(trace), previous_quits);
        assert_eq!(app.cx.windows().len(), 2);
        assert!(is_edited_in(&mut app, window_a));
        assert!(is_edited_in(&mut app, window_b));

        // Quitting again and discarding both (without further edits) commits once.
        app.dispatch_quit();
        assert!(app.cx.has_pending_prompt());
        app.answer_prompt("Discard");
        assert!(app.cx.has_pending_prompt());
        app.answer_prompt("Discard");
        assert!(!app.cx.has_pending_prompt());
        assert_eq!(
            completed_quit_count(trace),
            previous_quits + 1,
            "discarding both unchanged drafts must commit quit without asking a third time"
        );

        app.quit_cleanly();
        trace.assert_no_errors();
    });
}

#[test]
fn quit_asks_already_discarded_window_again_when_its_draft_changes_further() {
    capture_logs(|trace| {
        let mut app = RunningApp::boot();
        let window_a = app.window;
        let window_b = app.open_second_window();

        type_input_in(&mut app, window_a, "Draft A v1");
        type_input_in(&mut app, window_b, "Draft B v1");
        assert!(is_edited_in(&mut app, window_a));
        assert!(is_edited_in(&mut app, window_b));

        // Activate A so A prompts first.
        app.activate_window(window_a);
        assert_eq!(
            app.cx.read(|cx| cx.active_window()),
            Some(AnyWindowHandle::from(window_a))
        );

        let previous_quits = completed_quit_count(trace);
        app.dispatch_quit();
        assert!(app.cx.has_pending_prompt());

        // Discard A's v1 draft; B prompts next while A's draft text remains edited.
        app.answer_prompt("Discard");
        assert!(app.cx.has_pending_prompt());
        assert_eq!(completed_quit_count(trace), previous_quits);

        // Edit A further while B's prompt is open (edited flag stays true -> true,
        // only the draft revision changes).
        type_input_in(&mut app, window_a, " more");
        assert!(is_edited_in(&mut app, window_a));
        let updated_a = rendered_lines_in(&mut app, window_a);
        assert!(
            updated_a.iter().any(|line| line.contains(" more")),
            "window A must reflect the additional text typed during B's prompt: {updated_a:#?}"
        );

        // Discard B: A must be asked again for its updated draft, and B must not.
        app.answer_prompt("Discard");
        assert_eq!(
            completed_quit_count(trace),
            previous_quits,
            "quit must not commit when A's already-discarded draft changed further"
        );
        assert!(
            app.cx.has_pending_prompt(),
            "window A must be asked again after its draft changed further"
        );

        // Discard A's updated draft: quit commits immediately without re-asking B.
        app.answer_prompt("Discard");
        assert!(!app.cx.has_pending_prompt());
        assert_eq!(
            completed_quit_count(trace),
            previous_quits + 1,
            "discarding A's updated draft must commit quit without asking B again"
        );

        app.quit_cleanly();
        trace.assert_no_errors();
    });
}

#[test]
fn close_window_asks_again_when_draft_changes_during_own_prompt() {
    capture_logs(|trace| {
        let mut app = RunningApp::boot();
        let window = app.window;

        type_input_in(&mut app, window, "Initial draft");
        assert!(is_edited_in(&mut app, window));

        app.request_close();
        assert!(app.cx.has_pending_prompt());
        assert_eq!(app.cx.windows().len(), 1);

        // Edit the draft while the window's own close prompt is open.
        type_input_in(&mut app, window, " edited");
        let updated = rendered_lines_in(&mut app, window);
        assert!(
            updated.iter().any(|line| line.contains(" edited")),
            "window must reflect the additional text typed during its own prompt: {updated:#?}"
        );

        // Answering Discard for the earlier revision must ask again rather than close.
        app.answer_prompt("Discard");
        assert_eq!(
            app.cx.windows().len(),
            1,
            "window must not close when its draft changed while the prompt was open"
        );
        assert!(
            app.cx.has_pending_prompt(),
            "window must prompt again for the changed draft"
        );

        // Answering Discard with no further edits closes the window.
        app.answer_prompt("Discard");
        assert!(!app.cx.has_pending_prompt());
        assert!(
            app.cx.windows().is_empty(),
            "second Discard with unchanged draft must close the window"
        );

        app.quit_cleanly();
        trace.assert_no_errors();
    });
}
