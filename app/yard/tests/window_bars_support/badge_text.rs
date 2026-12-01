use super::with_badge;
use crate::window_bars_support::{Probe, TextRecorder};
use gpui::{HeadlessAppContext, px, size};
use std::sync::Arc;
use yard_app::Bars;

#[test]
fn badge_text_shows_exact_counts_up_to_99_and_caps_larger_counts() {
    let mut actual = Vec::new();
    for count in [3, 42, 99, 100, 123] {
        // Fresh text system for each count so a cached string cannot hide it.
        let text = Arc::new(TextRecorder::default());
        let mut cx = HeadlessAppContext::new(text.clone());
        cx.update(|cx| {
            yard_ui::init(cx);
            yard_shell::init(cx);
            yard_shell::configure_bars(cx, Bars::default());
            let ext = yard_shell::Extension::new(cx, "probe").unwrap();
            with_badge(cx, &ext);
            cx.global::<Probe>()
                .0
                .clone()
                .set_view_badge(cx, "explorer", Some(count));
        });
        let window = cx
            .open_window(size(px(1200.), px(900.)), yard_shell::new_shell)
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        let lines = text.lines.lock().unwrap();
        let badge: Vec<_> = lines
            .iter()
            .filter(|line| line.starts_with(|c: char| c.is_ascii_digit()))
            .cloned()
            .collect();
        actual.push((count, badge));
    }
    assert_eq!(
        actual,
        [
            (3, vec!["3".to_owned()]),
            (42, vec!["42".to_owned()]),
            (99, vec!["99".to_owned()]),
            (100, vec!["99+".to_owned()]),
            (123, vec!["99+".to_owned()])
        ]
    );
}
