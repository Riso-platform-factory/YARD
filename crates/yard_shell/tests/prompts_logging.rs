#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell::Prompt;

yard_log_capture::install_before_main!();

fn format_group(group: &TraceGroup) -> String {
    trace_text::group_label(group, trace_text::GroupFormat::NAME_TRIM)
}

fn collect_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &[],
            min_level: tracing::Level::TRACE,
            group: trace_text::GroupFormat::NAME_TRIM,
            fields: trace_text::FieldFormat::TRIM,
            message_quotes: trace_text::Quotes::Keep,
            records: Some(trace_text::RecordFilter {
                targets: &["yard"],
                min_level: log::Level::Trace,
                levels: trace_text::RecordLevels::AssertError,
                message_quotes: trace_text::Quotes::Keep,
            }),
        },
    )
}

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

fn draw(window: gpui::WindowHandle<yard_shell::Shell>, app: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

/// Asks `prompt` in `window` through the extension. The callback logs a line
/// the test can find inside the question's group.
fn ask(
    ext: &yard_shell::Extension,
    window: gpui::WindowHandle<yard_shell::Shell>,
    app: &mut TestAppContext,
    prompt: Prompt,
) {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            ext.prompt(prompt, window, cx, |_, _| {
                tracing::debug!("the test callback ran");
            });
        })
        .unwrap();
}

/// The innermost group enclosing `line`, or "" when no group was open.
fn group_of(line: &str) -> &str {
    line.split_once(": ").map(|(group, _)| group).unwrap_or("")
}

/// The integer value of the `name=value` field in `line`, if it is there.
fn field_value(line: &str, name: &str) -> Option<u128> {
    line.split_whitespace().find_map(|token| {
        let (field, value) = token.split_once('=')?;
        (field == name).then(|| value.parse().ok()).flatten()
    })
}

#[gpui::test]
fn asking_logs_a_prompt_group_that_stays_open_until_the_answer_comes(cx: &mut TestAppContext) {
    let (ordered, lines) = yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        {
            // The startup binds the default keys in `app-init`, before extensions run.
            let _group = tracing::info_span!("app-init").entered();
            app.update(yard_shell::bind_default_keys);
        }
        app.update(yard_ui::init);
        let ext = app.update(|cx| {
            let ext = yard_shell::Extension::new(cx, "tour").unwrap();
            ext.register(cx, "tour.card", &[], |node, _, _, cx| {
                cx.new(|_| Card {
                    node: node.to_string(),
                })
                .into()
            });
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "a", "tour.card", "root", "children");
            ext
        });
        let window = {
            let __yard_open = app
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
            let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let __yard_out = __yard_slot.clone();
            app.update(|__yard_cx| {
                __yard_cx
                    .spawn(async move |_| {
                        *__yard_out.borrow_mut() = Some(__yard_open.await);
                    })
                    .detach();
            });
            app.run_until_parked();
            __yard_slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        app.simulate_window_resize(window.into(), gpui::size(gpui::px(800.), gpui::px(600.)));
        draw(window, &mut app);
        // A warning with a detail; the callback's own line follows `answered`.
        ask(
            &ext,
            window,
            &mut app,
            Prompt::new(
                gpui::PromptLevel::Warning,
                "Save changes?",
                &["Save", "Don't Save", "Cancel"],
            )
            .detail("Your changes will be lost if you don't save them."),
        );
        assert!(app.has_pending_prompt(), "asking shows a pending prompt");
        app.simulate_prompt_answer("Don't Save");
        app.run_until_parked();
        assert!(
            !app.has_pending_prompt(),
            "the answer clears the pending prompt"
        );
        // A critical question without a detail.
        ask(
            &ext,
            window,
            &mut app,
            Prompt::new(
                gpui::PromptLevel::Critical,
                "Unrecoverable failure",
                &["Quit"],
            ),
        );
        assert!(app.has_pending_prompt(), "asking shows a pending prompt");
        app.simulate_prompt_answer("Quit");
        app.run_until_parked();
        assert!(!app.has_pending_prompt());
        // Two questions asked one after the other: two groups, each with its
        // own `answered`.
        ask(
            &ext,
            window,
            &mut app,
            Prompt::new(gpui::PromptLevel::Info, "First question", &["OK"]),
        );
        ask(
            &ext,
            window,
            &mut app,
            Prompt::new(gpui::PromptLevel::Info, "Second question", &["Yes", "No"]),
        );
        assert!(
            app.has_pending_prompt(),
            "the second question waits behind the first"
        );
        app.simulate_prompt_answer("OK");
        app.run_until_parked();
        assert!(
            app.has_pending_prompt(),
            "the second question is pending once the first is answered"
        );
        app.simulate_prompt_answer("No");
        app.run_until_parked();
        assert!(!app.has_pending_prompt());
        let ordered: Vec<String> = trace.groups().iter().map(format_group).collect();
        (ordered, collect_lines(trace))
    });
    // Every ask opens its own `prompt{buttons, default, level}` group: `level` one of
    // `info`, `warning`, `critical`, `buttons` the number of buttons.
    for group in [
        "prompt buttons=3 default=0 level=warning",
        "prompt buttons=1 default=0 level=critical",
        "prompt buttons=1 default=0 level=info",
        "prompt buttons=2 default=0 level=info",
    ] {
        assert_eq!(
            ordered.iter().filter(|span| span.as_str() == group).count(),
            1,
            "one `{group}` group in {ordered:#?}"
        );
    }
    assert_eq!(
        ordered
            .iter()
            .filter(|span| span.starts_with("prompt"))
            .count(),
        4,
        "four `prompt` groups in total in {ordered:#?}"
    );
    // Inside its group each question logs `answered` at DEBUG with `answer`
    // only, then the callback's own line.
    for (group, answer) in [
        ("prompt buttons=3 default=0 level=warning", 1),
        ("prompt buttons=1 default=0 level=critical", 0),
        ("prompt buttons=1 default=0 level=info", 0),
        ("prompt buttons=2 default=0 level=info", 1),
    ] {
        let answered_at: Vec<usize> = (0..lines.len())
            .filter(|&position| {
                let line = &lines[position];
                group_of(line) == group
                    && line.contains(": DEBUG")
                    && line.contains("answered")
                    && field_value(line, "answer") == Some(answer)
                    && !line.contains("label=")
            })
            .collect();
        assert_eq!(
            answered_at.len(),
            1,
            "one `answered` line with answer={answer} and no label in `{group}`: {lines:#?}"
        );
        assert!(
            (answered_at[0] + 1..lines.len()).any(|position| {
                let line = &lines[position];
                group_of(line) == group && line.contains("the test callback ran")
            }),
            "the callback's line is inside `{group}`, after `answered`: {lines:#?}"
        );
    }
    assert!(
        !lines.iter().any(|line| line.contains("no answer")),
        "every question was answered: {lines:#?}"
    );
    assert_eq!(
        lines.iter().filter(|line| line.contains(": ERROR")).count(),
        0,
        "nothing at ERROR in {lines:#?}"
    );
}
