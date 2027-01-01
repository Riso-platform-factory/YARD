#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, IntoElement, Styled, TestAppContext};
use std::{cell::RefCell, rc::Rc};

yard_log_capture::install_before_main!();

type Shown = Rc<RefCell<Vec<(String, gpui::Bounds<gpui::Pixels>)>>>;

struct Card {
    node: String,
    shown: Shown,
}
impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        let shown = self.shown.clone();
        gpui::canvas(
            move |bounds, _, _| shown.borrow_mut().push((node, bounds)),
            |_, _, _, _| {},
        )
        .size_full()
    }
}

fn draw(window: gpui::WindowHandle<yard_shell::Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn collect_lines(trace: &yard_log_capture::Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell::shell"],
            min_level: tracing::Level::DEBUG,
            group: trace_text::GroupFormat::NAME,
            fields: trace_text::FieldFormat::KEEP,
            message_quotes: trace_text::Quotes::Keep,
            records: None,
        },
    )
}

#[gpui::test]
fn tabs_keep_their_views_and_log_only_selection_changes(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let shown = Rc::new(RefCell::new(Vec::new()));
    let views = Rc::new(RefCell::new(Vec::new()));
    let lines = yard_log_capture::capture_trace(|trace| {
        cx.update(|cx| {
            let host = yard_shell::Extension::new(cx, "tour").unwrap();
            let guest = yard_shell::Extension::new(cx, "guest").unwrap();
            let shown = shown.clone();
            let views = views.clone();
            host.register(cx, "tour.card", &[], move |node, slots, _, cx| {
                assert!(slots.nodes("children").is_empty());
                let view: gpui::AnyView = cx
                    .new(|_| Card {
                        node: node.to_string(),
                        shown: shown.clone(),
                    })
                    .into();
                views.borrow_mut().push(view.downgrade());
                view
            });
            // A different extension can place the built-in without registering it.
            guest.place_root(cx, "root", "yard.tabs");
            host.place(cx, "missing", "tour.missing", "root", "children");
            host.place(cx, "hidden", "tour.card", "missing", "children");
            host.place(cx, "wrong-slot", "tour.card", "root", "side");
            for node in ["a", "b", "c"] {
                host.place(cx, node, "tour.card", "root", "children");
            }
        });
        let window = {
            let __yard_open = cx
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
            let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let __yard_out = __yard_slot.clone();
            cx.update(|__yard_cx| {
                __yard_cx
                    .spawn(async move |_| {
                        *__yard_out.borrow_mut() = Some(__yard_open.await);
                    })
                    .detach();
            });
            cx.run_until_parked();
            __yard_slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        cx.simulate_window_resize(window.into(), gpui::size(gpui::px(640.), gpui::px(480.)));
        shown.borrow_mut().clear();
        draw(window, cx);
        assert_eq!(views.borrow().len(), 3);
        let first = views.borrow()[0].upgrade().unwrap().entity_id();
        assert_eq!(shown.borrow().last().unwrap().0, "a");
        assert!(shown.borrow().iter().all(|(node, _)| node == "a"));
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        let tab_bounds = visual.debug_bounds("TAB-a").expect("first tab is rendered");
        let child_bounds = shown.borrow().last().unwrap().1;
        assert_eq!(child_bounds.size.width, gpui::px(640.));
        assert_eq!(child_bounds.origin.y, tab_bounds.bottom());
        assert_eq!(child_bounds.bottom(), gpui::px(480.));
        for (selector, node) in [("TAB-b", "b"), ("TAB-c", "c"), ("TAB-a", "a")] {
            let bounds = visual.debug_bounds(selector).expect("tab is rendered");
            visual.simulate_click(bounds.center(), Default::default());
            shown.borrow_mut().clear();
            draw(window, cx);
            assert!(!shown.borrow().is_empty());
            assert!(shown.borrow().iter().all(|(shown, _)| shown == node));
            assert!(views.borrow().iter().all(|view| view.upgrade().is_some()));
        }
        assert_eq!(views.borrow()[0].upgrade().unwrap().entity_id(), first);
        let before = collect_lines(trace);
        let bounds = visual.debug_bounds("TAB-a").unwrap();
        visual.simulate_click(bounds.center(), Default::default());
        assert_eq!(collect_lines(trace), before);
        assert_eq!(views.borrow().len(), 3, "switching must not create views");

        let mut nested = cx.new_app();
        nested.update(yard_ui::init);
        nested.update(|cx| {
            let host = yard_shell::Extension::new(cx, "tour").unwrap();
            let shown = shown.clone();
            host.register(cx, "tour.card", &[], move |node, _, _, cx| {
                cx.new(|_| Card {
                    node: node.to_string(),
                    shown: shown.clone(),
                })
                .into()
            });
            host.place_root(cx, "split", "yard.row");
            host.place(cx, "left", "tour.card", "split", "children");
            host.place(cx, "right", "yard.tabs", "split", "children");
            host.place(cx, "b", "tour.card", "right", "children");
            host.place(cx, "c", "tour.card", "right", "children");
        });
        let window = {
            let __yard_open = nested
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
            let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let __yard_out = __yard_slot.clone();
            nested.update(|__yard_cx| {
                __yard_cx
                    .spawn(async move |_| {
                        *__yard_out.borrow_mut() = Some(__yard_open.await);
                    })
                    .detach();
            });
            nested.run_until_parked();
            __yard_slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &nested);
        for width in [640., 800.] {
            nested
                .simulate_window_resize(window.into(), gpui::size(gpui::px(width), gpui::px(480.)));
            shown.borrow_mut().clear();
            draw(window, &mut nested);
            let shown = shown.borrow();
            assert!(shown.iter().all(|(node, _)| node == "left" || node == "b"));
            let bounds = shown.iter().find(|(node, _)| node == "b").unwrap().1;
            assert_eq!(bounds.origin.x, gpui::px(width / 2.));
            assert_eq!(bounds.size.width, gpui::px(width / 2.));
            assert_eq!(bounds.bottom(), gpui::px(480.));
        }
        let bounds = visual.debug_bounds("TAB-c").unwrap();
        visual.simulate_click(bounds.center(), Default::default());
        shown.borrow_mut().clear();
        draw(window, &mut nested);
        assert!(
            shown
                .borrow()
                .iter()
                .all(|(node, _)| node == "left" || node == "c")
        );
        assert!(shown.borrow().iter().any(|(node, _)| node == "c"));

        let mut empty = cx.new_app();
        empty.update(yard_ui::init);
        empty.update(|cx| {
            yard_shell::Extension::new(cx, "guest")
                .unwrap()
                .place_root(cx, "empty", "yard.tabs");
        });
        let window = {
            let __yard_open = empty
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
            let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let __yard_out = __yard_slot.clone();
            empty.update(|__yard_cx| {
                __yard_cx
                    .spawn(async move |_| {
                        *__yard_out.borrow_mut() = Some(__yard_open.await);
                    })
                    .detach();
            });
            empty.run_until_parked();
            __yard_slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        draw(window, &mut empty);
        collect_lines(trace)
    });
    let created: Vec<_> = lines
        .iter()
        .filter(|line| line.contains("tabs created"))
        .map(String::as_str)
        .collect();
    assert_eq!(
        created,
        [
            "component-create component=yard.tabs extension=guest node=root: DEBUG message=tabs created tabs=3",
            "component-create component=yard.tabs extension=tour node=right: DEBUG message=tabs created tabs=2",
            "component-create component=yard.tabs extension=guest node=empty: DEBUG message=tabs created tabs=0",
        ]
    );
    let selected: Vec<_> = lines
        .iter()
        .filter(|line| line.contains("tab selected"))
        .map(String::as_str)
        .collect();
    assert_eq!(
        selected,
        [
            "tab-click id=b: DEBUG message=tab selected tab=b tabs=root",
            "tab-click id=c: DEBUG message=tab selected tab=c tabs=root",
            "tab-click id=a: DEBUG message=tab selected tab=a tabs=root",
            "tab-click id=c: DEBUG message=tab selected tab=c tabs=right",
        ]
    );
}
