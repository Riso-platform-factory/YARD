//! #81 A: normalize repeated native roles before GPUI, retaining input identities.
#[path = "support/prompt_default.rs"]
mod support;

use gpui::{PromptButton, PromptLevel, TestAppContext};
use support::*;
use yard_shell::Prompt;

fn check_roles_and_indices(
    cx: &mut TestAppContext,
    original: Vec<PromptButton>,
    normalized: Vec<PromptButton>,
    default: Option<usize>,
) {
    let (ext, window) = setup(cx);
    let recording = record(cx);
    for original_index in 0..original.len() {
        let prompt = Prompt::with_buttons(PromptLevel::Warning, "Question", original.clone());
        let prompt = if let Some(index) = default {
            prompt.default_answer(index)
        } else {
            prompt
        };
        let answers = ask(&ext, window, cx, prompt);
        let shown = recording.borrow().shown.last().unwrap().clone();
        let mut expected = normalized.clone();
        if let Some(index) = default {
            let button = expected.remove(index);
            expected.insert(0, button);
        }
        assert_eq!(
            shown, expected,
            "the first input of each role keeps it; later inputs become Other"
        );
        assert!(
            shown
                .iter()
                .filter(|button| matches!(button, PromptButton::Ok(_)))
                .count()
                <= 1
        );
        assert!(
            shown
                .iter()
                .filter(|button| matches!(button, PromptButton::Cancel(_)))
                .count()
                <= 1
        );
        let position = shown
            .iter()
            .position(|button| button.label() == original[original_index].label())
            .unwrap();
        choose(&recording, position, cx);
        assert_eq!(*answers.borrow(), vec![Some(original_index)]);
    }
}

#[gpui::test]
fn repeated_ok_roles_are_normalized_with_and_without_an_explicit_default(cx: &mut TestAppContext) {
    for default in [None, Some(1)] {
        let mut app = cx.new_app();
        check_roles_and_indices(
            &mut app,
            vec![
                PromptButton::ok("Keep A"),
                PromptButton::ok("Keep B"),
                PromptButton::new("Discard"),
            ],
            vec![
                PromptButton::ok("Keep A"),
                PromptButton::new("Keep B"),
                PromptButton::new("Discard"),
            ],
            default,
        );
    }
}

#[gpui::test]
fn repeated_cancel_roles_are_normalized_with_and_without_an_explicit_default(
    cx: &mut TestAppContext,
) {
    for default in [None, Some(2)] {
        let mut app = cx.new_app();
        check_roles_and_indices(
            &mut app,
            vec![
                PromptButton::cancel("Keep A"),
                PromptButton::cancel("Keep B"),
                PromptButton::new("Discard"),
            ],
            vec![
                PromptButton::cancel("Keep A"),
                PromptButton::new("Keep B"),
                PromptButton::new("Discard"),
            ],
            default,
        );
    }
}

#[gpui::test]
fn reordered_ok_answers_keep_their_original_indices_through_windows_native_ids(
    cx: &mut TestAppContext,
) {
    let (ext, window) = setup(cx);
    let recording = record(cx);
    for original_index in 0..3 {
        let labels = ["Keep A", "Keep B", "Discard"];
        let answers = ask(
            &ext,
            window,
            cx,
            Prompt::with_buttons(
                PromptLevel::Warning,
                "Question",
                vec![
                    PromptButton::ok(labels[0]),
                    PromptButton::ok(labels[1]),
                    PromptButton::new(labels[2]),
                ],
            )
            .default_answer(1),
        );
        let shown = recording.borrow().shown.last().unwrap().clone();
        let position = shown
            .iter()
            .position(|button| button.label().as_ref() == labels[original_index])
            .unwrap();
        // Pinned GPUI Windows adapter (ddb90e5 gpui_windows/src/window.rs):
        // Ok => IDOK (1), Cancel => IDCANCEL (2), Other => -(position + 1).
        // Returned IDs are resolved to the first matching input. This models
        // that adapter deterministically; it does not launch a native dialog.
        let ids: Vec<_> = shown
            .iter()
            .enumerate()
            .map(|(position, button)| match button {
                PromptButton::Ok(_) => 1,
                PromptButton::Cancel(_) => 2,
                PromptButton::Other(_) => -(position as i32 + 1),
            })
            .collect();
        let returned_position = ids.iter().position(|id| *id == ids[position]).unwrap();
        choose(&recording, returned_position, cx);
        assert_eq!(
            *answers.borrow(),
            vec![Some(original_index)],
            "choosing {} through its native ID",
            labels[original_index]
        );
    }
}
