//! #81 A: production prompt contract; deliberately no `dev` feature gate.
#[path = "support/prompt_default.rs"]
mod support;

use gpui::{PromptButton, PromptLevel, TestAppContext, VisualTestContext};
use support::*;
use yard_shell::Prompt;

#[gpui::test]
fn default_is_first_at_gpui_and_every_answer_returns_its_original_index(cx: &mut TestAppContext) {
    let (ext, window) = setup(cx);
    let recording = record(cx);
    // Exercise every default, every displayed answer, and both constructors.
    for default in 0..3 {
        for position in 0..3 {
            for explicit_roles in [false, true] {
                let prompt = if explicit_roles {
                    Prompt::with_buttons(
                        PromptLevel::Warning,
                        "Question",
                        vec![
                            PromptButton::ok("Alpha"),
                            PromptButton::new("Beta"),
                            PromptButton::new("Gamma"),
                        ],
                    )
                } else {
                    Prompt::new(
                        PromptLevel::Warning,
                        "Question",
                        &["Alpha", "Beta", "Gamma"],
                    )
                }
                .default_answer(default);
                let answers = ask(&ext, window, cx, prompt);
                let buttons = recording.borrow().shown.last().unwrap().clone();
                assert_eq!(buttons.len(), 3);
                assert_eq!(
                    buttons[0].label().as_ref(),
                    ["Alpha", "Beta", "Gamma"][default]
                );
                let mut labels: Vec<_> = buttons.iter().map(|b| b.label().as_ref()).collect();
                labels.sort_unstable();
                assert_eq!(labels, ["Alpha", "Beta", "Gamma"]);
                let chosen = buttons[position].label().as_ref();
                let original = ["Alpha", "Beta", "Gamma"]
                    .iter()
                    .position(|label| *label == chosen)
                    .unwrap();
                if explicit_roles {
                    for button in &buttons {
                        assert_eq!(
                            button,
                            &if button.label().as_ref() == "Alpha" {
                                PromptButton::ok("Alpha")
                            } else {
                                PromptButton::new(button.label().clone())
                            }
                        );
                    }
                }
                choose(&recording, position, cx);
                assert_eq!(*answers.borrow(), vec![Some(original)]);
            }
        }
    }
}

#[gpui::test]
fn a_nondefault_cancel_keeps_its_role_and_original_index(cx: &mut TestAppContext) {
    let (ext, window) = setup(cx);
    let recording = record(cx);
    for position in 0..3 {
        let answers = ask(
            &ext,
            window,
            cx,
            Prompt::with_buttons(
                PromptLevel::Warning,
                "Question",
                vec![
                    PromptButton::new("Discard"),
                    PromptButton::cancel("Keep"),
                    PromptButton::ok("Save"),
                ],
            )
            .default_answer(2),
        );
        let shown = recording.borrow().shown.last().unwrap().clone();
        assert_eq!(shown[0], PromptButton::ok("Save"));
        assert!(shown.contains(&PromptButton::cancel("Keep")));
        let original = ["Discard", "Keep", "Save"]
            .iter()
            .position(|label| *label == shown[position].label().as_ref())
            .unwrap();
        choose(&recording, position, cx);
        assert_eq!(*answers.borrow(), vec![Some(original)]);
    }
}

#[gpui::test]
fn no_explicit_default_keeps_the_existing_gpui_order(cx: &mut TestAppContext) {
    let (ext, window) = setup(cx);
    let recording = record(cx);
    for position in 0..3 {
        let answers = ask(
            &ext,
            window,
            cx,
            Prompt::new(
                PromptLevel::Info,
                "Question",
                &["Save", "Discard", "Cancel"],
            ),
        );
        assert_eq!(
            recording.borrow().shown.last().unwrap(),
            &vec![
                PromptButton::new("Save"),
                PromptButton::new("Discard"),
                PromptButton::cancel("Cancel"),
            ]
        );
        choose(&recording, position, cx);
        assert_eq!(*answers.borrow(), vec![Some(position)]);
    }
}

#[gpui::test]
fn invalid_defaults_show_nothing_and_call_back_once_with_none(cx: &mut TestAppContext) {
    let (ext, window) = setup(cx);
    let recording = record(cx);
    for prompt in [
        Prompt::with_buttons(
            PromptLevel::Info,
            "Question",
            vec![PromptButton::new("Discard"), PromptButton::cancel("Keep")],
        )
        .default_answer(1),
        Prompt::with_buttons(
            PromptLevel::Info,
            "Question",
            vec![PromptButton::cancel("Keep"), PromptButton::new("Discard")],
        )
        .default_answer(0),
        Prompt::new(PromptLevel::Info, "Question", &["Only"]).default_answer(1),
        Prompt::new(PromptLevel::Info, "Question", &["Only"]).default_answer(usize::MAX),
        Prompt::new(PromptLevel::Info, "Question", &[]).default_answer(0),
    ] {
        let answers = ask(&ext, window, cx, prompt);
        cx.run_until_parked();
        assert!(
            recording.borrow().shown.is_empty(),
            "refusal must happen before GPUI"
        );
        assert!(!cx.has_pending_prompt());
        window
            .update(cx, |_, window, _| assert!(!window.has_active_prompt()))
            .unwrap();
        // Contract leaves callback payload open: refusal is treated as no answer.
        assert_eq!(*answers.borrow(), vec![None]);
    }
}

#[gpui::test]
fn linux_drawn_prompt_initial_focus_and_return_take_the_nonzero_default(cx: &mut TestAppContext) {
    let (ext, window) = setup(cx);
    // This is the Linux production renderer, explicitly installed on any host.
    cx.update(yard_shell::install_prompt_renderer);
    for key in ["enter", "space"] {
        let answers = ask(
            &ext,
            window,
            cx,
            Prompt::new(
                PromptLevel::Warning,
                "Question",
                &["Discard", "Keep Draft", "Later"],
            )
            .default_answer(1),
        );
        draw(window, cx);
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, cx| {
            assert!(window.has_active_prompt());
            assert!(window.focused(cx).is_some(), "the drawn prompt takes focus");
        });
        // Space tests initial button focus independently of Return routing.
        visual.simulate_keystrokes(key);
        cx.run_until_parked();
        assert_eq!(*answers.borrow(), vec![Some(1)], "{key}");
        window
            .update(cx, |_, window, _| assert!(!window.has_active_prompt()))
            .unwrap();
    }
}
