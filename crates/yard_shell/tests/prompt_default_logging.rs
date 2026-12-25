//! #81 A logging acceptance tests, isolated from non-capturing prompt tests.
#[path = "support/prompt_default.rs"]
mod support;

use gpui::{PromptButton, PromptLevel, TestAppContext};
use support::*;
use yard_shell::Prompt;
use yard_test::capture_logs;

yard_test::install_before_main!();

#[gpui::test]
fn prompt_group_records_original_default_index(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let (ext, window) = setup(cx);
        let recording = record(cx);
        for default in [None, Some(2)] {
            let prompt = Prompt::new(
                PromptLevel::Warning,
                "Question",
                &["Alpha", "Beta", "Gamma"],
            );
            let prompt = if let Some(index) = default {
                prompt.default_answer(index)
            } else {
                prompt
            };
            let answers = ask(&ext, window, cx, prompt);
            choose(&recording, 0, cx);
            assert_eq!(*answers.borrow(), vec![Some(default.unwrap_or(0))]);
        }
        let groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "prompt")
            .collect();
        assert_eq!(groups.len(), 2);
        for (group, default) in groups.iter().zip(["0", "2"]) {
            assert_eq!(
                group.fields.get("default").map(String::as_str),
                Some(default)
            );
            assert_eq!(group.fields.get("buttons").map(String::as_str), Some("3"));
            assert_eq!(
                group.fields.get("level").map(String::as_str),
                Some("warning")
            );
        }
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn refused_defaults_log_error_reason_without_answer_text(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let (ext, window) = setup(cx);
        let recording = record(cx);
        for (index, reason) in [(1, "cancel-default"), (2, "out-of-range")] {
            let before = trace.records().len();
            let answers = ask(
                &ext,
                window,
                cx,
                Prompt::with_buttons(
                    PromptLevel::Warning,
                    "PRIVATE-PROMPT-MESSAGE",
                    vec![
                        PromptButton::new("PRIVATE-ANSWER-ALPHA"),
                        PromptButton::cancel("PRIVATE-ANSWER-BETA"),
                    ],
                )
                .detail("PRIVATE-PROMPT-DETAIL")
                .default_answer(index),
            );
            cx.run_until_parked();
            assert!(recording.borrow().shown.is_empty());
            assert!(!cx.has_pending_prompt());
            assert_eq!(*answers.borrow(), vec![None]);
            let records = trace.records();
            let errors: Vec<_> = records[before..]
                .iter()
                .filter(|record| record.level == log::Level::Error)
                .collect();
            assert_eq!(
                errors.len(),
                1,
                "one diagnostic ERROR for {reason}: {records:#?}"
            );
            assert!(errors[0].message.contains(reason), "{records:#?}");
            for record in &records[before..] {
                assert!(
                    !record.message.contains("PRIVATE-"),
                    "answer text leaked: {record:#?}"
                );
            }
            let lines = trace.lines();
            assert!(
                lines.iter().any(|line| line.level == tracing::Level::ERROR
                    && (line.message.contains(reason)
                        || line
                            .fields
                            .get("reason")
                            .is_some_and(|value| value == reason))),
                "refusal reaches lifecycle ERROR: {lines:#?}"
            );
            for line in lines {
                assert!(
                    !format!("{line:?}").contains("PRIVATE-"),
                    "answer text leaked into lifecycle"
                );
            }
        }
    });
}

#[gpui::test]
fn successful_prompts_log_only_the_answer_index_and_no_private_text(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let (ext, window) = setup(cx);
        let recording = record(cx);
        let message = "PRIVATE-PROMPT-MESSAGE";
        let detail = "PRIVATE-PROMPT-DETAIL";
        let labels = ["PRIVATE-ANSWER-A", "PRIVATE-ANSWER-B", "PRIVATE-ANSWER-C"];
        for explicit_roles in [false, true] {
            for default in [None, Some(1)] {
                for original in 0..labels.len() {
                    let prompt = if explicit_roles {
                        Prompt::with_buttons(
                            PromptLevel::Warning,
                            message,
                            labels
                                .iter()
                                .map(|label| PromptButton::new(*label))
                                .collect(),
                        )
                    } else {
                        Prompt::new(PromptLevel::Warning, message, &labels)
                    }
                    .detail(detail);
                    let prompt = if let Some(index) = default {
                        prompt.default_answer(index)
                    } else {
                        prompt
                    };
                    let before = trace.lines().len();
                    let answers = ask(&ext, window, cx, prompt);
                    let shown = recording.borrow().shown.last().unwrap().clone();
                    let position = shown
                        .iter()
                        .position(|button| button.label().as_ref() == labels[original])
                        .unwrap();
                    choose(&recording, position, cx);
                    assert_eq!(*answers.borrow(), vec![Some(original)]);
                    let lines = trace.lines();
                    let answered: Vec<_> = lines[before..]
                        .iter()
                        .filter(|line| line.message == "answered")
                        .collect();
                    assert_eq!(answered.len(), 1);
                    assert_eq!(answered[0].level, tracing::Level::DEBUG);
                    assert_eq!(
                        answered[0].fields.get("answer"),
                        Some(&original.to_string())
                    );
                    assert_eq!(
                        answered[0].fields.len(),
                        1,
                        "chosen answer is logged by index only: {:?}",
                        answered[0]
                    );
                }
            }
        }
        // Inspect events, span fields, and diagnostics: private text belongs only in the UI.
        let captured = format!(
            "{:?} {:?} {:?}",
            trace.lines(),
            trace.groups(),
            trace.records()
        );
        for private in [message, detail, labels[0], labels[1], labels[2]] {
            assert!(
                !captured.contains(private),
                "private prompt text leaked: {private}: {captured}"
            );
        }
        trace.assert_no_errors();
    });
}
