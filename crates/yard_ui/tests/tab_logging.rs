//! YARD#165 Item 4: a `tab-click` debug group wraps a tab's Click, like `button-click`.

yard_log_capture::install_before_main!();

use gpui::{IntoElement, ParentElement, Styled, TestAppContext, px, size};
use yard_ui::{Tab, TabBar, v_flex};

struct Page;

impl gpui::Render for Page {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .items_start()
            .child(TabBar::new("bar").tabs(vec![
                Tab::new("notes", "Notes").on_click(|_, _| {
                    tracing::debug!("handled notes");
                }),
                Tab::new("plain", "Plain"),
            ]))
    }
}

#[gpui::test]
fn clicking_a_tab_groups_the_owners_line_in_tab_click(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let window = cx.open_window(size(px(400.), px(200.)), |_, _| Page);
    let mut cx = gpui::VisualTestContext::from_window(window.into(), cx);
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });

    let notes = cx
        .debug_bounds("TAB-notes")
        .expect("notes tab bounds")
        .center();
    let plain = cx
        .debug_bounds("TAB-plain")
        .expect("plain tab bounds")
        .center();

    yard_log_capture::capture_trace(|trace| {
        cx.simulate_click(notes, gpui::Modifiers::default());
        cx.simulate_click(plain, gpui::Modifiers::default());

        let groups = trace.groups();
        let clicks: Vec<_> = groups
            .iter()
            .filter(|group| group.level == tracing::Level::DEBUG && group.name == "tab-click")
            .collect();
        assert_eq!(
            clicks.len(),
            1,
            "only the clickable tab opens a tab-click group: {groups:?}"
        );
        assert!(
            clicks[0]
                .fields
                .get("id")
                .is_some_and(|id| id.contains("notes")),
            "the tab-click group carries the tab's id: {clicks:?}"
        );
        let lines = trace.lines_in(clicks[0]);
        assert!(
            lines
                .iter()
                .any(|line| line.message.contains("handled notes")),
            "the owner's line is inside the tab-click group: {:?}",
            trace.lines()
        );
    });
}
