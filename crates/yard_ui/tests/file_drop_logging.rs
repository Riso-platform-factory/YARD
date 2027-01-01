yard_log_capture::install_before_main!();

#[path = "support/file_drop.rs"]
#[expect(
    dead_code,
    reason = "the shared fixture also defines the accessible refusal text"
)]
mod support;

use gpui::{FileDropEvent, TestAppContext};
use support::{LABEL, Target, draw, enter, init, submit};
use tracing::Level;
use yard_ui::drag_drop::FileDropTarget;

#[gpui::test]
fn file_drop_logs_counts_fixed_results_and_hover_without_paths(cx: &mut TestAppContext) {
    init(cx);
    let fixture = tempfile::Builder::new()
        .prefix("private-drop-directory-67bd")
        .tempdir()
        .unwrap();
    let accepted = fixture.path().join("private-drop-accepted-328a.png");
    let refused = fixture
        .path()
        .join("private-drop-refused-e251.private-suffix");
    for path in [&accepted, &refused] {
        std::fs::write(path, []).unwrap();
    }
    let target = Target::new(
        cx,
        FileDropTarget::new("artwork", LABEL).with_suffixes([".png"]),
    );
    let mut visual = target.show(cx);

    yard_log_capture::capture_logs(|trace| {
        enter(&mut visual, std::slice::from_ref(&accepted));
        visual.simulate_event(FileDropEvent::Exited);
        draw(&mut visual);
        enter(&mut visual, std::slice::from_ref(&accepted));
        submit(&mut visual);
        enter(&mut visual, &[accepted.clone(), refused.clone()]);
        submit(&mut visual);
        assert_eq!(
            target.batches.borrow().as_slice(),
            &[vec![accepted.clone()]]
        );

        let all_groups = trace.groups();
        let groups: Vec<_> = all_groups
            .iter()
            .filter(|group| group.name == "file-drop")
            .collect();
        let expected = [
            ("1", "ok", None),
            ("2", "refused", Some("unsupported-suffix")),
        ];
        assert_eq!(groups.len(), expected.len(), "one group per submission");
        for (group, (files, result, reason)) in groups.into_iter().zip(expected) {
            assert_eq!(group.level, Level::INFO);
            assert_eq!(group.fields.get("files").map(String::as_str), Some(files));
            let mut lines = trace.lines_in(group).into_iter();
            let end = lines.next_back().expect("file-drop completion line");
            assert_eq!(end.level, Level::DEBUG);
            assert_eq!(end.fields.get("result").map(String::as_str), Some(result));
            let reasons: Vec<_> = lines
                .filter_map(|line| {
                    line.fields
                        .get("reason")
                        .cloned()
                        .map(|reason| (line.level, reason))
                })
                .collect();
            assert_eq!(
                reasons,
                reason
                    .map(|reason| (Level::INFO, reason.to_owned()))
                    .into_iter()
                    .collect::<Vec<_>>()
            );
        }

        let hover: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| line.target.starts_with("yard_ui") && line.message.contains("hover"))
            .collect();
        assert!(hover.len() >= 2, "hover must log entering and leaving");
        assert!(hover.iter().all(|line| line.level == Level::TRACE));

        trace.assert_absent(
            &[
                "private-drop-directory-67bd",
                "private-drop-accepted-328a.png",
                "private-drop-refused-e251.private-suffix",
                ".private-suffix",
                accepted.to_str().unwrap(),
                refused.to_str().unwrap(),
            ],
            "private file information in log output",
        );
    });
}
