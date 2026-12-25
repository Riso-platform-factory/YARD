// Kept in its own binary so notification callsite interest cannot race other tests.
use gpui::{
    SystemNotification, SystemNotificationAction, SystemNotificationResponse, TestAppContext,
};
use yard_test::capture_trace;

yard_test::install_before_main!();

#[gpui::test]
fn notification_lifecycle_withholds_private_title_and_tag(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_app_identity("dev.yard.test", "Yard Test"));
    let extension = cx.update(|cx| yard_shell::Extension::new(cx, "reports").unwrap());

    capture_trace(|trace| {
        cx.update(|cx| {
            extension.on_notification_response(cx, |_, _| {});
            extension.show_notification(
                SystemNotification {
                    tag: "jane-doe-42".into(),
                    title: "Quarterly report for Jane Doe".into(),
                    body: "Report ready".into(),
                    actions: vec![SystemNotificationAction {
                        id: "open".into(),
                        label: "Open".into(),
                    }],
                },
                cx,
            );
            extension.dismiss_notification("jane-doe-42", cx);
        });
        cx.simulate_system_notification_response(SystemNotificationResponse {
            tag: "reports/jane-doe-42".into(),
            action_id: Some("open".into()),
        });
        cx.run_until_parked();

        let groups = trace.groups();
        for kind in ["show", "dismiss"] {
            let group = groups
                .iter()
                .find(|group| {
                    group.name == "notification"
                        && group.fields.get("kind").map(String::as_str) == Some(kind)
                })
                .expect("notification group keeps its kind");
            assert_eq!(group.fields["extension"], "reports");
            if kind == "show" {
                let lines = trace.lines_in(group);
                let posted = lines.iter().find(|line| line.message == "posted").unwrap();
                assert_eq!(posted.fields["actions"], "1");
            } else {
                assert!(
                    trace
                        .lines_in(group)
                        .iter()
                        .any(|line| line.message == "dismissed")
                );
            }
        }
        let response = trace.group("notification-response").unwrap();
        assert_eq!(response.fields["extension"], "reports");
        assert_eq!(response.fields["action"], "open");
        assert!(
            trace
                .lines_in(&response)
                .iter()
                .any(|line| line.message == "handled")
        );

        let captured = format!("{groups:?}\n{:?}", trace.lines());
        for private in ["Jane", "jane-doe-42"] {
            assert!(
                !captured.contains(private),
                "private notification text leaked: {captured}"
            );
        }
        for group in groups.iter().filter(|group| {
            matches!(
                group.name.as_str(),
                "notification" | "notification-response"
            )
        }) {
            assert!(!group.fields.contains_key("tag"));
        }
        assert!(
            trace
                .lines()
                .iter()
                .all(|line| !line.fields.contains_key("title"))
        );
    });
}
