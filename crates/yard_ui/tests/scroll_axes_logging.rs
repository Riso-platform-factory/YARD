yard_log_capture::install_before_main!();

use gpui::{
    InteractiveElement, ParentElement, ScrollDelta, ScrollEvent, ScrollHandle, Styled,
    TestAppContext, TouchPhase, VisualTestContext, div, point, px, size,
};
use tracing::Level;
use yard_ui::{ScrollArea, ScrollAxes, v_flex};

struct BothArea {
    id: &'static str,
    handle: ScrollHandle,
}

impl gpui::Render for BothArea {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        v_flex().size_full().items_start().child(
            div()
                .debug_selector(|| "AREA".into())
                .w(px(150.))
                .h(px(100.))
                .child(
                    ScrollArea::new(self.id, &self.handle)
                        .axes(ScrollAxes::Both)
                        .w(px(150.))
                        .h(px(100.))
                        .child(div().w(px(500.)).h(px(500.)).flex_none()),
                ),
        )
    }
}

fn draw_a_frame(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

#[gpui::test]
fn scroll_area_wheel_steps_log_trace_only_without_opening_groups(cx: &mut TestAppContext) {
    const SECRET_AREA_ID: &str = "secret-scroll-area-id";

    cx.update(yard_ui::init);
    let handle = ScrollHandle::new();
    let window = cx.open_window(size(px(400.), px(400.)), |_, _| BothArea {
        id: SECRET_AREA_ID,
        handle: handle.clone(),
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    draw_a_frame(&mut cx);
    let area = cx.debug_bounds("AREA").expect("area draws");

    yard_log_capture::capture_logs(|trace| {
        // Horizontal-dominant wheel step.
        cx.simulate_event(ScrollEvent {
            position: area.center(),
            delta: ScrollDelta::Pixels(point(px(-48.), px(-12.))),
            touch_phase: TouchPhase::Moved,
            ..Default::default()
        });
        draw_a_frame(&mut cx);
        assert_eq!(handle.offset(), point(px(-48.), px(0.)));

        // Vertical-dominant wheel step.
        cx.simulate_event(ScrollEvent {
            position: area.center(),
            delta: ScrollDelta::Pixels(point(px(-12.), px(-48.))),
            touch_phase: TouchPhase::Moved,
            ..Default::default()
        });
        draw_a_frame(&mut cx);
        assert_eq!(handle.offset(), point(px(-48.), px(-48.)));

        // Wheel step clamping back to the horizontal start edge.
        cx.simulate_event(ScrollEvent {
            position: area.center(),
            delta: ScrollDelta::Pixels(point(px(10_000.), px(0.))),
            touch_phase: TouchPhase::Moved,
            ..Default::default()
        });
        draw_a_frame(&mut cx);
        assert_eq!(handle.offset(), point(px(0.), px(-48.)));

        // Unconsumed wheel event at the horizontal start edge.
        cx.simulate_event(ScrollEvent {
            position: area.center(),
            delta: ScrollDelta::Pixels(point(px(40.), px(0.))),
            touch_phase: TouchPhase::Moved,
            ..Default::default()
        });
        draw_a_frame(&mut cx);
        assert_eq!(handle.offset(), point(px(0.), px(-48.)));

        let groups = trace.groups();
        let yard_groups: Vec<_> = groups
            .iter()
            .filter(|group| group.target.starts_with("yard_ui"))
            .collect();
        assert!(
            yard_groups.is_empty(),
            "wheel events must not open any lifecycle group: {yard_groups:?}"
        );

        let lines = trace.lines();
        let scroll_lines: Vec<_> = lines
            .iter()
            .filter(|line| line.target.starts_with("yard_ui::scroll"))
            .collect();
        assert!(
            scroll_lines.len() >= 3,
            "each moving wheel step must log at trace (expected >= 3 lines): {scroll_lines:?}"
        );
        assert!(
            scroll_lines
                .iter()
                .all(|line| line.level == Level::TRACE && line.group.is_none()),
            "scroll area wheel lines must be TRACE with no active group: {scroll_lines:?}"
        );

        let non_trace_yard: Vec<_> = lines
            .iter()
            .filter(|line| line.target.starts_with("yard_ui") && line.level != Level::TRACE)
            .collect();
        assert!(
            non_trace_yard.is_empty(),
            "wheel events must not log debug, info, warn, or error from yard_ui: {non_trace_yard:?}"
        );

        let yard_diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.target.contains("yard_ui"))
            .collect();
        assert!(
            yard_diagnostics.is_empty(),
            "wheel events must not write diagnostic log records: {yard_diagnostics:?}"
        );

        trace.assert_absent(
            &[SECRET_AREA_ID],
            "scroll area wheel logs must not leak the application's element id",
        );
    });
}
