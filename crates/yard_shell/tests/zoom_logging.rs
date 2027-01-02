#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, IntoElement, TestAppContext};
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
    marker: usize,
    shown: Shown,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        let shown = self.shown.clone();
        // The shell must stretch a view that supplies no size of its own.
        gpui::canvas(
            move |bounds, _, _| shown.borrow_mut().push((node, bounds)),
            |_, _, _, _| {},
        )
    }
}

fn draw(window: gpui::WindowHandle<yard_shell::Shell>, app: &mut TestAppContext, shown: &Shown) {
    shown.borrow_mut().clear();
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn nodes(shown: &Shown) -> Vec<String> {
    shown
        .borrow()
        .iter()
        .map(|(node, _)| node.clone())
        .collect()
}

fn assert_zoomed(
    window: gpui::WindowHandle<yard_shell::Shell>,
    app: &mut TestAppContext,
    expected: Option<&str>,
) {
    assert_eq!(
        gpui::AnyWindowHandle::from(window)
            .update(app, |_, window, cx| yard_shell::zoomed(window, cx))
            .unwrap(),
        expected.map(str::to_owned)
    );
}

fn zoomed_card_content_bounds(
    window: gpui::WindowHandle<yard_shell::Shell>,
    app: &mut TestAppContext,
    with_strip: bool,
) -> gpui::Bounds<gpui::Pixels> {
    let body = gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            yard_shell::node_bounds(window, cx, "body").unwrap()
        })
        .unwrap();
    let (margin, strip) = gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            (
                yard_ui::Space::S8.px(window, cx),
                yard_ui::tab_bar_height(cx),
            )
        })
        .unwrap();
    let border = gpui::px(1.);
    let top_extra = if with_strip { strip } else { gpui::px(0.) };
    gpui::Bounds::new(
        gpui::point(
            body.origin.x + margin + border,
            body.origin.y + margin + border + top_extra,
        ),
        gpui::size(
            body.size.width - (margin + border) * 2.,
            body.size.height - (margin + border) * 2. - top_extra,
        ),
    )
}

#[gpui::test]
fn zoom_keeps_views_layout_and_logs_every_rule(cx: &mut TestAppContext) {
    let lines = yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        app.update(yard_ui::init);
        let shown = Shown::default();
        let views = Rc::new(RefCell::new(BTreeMap::new()));
        let (host, guest) = app.update(|cx| {
            let host = yard_shell::Extension::new(cx, "tour").unwrap();
            let guest = yard_shell::Extension::new(cx, "guest").unwrap();
            let shown = shown.clone();
            let views = views.clone();
            host.register(cx, "tour.card", &[], move |node, _, _, cx| {
                let view = cx.new(|_| Card {
                    node: node.to_string(),
                    marker: 0,
                    shown: shown.clone(),
                });
                views
                    .borrow_mut()
                    .insert(node.to_string(), view.downgrade());
                view.into()
            });
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "a", "tour.card", "root", "children");
            host.place(cx, "right", "yard.tabs", "root", "children");
            for node in ["b", "c"] {
                host.place(cx, node, "tour.card", "right", "children");
            }
            guest.zoom_at_start(cx, "missing");
            guest.zoom_at_start(cx, "root");
            guest.zoom_at_start(cx, "a");
            (host, guest)
        });
        let window = {
            let __yard_open = app
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
        assert_zoomed(window, &mut app, Some("a"));
        app.simulate_window_resize(window.into(), gpui::size(gpui::px(800.), gpui::px(600.)));
        window
            .update(&mut app, |_, window, _| window.refresh())
            .unwrap();
        draw(window, &mut app, &shown);
        assert_eq!(nodes(&shown), ["a"]);
        assert_eq!(
            shown.borrow()[0].1,
            zoomed_card_content_bounds(window, &mut app, true)
        );
        let original: BTreeMap<_, _> = views
            .borrow()
            .iter()
            .map(|(node, view)| (node.clone(), view.upgrade().unwrap().entity_id()))
            .collect();
        assert_eq!(original.len(), 3, "all views are created even while zoomed");
        app.update(|cx| {
            views.borrow()["a"]
                .upgrade()
                .unwrap()
                .update(cx, |card, _| card.marker = 2)
        });
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| guest.zoom_out(window, cx))
            .unwrap();
        assert_zoomed(window, &mut app, None);
        draw(window, &mut app, &shown);
        assert_eq!(nodes(&shown), ["a", "b"]);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        let point = |x| gpui::point(gpui::px(x), gpui::px(100.));
        visual.simulate_mouse_move(point(400.), None, Default::default());
        visual.simulate_mouse_down(point(400.), gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_move(point(500.), gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_up(point(500.), gpui::MouseButton::Left, Default::default());
        draw(window, &mut app, &shown);
        let tab = visual.debug_bounds("TAB-c").unwrap();
        visual.simulate_click(tab.center(), Default::default());
        draw(window, &mut app, &shown);
        assert_eq!(nodes(&shown), ["a", "c"]);
        let before = shown.borrow().clone();
        assert_eq!(before[0].1.size.width, gpui::px(500.));
        let selection_logs = collect_lines(trace)
            .iter()
            .filter(|line| line.contains("tab selected"))
            .count();
        visual.update(|window, cx| guest.set_zoomed(window, cx, "c"));
        draw(window, &mut app, &shown);
        assert_eq!(nodes(&shown), ["c"]);
        assert_eq!(
            shown.borrow()[0].1.size,
            zoomed_card_content_bounds(window, &mut app, true).size
        );
        assert!(
            visual.debug_bounds("TAB-c").is_none(),
            "only the zoomed view is drawn"
        );
        visual.update(|window, cx| host.set_zoomed(window, cx, "a"));
        assert_zoomed(window, &mut app, Some("a"));
        draw(window, &mut app, &shown);
        assert_eq!(nodes(&shown), ["a"]);
        visual.update(|window, cx| {
            for node in ["missing", "root", "Bad", "", "0bad", "bad.id"] {
                guest.set_zoomed(window, cx, node);
                assert_eq!(yard_shell::zoomed(window, cx).as_deref(), Some("a"));
            }
            host.set_hidden(window, cx, "b", true);
            guest.set_zoomed(window, cx, "b");
            assert_eq!(yard_shell::zoomed(window, cx).as_deref(), Some("a"));
            host.set_hidden(window, cx, "b", false);
            host.set_hidden(window, cx, "right", true);
            guest.set_zoomed(window, cx, "c");
            assert_eq!(yard_shell::zoomed(window, cx).as_deref(), Some("a"));
            host.set_hidden(window, cx, "right", false);
            guest.zoom_out(window, cx);
        });
        draw(window, &mut app, &shown);
        assert_eq!(
            *shown.borrow(),
            before,
            "shares and selected c are exactly restored"
        );
        assert_eq!(
            collect_lines(trace)
                .iter()
                .filter(|line| line.contains("tab selected"))
                .count(),
            selection_logs
        );
        for (node, view) in views.borrow().iter() {
            assert_eq!(view.upgrade().unwrap().entity_id(), original[node]);
        }
        assert_eq!(
            app.update(|cx| views.borrow()["a"].upgrade().unwrap().read(cx).marker),
            2
        );
        // Zooming an unselected tab does not select it upon restoration.
        visual.update(|window, cx| guest.set_zoomed(window, cx, "b"));
        draw(window, &mut app, &shown);
        assert_eq!(nodes(&shown), ["b"]);
        visual.update(|window, cx| guest.zoom_out(window, cx));
        draw(window, &mut app, &shown);
        assert_eq!(*shown.borrow(), before);
        // Containers are valid zoom targets too.
        visual.update(|window, cx| guest.set_zoomed(window, cx, "right"));
        draw(window, &mut app, &shown);
        assert_eq!(nodes(&shown), ["c"]);
        assert_eq!(
            shown.borrow()[0].1.size.width,
            zoomed_card_content_bounds(window, &mut app, false)
                .size
                .width
        );
        visual.update(|window, cx| guest.zoom_out(window, cx));
        // Both direct and ancestor hide clear zoom, without automatically restoring it.
        for hidden in ["c", "right"] {
            visual.update(|window, cx| {
                guest.set_zoomed(window, cx, "c");
                host.set_hidden(window, cx, hidden, true);
            });
            assert_zoomed(window, &mut app, None);
            draw(window, &mut app, &shown);
            assert!(!nodes(&shown).contains(&"c".to_owned()));
            visual.update(|window, cx| host.set_hidden(window, cx, hidden, false));
            assert_zoomed(window, &mut app, None);
        }
        visual.update(|window, cx| {
            host.set_hidden(window, cx, "right", true);
            guest.set_zoomed(window, cx, "a");
            host.move_node(window, cx, "a", "right", "children", 0);
        });
        assert_zoomed(window, &mut app, None);
        draw(window, &mut app, &shown);
        assert!(shown.borrow().is_empty());
        visual.update(|window, cx| {
            host.move_node(window, cx, "a", "root", "children", 0);
            host.set_hidden(window, cx, "right", false);
        });
        // Refused operations and removing a sibling leave the zoom in place.
        visual.update(|window, cx| {
            guest.set_zoomed(window, cx, "c");
            host.remove(window, cx, "root");
            host.set_hidden(window, cx, "root", true);
            host.remove(window, cx, "missing");
            host.remove(window, cx, "a");
        });
        assert_zoomed(window, &mut app, Some("c"));
        visual.update(|window, cx| host.remove(window, cx, "c"));
        assert_zoomed(window, &mut app, None);
        draw(window, &mut app, &shown);
        assert_eq!(nodes(&shown), ["b"]);
        assert!(views.borrow()["c"].upgrade().is_none());
        visual.update(|window, cx| {
            guest.set_zoomed(window, cx, "b");
            host.remove(window, cx, "right");
        });
        assert_zoomed(window, &mut app, None);
        draw(window, &mut app, &shown);
        assert!(shown.borrow().is_empty());
        assert!(views.borrow()["b"].upgrade().is_none());
        visual.update(|window, cx| guest.zoom_out(window, cx));
        for (node, component, slot) in [
            ("no-component", "tour.missing", "children"),
            ("no-slot", "yard.row", "missing"),
        ] {
            let mut app = cx.new_app();
            app.update(yard_ui::init);
            let host = app.update(|cx| {
                let host = yard_shell::Extension::new(cx, "tour").unwrap();
                host.place_root(cx, "root", "yard.row");
                host.place(cx, node, component, "root", slot);
                host.zoom_at_start(cx, node);
                host
            });
            let task = app
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
            let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let out = slot.clone();
            app.update(|cx| {
                cx.spawn(async move |_| {
                    *out.borrow_mut() = Some(task.await);
                })
                .detach();
            });
            app.run_until_parked();
            let window = slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap();
            assert_zoomed(window, &mut app, None);
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| host.set_zoomed(window, cx, node))
                .unwrap();
            assert_zoomed(window, &mut app, None);
        }
        collect_lines(trace)
    });
    for line in [
        "zoom extension=guest node=missing: INFO message=the node is not in the tree",
        "zoom extension=guest node=root: INFO message=the root already fills the body",
        "zoom extension=guest node=b: INFO message=the node is hidden or under a hidden node",
        "zoom extension=guest node=c: INFO message=the node is hidden or under a hidden node",
        "zoom extension=tour node=a: DEBUG message=replaced previous=c",
        "zoom extension=guest node=c: DEBUG message=zoomed node=c",
        "zoom-out extension=guest: DEBUG message=zoomed out node=a",
        "zoom-out extension=guest: DEBUG message=nothing zoomed",
        "zoom extension=guest node=Bad: ERROR message=invalid node ID \"Bad\": a slug must start with a lowercase ASCII letter",
        "layout-op extension=tour node=a op=move: DEBUG message=zoom cleared node=a",
        "shell-create root=root window=4294967297: DEBUG message=zoom cleared node=no-component",
        "shell-create root=root window=4294967297: DEBUG message=zoom cleared node=no-slot",
        "zoom extension=tour node=no-component: INFO message=the node has no view",
        "zoom extension=tour node=no-slot: INFO message=the node has no view",
        "layout-op extension=tour node=c op=hide: DEBUG message=zoom cleared node=c",
        "layout-op extension=tour node=right op=hide: DEBUG message=zoom cleared node=c",
        "layout-op extension=tour node=c op=remove: DEBUG message=zoom cleared node=c",
        "layout-op extension=tour node=right op=remove: DEBUG message=zoom cleared node=b",
    ] {
        assert!(
            lines.iter().any(|actual| actual == line),
            "missing {line:?} in {lines:#?}"
        );
    }
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.contains("zoom cleared"))
            .count(),
        7
    );
    assert_eq!(
        lines.iter().filter(|line| line.contains(": ERROR")).count(),
        6
    );
}
