use gpui::TestAppContext;
use yard_test::{TestApp, capture_logs};
use yard_ui::{InterfaceScale, change_interface_scale, interface_scale};

yard_test::install_before_main!();

fn scale_groups(trace: &yard_test::Trace, from: usize) -> Vec<yard_test::TraceGroup> {
    trace
        .groups()
        .into_iter()
        .skip(from)
        .filter(|group| group.name == "interface-scale")
        .collect()
}

#[gpui::test]
fn interface_scale_opens_one_info_group_per_actual_change_and_none_otherwise(
    cx: &mut TestAppContext,
) {
    let _app = TestApp::builder().boot(cx);

    capture_logs(|trace| {
        let mut cursor = trace.groups().len();

        // Reset at 100 is a no-op: no group, no error.
        cx.update(|cx| change_interface_scale(cx, InterfaceScale::Reset));
        assert!(scale_groups(trace, cursor).is_empty());
        cursor = trace.groups().len();

        // Increase 100 -> 110 opens one INFO group with percent=110.
        cx.update(|cx| change_interface_scale(cx, InterfaceScale::Increase));
        let groups = scale_groups(trace, cursor);
        assert_eq!(groups.len(), 1, "{groups:#?}");
        assert_eq!(groups[0].level, tracing::Level::INFO);
        assert!(groups[0].entered);
        assert_eq!(
            groups[0].fields.get("percent").map(String::as_str),
            Some("110")
        );
        cursor = trace.groups().len();

        // Decrease 110 -> 100 opens one INFO group with percent=100.
        cx.update(|cx| change_interface_scale(cx, InterfaceScale::Decrease));
        let groups = scale_groups(trace, cursor);
        assert_eq!(groups.len(), 1, "{groups:#?}");
        assert_eq!(groups[0].level, tracing::Level::INFO);
        assert_eq!(
            groups[0].fields.get("percent").map(String::as_str),
            Some("100")
        );

        // Step to max (300) and verify an extra Increase opens no group.
        while cx.read(interface_scale) < 300 {
            cx.update(|cx| change_interface_scale(cx, InterfaceScale::Increase));
        }
        cursor = trace.groups().len();
        cx.update(|cx| change_interface_scale(cx, InterfaceScale::Increase));
        assert_eq!(cx.read(interface_scale), 300);
        assert!(scale_groups(trace, cursor).is_empty());

        // Step to min (50) and verify an extra Decrease opens no group.
        while cx.read(interface_scale) > 50 {
            cx.update(|cx| change_interface_scale(cx, InterfaceScale::Decrease));
        }
        cursor = trace.groups().len();
        cx.update(|cx| change_interface_scale(cx, InterfaceScale::Decrease));
        assert_eq!(cx.read(interface_scale), 50);
        assert!(scale_groups(trace, cursor).is_empty());

        // Reset from 50 -> 100 opens one INFO group with percent=100.
        cx.update(|cx| change_interface_scale(cx, InterfaceScale::Reset));
        let groups = scale_groups(trace, cursor);
        assert_eq!(groups.len(), 1, "{groups:#?}");
        assert_eq!(groups[0].level, tracing::Level::INFO);
        assert_eq!(
            groups[0].fields.get("percent").map(String::as_str),
            Some("100")
        );

        trace.assert_no_errors();
        let warnings: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.level == log::Level::Warn)
            .collect();
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:#?}");
    });
}
