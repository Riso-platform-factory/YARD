use gpui::{AnyWindowHandle, TestAppContext, VisualTestContext, WindowOptions};
use yard_shell::Extension;
use yard_test::capture_logs_on_all_threads;

yard_test::install_before_main!();

#[gpui::test(iterations = 20)]
fn title_set_and_reset_log_the_window_and_ownership_without_the_title(cx: &mut TestAppContext) {
    const OWN_TITLE: &str = "/private/yard/title-probe-A6W9";
    const NUL_TOKEN: &str = "nul-probe-B4Q8";
    const NUL_TITLE: &str = "Private\0nul-probe-B4Q8";
    const APP_NUL_TOKEN: &str = "app-nul-D9K3";
    const APP_NUL_TITLE: &str = "Private\0app-nul-D9K3";

    let (extension, window_slot) = cx.update(|cx| {
        yard_ui::init(cx);
        let extension = Extension::new(cx, "title-probe").unwrap();
        let task = cx.open_window(WindowOptions::default(), yard_shell::new_shell);
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
        (extension, slot)
    });
    cx.run_until_parked();
    let window = window_slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    let window = AnyWindowHandle::from(window);
    let id = window.window_id().as_u64().to_string();
    let mut visual = VisualTestContext::from_window(window, cx);
    capture_logs_on_all_threads(|trace| {
        visual.update(|window, cx| extension.set_window_title(window, OWN_TITLE, cx));
        visual.run_until_parked();
        assert_eq!(visual.window_title().as_deref(), Some(OWN_TITLE));
        visual.update(|window, cx| extension.set_window_title(window, NUL_TITLE, cx));
        visual.run_until_parked();
        assert_eq!(visual.window_title().as_deref(), Some(OWN_TITLE));
        visual.update(|window, cx| extension.set_window_title(window, " \t ", cx));
        visual.run_until_parked();
        visual.update(|window, cx| extension.reset_window_title(window, cx));
        visual.run_until_parked();
        cx.update(|cx| yard_shell::set_window_title(cx, APP_NUL_TITLE));
        cx.run_until_parked();

        let groups = trace.groups();
        let lines = trace.lines();
        let records = trace.records();
        let writes: Vec<_> = groups
            .iter()
            .filter(|group| group.name == "window-title-set")
            .collect();
        assert_eq!(writes.len(), 4, "{writes:?}");
        for (group, own) in writes.iter().zip(["true", "true", "false", "false"]) {
            assert_eq!(group.level, tracing::Level::INFO);
            assert_eq!(group.fields.get("window"), Some(&id));
            assert_eq!(group.fields.get("own").map(String::as_str), Some(own));
        }
        let nul_group_id = writes[1].id;
        assert!(
            lines.iter().any(|line| {
                line.group == Some(nul_group_id)
                    && line.level == tracing::Level::INFO
                    && line.fields.get("reason").map(String::as_str) == Some("nul-character")
            }),
            "missing INFO refusal line inside the NUL window-title-set group: {lines:#?}"
        );
        assert!(
            !lines.iter().any(|line| line.level == tracing::Level::ERROR),
            "unexpected ERROR in lifecycle trace: {lines:#?}"
        );
        assert!(
            !records
                .iter()
                .any(|record| record.level == log::Level::Error),
            "unexpected ERROR in diagnostic log: {records:#?}"
        );
        let lifecycle = format!("{groups:?}\n{lines:?}");
        let diagnostics = format!("{records:?}");
        for secret in [
            OWN_TITLE,
            NUL_TITLE,
            NUL_TOKEN,
            APP_NUL_TITLE,
            APP_NUL_TOKEN,
        ] {
            assert!(
                !lifecycle.contains(secret),
                "lifecycle trace leaked {secret:?}"
            );
            assert!(
                !diagnostics.contains(secret),
                "diagnostic log leaked {secret:?}"
            );
        }
    });
}
