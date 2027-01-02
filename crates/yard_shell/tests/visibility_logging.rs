#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, IntoElement, Styled, TestAppContext};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use yard_log_capture::Trace;

yard_log_capture::install_before_main!();

fn collect_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell", "yard_layout"],
            min_level: tracing::Level::DEBUG,
            group: trace_text::GroupFormat::NAME_STRIP_ALL,
            fields: trace_text::FieldFormat::STRIP_ALL,
            message_quotes: trace_text::Quotes::Keep,
            records: Some(trace_text::RecordFilter {
                targets: &["yard_shell"],
                min_level: log::Level::Trace,
                levels: trace_text::RecordLevels::AssertError,
                message_quotes: trace_text::Quotes::Keep,
            }),
        },
    )
}

type Shown = Rc<RefCell<Vec<(String, gpui::Bounds<gpui::Pixels>)>>>;
struct Card {
    node: String,
    shown: Shown,
    slots: yard_shell::Slots,
}
impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        use gpui::ParentElement;
        let node = self.node.clone();
        let shown = self.shown.clone();
        gpui::div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                gpui::canvas(
                    move |bounds, _, _| shown.borrow_mut().push((node, bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(self.slots.views("body"))
    }
}

fn draw(window: gpui::WindowHandle<yard_shell::Shell>, cx: &mut TestAppContext, shown: &Shown) {
    shown.borrow_mut().clear();
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn widths(shown: &Shown, expected: &[(&str, f32)]) {
    let shown = shown.borrow();
    assert_eq!(shown.len(), expected.len(), "{shown:?}");
    for ((node, bounds), (expected_node, width)) in shown.iter().zip(expected) {
        assert_eq!(node, expected_node);
        assert_eq!(bounds.size.width, gpui::px(*width));
    }
}

fn shown_nodes(shown: &Shown) -> Vec<String> {
    shown
        .borrow()
        .iter()
        .map(|(node, _)| node.clone())
        .collect()
}

fn register(cx: &mut gpui::App, ext: &yard_shell::Extension, shown: &Shown) {
    let shown = shown.clone();
    ext.register(cx, "tour.card", &["body"], move |node, slots, _, cx| {
        cx.new(|_| Card {
            node: node.to_string(),
            shown: shown.clone(),
            slots,
        })
        .into()
    });
}

#[gpui::test]
fn visibility_retains_views_shares_and_selection_and_logs_each_result(cx: &mut TestAppContext) {
    let lines = yard_log_capture::capture_logs(|trace| {
        slots_contract(cx);
        splits_contract(cx);
        tabs_contract(cx, trace);
        collect_lines(trace)
    });
    for line in [
        "layout-op extension=guest node=b op=hide: DEBUG message=node hidden node=b",
        "layout-op extension=guest node=b op=show: DEBUG message=node shown node=b",
        "layout-op extension=guest node=b op=show: DEBUG message=already in that state hidden=false node=b",
        "layout-op extension=guest node=root op=hide: INFO message=the root cannot be hidden or shown node=root",
        "layout-op extension=guest node=root op=show: INFO message=the root cannot be hidden or shown node=root",
        "layout-op extension=guest node=missing op=hide: INFO message=the node is not in the tree node=missing",
        "layout-op extension=guest node=missing op=show: INFO message=the node is not in the tree node=missing",
        "layout-op extension=guest node=Bad op=hide: ERROR message=invalid node ID \"Bad\": a slug must start with a lowercase ASCII letter",
    ] {
        assert!(
            lines.iter().any(|actual| actual == line),
            "missing {line:?} in {lines:#?}"
        );
    }
    assert_eq!(
        lines.iter().filter(|line| line.contains(": ERROR")).count(),
        1
    );
}

fn slots_contract(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    app.update(yard_ui::init);
    let shown = Shown::default();
    let slots = Rc::new(RefCell::new(BTreeMap::new()));
    let created = Rc::new(RefCell::new(BTreeMap::new()));
    let (host, guest) = app.update(|cx| {
        let host = yard_shell::Extension::new(cx, "tour").unwrap();
        let guest = yard_shell::Extension::new(cx, "guest").unwrap();
        let slots = slots.clone();
        let created = created.clone();
        let shown = shown.clone();
        host.register(cx, "tour.card", &["body"], move |node, children, _, cx| {
            slots
                .borrow_mut()
                .insert(node.to_string(), children.clone());
            let view: gpui::AnyView = cx
                .new(|_| Card {
                    node: node.to_string(),
                    shown: shown.clone(),
                    slots: children,
                })
                .into();
            created
                .borrow_mut()
                .insert(node.to_string(), view.downgrade());
            view
        });
        host.place_root(cx, "root", "tour.card");
        for (node, parent) in [("a", "root"), ("b", "root"), ("inner", "b")] {
            host.place(cx, node, "tour.card", parent, "body");
        }
        guest.hide_at_start(cx, "b");
        (host, guest)
    });
    let window = {
        let __yard_open =
            app.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    assert_eq!(
        created.borrow().len(),
        4,
        "initially hidden views are created too"
    );
    let root = slots.borrow()["root"].clone();
    assert_eq!(
        root.nodes("body")
            .iter()
            .map(|id| id.as_str())
            .collect::<Vec<_>>(),
        ["a"]
    );
    assert_eq!(root.views("body").len(), 1);
    let b = created.borrow()["b"].upgrade().unwrap().entity_id();
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["root", "a"]);
    gpui::AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "inner", true)
        })
        .unwrap();
    gpui::AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            guest.set_hidden(window, cx, "b", false)
        })
        .unwrap();
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["root", "a", "b"]);
    assert_eq!(created.borrow()["b"].upgrade().unwrap().entity_id(), b);
    let b_view = root.views("body")[1].entity_id();
    gpui::AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            assert!(yard_shell::is_hidden(window, cx, "inner"));
            guest.set_hidden(window, cx, "inner", false);
            guest.set_hidden(window, cx, "b", false);
            for hidden in [true, false] {
                guest.set_hidden(window, cx, "root", hidden);
                guest.set_hidden(window, cx, "missing", hidden);
            }
            guest.set_hidden(window, cx, "Bad", true);
        })
        .unwrap();
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["root", "a", "b", "inner"]);
    assert_eq!(root.views("body")[1].entity_id(), b_view);
    assert_eq!(created.borrow()["b"].upgrade().unwrap().entity_id(), b);
    assert_eq!(created.borrow().len(), 4);
    assert!(
        created
            .borrow()
            .values()
            .all(|view| view.upgrade().is_some())
    );
}

fn drag(visual: &mut gpui::VisualTestContext, from: f32, to: f32) {
    let position = |x| gpui::point(gpui::px(x), gpui::px(100.));
    visual.simulate_mouse_move(position(from), None, Default::default());
    visual.simulate_mouse_down(position(from), gpui::MouseButton::Left, Default::default());
    visual.simulate_mouse_move(position(to), gpui::MouseButton::Left, Default::default());
    visual.simulate_mouse_up(position(to), gpui::MouseButton::Left, Default::default());
}

fn splits_contract(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    app.update(yard_ui::init);
    let shown = Shown::default();
    let ext = app.update(|cx| {
        let ext = yard_shell::Extension::new(cx, "tour").unwrap();
        register(cx, &ext, &shown);
        ext.place_root(cx, "root", "yard.row");
        for node in ["a", "b", "c"] {
            ext.place(cx, node, "tour.card", "root", "children");
        }
        ext
    });
    let window = {
        let __yard_open =
            app.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    app.simulate_window_resize(window.into(), gpui::size(gpui::px(600.), gpui::px(400.)));
    draw(window, &mut app, &shown);
    widths(&shown, &[("a", 200.), ("b", 200.), ("c", 200.)]);
    let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
    drag(&mut visual, 200., 300.);
    // No explicit render between changing the vector and hiding its middle ID.
    visual.update(|window, cx| ext.set_hidden(window, cx, "b", true));
    draw(window, &mut app, &shown);
    widths(&shown, &[("a", 360.), ("c", 240.)]);
    visual.update(|window, cx| ext.set_hidden(window, cx, "b", false));
    draw(window, &mut app, &shown);
    widths(&shown, &[("a", 300.), ("b", 100.), ("c", 200.)]);
    visual.update(|window, cx| ext.set_hidden(window, cx, "a", true));
    draw(window, &mut app, &shown);
    widths(&shown, &[("b", 200.), ("c", 400.)]);
    drag(&mut visual, 200., 300.);
    visual.update(|window, cx| ext.set_hidden(window, cx, "a", false));
    draw(window, &mut app, &shown);
    widths(&shown, &[("a", 300.), ("b", 150.), ("c", 150.)]);
    visual.update(|window, cx| {
        for node in ["a", "b", "c"] {
            ext.set_hidden(window, cx, node, true);
        }
    });
    draw(window, &mut app, &shown);
    widths(&shown, &[]);
    visual.update(|window, cx| ext.set_hidden(window, cx, "b", false));
    draw(window, &mut app, &shown);
    widths(&shown, &[("b", 600.)]);
    visual.update(|window, cx| {
        for node in ["a", "c"] {
            ext.set_hidden(window, cx, node, false);
        }
    });
    draw(window, &mut app, &shown);
    widths(&shown, &[("a", 300.), ("b", 150.), ("c", 150.)]);
}

fn tabs_contract(cx: &mut TestAppContext, trace: &Trace) {
    let mut app = cx.new_app();
    app.update(yard_ui::init);
    let shown = Shown::default();
    let ext = app.update(|cx| {
        let ext = yard_shell::Extension::new(cx, "tour").unwrap();
        register(cx, &ext, &shown);
        ext.place_root(cx, "root", "yard.tabs");
        for node in ["a", "b", "c"] {
            ext.place(cx, node, "tour.card", "root", "children");
        }
        ext
    });
    let window = {
        let __yard_open =
            app.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    app.simulate_window_resize(window.into(), gpui::size(gpui::px(600.), gpui::px(400.)));
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["a"]);
    let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
    let bounds = visual.debug_bounds("TAB-c").unwrap();
    visual.simulate_click(bounds.center(), Default::default());
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["c"]);
    visual.update(|window, cx| ext.set_hidden(window, cx, "a", true));
    draw(window, &mut app, &shown);
    assert_eq!(
        shown_nodes(&shown),
        ["c"],
        "selection follows ID after earlier tab disappears"
    );
    assert!(visual.debug_bounds("TAB-a").is_none());
    visual.update(|window, cx| ext.set_hidden(window, cx, "c", true));
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["b"]);
    visual.update(|window, cx| ext.set_hidden(window, cx, "c", false));
    draw(window, &mut app, &shown);
    assert_eq!(
        shown_nodes(&shown),
        ["b"],
        "show does not restore the old selection"
    );
    let bounds = visual.debug_bounds("TAB-c").unwrap();
    visual.simulate_click(bounds.center(), Default::default());
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["c"]);
    visual.update(|window, cx| {
        for node in ["b", "c"] {
            ext.set_hidden(window, cx, node, true);
        }
    });
    draw(window, &mut app, &shown);
    assert!(shown.borrow().is_empty());
    visual.update(|window, cx| ext.set_hidden(window, cx, "a", false));
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["a"]);
    let selected: Vec<_> = collect_lines(trace)
        .into_iter()
        .filter(|line| line.contains("tab selected"))
        .collect();
    assert_eq!(
        selected.len(),
        2,
        "fallbacks must not log tab selected: {selected:?}"
    );
    assert!(
        selected
            .iter()
            .all(|line| line.as_str()
                == "tab-click id=c: DEBUG message=tab selected tab=c tabs=root")
    );
}
