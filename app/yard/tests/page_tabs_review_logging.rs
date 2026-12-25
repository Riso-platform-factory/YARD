#[path = "window_bars_support/pages.rs"]
mod pages;
mod window_bars_support;
use gpui::TestAppContext;
use pages::*;
use window_bars_support::*;
use yard_test::{capture_trace, press_key};

yard_test::install_before_main!();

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
