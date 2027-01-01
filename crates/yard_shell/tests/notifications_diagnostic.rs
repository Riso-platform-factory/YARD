use gpui::{
    App, SystemNotification, SystemNotificationAction, SystemNotificationResponse, TestAppContext,
};
use std::{cell::RefCell, rc::Rc};
use yard_log_capture::Trace;

yard_log_capture::install_before_main!();

fn errors(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard_shell") && record.level == log::Level::Error
        })
        .map(|record| record.message)
        .collect()
}

fn warnings(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard_shell") && record.level == log::Level::Warn
        })
        .map(|record| record.message)
        .collect()
}

#[gpui::test]
fn second_handler_registration_logs_diagnostic_error_and_other_operations_do_not(
    cx: &mut TestAppContext,
) {
    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| cx.set_app_identity("dev.yard.test", "Yard Test"));
        let alpha = cx.update(|cx| yard_shell::Extension::new(cx, "alpha").unwrap());
        let _quiet = cx.update(|cx| yard_shell::Extension::new(cx, "quiet").unwrap());

        let received: Rc<RefCell<Vec<SystemNotificationResponse>>> =
            Rc::new(RefCell::new(Vec::new()));
        cx.update(|cx| {
            let sink = received.clone();
            alpha.on_notification_response(
                cx,
                move |response: SystemNotificationResponse, _: &mut App| {
                    sink.borrow_mut().push(response);
                },
            );
            alpha.show_notification(
                SystemNotification {
                    tag: "build".into(),
                    title: "Build finished".into(),
                    body: "3 warnings".into(),
                    actions: Vec::new(),
                },
                cx,
            );
            alpha.dismiss_notification("build", cx);
        });

        for response in [
            SystemNotificationResponse {
                tag: "alpha/build".into(),
                action_id: None,
            },
            SystemNotificationResponse {
                tag: "quiet/ping".into(),
                action_id: None,
            },
            SystemNotificationResponse {
                tag: "ghost/x".into(),
                action_id: None,
            },
            SystemNotificationResponse {
                tag: "orphan".into(),
                action_id: None,
            },
        ] {
            cx.simulate_system_notification_response(response);
            cx.run_until_parked();
        }

        assert!(
            errors(trace).is_empty(),
            "normal notification operations must not log diagnostic errors: {:?}",
            errors(trace)
        );
        assert!(
            warnings(trace).is_empty(),
            "normal notification operations must not log diagnostic warnings: {:?}",
            warnings(trace)
        );

        cx.update(|cx| {
            alpha.on_notification_response(cx, |_: SystemNotificationResponse, _: &mut App| {});
        });

        assert_eq!(
            errors(trace).len(),
            1,
            "a second handler registration must log one diagnostic error: {:?}",
            errors(trace)
        );
        assert!(
            warnings(trace).is_empty(),
            "a second handler registration must not log diagnostic warnings: {:?}",
            warnings(trace)
        );

        cx.simulate_system_notification_response(SystemNotificationResponse {
            tag: "alpha/build".into(),
            action_id: Some("open".into()),
        });
        cx.run_until_parked();
        assert_eq!(
            received.borrow().len(),
            2,
            "the first handler must keep answering after the refused registration"
        );
        assert_eq!(errors(trace).len(), 1, "{:?}", errors(trace));
    });
}

#[gpui::test]
fn diagnostic_log_never_records_notification_title_or_body(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let secret_title = "PRIVATE-NOTIFICATION-TITLE-9f3a";
        let secret_body = "PRIVATE-NOTIFICATION-BODY-7c2e";

        cx.update(|cx| cx.set_app_identity("dev.yard.test", "Yard Test"));
        let alpha = cx.update(|cx| yard_shell::Extension::new(cx, "alpha").unwrap());

        let received: Rc<RefCell<Vec<SystemNotificationResponse>>> =
            Rc::new(RefCell::new(Vec::new()));
        cx.update(|cx| {
            let sink = received.clone();
            alpha.on_notification_response(
                cx,
                move |response: SystemNotificationResponse, _: &mut App| {
                    sink.borrow_mut().push(response);
                },
            );
            alpha.show_notification(
                SystemNotification {
                    tag: "build".into(),
                    title: secret_title.into(),
                    body: secret_body.into(),
                    actions: vec![SystemNotificationAction {
                        id: "open".into(),
                        label: "Open".into(),
                    }],
                },
                cx,
            );
        });

        cx.simulate_system_notification_response(SystemNotificationResponse {
            tag: "alpha/build".into(),
            action_id: Some("open".into()),
        });
        cx.run_until_parked();

        cx.simulate_system_notification_response(SystemNotificationResponse {
            tag: "alpha/build".into(),
            action_id: None,
        });
        cx.run_until_parked();

        cx.update(|cx| {
            alpha.dismiss_notification("build", cx);
        });

        assert_eq!(
            received.borrow().len(),
            2,
            "both simulated responses must have reached the handler"
        );

        trace.assert_absent(
            &[secret_title, secret_body],
            "diagnostic log must never contain notification title or body",
        );
    });
}
