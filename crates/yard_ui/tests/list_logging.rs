yard_log_capture::install_before_main!();

use gpui::{InteractiveElement, ParentElement, Styled, TestAppContext, div};
use yard_ui::{Label, List, ListHeader, ListItem, ListSeparator, v_flex};

struct Page;

impl gpui::Render for Page {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        v_flex().size_full().child(
            List::new()
                .header(ListHeader::new("Section"))
                .child(
                    div().debug_selector(|| "PICK".into()).child(
                        ListItem::new("pick")
                            .child(Label::new("Pick"))
                            .on_click(|_, _| {
                                tracing::debug!("handled pick");
                            }),
                    ),
                )
                .child(ListSeparator)
                .child(
                    div().debug_selector(|| "LOCKED".into()).child(
                        ListItem::new("locked")
                            .disabled(true)
                            .child(Label::new("Locked"))
                            .on_click(|_, _| {
                                tracing::debug!("handled locked");
                            }),
                    ),
                ),
        )
    }
}

#[gpui::test]
fn a_draw_logs_nothing_and_each_click_opens_a_group_around_the_owners_line(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    let (_page, cx) = cx.add_window_view(|_, _| Page);

    yard_log_capture::capture_trace(|trace| {
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });

        let lines = trace.lines();
        assert!(
            !lines
                .iter()
                .any(|line| line.target.contains("yard_ui::list")),
            "drawing a list, a header, items, and a separator logs nothing: {lines:?}"
        );
        let groups = trace.groups();
        assert!(
            !groups
                .iter()
                .any(|group| group.name.contains("list-item-click")),
            "drawing opens no click group: {groups:?}"
        );
    });

    let pick = cx
        .debug_bounds("PICK")
        .expect("the enabled item's bounds")
        .center();
    let locked = cx
        .debug_bounds("LOCKED")
        .expect("the disabled item's bounds")
        .center();
    yard_log_capture::capture_trace(|trace| {
        cx.simulate_click(pick, gpui::Modifiers::default());
        cx.simulate_click(pick, gpui::Modifiers::default());
        cx.simulate_click(locked, gpui::Modifiers::default());

        let groups = trace.groups();
        let clicks: Vec<_> = groups
            .iter()
            .filter(|group| group.level == tracing::Level::DEBUG && group.name == "list-item-click")
            .collect();
        assert_eq!(
            clicks.len(),
            2,
            "each click on the enabled item opens one group: {groups:?}"
        );
        assert!(
            clicks
                .iter()
                .all(|group| { group.fields.get("id").is_some_and(|id| id.contains("pick")) }),
            "each click group carries the item's id: {clicks:?}"
        );
        let lines = trace.lines();
        let handled: Vec<_> = clicks
            .iter()
            .flat_map(|group| trace.lines_in(group))
            .filter(|line| line.message.contains("handled pick"))
            .collect();
        assert_eq!(
            handled.len(),
            2,
            "the owner's line is inside each click group: {lines:?}"
        );
        assert!(
            !lines
                .iter()
                .any(|line| line.message.contains("handled locked")),
            "a disabled item's handler never runs: {lines:?}"
        );
        assert!(
            !groups.iter().any(|group| {
                group.name.contains("list-item-click")
                    && group
                        .fields
                        .get("id")
                        .is_some_and(|id| id.contains("locked"))
            }),
            "a disabled item opens no click group: {groups:?}"
        );
    });
}
