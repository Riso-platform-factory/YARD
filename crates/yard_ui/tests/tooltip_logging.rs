yard_log_capture::install_before_main!();

use gpui::{
    InteractiveElement, KeyBinding, Modifiers, ParentElement, Styled, TestAppContext,
    VisualTestContext, div, px, size,
};
use std::time::Duration;
use yard_ui::{Button, Tooltip, v_flex};

gpui::actions!(tooltip_logging_test, [Quit]);

#[cfg(target_os = "macos")]
const QUIT_KEYS: &str = "cmd-q";
#[cfg(not(target_os = "macos"))]
const QUIT_KEYS: &str = "ctrl-q";

// The keys' text as Zed's `text_for_keystroke` writes it on this OS.
#[cfg(target_os = "macos")]
const QUIT_TEXT: &str = "Command-Q";
#[cfg(not(target_os = "macos"))]
const QUIT_TEXT: &str = "Ctrl-Q";

struct Page;

impl gpui::Render for Page {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        v_flex().size_full().child(
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .debug_selector(|| "QUIT".into())
                .child(
                    Button::new("quit", "Quit")
                        .tooltip(Tooltip::for_action("Quit the gallery", &Quit)),
                ),
        )
    }
}

// A window of a known size: 400px wide, 600px tall.
fn open_test_window(
    view: impl gpui::Render + 'static,
    cx: &mut TestAppContext,
) -> VisualTestContext {
    let window = cx.open_window(size(px(400.), px(600.)), |_, _| view);
    VisualTestContext::from_window(window.into(), cx)
}

// Draws a frame so `debug_bounds` sees the painted elements.
fn draw_a_frame(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

#[gpui::test]
fn resting_the_pointer_logs_nothing_and_the_shown_tooltip_logs_one_group_with_its_fields(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    cx.update(|cx| {
        cx.bind_keys([KeyBinding::new(QUIT_KEYS, Quit, None)]);
    });
    let mut cx = open_test_window(Page, cx);
    draw_a_frame(&mut cx);
    let rest = cx.debug_bounds("QUIT").expect("the button draws").center();

    yard_log_capture::capture_trace(|trace| {
        cx.simulate_mouse_move(rest, None, Modifiers::default());

        let groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| {
                group.target.starts_with("yard_ui") && group.level <= tracing::Level::DEBUG
            })
            .collect();
        let lines: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| {
                line.target.starts_with("yard_ui") && line.level <= tracing::Level::DEBUG
            })
            .collect();
        assert!(
            groups.is_empty() && lines.is_empty(),
            "a move over a tooltip'd element logs nothing at DEBUG or above: {groups:?} {lines:?}"
        );
    });

    yard_log_capture::capture_trace(|trace| {
        cx.executor().advance_clock(Duration::from_millis(600));
        cx.run_until_parked();
        draw_a_frame(&mut cx);

        let all_groups = trace.groups();
        let groups: Vec<_> = all_groups
            .iter()
            .filter(|group| group.level == tracing::Level::INFO && group.name == "tooltip-show")
            .collect();
        assert_eq!(
            groups.len(),
            1,
            "showing the tooltip opens one `tooltip-show` group: {all_groups:?}"
        );
        assert!(
            groups[0]
                .fields
                .get("title")
                .is_some_and(|title| title.contains("Quit the gallery")),
            "the group carries the title: {:?}",
            groups[0]
        );
        let all_lines = trace.lines();
        let built: Vec<_> = all_lines
            .iter()
            .filter(|line| line.message.contains("tooltip built"))
            .collect();
        assert_eq!(built.len(), 1, "one `tooltip built` line: {all_lines:?}");
        assert_eq!(
            built[0].group,
            Some(groups[0].id),
            "the built line sits inside the group: {:?}",
            built[0]
        );
        assert!(
            built[0].level == tracing::Level::DEBUG
                && built[0].target.starts_with("yard_ui")
                && built[0]
                    .fields
                    .get("keys")
                    .is_some_and(|keys| keys.contains(QUIT_TEXT)),
            "the line is a yard_ui DEBUG naming the bound keys: {:?}",
            built[0]
        );
        assert_eq!(
            built[0].fields.get("meta").map(String::as_str),
            Some("false"),
            "the line says the tooltip has no detail line: {:?}",
            built[0]
        );
    });
}
