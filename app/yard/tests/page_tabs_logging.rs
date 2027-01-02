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

fn keyboard_selection(cx: &mut TestAppContext, key: &str) {
    capture_trace(|trace| {
        fn fixture(cx: &mut gpui::App, ext: &yard_shell::Extension) {
            counted_root(cx, ext);
            register_page(cx, ext, "one", "Page One");
            register_page(cx, ext, "two", "Page Two");
        }
        let (app, window) = app(cx, fixture);
        let mut visual = app.visual(cx);
        open(window, cx, "one");
        open(window, cx, "two");
        let focus = focus_of(window, cx, "two");
        visual.update(|window, cx| focus.focus(window, cx));
        press_key(&mut visual, "f6");
        draw(window, cx);
        let mark = trace.groups().len();
        press_key(&mut visual, key);
        draw(window, cx);
        let groups = trace.groups();
        let selections: Vec<_> = groups[mark..]
            .iter()
            .filter(|group| group.name == "page-select")
            .collect();
        assert!(
            !selections.is_empty(),
            "{key} in the tab list must select a page"
        );
        assert!(
            selections
                .iter()
                .all(|group| group.level == tracing::Level::INFO
                    && group.fields.get("via").map(String::as_str) == Some("key")
                    && group.fields.contains_key("page")),
            "{key} must log page-select via=key: {selections:?}"
        );
    });
}
#[gpui::test]
fn tab_list_left_selects_via_key(cx: &mut TestAppContext) {
    keyboard_selection(cx, "left");
}
#[gpui::test]
fn tab_list_enter_selects_via_key(cx: &mut TestAppContext) {
    keyboard_selection(cx, "enter");
}
#[gpui::test]
fn tab_list_space_selects_via_key(cx: &mut TestAppContext) {
    keyboard_selection(cx, "space");
}
