#[path = "window_bars_support/pages.rs"]
mod pages;
#[path = "page_tabs_support/mod.rs"]
mod support;
mod window_bars_support;
use gpui::TestAppContext;
use pages::*;
use support::*;
use window_bars_support::*;
use yard_test::{capture_trace, press_key};

yard_test::install_before_main!();

#[gpui::test]
fn selecting_and_refused_root_close_log_ids_and_routes(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let (app, window) = app(cx, pages);
        let mut visual = app.visual(cx);
        open(window, cx, "one");
        assert!(
            trace
                .groups()
                .iter()
                .any(|group| group.name == "page-select"
                    && group.level == tracing::Level::INFO
                    && group.fields.get("page").map(String::as_str) == Some("one")
                    && group.fields.get("via").map(String::as_str) == Some("open")),
            "opening must select in a page-select group with page=one via=open"
        );
        open(window, cx, "two");
        select(&mut visual, "one");
        press_key(&mut visual, "ctrl-tab");
        draw(window, cx);
        close(window, cx, "two");
        let groups = trace.groups();
        for via in ["open", "click", "key", "close"] {
            assert!(
                groups.iter().any(|g| g.name == "page-select"
                    && g.level == tracing::Level::INFO
                    && g.fields.get("via").map(String::as_str) == Some(via)
                    && g.fields.contains_key("page")),
                "missing page-select via={via}: {groups:?}"
            );
        }
        assert!(
            groups
                .iter()
                .filter(|g| g.name == "page-close")
                .all(|g| g.fields.contains_key("via"))
        );
        assert!(
            !format!("{groups:?}").contains("Page One"),
            "titles are private"
        );
        // Closing the last page logs DEBUG "root shown" inside `page-close` and opens no `page-select`.
        let group_mark = trace.groups().len();
        close(window, cx, "one");
        let groups = trace.groups();
        let last_close = groups[group_mark..]
            .iter()
            .find(|g| {
                g.name == "page-close" && g.fields.get("page").map(String::as_str) == Some("one")
            })
            .expect("closing last page opens page-close group");
        assert!(
            trace
                .lines_in(last_close)
                .iter()
                .any(|line| line.level == tracing::Level::DEBUG && line.message == "root shown"),
            "closing the last page must log DEBUG \"root shown\" in page-close"
        );
        assert!(
            !groups[group_mark..].iter().any(|g| g.name == "page-select"),
            "closing the last page must not open page-select"
        );

        let mark = trace.lines().len();
        dispatch(&mut visual, "yard::ClosePage");
        draw(window, cx);
        let lines = trace.lines();
        assert!(
            lines[mark..]
                .iter()
                .any(|line| line.level == tracing::Level::INFO && line.message.contains("refus"))
        );
        assert!(
            lines[mark..]
                .iter()
                .all(|line| line.level != tracing::Level::WARN
                    && line.level != tracing::Level::ERROR)
        );
    });
}
