use gpui::{AppContext, AssetSource};
use std::sync::Arc;
use yard_ui::{Assets, Icon, IconName, IconSize, TextColor};

// One page drawing one icon, which must log one trace line per draw.
struct Page;

impl gpui::Render for Page {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        Icon::new(IconName::Close)
            .size(IconSize::Small)
            .color(TextColor::Warning)
    }
}

#[test]
fn an_icon_draw_logs_one_trace_line_and_a_missing_asset_warns() {
    let mut cx = gpui::HeadlessAppContext::with_asset_source(
        Arc::new(gpui::NoopTextSystem),
        Arc::new(Assets),
    );
    cx.update(yard_ui::init);

    let window = cx
        .open_window(gpui::size(gpui::px(400.), gpui::px(300.)), |_, cx| {
            cx.new(|_| Page)
        })
        .unwrap();

    yard_log_capture::capture_logs(|trace| {
        cx.update_window(window.into(), |_, window, cx| {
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
        assert_eq!(
            events.len(),
            2,
            "two draws of one icon must log one line each: {events:?}"
        );
        for event in &events {
            assert_eq!(
                event.level,
                tracing::Level::TRACE,
                "a line above trace: {event:?}"
            );
            assert_eq!(
                event.fields.get("id").map(String::as_str),
                Some("yard.close"),
                "the icon's name must be on its line: {event:?}"
            );
            assert_eq!(
                event.fields.get("size").map(String::as_str),
                Some("Small"),
                "the icon's size must be on its line: {event:?}"
            );
            assert_eq!(
                event.fields.get("color").map(String::as_str),
                Some("Warning"),
                "the icon's color must be on its line: {event:?}"
            );
        }
        let draw_diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.target.starts_with("yard_ui"))
            .collect();
        assert!(
            draw_diagnostics.is_empty(),
            "a draw must not log to the diagnostic log: {draw_diagnostics:?}"
        );
    });

    yard_log_capture::capture_logs(|trace| {
        assert!(Assets.load("icons/nope.svg").unwrap().is_none());
        let diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.target.starts_with("yard_ui"))
            .collect();
        assert_eq!(
            diagnostics.len(),
            1,
            "a missing asset must log one warning: {diagnostics:?}"
        );
        assert_eq!(
            diagnostics[0].level,
            log::Level::Warn,
            "the line must be a WARN: {:?}",
            diagnostics[0]
        );
        assert!(
            diagnostics[0].message.contains("icons/nope.svg"),
            "the line must name the path: {:?}",
            diagnostics[0]
        );
    });
}
