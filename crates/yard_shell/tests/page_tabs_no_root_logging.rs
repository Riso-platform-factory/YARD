//! S47 logging acceptance tests for `yard_shell`: "root shown" debug line, no `page-select` on
//! closing the last page or cycling with no page, and INFO refusal on `ClosePage` with no page.

use gpui::{
    AnyWindowHandle, AppContext, Context, InteractiveElement, IntoElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, div, px, size,
};
use tracing::Level;
use yard_shell::{Bars, ClosePage, Extension, Page};
use yard_test::{capture_logs, press_key};

yard_test::install_before_main!();

#[cfg(target_os = "macos")]
const CLOSE_KEY: &str = "cmd-w";
#[cfg(not(target_os = "macos"))]
const CLOSE_KEY: &str = "ctrl-w";

struct Marker(&'static str);

impl Render for Marker {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let selector = self.0;
        div()
            .id(selector)
            .debug_selector(move || selector.into())
            .size_full()
    }
}

fn draw(window: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn closing_last_page_logs_root_shown_without_page_select_and_refuses_close_with_no_page(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        cx.update(|cx| {
            yard_ui::init(cx);
            yard_shell::bind_default_keys(cx);
            yard_shell::configure_bars(cx, Bars::default());
            yard_shell::set_window_title(cx, "Workspace");
        });
        let ext = cx.update(|cx| {
            let ext = Extension::new(cx, "probe").unwrap();
            ext.register(cx, "probe.root", &[], |_, _, _, cx| {
                cx.new(|_| Marker("root")).into()
            });
            ext.place_root(cx, "root", "probe.root");
            for (id, title, selector) in [
                ("one", "Page One", "page-one"),
                ("two", "Page Two", "page-two"),
            ] {
                ext.register_page(cx, Page::new(id).title(title), move |_, cx| {
                    cx.new(|_| Marker(selector)).into()
                });
            }
            ext
        });
        let task =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        let window: AnyWindowHandle = slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
            .into();
        cx.simulate_window_resize(window, size(px(1200.), px(800.)));
        draw(window, cx);
        let mut visual = VisualTestContext::from_window(window, cx);

        // 1. `cmd-w` / `ctrl-w` and `yard::ClosePage` with no page open refuse with INFO.
        for trigger in ["key", "action"] {
            let g_mark = trace.groups().len();
            let l_mark = trace.lines().len();
            if trigger == "key" {
                press_key(&mut visual, CLOSE_KEY);
            } else {
                visual.dispatch_action(ClosePage);
            }
            draw(window, cx);
            let lines = trace.lines();
            let groups = trace.groups();
            assert!(
                lines[l_mark..].iter().any(|line| line.level == Level::INFO),
                "ClosePage via {trigger} with no page must log an INFO refusal: {:?}",
                &lines[l_mark..]
            );
            assert!(
                lines[l_mark..]
                    .iter()
                    .all(|line| line.level != Level::WARN && line.level != Level::ERROR),
                "ClosePage refusal via {trigger} must not warn or error: {:?}",
                &lines[l_mark..]
            );
            assert!(
                !groups[g_mark..].iter().any(|g| g.name == "page-select"),
                "refused ClosePage via {trigger} must open no page-select group"
            );
        }

        // 2. `ctrl-tab` / `ctrl-shift-tab` with no page open do nothing and open no `page-select`.
        let g_mark = trace.groups().len();
        press_key(&mut visual, "ctrl-tab");
        press_key(&mut visual, "ctrl-shift-tab");
        draw(window, cx);
        assert!(
            !trace.groups()[g_mark..]
                .iter()
                .any(|g| g.name == "page-select"),
            "cycling with no page open must open no page-select group"
        );

        // 3. Open two pages, switch via key and click, close one -> `page-select` keeps its fields.
        window
            .update(cx, |_, window, cx| {
                ext.open_page(window, cx, "one");
                ext.open_page(window, cx, "two");
            })
            .unwrap();
        draw(window, cx);
        press_key(&mut visual, "ctrl-tab");
        draw(window, cx);
        let tab = visual.debug_bounds("page-tab:two").expect("page-tab:two");
        visual.simulate_click(tab.center(), Default::default());
        draw(window, cx);
        window
            .update(cx, |_, window, cx| ext.close_page(window, cx, "two"))
            .unwrap();
        draw(window, cx);
        let groups = trace.groups();
        for via in ["open", "key", "click", "close"] {
            assert!(
                groups.iter().any(|g| g.name == "page-select"
                    && g.level == Level::INFO
                    && g.fields.get("via").map(String::as_str) == Some(via)
                    && g.fields.contains_key("page")),
                "missing page-select via={via}: {groups:?}"
            );
        }

        // 4. Closing the last page logs DEBUG "root shown" inside `page-close` and opens NO `page-select`.
        let g_mark = trace.groups().len();
        window
            .update(cx, |_, window, cx| ext.close_page(window, cx, "one"))
            .unwrap();
        draw(window, cx);
        let groups = trace.groups();
        let new_groups = &groups[g_mark..];
        let close_group = new_groups
            .iter()
            .find(|g| {
                g.name == "page-close"
                    && g.level == Level::INFO
                    && g.fields.get("page").map(String::as_str) == Some("one")
            })
            .unwrap_or_else(|| panic!("missing page-close group: {new_groups:?}"));
        let close_lines = trace.lines_in(close_group);
        assert!(
            close_lines
                .iter()
                .any(|line| line.level == Level::DEBUG && line.message == "root shown"),
            "closing the last page must log DEBUG \"root shown\" in page-close: {close_lines:?}"
        );
        assert!(
            !new_groups.iter().any(|g| g.name == "page-select"),
            "closing the last page must open no page-select group: {new_groups:?}"
        );

        assert!(trace.warnings().is_empty(), "{:?}", trace.warnings());
        trace.assert_no_errors();
    });
}
