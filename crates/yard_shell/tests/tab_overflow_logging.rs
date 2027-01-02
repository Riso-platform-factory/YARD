#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{
    AppContext, InteractiveElement, IntoElement, ScrollDelta, ScrollEvent, Styled, TestAppContext,
    point, px,
};
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn lines_with(trace: &yard_log_capture::Trace, text: &str) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell"],
            min_level: tracing::Level::TRACE,
            group: trace_text::GroupFormat::NAME,
            fields: trace_text::FieldFormat::KEEP,
            message_quotes: trace_text::Quotes::Keep,
            records: None,
        },
    )
    .into_iter()
    .filter(|line| line.contains(text))
    .collect()
}

fn diag_errors(trace: &yard_log_capture::Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard_shell") && record.level == log::Level::Error
        })
        .map(|record| record.message)
        .collect()
}

// The window is narrow: twenty `tNN` tabs cannot fit in its width.
const WINDOW_WIDTH: f32 = 480.;
const TABS: [&str; 20] = [
    "t01", "t02", "t03", "t04", "t05", "t06", "t07", "t08", "t09", "t10", "t11", "t12", "t13",
    "t14", "t15", "t16", "t17", "t18", "t19", "t20",
];

// A card fills the zone its container gives it, found as `CARD-<node>`.
struct Card {
    node: String,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
    }
}

fn draw(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn open_and_draw(app: &mut TestAppContext) -> gpui::WindowHandle<shell::Shell> {
    let window = {
        let __yard_open =
            app.update(|cx| cx.open_window(gpui::WindowOptions::default(), shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        app.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        app.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    app.simulate_window_resize(window.into(), gpui::size(px(WINDOW_WIDTH), px(360.)));
    draw(window, app);
    window
}

// A tabs container over twenty cards, placed before the window opens so they
// are the default layout; the cards' tabs are `TAB-<node>`.
fn setup(app: &mut TestAppContext) -> shell::Extension {
    app.update(|cx| {
        yard_ui::init(cx);
        let host = shell::Extension::new(cx, "tour").unwrap();
        host.register(cx, "tour.card", &[], |node, _, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
            })
            .into()
        });
        host.place_root(cx, "tabs", "yard.tabs");
        for node in TABS {
            host.place(cx, node, "tour.card", "tabs", "children");
        }
        host
    })
}

fn selected(visual: &mut gpui::VisualTestContext) -> Option<String> {
    visual.update(|window, cx| shell::selected_tab(window, cx, "tabs").map(|node| node.to_string()))
}

fn click(visual: &mut gpui::VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
}

#[gpui::test]
fn tab_scrolled_into_view_is_logged_once_and_only_when_the_row_moves(cx: &mut TestAppContext) {
    let (lines, scrolled, errs) = yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let _host = setup(&mut app);
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        // Selecting a tab that is in view does not move the row.
        click(&mut visual, "TAB-t02");
        draw(window, &mut app);
        assert_eq!(selected(&mut visual).as_deref(), Some("t02"));
        assert!(
            lines_with(trace, "tab scrolled into view").is_empty(),
            "no `tab scrolled into view` while the row does not move: {:?}",
            lines_with(trace, "tab scrolled into view")
        );
        // Select t20 through the container's focus: the row moves to show it.
        click(&mut visual, "CARD-t02");
        draw(window, &mut app);
        for _ in 1..TABS.len() - 1 {
            visual.dispatch_action(shell::SelectNextTab);
        }
        draw(window, &mut app);
        assert_eq!(selected(&mut visual).as_deref(), Some("t20"));
        // Selecting t19, in view once t20 is shown, does not move the row.
        click(&mut visual, "TAB-t19");
        draw(window, &mut app);
        assert_eq!(selected(&mut visual).as_deref(), Some("t19"));
        assert!(
            lines_with(trace, "tab bar scrolled").is_empty(),
            "scrolls into view are not scrolls by the user: {:?}",
            lines_with(trace, "tab bar scrolled")
        );
        // The wheel over the bar is the user's scroll.
        let over = visual
            .debug_bounds("TAB-t19")
            .expect("t19's tab draws")
            .center();
        visual.simulate_event(ScrollEvent {
            position: over,
            delta: ScrollDelta::Pixels(point(px(40.), px(0.))),
            ..Default::default()
        });
        draw(window, &mut app);
        assert!(
            !lines_with(trace, "tab bar scrolled").is_empty(),
            "the wheel over the bar logs `tab bar scrolled`"
        );
        let all_lines = trace_text::collect_lines(
            trace,
            &trace_text::LineOptions {
                targets: &["yard_shell"],
                min_level: tracing::Level::TRACE,
                group: trace_text::GroupFormat::NAME,
                fields: trace_text::FieldFormat::KEEP,
                message_quotes: trace_text::Quotes::Keep,
                records: None,
            },
        );
        let scrolled = lines_with(trace, "tab bar scrolled");
        let errs = diag_errors(trace);
        (all_lines, scrolled, errs)
    });
    let into_view: Vec<&String> = lines
        .iter()
        .filter(|line| line.contains("tab scrolled into view"))
        .collect();
    // `dispatch_action` draws a frame after each action, as the app does
    // between key presses: each step that moves the row logs one line.
    assert!(
        !into_view.is_empty(),
        "a step that moves the row logs `tab scrolled into view`: {lines:#?}"
    );
    assert!(
        into_view
            .iter()
            .all(|line| line.contains("DEBUG") && line.contains("tabs=tabs")),
        "every `tab scrolled into view` is a debug naming the container: {into_view:?}"
    );
    let nodes: Vec<&str> = into_view
        .iter()
        .map(|line| {
            line.split_whitespace()
                .filter_map(|field| field.strip_prefix("node="))
                .next_back()
                .unwrap_or_else(|| panic!("`tab scrolled into view` names a tab: {line}"))
        })
        .collect();
    let order: Vec<usize> = nodes
        .iter()
        .map(|node| {
            TABS[2..]
                .iter()
                .position(|tab| tab == node)
                .unwrap_or_else(|| panic!("{node} is a tab the stepping went to"))
        })
        .collect();
    assert!(
        order.windows(2).all(|pair| pair[0] < pair[1]),
        "the lines' nodes are the tabs in the order they were stepped to: {nodes:?}"
    );
    assert!(
        into_view.last().unwrap().contains("node=t20"),
        "the last `tab scrolled into view` names t20: {}",
        into_view.last().unwrap()
    );
    assert!(
        scrolled.iter().all(|line| line.contains("TRACE")),
        "`tab bar scrolled` is a trace: {scrolled:?}"
    );
    assert!(
        scrolled
            .iter()
            .all(|line| line.contains("tabs=tabs") && line.contains("offset=")),
        "`tab bar scrolled` names the container and the offset: {scrolled:?}"
    );
    assert!(errs.is_empty(), "{errs:?}");
}
