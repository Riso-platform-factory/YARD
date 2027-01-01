#[path = "support/contracts.rs"]
mod support;
use gpui::TestAppContext;
use support::Fixture;

yard_log_capture::install_before_main!();

fn allowed_spans(target: &str) -> Option<&'static [&'static str]> {
    if target.starts_with("settings_editor") {
        Some(&[
            "settings-editor-open",
            "settings-editor-change",
            "settings-page-select",
        ])
    } else if target.starts_with("yard_ui::text_input") {
        Some(&[
            "text-input-keys",
            "text-input-set-value",
            "text-field-limit",
        ])
    } else if target.starts_with("yard_ui::toast_layer") {
        Some(&["toast-enqueue", "toast-hide", "toast-show", "toast-action"])
    } else if target.starts_with("yard_ui::feedback") {
        Some(&[])
    } else {
        None
    }
}

fn allowed_messages(target: &str) -> Option<&'static [&'static str]> {
    if target.starts_with("settings_editor") {
        Some(&[
            "opened",
            "refused",
            "structured commit completed",
            "settings-search-matches",
        ])
    } else if target.starts_with("yard_ui::text_input") {
        Some(&[
            "binding text input key",
            "set",
            "text changed",
            "limited text input",
            "cut",
            "text confirmed",
            "copied",
            "pasted",
            "starting pointer selection",
            "extending pointer selection",
        ])
    } else if target.starts_with("yard_ui::toast_layer") {
        Some(&[
            "dropped oldest waiting toast",
            "timer started",
            "timer paused",
            "timer resumed",
            "rendering toast layer",
        ])
    } else if target.starts_with("yard_ui::feedback") {
        Some(&[])
    } else {
        None
    }
}

#[gpui::test]
fn settings_inputs_and_announcements_add_no_logging_or_private_text_over_twenty_runs(
    cx: &mut TestAppContext,
) {
    let mut leaks = Vec::new();
    for _ in 0..20 {
        let mut app = cx.new_app();
        let mut announcements = Vec::new();
        yard_log_capture::capture_logs(|trace| {
            let mut f = Fixture::new(
                &mut app,
                r##"{"sample":{"greeting":"SAVED_PRIVATE_6c9","colours":{"PRIVATE_CUSTOMER_NAME":"#123456"},"switches":{"PRIVATE_BOOL_TRUE_4a1":true,"PRIVATE_BOOL_FALSE_b27":false}}}"##,
            );
            f.open();
            f.search("INPUT_PRIVATE_8e1");
            let count_search = || {
                trace
                    .lines()
                    .into_iter()
                    .filter(|l| {
                        l.target.starts_with("settings_editor")
                            && l.message == "settings-search-matches"
                    })
                    .count()
            };
            let before_redraw = count_search();
            f.visual.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
            assert!(
                count_search() - before_redraw <= 1,
                "one unchanged-query redraw computes matches at most once"
            );
            f.search("");
            f.click("settings-nav:app:sample");
            f.edit_with_keyboard("item:sample.folders:0", "STRUCTURED_PRIVATE_94e");
            f.edit_with_keyboard(
                "value:sample.colours:PRIVATE_CUSTOMER_NAME",
                "PRIVATE_VALUE_47c",
            );
            assert_eq!(f.json()["sample"]["folders"][0], "STRUCTURED_PRIVATE_94e");
            assert_eq!(
                f.json()["sample"]["colours"]["PRIVATE_CUSTOMER_NAME"],
                "PRIVATE_VALUE_47c"
            );
            f.edit("field:sample.greeting", "TYPED_PRIVATE_2a7");
            f.edit("field:sample.greeting", "REFUSED_PRIVATE_31a");
            let tree = f
                .visual
                .update(|w, cx| yard_shell::debug_feedback_a11y_snapshot(w, cx));
            announcements.extend(
                tree.nodes
                    .iter()
                    .filter(|(_, n)| n.live().is_some())
                    .filter_map(|(_, n)| n.label().or(n.value()))
                    .map(str::to_owned),
            );
            f.click("TOAST-DISMISS");
            f.click("reset:sample.greeting");
            let tree = f
                .visual
                .update(|w, cx| yard_shell::debug_feedback_a11y_snapshot(w, cx));
            announcements.extend(
                tree.nodes
                    .iter()
                    .filter(|(_, n)| n.live().is_some())
                    .filter_map(|(_, n)| n.label().or(n.value()))
                    .map(str::to_owned),
            );
            let mut repair_app = app.new_app();
            let mut repair = Fixture::new(
                &mut repair_app,
                r#"{"sample":{"folders":42,"greeting":"REPAIR_PRIVATE_7f2"}}"#,
            );
            repair.open();
            repair.click("settings-nav:app:sample");
            repair.click("repair-section:sample");
            repair.click("repair-confirm");
            let tree = repair
                .visual
                .update(|w, cx| yard_shell::debug_feedback_a11y_snapshot(w, cx));
            announcements.extend(
                tree.nodes
                    .iter()
                    .filter(|(_, n)| n.live().is_some())
                    .filter_map(|(_, n)| n.label().or(n.value()))
                    .map(str::to_owned),
            );

            assert!(
                announcements.len() >= 3,
                "exercise actual announcements before checking their privacy"
            );

            let mut unexpected = Vec::new();
            for group in trace.groups() {
                if allowed_spans(&group.target)
                    .is_some_and(|names| !names.contains(&group.name.as_str()))
                {
                    unexpected.push(group.name);
                }
            }

            let mut search_match_events = 0usize;
            let mut saw_structured_commit = false;
            for line in trace.lines() {
                if line.target.starts_with("settings_editor")
                    && line.message == "settings-search-matches"
                {
                    assert_eq!(line.level, tracing::Level::TRACE);
                    assert_eq!(
                        line.fields.keys().map(String::as_str).collect::<Vec<_>>(),
                        ["count"],
                        "search logging carries only a count, never query or values"
                    );
                    assert!(
                        line.fields["count"].parse::<u64>().is_ok(),
                        "match count must be numeric: {:?}",
                        line.fields
                    );
                    search_match_events += 1;
                }
                if line.message == "structured commit completed" {
                    saw_structured_commit = true;
                }
                if allowed_messages(&line.target)
                    .is_some_and(|messages| !messages.contains(&line.message.as_str()))
                {
                    unexpected.push(line.message);
                }
            }

            assert!(
                saw_structured_commit,
                "structured write exercises its allowed message"
            );
            assert!(
                search_match_events > 0,
                "exercise the count-only TRACE search event before checking privacy"
            );
            assert!(
                unexpected.is_empty(),
                "only approved Settings groups and events are logged: {unexpected:?}"
            );
            assert!(
                !trace
                    .records()
                    .iter()
                    .any(|r| r.target.starts_with("settings_editor")),
                "no new diagnostic logging"
            );

            let mut rendered = Vec::new();
            for g in trace.groups() {
                rendered.push(format!("{} {} {:?}", g.target, g.name, g.fields));
            }
            for l in trace.lines() {
                rendered.push(format!("{} {} {:?}", l.target, l.message, l.fields));
            }
            for r in trace.records() {
                rendered.push(format!("{} {}", r.target, r.message));
            }
            for private in [
                "STRUCTURED_PRIVATE_94e",
                "PRIVATE_VALUE_47c",
                "SAVED_PRIVATE_6c9",
                "INPUT_PRIVATE_8e1",
                "TYPED_PRIVATE_2a7",
                "REPAIR_PRIVATE_7f2",
                "REFUSED_PRIVATE_31a",
                "PRIVATE_CUSTOMER_NAME",
                "PRIVATE_BOOL_TRUE_4a1",
                "PRIVATE_BOOL_FALSE_b27",
            ]
            .into_iter()
            .chain(announcements.iter().map(String::as_str))
            {
                if rendered.iter().any(|entry| entry.contains(private)) {
                    leaks.push(private.to_owned());
                }
            }
        });
    }
    assert!(
        leaks.is_empty(),
        "private text reached log lines over twenty runs: {leaks:?}"
    );
}
