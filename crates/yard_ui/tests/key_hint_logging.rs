yard_log_capture::install_before_main!();

use gpui::{InteractiveElement, KeyBinding, ParentElement, Styled};
use yard_ui::{KeyHint, v_flex};

gpui::actions!(key_hint_test, [ToggleZoom]);

struct Page;

impl gpui::Render for Page {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        v_flex()
            .size_full()
            .key_context("Shell")
            .child(KeyHint::for_action(&ToggleZoom, cx))
    }
}

#[gpui::test]
fn drawing_a_hint_logs_no_group_and_no_line_at_debug_or_above(cx: &mut gpui::TestAppContext) {
    cx.update(yard_ui::init);
    cx.update(|cx| {
        cx.bind_keys([KeyBinding::new("shift-escape", ToggleZoom, Some("Shell"))]);
    });
    let window = cx.add_window(|_, _| Page);

    // Two draws: the second resolves the binding against the first frame's
    // keymap state, so the resolution path itself is exercised.
    yard_log_capture::capture_trace(|trace| {
        gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| {
                window.refresh();
                let _ = window.draw(cx);
                let _ = window.draw(cx);
            })
            .unwrap();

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
            "a hint reads the keymap and changes nothing: {groups:?} {lines:?}"
        );
    });
}
