#[allow(dead_code)]
#[path = "support/menu.rs"]
mod support;

use gpui::{IntoElement, TestAppContext, div, point, px};
use support::Fixture;
use yard_ui::Menu;

yard_log_capture::install_before_main!();

const LABELS: [&str; 2] = ["private-column-781", "private-column-452"];

#[gpui::test]
fn each_check_logs_one_run_without_closing_or_exposing_labels(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    yard_log_capture::capture_logs(|trace| {
        fixture.visual.update(|window, cx| {
            Menu::persistent("columns", window, cx, |menu, _, _| {
                LABELS
                    .into_iter()
                    .fold(menu, |menu, label| menu.check(label, false, |_, _| {}))
            })
            .open(window, cx, point(px(20.), px(20.)));
        });
        fixture.draw();
        for (index, key) in ["enter", "space"].into_iter().enumerate() {
            if index > 0 {
                fixture.key("down");
            }
            fixture.key(key);
            let runs = trace
                .groups()
                .into_iter()
                .filter(|g| g.name == "menu-run")
                .count();
            let closes = trace
                .lines()
                .into_iter()
                .filter(|l| l.message.contains("closed menu"))
                .count();
            assert_eq!(runs, index + 1, "one menu-run per choice");
            assert_eq!(closes, 0, "closed menu before dismissal");
        }
        fixture.key("escape");
        let closes = trace
            .lines()
            .into_iter()
            .filter(|l| l.message.contains("closed menu"))
            .count();
        assert_eq!(closes, 1);
        trace.assert_absent(&LABELS, "menu label leaked");
    });
}
