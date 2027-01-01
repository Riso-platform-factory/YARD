use gpui::{
    App, SystemNotification, SystemNotificationAction, SystemNotificationResponse, TestAppContext,
};
use yard_log_capture::{Trace, TraceGroup, group_and_descendants};

yard_log_capture::install_before_main!();

const HANDLER_TARGET: &str = "notifications_test_handler";

#[derive(Clone, Debug)]
struct CombinedEvent {
    level: tracing::Level,
    target: String,
    group: Option<u64>,
    message: String,
    fields: std::collections::BTreeMap<String, String>,
    is_diagnostic: bool,
}

fn field<'a>(
    fields: &'a std::collections::BTreeMap<String, String>,
    name: &str,
) -> Option<&'a str> {
    fields.get(name).map(|v| v.trim_matches('"'))
}

fn spans_named_since(trace: &Trace, mark: usize, name: &str) -> Vec<TraceGroup> {
    trace.groups()[mark..]
        .iter()
        .filter(|span| span.target.starts_with("yard_shell") && span.name == name)
        .cloned()
        .collect()
}

fn all_events(trace: &Trace) -> Vec<CombinedEvent> {
    let mut entries: Vec<(u64, CombinedEvent)> = Vec::new();
    for line in trace.lines() {
        if !(line.target.starts_with("yard_shell") || line.target == HANDLER_TARGET)
            || line.level == tracing::Level::TRACE
        {
            continue;
        }
        entries.push((
            line.order,
            CombinedEvent {
                level: line.level,
                target: line.target,
                group: line.group,
                message: line.message,
                fields: line.fields,
                is_diagnostic: false,
            },
        ));
    }
    for record in trace.records() {
        if !record.target.starts_with("yard_shell") {
            continue;
        }
        let level = match record.level {
            log::Level::Error => tracing::Level::ERROR,
            log::Level::Warn => tracing::Level::WARN,
            log::Level::Info => tracing::Level::INFO,
            log::Level::Debug => tracing::Level::DEBUG,
            log::Level::Trace => continue,
        };
        entries.push((
            record.order,
            CombinedEvent {
                level,
                target: record.target,
                group: record.group,
                message: record.message,
                fields: std::collections::BTreeMap::new(),
                is_diagnostic: true,
            },
        ));
    }
    entries.sort_by_key(|(order, _)| *order);
    entries.into_iter().map(|(_, event)| event).collect()
}

fn events_in_span(trace: &Trace, span_id: u64) -> Vec<CombinedEvent> {
    let ids = group_and_descendants(&trace.groups(), span_id);
    all_events(trace)
        .into_iter()
        .filter(|event| event.group.is_some_and(|id| ids.contains(&id)))
        .collect()
}

fn is_shell_event(event: &CombinedEvent, level: tracing::Level, substring: &str) -> bool {
    !event.is_diagnostic
        && event.target.starts_with("yard_shell")
        && event.level == level
        && event.message.contains(substring)
}

fn is_shell_or_diagnostic(event: &CombinedEvent) -> bool {
    event.is_diagnostic || event.target.starts_with("yard_shell")
}

fn assert_span_field(span: &TraceGroup, name: &str, expected: &str) {
    assert_eq!(
        field(&span.fields, name),
        Some(expected),
        "expected `{name}={expected}` on span {span:#?}"
    );
}

fn assert_no_warn_or_error(events: &[CombinedEvent], context: &str) {
    let bad: Vec<&CombinedEvent> = events
        .iter()
        .filter(|event| {
            is_shell_or_diagnostic(event)
                && matches!(event.level, tracing::Level::WARN | tracing::Level::ERROR)
        })
        .collect();
    assert!(
        bad.is_empty(),
        "expected no WARN or ERROR during {context}, got: {bad:#?}"
    );
}

fn captured(cx: &mut TestAppContext, test: impl FnOnce(&mut TestAppContext, &Trace)) {
    yard_log_capture::capture_logs(|trace| test(cx, trace));
}

#[gpui::test]
fn notifications_log_groups_fields_and_levels(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        cx.update(|cx| cx.set_app_identity("dev.yard.test", "Yard Test"));
        let alpha = cx.update(|cx| yard_shell::Extension::new(cx, "alpha").unwrap());
        let _quiet = cx.update(|cx| yard_shell::Extension::new(cx, "quiet").unwrap());

        // 1. First handler registration: `notification-handler-register{extension}` with DEBUG `registered`.
        let span_mark = trace.groups().len();
        let event_mark = all_events(trace).len();
        cx.update(|cx| {
            alpha.on_notification_response(
                cx,
                |response: SystemNotificationResponse, _: &mut App| {
                    tracing::debug!(
                        target: HANDLER_TARGET,
                        tag = response.tag.as_ref(),
                        "test notification handler ran"
                    );
                },
            );
        });
        let spans = spans_named_since(trace, span_mark, "notification-handler-register");
        assert_eq!(
            spans.len(),
            1,
            "first registration must open one `notification-handler-register` group: {spans:#?}"
        );
        let register_span = &spans[0];
        assert_eq!(register_span.level, tracing::Level::INFO);
        assert_span_field(register_span, "extension", "alpha");
        let events = events_in_span(trace, register_span.id);
        assert!(
            events
                .iter()
                .any(|event| is_shell_event(event, tracing::Level::DEBUG, "registered")),
            "expected DEBUG `registered` in notification-handler-register: {events:#?}"
        );
        assert_no_warn_or_error(&all_events(trace)[event_mark..], "first registration");

        // 2. Post notification: `notification{extension, kind="show"}` with DEBUG `posted` carrying `actions` and no `title`.
        let span_mark = trace.groups().len();
        let event_mark = all_events(trace).len();
        cx.update(|cx| {
            alpha.show_notification(
                SystemNotification {
                    tag: "build".into(),
                    title: "Build finished".into(),
                    body: "3 warnings".into(),
                    actions: vec![
                        SystemNotificationAction {
                            id: "open".into(),
                            label: "Open".into(),
                        },
                        SystemNotificationAction {
                            id: "mute".into(),
                            label: "Mute".into(),
                        },
                    ],
                },
                cx,
            );
        });
        let spans = spans_named_since(trace, span_mark, "notification");
        assert_eq!(
            spans.len(),
            1,
            "show_notification must open one `notification` group: {spans:#?}"
        );
        let show_span = &spans[0];
        assert_eq!(show_span.level, tracing::Level::INFO);
        assert_span_field(show_span, "extension", "alpha");
        assert!(
            !show_span.fields.contains_key("tag"),
            "notification groups must omit `tag`: {show_span:#?}"
        );
        assert_span_field(show_span, "kind", "show");
        let events = events_in_span(trace, show_span.id);
        let posted = events
            .iter()
            .find(|event| is_shell_event(event, tracing::Level::DEBUG, "posted"))
            .unwrap_or_else(|| {
                panic!("expected DEBUG `posted` in notification show group: {events:#?}")
            });
        assert!(
            !posted.fields.contains_key("title"),
            "`posted` must omit `title`: {posted:#?}"
        );
        assert_eq!(
            field(&posted.fields, "actions"),
            Some("2"),
            "expected `actions=2` on `posted` event: {posted:#?}"
        );
        assert_no_warn_or_error(&all_events(trace)[event_mark..], "show_notification");

        // 3. Dismiss notification: `notification{extension, kind="dismiss"}` with DEBUG `dismissed`.
        let span_mark = trace.groups().len();
        let event_mark = all_events(trace).len();
        cx.update(|cx| {
            alpha.dismiss_notification("build", cx);
        });
        let spans = spans_named_since(trace, span_mark, "notification");
        assert_eq!(
            spans.len(),
            1,
            "dismiss_notification must open one `notification` group: {spans:#?}"
        );
        let dismiss_span = &spans[0];
        assert_eq!(dismiss_span.level, tracing::Level::INFO);
        assert_span_field(dismiss_span, "extension", "alpha");
        assert!(
            !dismiss_span.fields.contains_key("tag"),
            "notification groups must omit `tag`: {dismiss_span:#?}"
        );
        assert_span_field(dismiss_span, "kind", "dismiss");
        let events = events_in_span(trace, dismiss_span.id);
        assert!(
            events
                .iter()
                .any(|event| is_shell_event(event, tracing::Level::DEBUG, "dismissed")),
            "expected DEBUG `dismissed` in notification dismiss group: {events:#?}"
        );
        assert_no_warn_or_error(&all_events(trace)[event_mark..], "dismiss_notification");

        // 4. Handled body response: `notification-response{extension, action=""}` with DEBUG `handled` and handler line inside.
        let span_mark = trace.groups().len();
        let event_mark = all_events(trace).len();
        cx.simulate_system_notification_response(SystemNotificationResponse {
            tag: "alpha/build".into(),
            action_id: None,
        });
        cx.run_until_parked();
        let spans = spans_named_since(trace, span_mark, "notification-response");
        assert_eq!(
            spans.len(),
            1,
            "handled body response must open one `notification-response` group: {spans:#?}"
        );
        let body_span = &spans[0];
        assert_eq!(body_span.level, tracing::Level::INFO);
        assert_span_field(body_span, "extension", "alpha");
        assert!(
            !body_span.fields.contains_key("tag"),
            "notification groups must omit `tag`: {body_span:#?}"
        );
        assert_span_field(body_span, "action", "");
        let events = events_in_span(trace, body_span.id);
        assert!(
            events
                .iter()
                .any(|event| is_shell_event(event, tracing::Level::DEBUG, "handled")),
            "expected DEBUG `handled` in body notification-response group: {events:#?}"
        );
        assert!(
            events.iter().any(|event| {
                event.target == HANDLER_TARGET && field(&event.fields, "tag") == Some("build")
            }),
            "expected handler's own log line inside body notification-response group: {events:#?}"
        );
        assert_no_warn_or_error(&all_events(trace)[event_mark..], "handled body response");

        // 5. Handled action response: `notification-response{extension, action="open"}` with DEBUG `handled` and handler line inside.
        let span_mark = trace.groups().len();
        let event_mark = all_events(trace).len();
        cx.simulate_system_notification_response(SystemNotificationResponse {
            tag: "alpha/build".into(),
            action_id: Some("open".into()),
        });
        cx.run_until_parked();
        let spans = spans_named_since(trace, span_mark, "notification-response");
        assert_eq!(
            spans.len(),
            1,
            "handled action response must open one `notification-response` group: {spans:#?}"
        );
        let action_span = &spans[0];
        assert_eq!(action_span.level, tracing::Level::INFO);
        assert_span_field(action_span, "extension", "alpha");
        assert!(
            !action_span.fields.contains_key("tag"),
            "notification groups must omit `tag`: {action_span:#?}"
        );
        assert_span_field(action_span, "action", "open");
        let events = events_in_span(trace, action_span.id);
        assert!(
            events
                .iter()
                .any(|event| is_shell_event(event, tracing::Level::DEBUG, "handled")),
            "expected DEBUG `handled` in action notification-response group: {events:#?}"
        );
        assert!(
            events.iter().any(|event| {
                event.target == HANDLER_TARGET && field(&event.fields, "tag") == Some("build")
            }),
            "expected handler's own log line inside action notification-response group: {events:#?}"
        );
        assert_no_warn_or_error(&all_events(trace)[event_mark..], "handled action response");

        // 6. Unhandled response (extension with no handler) and unknown extension tags:
        //    each opens `notification-response{extension, action}` with INFO inside it and no WARN/ERROR.
        for (label, response, expected_ext, expected_action) in [
            (
                "extension without handler",
                SystemNotificationResponse {
                    tag: "quiet/ping".into(),
                    action_id: None,
                },
                "quiet",
                "",
            ),
            (
                "unknown extension prefix",
                SystemNotificationResponse {
                    tag: "ghost/x".into(),
                    action_id: None,
                },
                "ghost",
                "",
            ),
            (
                "tag without slash",
                SystemNotificationResponse {
                    tag: "orphan".into(),
                    action_id: Some("open".into()),
                },
                "",
                "open",
            ),
        ] {
            let span_mark = trace.groups().len();
            let event_mark = all_events(trace).len();
            cx.simulate_system_notification_response(response);
            cx.run_until_parked();
            let spans = spans_named_since(trace, span_mark, "notification-response");
            assert_eq!(
                spans.len(),
                1,
                "{label} must open one `notification-response` group: {spans:#?}"
            );
            let unhandled_span = &spans[0];
            assert_eq!(unhandled_span.level, tracing::Level::INFO);
            assert_span_field(unhandled_span, "extension", expected_ext);
            assert!(
                !unhandled_span.fields.contains_key("tag"),
                "notification groups must omit `tag`: {unhandled_span:#?}"
            );
            assert_span_field(unhandled_span, "action", expected_action);
            let in_group = events_in_span(trace, unhandled_span.id);
            assert!(
                in_group.iter().any(|event| {
                    !event.is_diagnostic
                        && event.target.starts_with("yard_shell")
                        && event.level == tracing::Level::INFO
                }),
                "expected INFO line inside `notification-response` for {label}, got: {in_group:#?}"
            );
            let events = all_events(trace)[event_mark..].to_vec();
            assert!(
                !events
                    .iter()
                    .any(|event| is_shell_event(event, tracing::Level::DEBUG, "handled")),
                "{label} must not log DEBUG `handled`: {events:#?}"
            );
            assert!(
                !events.iter().any(|event| event.target == HANDLER_TARGET),
                "{label} must not invoke a handler: {events:#?}"
            );
            assert_no_warn_or_error(&events, label);
        }

        // 7. Second registration for the same extension: `notification-handler-register{extension}` with ERROR.
        let span_mark = trace.groups().len();
        cx.update(|cx| {
            alpha.on_notification_response(cx, |_: SystemNotificationResponse, _: &mut App| {});
        });
        let spans = spans_named_since(trace, span_mark, "notification-handler-register");
        assert_eq!(
            spans.len(),
            1,
            "second registration must open one `notification-handler-register` group: {spans:#?}"
        );
        let second_span = &spans[0];
        assert_eq!(second_span.level, tracing::Level::INFO);
        assert_span_field(second_span, "extension", "alpha");
        let events = events_in_span(trace, second_span.id);
        assert!(
            events.iter().any(|event| {
                is_shell_or_diagnostic(event) && event.level == tracing::Level::ERROR
            }),
            "expected ERROR in second notification-handler-register group: {events:#?}"
        );
        assert!(
            !events
                .iter()
                .any(|event| is_shell_event(event, tracing::Level::DEBUG, "registered")),
            "refused second registration must not log DEBUG `registered`: {events:#?}"
        );
    });
}

#[gpui::test]
fn first_show_installs_response_handler_and_logs_info_in_group(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        cx.update(|cx| cx.set_app_identity("dev.yard.test", "Yard Test"));
        let alpha = cx.update(|cx| yard_shell::Extension::new(cx, "alpha").unwrap());

        cx.update(|cx| {
            alpha.show_notification(
                SystemNotification {
                    tag: "ping".into(),
                    title: "Ping".into(),
                    body: "No handler registered".into(),
                    actions: Vec::new(),
                },
                cx,
            );
        });

        let span_mark = trace.groups().len();
        let event_mark = all_events(trace).len();
        cx.simulate_system_notification_response(SystemNotificationResponse {
            tag: "alpha/ping".into(),
            action_id: None,
        });
        cx.run_until_parked();

        let spans = spans_named_since(trace, span_mark, "notification-response");
        assert_eq!(
            spans.len(),
            1,
            "response after show_notification with no registered handler must open one `notification-response` group: {spans:#?}"
        );
        let response_span = &spans[0];
        assert_eq!(response_span.level, tracing::Level::INFO);
        assert_span_field(response_span, "extension", "alpha");
        assert!(
            !response_span.fields.contains_key("tag"),
            "notification groups must omit `tag`: {response_span:#?}"
        );
        assert_span_field(response_span, "action", "");
        let in_group = events_in_span(trace, response_span.id);
        assert!(
            in_group.iter().any(|event| {
                !event.is_diagnostic
                    && event.target.starts_with("yard_shell")
                    && event.level == tracing::Level::INFO
            }),
            "expected INFO line inside `notification-response` when no handler was registered: {in_group:#?}"
        );
        let events = all_events(trace)[event_mark..].to_vec();
        assert!(
            !events
                .iter()
                .any(|event| is_shell_event(event, tracing::Level::DEBUG, "handled")),
            "unhandled response must not log DEBUG `handled`: {events:#?}"
        );
        assert_no_warn_or_error(&events, "response after show without handler");
    });
}
