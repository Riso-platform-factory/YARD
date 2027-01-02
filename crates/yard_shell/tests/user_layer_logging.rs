#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, IntoElement, ParentElement, Styled, TestAppContext, px};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell as shell;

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
            records: None,
        },
    )
}

fn collect_stacks(trace: &Trace) -> Vec<Vec<String>> {
    let groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|group| (group.id, group)).collect();
    groups
        .iter()
        .filter(|group| group.target.starts_with("yard_shell"))
        .map(|group| {
            let mut stack = vec![trace_text::group_label(
                group,
                trace_text::GroupFormat::NAME_STRIP_ALL,
            )];
            let mut parent = group.parent;
            while let Some(id) = parent {
                let Some(ancestor) = by_id.get(&id) else {
                    break;
                };
                stack.push(trace_text::group_label(
                    ancestor,
                    trace_text::GroupFormat::NAME_STRIP_ALL,
                ));
                parent = ancestor.parent;
            }
            stack.reverse();
            stack
        })
        .collect()
}

type Shown = Rc<RefCell<Vec<(String, gpui::Bounds<gpui::Pixels>)>>>;

struct Card {
    node: String,
    marker: usize,
    slots: shell::Slots,
    shown: Shown,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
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
            .children(
                self.slots
                    .views("body")
                    .into_iter()
                    .map(|view| gpui::div().flex_1().min_h_0().child(view)),
            )
    }
}

// Draw without forcing a refresh: operations and reset must schedule it themselves.
fn draw(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext, shown: &Shown) {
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

fn click(visual: &mut gpui::VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    visual.simulate_click(bounds.center(), Default::default());
}

fn drag(
    visual: &mut gpui::VisualTestContext,
    from: gpui::Point<gpui::Pixels>,
    to: gpui::Point<gpui::Pixels>,
) {
    visual.simulate_mouse_move(from, None, Default::default());
    visual.simulate_mouse_down(from, gpui::MouseButton::Left, Default::default());
    visual.simulate_mouse_move(to, gpui::MouseButton::Left, Default::default());
    visual.simulate_mouse_up(to, gpui::MouseButton::Left, Default::default());
}

#[gpui::test]
fn user_layer_records_and_reset_reconciles_every_contract_row(cx: &mut TestAppContext) {
    yard_log_capture::capture_trace(|trace| {
        let mut app = cx.new_app();
        app.update(yard_ui::init);
        let shown = Shown::default();
        let views = Rc::new(RefCell::new(BTreeMap::new()));
        let created = Rc::new(RefCell::new(Vec::new()));
        let (host, guest) = app.update(|cx| {
            let host = shell::Extension::new(cx, "tour").unwrap();
            let guest = shell::Extension::new(cx, "guest").unwrap();
            let saved_views = views.clone();
            let saved_created = created.clone();
            let factory_host = host.clone();
            let shown = shown.clone();
            host.register(cx, "tour.card", &["body"], move |node, slots, _, cx| {
                factory_host.place(cx, "factory-late", "tour.card", "root", "children");
                saved_created.borrow_mut().push(node.to_string());
                let card = cx.new(|_| Card {
                    node: node.to_string(),
                    marker: 0,
                    slots,
                    shown: shown.clone(),
                });
                saved_views
                    .borrow_mut()
                    .insert(node.to_string(), card.downgrade());
                card.into()
            });
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "a", "tour.card", "root", "children");
            host.place(cx, "inner", "tour.card", "a", "body");
            host.place(cx, "left", "yard.tabs", "root", "children");
            host.place(cx, "right", "yard.tabs", "root", "children");
            for (node, parent) in [("b", "left"), ("c", "left"), ("d", "right"), ("e", "right")] {
                host.place(cx, node, "tour.card", parent, "children");
            }
            // The default is fixed at window open, including init-time operations.
            host.hide_at_start(cx, "e");
            (host, guest)
        });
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
        let any_window = gpui::AnyWindowHandle::from(window);
        app.simulate_window_resize(window.into(), gpui::size(px(900.), px(600.)));
        window
            .update(&mut app, |_, window, _| window.refresh())
            .unwrap();
        draw(window, &mut app, &shown);
        assert_eq!(nodes(&shown), ["a", "inner", "b", "d"]);
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            0
        );
        let original: BTreeMap<_, _> = views
            .borrow()
            .iter()
            .map(|(node, view)| (node.clone(), view.upgrade().unwrap().entity_id()))
            .collect();
        app.update(|cx| {
            for node in ["a", "inner", "b", "c", "d", "e"] {
                views.borrow()[node]
                    .upgrade()
                    .unwrap()
                    .update(cx, |card, _| card.marker = 42);
            }
        });

        // A drag records one set-props; tab selection and zoom stay view state.
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        drag(
            &mut visual,
            gpui::point(px(300.), px(300.)),
            gpui::point(px(400.), px(300.)),
        );
        draw(window, &mut app, &shown);
        assert_eq!(shown.borrow()[0].1.size.width, px(400.));
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            1
        );
        click(&mut visual, "TAB-c");
        draw(window, &mut app, &shown);
        assert_eq!(nodes(&shown), ["a", "inner", "c", "d"]);
        visual.update(|window, cx| host.set_zoomed(window, cx, "c"));
        draw(window, &mut app, &shown);
        assert_eq!(nodes(&shown), ["c"]);
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            1
        );
        let creates = created.borrow().len();
        let before_reset = collect_lines(trace).len();
        any_window
            .update(&mut app, |_, window, cx| guest.reset_layout(window, cx))
            .unwrap();
        assert_eq!(visual.update(|window, cx| shell::zoomed(window, cx)), None);
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            0
        );
        assert_eq!(created.borrow().len(), creates);
        let reset_lines = collect_lines(trace)[before_reset..].to_vec();
        for line in [
            "layout-reset extension=guest: DEBUG message=user layer dropped dropped=1",
            "props-read component=yard.row node=root: DEBUG message=props read keys=",
            "layout-reset extension=guest: DEBUG message=view told node=root",
        ] {
            assert!(
                reset_lines.iter().any(|actual| actual == line),
                "missing {line} in {reset_lines:#?}"
            );
        }
        // The dropped set-props restores equal shares; zoom and selection clear too.
        draw(window, &mut app, &shown);
        assert_eq!(nodes(&shown), ["a", "inner", "b", "d"]);
        for node in ["a", "b", "d"] {
            assert_eq!(
                shown
                    .borrow()
                    .iter()
                    .find(|(id, _)| id == node)
                    .unwrap()
                    .1
                    .size
                    .width,
                px(300.)
            );
        }

        // A real tab drag uses the shell's layout-op and records exactly once.
        let start = visual.debug_bounds("TAB-b").unwrap().center();
        let target = visual.debug_bounds("TABBAR-right").unwrap().center();
        visual.simulate_mouse_move(start, None, Default::default());
        visual.simulate_mouse_down(start, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_move(
            gpui::point(start.x + px(5.), start.y),
            gpui::MouseButton::Left,
            Default::default(),
        );
        draw(window, &mut app, &shown);
        visual.simulate_mouse_move(target, gpui::MouseButton::Left, Default::default());
        draw(window, &mut app, &shown);
        visual.simulate_mouse_up(target, gpui::MouseButton::Left, Default::default());
        draw(window, &mut app, &shown);
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            1
        );
        assert!(visual.debug_bounds("TAB-b").unwrap().origin.x > px(600.));
        // Refused model and shell operations never enter the layer.
        let before_refusals = collect_lines(trace).len();
        any_window
            .update(&mut app, |_, window, cx| {
                guest.remove(window, cx, "root");
                host.add(window, cx, "bad-slot", "tour.card", "a", "side");
                host.set_hidden(window, cx, "missing", true);
                assert_eq!(shell::user_layer_len(window, cx), 1);
            })
            .unwrap();
        assert!(
            !collect_lines(trace)[before_refusals..]
                .iter()
                .any(|line| line.contains("recorded"))
        );

        any_window
            .update(&mut app, |_, window, cx| {
                host.add(window, cx, "added", "tour.card", "root", "children");
                host.add(window, cx, "sub", "tour.card", "added", "body");
                guest.remove(window, cx, "a");
                guest.set_hidden(window, cx, "d", true);
                guest.set_hidden(window, cx, "e", false);
                assert_eq!(shell::user_layer_len(window, cx), 6);
                guest.set_zoomed(window, cx, "c");
            })
            .unwrap();
        draw(window, &mut app, &shown);
        assert_eq!(nodes(&shown), ["c"]);
        assert!(views.borrow()["a"].upgrade().is_none());
        assert!(views.borrow()["inner"].upgrade().is_none());
        let added = views.borrow()["added"].clone();
        let sub = views.borrow()["sub"].clone();
        let before_reset = collect_lines(trace).len();
        created.borrow_mut().clear();
        any_window
            .update(&mut app, |_, window, cx| guest.reset_layout(window, cx))
            .unwrap();
        // No explicit refresh: reset must invalidate the window.
        draw(window, &mut app, &shown);
        assert_eq!(nodes(&shown), ["a", "inner", "b", "d"]);
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            0
        );
        assert_eq!(visual.update(|window, cx| shell::zoomed(window, cx)), None);
        assert!(visual.update(|window, cx| shell::is_hidden(window, cx, "e")));
        assert!(!visual.update(|window, cx| shell::is_hidden(window, cx, "d")));
        for node in ["a", "b", "d"] {
            assert_eq!(
                shown
                    .borrow()
                    .iter()
                    .find(|(id, _)| id == node)
                    .unwrap()
                    .1
                    .size
                    .width,
                px(300.)
            );
        }
        assert_eq!(
            *created.borrow(),
            ["a", "inner"],
            "missing views are created parent first under a kept root"
        );
        for node in ["a", "inner"] {
            let view = views.borrow()[node].upgrade().unwrap();
            assert_ne!(view.entity_id(), original[node]);
            assert_eq!(app.update(|cx| view.read(cx).marker), 0);
        }
        for node in ["b", "c", "d", "e"] {
            let view = views.borrow()[node].upgrade().unwrap();
            assert_eq!(view.entity_id(), original[node], "kept {node} entity");
            assert_eq!(app.update(|cx| view.read(cx).marker), 42);
        }
        assert!(added.upgrade().is_none());
        assert!(sub.upgrade().is_none());
        let reset_lines = collect_lines(trace)[before_reset..].to_vec();
        for line in [
            "layout-reset extension=guest: DEBUG message=user layer dropped dropped=6",
            "layout-reset extension=guest: DEBUG message=view dropped node=added",
            "layout-reset extension=guest: DEBUG message=view dropped node=sub",
        ] {
            assert!(
                reset_lines.iter().any(|actual| actual == line),
                "missing {line} in {reset_lines:#?}"
            );
        }
        let lines = collect_lines(trace);
        let stacks = collect_stacks(trace);
        for expected in [
            vec![
                "window id=4294967297",
                "layout-reset extension=guest",
                "component-create component=tour.card extension=tour node=a",
            ],
            vec![
                "window id=4294967297",
                "layout-reset extension=guest",
                "component-create component=tour.card extension=tour node=a",
                "component-create component=tour.card extension=tour node=inner",
            ],
        ] {
            assert!(
                stacks
                    .iter()
                    .any(|stack| stack.iter().map(String::as_str).collect::<Vec<_>>() == expected),
                "missing {expected:?} in {stacks:#?}"
            );
        }
        let recorded_resize =
            "layout-op extension=yard node=root op=props: DEBUG message=recorded user_layer=1";
        assert!(lines.iter().any(|line| line == recorded_resize));
        let recorded_drag =
            "layout-op extension=yard node=b op=move: DEBUG message=recorded user_layer=1";
        assert!(lines.iter().any(|line| line == recorded_drag));
        for (op, node, count) in [
            ("add", "added", 2),
            ("add", "sub", 3),
            ("remove", "a", 4),
            ("hide", "d", 5),
            ("show", "e", 6),
        ] {
            let expected = format!(
                "layout-op extension={} node={node} op={op}: DEBUG message=recorded user_layer={count}",
                if op == "add" { "tour" } else { "guest" }
            );
            assert!(
                lines.contains(&expected),
                "missing {expected} in {lines:#?}"
            );
        }
        // A missing descendant under a kept component must also be recreated.
        let restored_a = views.borrow()["a"].upgrade().unwrap().entity_id();
        visual.update(|window, cx| guest.remove(window, cx, "inner"));
        created.borrow_mut().clear();
        any_window
            .update(&mut app, |_, window, cx| guest.reset_layout(window, cx))
            .unwrap();
        assert_eq!(*created.borrow(), ["inner"]);
        assert_eq!(
            views.borrow()["a"].upgrade().unwrap().entity_id(),
            restored_a
        );

        // Startup placement cannot mutate the fixed default or bypass the layer.
        visual.update(|window, cx| {
            host.place(cx, "late", "tour.card", "root", "children");
            host.place_root(cx, "late-root", "tour.card");
            assert_eq!(shell::user_layer_len(window, cx), 0);
        });
        any_window
            .update(&mut app, |_, window, cx| {
                host.add(window, cx, "late", "tour.card", "root", "children");
                assert_eq!(
                    shell::user_layer_len(window, cx),
                    1,
                    "refused startup placement consumes no ID"
                );
                host.reset_layout(window, cx);
            })
            .unwrap();
        draw(window, &mut app, &shown);
        assert_eq!(nodes(&shown), ["a", "inner", "b", "d"]);

        let lines = collect_lines(trace);
        for group in [
            "node-place component=tour.card node=late parent=root slot=children",
            "root-place component=tour.card node=late-root",
        ] {
            assert!(lines.contains(&format!(
                "{group}: INFO message=the window is open; add the node with add"
            )));
        }

        // Reusing a removed default ID must not keep its user-added replacement view.
        let replacements = Rc::new(RefCell::new(Vec::new()));
        visual.update(|window, cx| {
            let replacements = replacements.clone();
            host.register(cx, "tour.replacement", &[], move |_, _, _, cx| {
                let view: gpui::AnyView = cx.new(|_| gpui::Empty).into();
                replacements.borrow_mut().push(view.downgrade());
                view
            });
            guest.remove(window, cx, "a");
            // Move a kept child into the removed node's original default slot.
            guest.move_node(window, cx, "b", "root", "children", 0);
        });
        let replacement = any_window
            .update(&mut app, |_, window, cx| {
                host.add(window, cx, "a", "tour.replacement", "root", "children");
                assert_eq!(shell::user_layer_len(window, cx), 3);
                let replacement = replacements.borrow_mut().remove(0);
                host.reset_layout(window, cx);
                replacement
            })
            .unwrap();
        draw(window, &mut app, &shown);
        assert!(replacement.upgrade().is_none());
        assert_eq!(nodes(&shown), ["a", "inner", "b", "d"]);
        assert_ne!(
            views.borrow()["a"].upgrade().unwrap().entity_id(),
            restored_a
        );
        assert_eq!(
            views.borrow()["b"].upgrade().unwrap().entity_id(),
            original["b"]
        );
        // Recreating a parent must preserve a child that survived elsewhere.
        let inner = views.borrow()["inner"].upgrade().unwrap().entity_id();
        visual.update(|window, cx| {
            guest.move_node(window, cx, "inner", "root", "children", 0);
            guest.remove(window, cx, "a");
        });
        any_window
            .update(&mut app, |_, window, cx| guest.reset_layout(window, cx))
            .unwrap();
        draw(window, &mut app, &shown);
        assert_eq!(
            views.borrow()["inner"].upgrade().unwrap().entity_id(),
            inner
        );
        assert_eq!(nodes(&shown), ["a", "inner", "b", "d"]);

        // Reset with no layout change still clears zoom and logs one `zoom cleared`.
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            0
        );
        visual.update(|window, cx| guest.set_zoomed(window, cx, "c"));
        draw(window, &mut app, &shown);
        assert_eq!(nodes(&shown), ["c"]);
        let before_zoom_reset = collect_lines(trace).len();
        any_window
            .update(&mut app, |_, window, cx| guest.reset_layout(window, cx))
            .unwrap();
        let zoom_reset_lines = collect_lines(trace)[before_zoom_reset..].to_vec();
        let zoom_cleared = zoom_reset_lines
            .iter()
            .filter(|line| {
                line.starts_with("layout-reset extension=guest: DEBUG")
                    && line.contains("zoom cleared")
                    && line.contains("node=c")
            })
            .count();
        assert_eq!(
            zoom_cleared, 1,
            "expected one `zoom cleared` inside layout-reset, got {zoom_reset_lines:#?}"
        );
        draw(window, &mut app, &shown);
        assert_eq!(nodes(&shown), ["a", "inner", "b", "d"]);

        // Opening another shell must preserve the first startup default and layer.
        visual.update(|window, cx| guest.set_hidden(window, cx, "b", true));
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            1
        );
        let second = {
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
        assert_eq!(
            gpui::AnyWindowHandle::from(second)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            0
        );
        second
            .update(&mut app, |_, window, cx| guest.reset_layout(window, cx))
            .unwrap();
        assert_eq!(
            gpui::AnyWindowHandle::from(second)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            0
        );
        draw(second, &mut app, &shown);
        assert_eq!(nodes(&shown), ["a", "inner", "b", "d"]);
    });
}
