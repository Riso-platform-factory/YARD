#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, IntoElement, Styled, TestAppContext};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use yard_log_capture::{Trace, TraceGroup};

yard_log_capture::install_before_main!();

fn group_label(group: &TraceGroup) -> String {
    trace_text::group_label(group, trace_text::GroupFormat::NAME)
}

fn collect_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell", "yard_layout"],
            min_level: tracing::Level::DEBUG,
            group: trace_text::GroupFormat::NAME,
            fields: trace_text::FieldFormat::KEEP,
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

fn collect_stacks(trace: &Trace) -> Vec<Vec<String>> {
    let groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|group| (group.id, group)).collect();
    groups
        .iter()
        .filter(|group| group.target.starts_with("yard_shell"))
        .map(|group| {
            let mut stack = vec![group_label(group)];
            let mut parent = group.parent;
            while let Some(id) = parent {
                let Some(ancestor) = by_id.get(&id) else {
                    break;
                };
                stack.push(group_label(ancestor));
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

fn shown_nodes(shown: &Shown) -> Vec<String> {
    shown
        .borrow()
        .iter()
        .map(|(node, _)| node.clone())
        .collect()
}

fn widths(shown: &Shown, expected: &[(&str, f32)]) {
    let shown = shown.borrow();
    assert_eq!(shown.len(), expected.len(), "{shown:?}");
    for ((node, bounds), (expected_node, width)) in shown.iter().zip(expected) {
        assert_eq!(node, expected_node);
        assert_eq!(bounds.size.width, gpui::px(*width));
    }
}

fn drag(visual: &mut gpui::VisualTestContext, from: f32, to: f32) {
    let position = |x| gpui::point(gpui::px(x), gpui::px(100.));
    visual.simulate_mouse_move(position(from), None, Default::default());
    visual.simulate_mouse_down(position(from), gpui::MouseButton::Left, Default::default());
    visual.simulate_mouse_move(position(to), gpui::MouseButton::Left, Default::default());
    visual.simulate_mouse_up(position(to), gpui::MouseButton::Left, Default::default());
}

#[gpui::test]
fn operations_reconcile_views_slots_containers_and_logs(cx: &mut TestAppContext) {
    let (lines, span_stacks) = yard_log_capture::capture_logs(|trace| {
        lifecycle_and_refusals_contract(cx);
        splits_and_visibility_contract(cx);
        tabs_and_visibility_contract(cx, trace);
        (collect_lines(trace), collect_stacks(trace))
    });

    // Added views are created inside layout-op > component-create.
    for stack in [
        vec![
            "window id=4294967297".into(),
            "layout-op extension=tour node=d op=add".into(),
            "component-create component=tour.card extension=tour node=d".into(),
        ],
        vec![
            "window id=4294967297".into(),
            "layout-op extension=guest node=extra_row op=add".into(),
            "component-create component=yard.row extension=guest node=extra_row".into(),
        ],
        vec![
            "window id=4294967297".into(),
            "layout-op extension=guest node=probe op=add".into(),
            "component-create component=guest.probe extension=guest node=probe".into(),
        ],
    ] {
        assert!(
            span_stacks.contains(&stack),
            "missing {stack:?} in {span_stacks:#?}"
        );
    }

    for line in [
        // Applied operations: add, move, hide, show, remove + view drops.
        "layout-op extension=tour node=d op=add: DEBUG message=node added component=tour.card extension=tour node=d parent=root slot=children",
        "layout-op extension=guest node=extra_row op=add: DEBUG message=node added component=yard.row extension=guest node=extra_row parent=root slot=children",
        "component-create component=yard.row extension=guest node=extra_row: DEBUG message=split created axis=row children=0",
        "layout-op extension=guest node=b op=move: DEBUG message=node moved index=3 node=b parent=root slot=children",
        "layout-op extension=guest node=b op=hide: DEBUG message=node hidden node=b",
        "layout-op extension=guest node=b op=show: DEBUG message=node shown node=b",
        "layout-op extension=guest node=b op=show: DEBUG message=already in that state hidden=false node=b",
        "layout-op extension=guest node=right op=remove: DEBUG message=node removed node=right removed=2",
        "layout-op extension=guest node=right op=remove: DEBUG message=view dropped node=right",
        "layout-op extension=guest node=right op=remove: DEBUG message=view dropped node=c",
        // Shell refusals (INFO).
        "layout-op extension=tour node=unreg op=add: INFO message=component is not registered component=tour.missing node=unreg",
        "layout-op extension=tour node=builtin_unreg op=add: INFO message=component is not registered component=yard.missing node=builtin_unreg",
        "layout-op extension=guest node=foreign op=add: INFO message=component is not in the extension's namespace component=tour.card extension=guest node=foreign",
        "layout-op extension=tour node=bad_slot_add op=add: INFO message=parent component does not declare slot node=bad_slot_add parent=a parent_component=tour.card slot=side",
        "layout-op extension=tour node=c op=move: INFO message=parent component does not declare slot node=c parent=b parent_component=tour.card slot=side",
        // Model refusals (INFO).
        "layout-op extension=tour node=d op=add: INFO message=the node ID is already in the tree component=tour.card extension=tour node=d parent=root slot=children",
        "layout-op extension=tour node=orphan op=add: INFO message=the parent is not in the tree component=tour.card extension=tour node=orphan parent=nowhere slot=body",
        "layout-op extension=tour node=missing op=remove: INFO message=the node is not in the tree node=missing",
        "layout-op extension=tour node=root op=remove: INFO message=the root cannot be removed node=root",
        "layout-op extension=tour node=missing op=move: INFO message=the node is not in the tree index=0 node=missing parent=root slot=children",
        "layout-op extension=tour node=root op=move: INFO message=the root cannot be moved index=0 node=root parent=a slot=body",
        "layout-op extension=tour node=a op=move: INFO message=the parent is not in the tree index=0 node=a parent=nowhere slot=body",
        "layout-op extension=tour node=right op=move: INFO message=moving a node into itself or its subtree would make a cycle index=0 node=right parent=right slot=children",
        "layout-op extension=tour node=right op=move: INFO message=moving a node into itself or its subtree would make a cycle index=0 node=right parent=c slot=body",
        "layout-op extension=tour node=missing op=hide: INFO message=the node is not in the tree node=missing",
        "layout-op extension=tour node=missing op=show: INFO message=the node is not in the tree node=missing",
        "layout-op extension=tour node=root op=hide: INFO message=the root cannot be hidden or shown node=root",
        "layout-op extension=tour node=root op=show: INFO message=the root cannot be hidden or shown node=root",
        // Invalid slug errors (ERROR).
        r#"layout-op extension=tour node=Bad op=add: ERROR message=invalid node ID "Bad": a slug must start with a lowercase ASCII letter"#,
        r#"layout-op extension=tour node=ok op=add: ERROR message=invalid component ID "Bad.Card": a slug must start with a lowercase ASCII letter"#,
        r#"layout-op extension=tour node=ok op=add: ERROR message=invalid parent ID "Bad": a slug must start with a lowercase ASCII letter"#,
        r#"layout-op extension=tour node=ok op=add: ERROR message=invalid slot name "Bad": a slug must start with a lowercase ASCII letter"#,
        r#"layout-op extension=tour node=Bad op=remove: ERROR message=invalid node ID "Bad": a slug must start with a lowercase ASCII letter"#,
        r#"layout-op extension=tour node=Bad op=move: ERROR message=invalid node ID "Bad": a slug must start with a lowercase ASCII letter"#,
        r#"layout-op extension=tour node=a op=move: ERROR message=invalid parent ID "Bad": a slug must start with a lowercase ASCII letter"#,
        r#"layout-op extension=tour node=a op=move: ERROR message=invalid slot name "Bad": a slug must start with a lowercase ASCII letter"#,
        r#"layout-op extension=tour node=Bad op=hide: ERROR message=invalid node ID "Bad": a slug must start with a lowercase ASCII letter"#,
    ] {
        assert!(
            lines.iter().any(|actual| actual == line),
            "missing {line:?} in {lines:#?}"
        );
    }
    assert_eq!(
        lines.iter().filter(|line| line.contains(": ERROR")).count(),
        9
    );
}

fn lifecycle_and_refusals_contract(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    app.update(yard_ui::init);
    let shown = Shown::default();
    let slots_by_node = Rc::new(RefCell::new(BTreeMap::new()));
    let weak_views = Rc::new(RefCell::new(BTreeMap::new()));
    let probe_windows = Rc::new(RefCell::new(BTreeMap::new()));

    let (host, guest) = app.update(|cx| {
        let host = yard_shell::Extension::new(cx, "tour").unwrap();
        let guest = yard_shell::Extension::new(cx, "guest").unwrap();
        let shown = shown.clone();
        let card_slots = slots_by_node.clone();
        let card_weaks = weak_views.clone();
        host.register(cx, "tour.card", &["body"], move |node, slots, _, cx| {
            card_slots
                .borrow_mut()
                .insert(node.to_string(), slots.clone());
            let view: gpui::AnyView = cx
                .new(|_| Card {
                    node: node.to_string(),
                    shown: shown.clone(),
                    slots,
                })
                .into();
            card_weaks
                .borrow_mut()
                .insert(node.to_string(), view.downgrade());
            view
        });
        let probe_weaks = weak_views.clone();
        let probe_wins = probe_windows.clone();
        guest.register(cx, "guest.probe", &[], move |node, _, window, cx| {
            probe_wins
                .borrow_mut()
                .insert(node.to_string(), window.window_handle());
            let view: gpui::AnyView = cx.new(|_| gpui::Empty).into();
            probe_weaks
                .borrow_mut()
                .insert(node.to_string(), view.downgrade());
            view
        });
        host.place_root(cx, "root", "yard.row");
        host.place(cx, "a", "tour.card", "root", "children");
        host.place(cx, "right", "yard.column", "root", "children");
        host.place(cx, "b", "tour.card", "right", "children");
        host.place(cx, "c", "tour.card", "right", "children");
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
    let any_window = gpui::AnyWindowHandle::from(window);
    app.simulate_window_resize(window.into(), gpui::size(gpui::px(600.), gpui::px(400.)));
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["a", "b", "c"]);

    let b_entity = weak_views.borrow()["b"].upgrade().unwrap().entity_id();

    // Add `d` and a child `sub` under `b`.
    any_window
        .update(&mut app, |_, window, cx| {
            host.add(window, cx, "d", "tour.card", "root", "children");
            host.add(window, cx, "sub", "tour.card", "b", "body");
        })
        .unwrap();
    assert_eq!(
        slots_by_node.borrow()["b"]
            .nodes("body")
            .iter()
            .map(|n| n.as_str())
            .collect::<Vec<_>>(),
        ["sub"]
    );
    let sub_entity = weak_views.borrow()["sub"].upgrade().unwrap().entity_id();
    let sub_view = slots_by_node.borrow()["b"].views("body")[0].entity_id();
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["a", "b", "sub", "c", "d"]);

    // Move `b` (with `sub`) to `root.children` at the end, through `guest`'s handle.
    any_window
        .update(&mut app, |_, window, cx| {
            guest.move_node(window, cx, "b", "root", "children", usize::MAX);
        })
        .unwrap();
    assert_eq!(
        slots_by_node.borrow()["b"].views("body")[0].entity_id(),
        sub_view
    );
    assert_eq!(
        weak_views.borrow()["sub"].upgrade().unwrap().entity_id(),
        sub_entity
    );
    assert_eq!(
        weak_views.borrow()["b"].upgrade().unwrap().entity_id(),
        b_entity,
        "moving keeps the exact view entity"
    );
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["a", "c", "d", "b", "sub"]);

    // Guest adds a built-in container and its own component, then removes the subtree.
    any_window
        .update(&mut app, |_, window, cx| {
            guest.add(window, cx, "extra_row", "yard.row", "root", "children");
            guest.add(window, cx, "probe", "guest.probe", "extra_row", "children");
        })
        .unwrap();
    assert!(weak_views.borrow()["probe"].upgrade().is_some());
    assert_eq!(probe_windows.borrow()["probe"], any_window);
    any_window
        .update(&mut app, |_, window, cx| {
            guest.remove(window, cx, "extra_row");
        })
        .unwrap();
    draw(window, &mut app, &shown);
    assert!(weak_views.borrow()["probe"].upgrade().is_none());

    // Move `d` and `b` into `a.body`, checking `a`'s Slots::views directly.
    let d_entity = weak_views.borrow()["d"].upgrade().unwrap().entity_id();
    any_window
        .update(&mut app, |_, window, cx| {
            host.move_node(window, cx, "d", "a", "body", 0);
        })
        .unwrap();
    let d_view = slots_by_node.borrow()["a"].views("body")[0].entity_id();
    any_window
        .update(&mut app, |_, window, cx| {
            host.move_node(window, cx, "b", "a", "body", 0);
        })
        .unwrap();
    let a_views = slots_by_node.borrow()["a"].views("body");
    assert_eq!(a_views.len(), 2);
    assert_eq!(
        slots_by_node.borrow()["a"]
            .nodes("body")
            .iter()
            .map(|id| id.as_str())
            .collect::<Vec<_>>(),
        ["b", "d"]
    );
    let b_view = a_views[0].entity_id();
    assert_eq!(a_views[1].entity_id(), d_view);
    assert_eq!(
        weak_views.borrow()["b"].upgrade().unwrap().entity_id(),
        b_entity
    );
    assert_eq!(
        weak_views.borrow()["d"].upgrade().unwrap().entity_id(),
        d_entity
    );
    drop(a_views);

    // Hide and show through the unified operation path.
    any_window
        .update(&mut app, |_, window, cx| {
            guest.set_hidden(window, cx, "b", true);
            assert!(yard_shell::is_hidden(window, cx, "b"));
        })
        .unwrap();
    assert_eq!(slots_by_node.borrow()["a"].views("body").len(), 1);
    assert_eq!(
        slots_by_node.borrow()["a"].views("body")[0].entity_id(),
        d_view
    );
    any_window
        .update(&mut app, |_, window, cx| {
            guest.set_hidden(window, cx, "b", false);
            assert!(!yard_shell::is_hidden(window, cx, "b"));
            guest.set_hidden(window, cx, "b", false);
        })
        .unwrap();
    assert_eq!(slots_by_node.borrow()["a"].views("body").len(), 2);
    assert_eq!(
        slots_by_node.borrow()["a"].views("body")[0].entity_id(),
        b_view
    );

    // Exercise every refusal (shell, model, and invalid slugs); the tree must not change.
    let snapshot_before = {
        draw(window, &mut app, &shown);
        shown_nodes(&shown)
    };
    any_window
        .update(&mut app, |_, window, cx| {
            host.add(window, cx, "unreg", "tour.missing", "root", "children");
            host.add(
                window,
                cx,
                "builtin_unreg",
                "yard.missing",
                "root",
                "children",
            );
            guest.add(window, cx, "foreign", "tour.card", "root", "children");
            host.add(window, cx, "bad_slot_add", "tour.card", "a", "side");
            host.move_node(window, cx, "c", "b", "side", 0);

            host.add(window, cx, "d", "tour.card", "root", "children");
            host.add(window, cx, "orphan", "tour.card", "nowhere", "body");
            host.remove(window, cx, "missing");
            host.remove(window, cx, "root");
            host.move_node(window, cx, "missing", "root", "children", 0);
            host.move_node(window, cx, "root", "a", "body", 0);
            host.move_node(window, cx, "a", "nowhere", "body", 0);
            host.move_node(window, cx, "right", "right", "children", 0);
            host.move_node(window, cx, "right", "c", "body", 0);
            host.set_hidden(window, cx, "missing", true);
            host.set_hidden(window, cx, "missing", false);
            host.set_hidden(window, cx, "root", true);
            host.set_hidden(window, cx, "root", false);

            host.add(window, cx, "Bad", "tour.card", "root", "children");
            host.add(window, cx, "ok", "Bad.Card", "root", "children");
            host.add(window, cx, "ok", "tour.card", "Bad", "children");
            host.add(window, cx, "ok", "tour.card", "root", "Bad");
            host.remove(window, cx, "Bad");
            host.move_node(window, cx, "Bad", "root", "children", 0);
            host.move_node(window, cx, "a", "Bad", "children", 0);
            host.move_node(window, cx, "a", "root", "Bad", 0);
            host.set_hidden(window, cx, "Bad", true);
        })
        .unwrap();
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), snapshot_before);

    // Remove `right`, dropping `right` and `c`'s views while keeping `a`, `b`, `sub`, `d`.
    any_window
        .update(&mut app, |_, window, cx| {
            guest.remove(window, cx, "right");
        })
        .unwrap();
    draw(window, &mut app, &shown);
    assert!(weak_views.borrow()["c"].upgrade().is_none());
    for alive in ["a", "b", "sub", "d"] {
        assert!(
            weak_views.borrow()[alive].upgrade().is_some(),
            "{alive} must remain alive"
        );
    }

    // Remove `b`, dropping both `b` and its child `sub`.
    slots_by_node.borrow_mut().remove("b");
    slots_by_node.borrow_mut().remove("sub");
    any_window
        .update(&mut app, |_, window, cx| {
            host.remove(window, cx, "b");
        })
        .unwrap();
    draw(window, &mut app, &shown);
    assert!(weak_views.borrow()["b"].upgrade().is_none());
    assert!(weak_views.borrow()["sub"].upgrade().is_none());
    assert_eq!(shown_nodes(&shown), ["a", "d"]);
}

fn splits_and_visibility_contract(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    app.update(yard_ui::init);
    let shown = Shown::default();
    let ext = app.update(|cx| {
        let ext = yard_shell::Extension::new(cx, "tour").unwrap();
        let shown = shown.clone();
        ext.register(cx, "tour.card", &["body"], move |node, slots, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
                shown: shown.clone(),
                slots,
            })
            .into()
        });
        ext.place_root(cx, "root", "yard.row");
        for node in ["a", "b"] {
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
    widths(&shown, &[("a", 300.), ("b", 300.)]);

    let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
    // Resize `a` and `b` from [1.0, 1.0] to [1.5, 0.5] ([450, 150]).
    drag(&mut visual, 300., 450.);
    // Hiding `b` preserves its 0.5 share when shown again.
    gpui::AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.set_hidden(window, cx, "b", true);
        })
        .unwrap();
    draw(window, &mut app, &shown);
    widths(&shown, &[("a", 600.)]);
    gpui::AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.set_hidden(window, cx, "b", false);
        })
        .unwrap();
    draw(window, &mut app, &shown);
    widths(&shown, &[("a", 450.), ("b", 150.)]);

    // Moving `b` out of `root` keeps `b`'s entry in `root`'s `shares` prop, so
    // moving `b` back gives it its share again -> shares [1.5, 0.5] = [450, 150].
    gpui::AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.move_node(window, cx, "b", "a", "body", 0);
            ext.move_node(window, cx, "b", "root", "children", usize::MAX);
        })
        .unwrap();
    draw(window, &mut app, &shown);
    widths(&shown, &[("a", 450.), ("b", 150.)]);
}

fn tabs_and_visibility_contract(cx: &mut TestAppContext, trace: &Trace) {
    let mut app = cx.new_app();
    app.update(yard_ui::init);
    let shown = Shown::default();
    let ext = app.update(|cx| {
        let ext = yard_shell::Extension::new(cx, "tour").unwrap();
        let shown = shown.clone();
        ext.register(cx, "tour.card", &["body"], move |node, slots, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
                shown: shown.clone(),
                slots,
            })
            .into()
        });
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "tabs", "yard.tabs", "root", "children");
        ext.place(cx, "park", "yard.column", "root", "children");
        for node in ["a", "b", "c"] {
            ext.place(cx, node, "tour.card", "tabs", "children");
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
    let click_tab = |visual: &mut gpui::VisualTestContext, selector| {
        let bounds = visual.debug_bounds(selector).unwrap();
        visual.simulate_click(bounds.center(), Default::default());
    };
    click_tab(&mut visual, "TAB-c");
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["c"]);

    // Hide `a`; `c` stays selected.
    gpui::AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.set_hidden(window, cx, "a", true);
        })
        .unwrap();
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["c"]);

    // Move selected `c` out of `tabs` into `park`: `tabs` falls back to first shown (`b`).
    gpui::AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.move_node(window, cx, "c", "park", "children", 0);
        })
        .unwrap();
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["b", "c"]);

    // Show `a`: `b` stays selected until `a` is clicked; removing `b` falls back to `a`.
    gpui::AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.set_hidden(window, cx, "a", false);
        })
        .unwrap();
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["b", "c"]);
    gpui::AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.remove(window, cx, "b");
        })
        .unwrap();
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["a", "c"]);

    let lines = collect_lines(trace);
    let selected: Vec<_> = lines
        .iter()
        .filter(|line| line.contains("tab selected"))
        .collect();
    assert_eq!(
        selected,
        [&String::from(
            "tab-click id=c: DEBUG message=tab selected tab=c tabs=tabs"
        )]
    );
}
