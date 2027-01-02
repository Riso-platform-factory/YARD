// Alone in this binary so other tests cannot race on the pointer selection callsites.
#[allow(dead_code)]
#[path = "support/text_area.rs"]
mod text_area_support;

use gpui::{Modifiers, MouseButton, MouseDownEvent, TestAppContext};
use tracing::Level;
yard_log_capture::install_before_main!();
use yard_ui::TextArea;

const TEXT: &str = "privateAlpha privateBeta";

#[gpui::test]
fn word_drag_traces_only_start_and_extension_without_text(cx: &mut TestAppContext) {
    let mut f = text_area_support::Fixture::new(cx, 480., Some(3), false);
    f.cx.simulate_input(TEXT);
    f.draw();
    let start = f.bounds(2..3).center();
    let end = f.bounds(16..17).center();
    yard_log_capture::capture_logs(|trace| {
        f.cx.simulate_event(MouseDownEvent {
            position: start,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        f.cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        f.cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        assert_eq!(f.read(TextArea::selection), 0..TEXT.len());
        assert_eq!(
            trace
                .lines()
                .iter()
                .filter(|line| line.target == "yard_ui::text_input::editing")
                .map(|line| (line.level, line.message.clone()))
                .collect::<Vec<_>>(),
            [
                (Level::TRACE, "starting pointer selection".to_owned()),
                (Level::TRACE, "extending pointer selection".to_owned()),
            ]
        );
        trace.assert_absent(
            &TEXT.split_whitespace().collect::<Vec<_>>(),
            "pointer selection privacy",
        );
    });
}
