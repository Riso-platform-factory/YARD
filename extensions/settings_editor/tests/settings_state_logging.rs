#[path = "support/contracts.rs"]
mod support;

use gpui::TestAppContext;
use support::Fixture;

yard_test::install_before_main!();

#[gpui::test]
fn ten_frames_without_an_event_emit_no_extra_settings_editor_log_lines(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r#"{"sample":{"greeting":"custom"}}"#);

    yard_test::capture_logs(|trace| {
        f.open();
        f.click("settings-nav:app:sample");
        f.click("reset:sample.greeting");
        f.draw();

        let groups_before = trace.groups().len();
        let lines_before = trace.lines().len();
        let records_before = trace.records().len();

        for _ in 0..10 {
            f.visual.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
                let _ = window.draw(cx);
            });
            f.visual.run_until_parked();
        }

        let groups = trace.groups();
        let new_groups: Vec<_> = groups[groups_before..]
            .iter()
            .filter(|g| g.name.starts_with("settings"))
            .collect();
        assert!(
            new_groups.is_empty(),
            "ten redraws without an event must not open settings groups: {new_groups:?}"
        );

        let lines = trace.lines();
        let new_lines: Vec<_> = lines[lines_before..]
            .iter()
            .filter(|line| line.target.starts_with("settings_editor"))
            .collect();
        let non_trace: Vec<_> = new_lines
            .iter()
            .filter(|line| line.level < tracing::Level::TRACE)
            .collect();
        assert!(
            non_trace.is_empty(),
            "ten redraws without an event must not emit settings_editor INFO/DEBUG/WARN/ERROR lines: {non_trace:?}"
        );

        let records = trace.records();
        let new_records: Vec<_> = records[records_before..]
            .iter()
            .filter(|r| {
                r.target.starts_with("settings_editor") || r.target.starts_with("yard_settings")
            })
            .collect();
        assert!(
            new_records.is_empty(),
            "ten redraws without an event must not emit diagnostic records: {new_records:?}"
        );
    });
}
