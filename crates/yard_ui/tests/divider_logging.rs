yard_log_capture::install_before_main!();

use gpui::{ParentElement, Styled, px};
use yard_ui::{Divider, DividerColor, h_flex, v_flex};

// One page drawing a divider of each direction, style, and color, each of
// which must log one trace line per draw.
struct Page;

impl gpui::Render for Page {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        v_flex()
            .w(px(200.))
            .child(Divider::horizontal().color(DividerColor::Border))
            .child(
                h_flex()
                    .h(px(80.))
                    .child(Divider::vertical_dashed().color(DividerColor::BorderFaded)),
            )
            .child(Divider::horizontal_dashed().color(DividerColor::BorderVariant))
    }
}

#[gpui::test]
fn drawing_dividers_logs_one_trace_line_per_draw(cx: &mut gpui::TestAppContext) {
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
        6,
        "two draws of three dividers must log one line each: {events:?}"
    );
    for event in &events {
        assert_eq!(
            event.level,
            tracing::Level::TRACE,
            "a line above trace: {event:?}"
        );
    }

    let solid: Vec<_> = events
        .iter()
        .filter(|event| {
            event.fields.get("direction").map(String::as_str) == Some("Horizontal")
                && event.fields.get("style").map(String::as_str) == Some("Solid")
        })
        .collect();
    assert_eq!(
        solid.len(),
        2,
        "the solid horizontal divider must log once per draw: {events:?}"
    );
    for event in solid {
        let color = event.fields.get("color").map(String::as_str);
        assert_eq!(
            color,
            Some("Border"),
            "its color must be Border on its line: {event:?}"
        );
    }

    let vertical: Vec<_> = events
        .iter()
        .filter(|event| event.fields.get("direction").map(String::as_str) == Some("Vertical"))
        .collect();
    assert_eq!(
        vertical.len(),
        2,
        "the vertical divider must log once per draw: {events:?}"
    );
    for event in vertical {
        assert_eq!(
            event.fields.get("style").map(String::as_str),
            Some("Dashed"),
            "its style must be on its line: {event:?}"
        );
        assert_eq!(
            event.fields.get("color").map(String::as_str),
            Some("BorderFaded"),
            "its color must be on its line: {event:?}"
        );
    }

    let dashed: Vec<_> = events
        .iter()
        .filter(|event| {
            event.fields.get("direction").map(String::as_str) == Some("Horizontal")
                && event.fields.get("style").map(String::as_str) == Some("Dashed")
        })
        .collect();
    assert_eq!(
        dashed.len(),
        2,
        "the horizontal dashed divider must log once per draw: {events:?}"
    );
    for event in dashed {
        assert_eq!(
            event.fields.get("color").map(String::as_str),
            Some("BorderVariant"),
            "its color must be on its line: {event:?}"
        );
    }

    assert!(
        diagnostics.is_empty(),
        "a draw must not log to the diagnostic log: {diagnostics:?}"
    );
}
