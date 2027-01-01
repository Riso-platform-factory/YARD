yard_log_capture::install_before_main!();

use gpui::ParentElement;
use yard_ui::{Headline, HeadlineSize, Label, LabelSize, TextColor, h_flex, v_flex};

// One page drawing a label and a headline, each of which must log one trace
// line per draw.
struct Page;

impl gpui::Render for Page {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        v_flex()
            .child(
                h_flex().child(
                    Label::new("a label")
                        .size(LabelSize::Small)
                        .color(TextColor::Warning),
                ),
            )
            .child(Headline::new("a headline").size(HeadlineSize::Medium))
    }
}

#[gpui::test]
fn drawing_text_logs_one_trace_line_per_element(cx: &mut gpui::TestAppContext) {
    cx.update(yard_ui::init);
    let window = cx.add_window(|_, _| Page);
    let (events, diagnostics) = yard_log_capture::capture_logs(|trace| {
        gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| {
                window.refresh();
                let _ = window.draw(cx);
                let _ = window.draw(cx);
            })
            .unwrap();
        let events: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| line.target.starts_with("yard_ui"))
            .collect();
        let diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.target.starts_with("yard_ui"))
            .collect();
        (events, diagnostics)
    });

    assert_eq!(
        events.len(),
        4,
        "two draws of a label and a headline must log one line each: {events:?}"
    );
    for event in &events {
        assert_eq!(
            event.level,
            tracing::Level::TRACE,
            "a line above trace: {event:?}"
        );
    }
    let label: Vec<_> = events
        .iter()
        .filter(|event| event.fields.get("color").map(String::as_str) == Some("Warning"))
        .collect();
    assert_eq!(
        label.len(),
        2,
        "the label's color must be on its lines: {events:?}"
    );
    assert!(
        label
            .iter()
            .all(|event| event.fields.get("size").map(String::as_str) == Some("Small")),
        "the label's size must be on its lines: {events:?}"
    );
    let headline: Vec<_> = events
        .iter()
        .filter(|event| event.fields.get("size").map(String::as_str) == Some("Medium"))
        .collect();
    assert_eq!(
        headline.len(),
        2,
        "the headline's size must be on its lines: {events:?}"
    );
    assert!(
        diagnostics.is_empty(),
        "a draw must not log to the diagnostic log: {diagnostics:?}"
    );
}
