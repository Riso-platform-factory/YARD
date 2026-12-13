//! No explicit default preserves existing prompts, including cancel-role answer 0.
#[path = "support/prompt_default.rs"]
mod support;

use gpui::{PromptButton, PromptLevel, TestAppContext};
use support::*;
use yard_shell::Prompt;

#[gpui::test]
fn no_explicit_default_shows_a_cancel_first_prompt_unchanged(cx: &mut TestAppContext) {
    let (ext, window) = setup(cx);
    let recording = record(cx);
    for inferred_role in [false, true] {
        let labels = if inferred_role {
            ["Cancel", "Cancel Jobs and Quit", "Wait and Quit"]
        } else {
            ["Keep Open", "Cancel Jobs and Quit", "Wait and Quit"]
        };
        let expected = vec![
            PromptButton::cancel(labels[0]),
            PromptButton::new(labels[1]),
            PromptButton::new(labels[2]),
        ];
        for position in 0..3 {
            let prompt = if inferred_role {
                Prompt::new(PromptLevel::Warning, "Jobs are running", &labels)
            } else {
                Prompt::with_buttons(PromptLevel::Warning, "Jobs are running", expected.clone())
            };
            let shown_before = recording.borrow().shown.len();
            let answers = ask(&ext, window, cx, prompt);
            assert_eq!(recording.borrow().shown.len(), shown_before + 1);
            assert_eq!(recording.borrow().shown.last(), Some(&expected));
            window
                .update(cx, |_, window, _| assert!(window.has_active_prompt()))
                .unwrap();
            assert!(
                answers.borrow().is_empty(),
                "no refusal callback before an answer"
            );
            choose(&recording, position, cx);
            assert_eq!(*answers.borrow(), vec![Some(position)]);
            window
                .update(cx, |_, window, _| assert!(!window.has_active_prompt()))
                .unwrap();
        }
    }
}
