yard_log_capture::install_before_main!();

use gpui::{
    InteractiveElement, IntoElement, ParentElement, ScrollDelta, ScrollEvent, Styled,
    TestAppContext, UniformListScrollHandle, div, point, px,
};
use std::{cell::RefCell, ops::Range, rc::Rc};
use yard_ui::ScrollList;

struct Rows {
    handle: UniformListScrollHandle,
    ranges: Rc<RefCell<Vec<Range<usize>>>>,
}

impl gpui::Render for Rows {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let ranges = self.ranges.clone();
        div().size_full().child(
            div().debug_selector(|| "LIST".into()).w(px(300.)).child(
                ScrollList::new(
                    "scroll-rows",
                    1000,
                    &self.handle,
                    move |range: Range<usize>, _: &mut gpui::Window, _: &mut gpui::App| {
                        ranges.borrow_mut().push(range.clone());
                        range
                            .map(|ix| {
                                div()
                                    .h(px(20.))
                                    .child(format!("Row {ix}"))
                                    .into_any_element()
                            })
                            .collect()
                    },
                )
                .h(px(200.))
                .w(px(300.)),
            ),
        )
    }
}

#[gpui::test]
fn a_list_logs_rows_drawn_once_per_frame_at_trace_with_the_ranges_fields(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let ranges = Rc::new(RefCell::new(Vec::new()));
    let (_view, cx) = cx.add_window_view(|_, _| Rows {
        handle: UniformListScrollHandle::new(),
        ranges: ranges.clone(),
    });

    yard_log_capture::capture_trace(|trace| {
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });

        let lines = trace.lines();
        let drawn: Vec<_> = lines
            .iter()
            .filter(|line| line.message.contains("rows drawn"))
            .collect();
        assert_eq!(
            drawn.len(),
            1,
            "one `rows drawn` line per drawn frame: {lines:?}"
        );
        let line = drawn[0];
        assert_eq!(
            line.level,
            tracing::Level::TRACE,
            "`rows drawn` is at trace: {line:?}"
        );
        assert!(
            line.fields.get("id").is_some_and(|id| id == "scroll-rows"),
            "`rows drawn` carries the list's id: {line:?}"
        );
        let visible = ranges
            .borrow()
            .last()
            .cloned()
            .expect("the frame asked for rows");
        assert_eq!(
            line.fields.get("first").map(String::as_str),
            Some(visible.start.to_string().as_str()),
            "`rows drawn` carries the range's first row: {line:?} vs {visible:?}"
        );
        assert_eq!(
            line.fields.get("count").map(String::as_str),
            Some(visible.len().to_string().as_str()),
            "`rows drawn` carries the range's row count: {line:?} vs {visible:?}"
        );
        assert!(
            !lines
                .iter()
                .any(|line| line.target.contains("yard_ui") && !line.message.contains("rows drawn")),
            "drawing a list logs nothing else: {lines:?}"
        );
    });

    // A scroll changes the range the next frame's line carries.
    let list = cx.debug_bounds("LIST").expect("the list draws");
    cx.simulate_event(ScrollEvent {
        position: list.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-200.))),
        ..Default::default()
    });
    yard_log_capture::capture_trace(|trace| {
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });

        let lines = trace.lines();
        let drawn: Vec<_> = lines
            .iter()
            .filter(|line| line.message.contains("rows drawn"))
            .collect();
        assert_eq!(
            drawn.len(),
            1,
            "the scrolled frame logs one `rows drawn` line of its own: {lines:?}"
        );
        let line = drawn[0];
        let visible = ranges
            .borrow()
            .last()
            .cloned()
            .expect("the frame asked for rows");
        assert!(visible.start > 0, "the list scrolled: {visible:?}");
        assert!(
            line.fields.get("first").map(String::as_str)
                == Some(visible.start.to_string().as_str())
                && line.fields.get("count").map(String::as_str)
                    == Some(visible.len().to_string().as_str()),
            "`rows drawn` follows the scrolling: {line:?} vs {visible:?}"
        );
    });
}
