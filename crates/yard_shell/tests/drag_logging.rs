use gpui::{AppContext, Bounds, IntoElement, Pixels, Point, Styled, TestAppContext, px};
use std::{cell::RefCell, collections::BTreeMap, fmt::Write as _, rc::Rc};
use yard_log_capture::{Trace, TraceGroup};

yard_log_capture::install_before_main!();

fn format_group(group: &TraceGroup) -> String {
    let mut text = group.name.clone();
    for (key, value) in &group.fields {
        write!(text, " {key}={}", value.trim_matches('"')).unwrap();
    }
    text
}

fn line_mark(trace: &Trace) -> usize {
    trace.lines().len()
}

fn lines_since(trace: &Trace, mark: usize) -> Vec<String> {
    let groups: BTreeMap<u64, String> = trace
        .groups()
        .into_iter()
        .map(|group| (group.id, format_group(&group)))
        .collect();
    trace.lines()[mark..]
        .iter()
        .filter(|line| {
            (line.target.starts_with("yard_shell") || line.target.starts_with("yard_layout"))
                && line.level != tracing::Level::TRACE
        })
        .map(|line| {
            let group = line
                .group
                .and_then(|id| groups.get(&id))
                .map(String::as_str)
                .unwrap_or("none");
            let mut text = format!("{group}: {}", line.level);
            if !line.message.is_empty() {
                write!(text, " message={}", line.message).unwrap();
            }
            for (key, value) in &line.fields {
                write!(text, " {key}={}", value.trim_matches('"')).unwrap();
            }
            text
        })
        .collect()
}

type Shown = Rc<RefCell<Vec<(String, Bounds<Pixels>)>>>;

struct Card {
    node: String,
    marker: usize,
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
            .children(
                self.slots
                    .views("body")
                    .into_iter()
                    .map(|view| gpui::div().flex_1().min_h_0().child(view)),
            )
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

fn card_bounds(shown: &Shown, name: &str) -> Bounds<Pixels> {
    shown
        .borrow()
        .iter()
        .find(|(node, _)| node == name)
        .unwrap_or_else(|| panic!("missing card {name} in {:?}", shown.borrow()))
        .1
}

fn assert_no_overlays(visual: &mut gpui::VisualTestContext) {
    for selector in [
        "DROP-OVERLAY-left",
        "DROP-OVERLAY-right",
        "DROP-OVERLAY-top",
        "DROP-OVERLAY-bottom",
        "DROP-OVERLAY-center",
    ] {
        assert!(
            visual.debug_bounds(selector).is_none(),
            "unexpected {selector}"
        );
    }
}

fn drag_tab(
    window: gpui::WindowHandle<yard_shell::Shell>,
    app: &mut TestAppContext,
    visual: &mut gpui::VisualTestContext,
    shown: &Shown,
    from_selector: &'static str,
    to: Point<Pixels>,
    expected_overlay: Option<(&'static str, Bounds<Pixels>)>,
) {
    let start = visual
        .debug_bounds(from_selector)
        .unwrap_or_else(|| panic!("missing {from_selector}"))
        .center();
    visual.simulate_mouse_move(start, None, Default::default());
    visual.simulate_mouse_down(start, gpui::MouseButton::Left, Default::default());
    let nudge = gpui::point(start.x + px(5.), start.y);
    visual.simulate_mouse_move(nudge, gpui::MouseButton::Left, Default::default());
    draw(window, app, shown);

    let mid = gpui::point((start.x + to.x) * 0.5, (start.y + to.y) * 0.5);
    visual.simulate_mouse_move(mid, gpui::MouseButton::Left, Default::default());
    visual.simulate_mouse_move(to, gpui::MouseButton::Left, Default::default());
    draw(window, app, shown);

    match expected_overlay {
        Some((selector, expected)) => {
            let actual = visual
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("missing overlay {selector}"));
            assert_eq!(actual, expected, "overlay bounds for {selector}");
        }
        None => assert_no_overlays(visual),
    }

    visual.simulate_mouse_up(to, gpui::MouseButton::Left, Default::default());
    draw(window, app, shown);
    assert_no_overlays(visual);
}

#[gpui::test]
fn drags_move_tabs_onto_bars_and_edges_and_log_as_yard(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        tab_bars_row_edges_own_position_and_ignored_drops(cx, trace);
        column_edges_and_cross_axis_drop(cx, trace);
        cycle_drop_is_refused(cx, trace);
        escape_cancel_logs_once_at_debug(cx, trace);
        center_drop_on_row_child_logs_drop_ignored(cx, trace);

        let trace_zones = trace
            .lines()
            .into_iter()
            .filter(|line| {
                (line.target.starts_with("yard_shell") || line.target.starts_with("yard_layout"))
                    && line.level == tracing::Level::TRACE
                    && line.message.contains("drop zone")
            })
            .count();
        assert!(trace_zones > 0, "zone computation must log at trace level");
        let non_trace_zones = trace.lines().into_iter().any(|line| {
            (line.target.starts_with("yard_shell") || line.target.starts_with("yard_layout"))
                && line.level != tracing::Level::TRACE
                && line.message.contains("drop zone")
        });
        assert!(
            !non_trace_zones,
            "zone computation must never log above trace"
        );
    });
}

fn tab_bars_row_edges_own_position_and_ignored_drops(cx: &mut TestAppContext, trace: &Trace) {
    let mut app = cx.new_app();
    app.update(yard_ui::init);
    let shown = Shown::default();
    let entities = Rc::new(RefCell::new(BTreeMap::new()));

    app.update(|cx| {
        let host = yard_shell::Extension::new(cx, "tour").unwrap();
        let shown = shown.clone();
        let entities = entities.clone();
        host.register(cx, "tour.card", &["body"], move |node, slots, _, cx| {
            let marker = if node.as_str() == "a" { 42 } else { 0 };
            let card = cx.new(|_| Card {
                node: node.to_string(),
                marker,
                shown: shown.clone(),
                slots,
            });
            entities.borrow_mut().insert(node.to_string(), card.clone());
            card.into()
        });
        host.place_root(cx, "root", "yard.row");
        host.place(cx, "left", "yard.tabs", "root", "children");
        host.place(cx, "right", "yard.tabs", "root", "children");
        host.place(cx, "a", "tour.card", "left", "children");
        host.place(cx, "b", "tour.card", "left", "children");
        host.place(cx, "c", "tour.card", "right", "children");
        host.place(cx, "d", "tour.card", "right", "children");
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
    app.simulate_window_resize(window.into(), gpui::size(px(1200.), px(600.)));
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["a", "c"]);

    let a_id = entities.borrow()["a"].entity_id();
    let c_id = entities.borrow()["c"].entity_id();

    let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);

    // 1. Dropping a tab on its own current position (onto itself, and last tab onto its own bar)
    // logs `drop ignored` without calling move.
    let before_own = line_mark(trace);
    let tab_a_center = visual.debug_bounds("TAB-a").unwrap().center();
    drag_tab(
        window,
        &mut app,
        &mut visual,
        &shown,
        "TAB-a",
        tab_a_center,
        None,
    );
    let left_bar_end = {
        let bar = visual.debug_bounds("TABBAR-left").unwrap();
        gpui::point(bar.right() - px(10.), bar.center().y)
    };
    drag_tab(
        window,
        &mut app,
        &mut visual,
        &shown,
        "TAB-b",
        left_bar_end,
        None,
    );
    assert_eq!(
        lines_since(trace, before_own),
        [
            "focus-change node=left: DEBUG message=focused",
            "none: DEBUG message=drag started node=a",
            "window id=4294967297: DEBUG message=drop ignored node=a",
            "none: DEBUG message=drag started node=b",
            "window id=4294967297: DEBUG message=drop ignored node=b",
        ]
    );
    assert_eq!(shown_nodes(&shown), ["a", "c"]);

    // 2. Drop `a` onto the empty part of `right`'s tab bar (near the right edge of `right` so we
    // also confirm `root`'s split-edge overlay does not claim the tab bar).
    let before_bar_end = line_mark(trace);
    let right_bar_end = {
        let bar = visual.debug_bounds("TABBAR-right").unwrap();
        gpui::point(bar.right() - px(10.), bar.center().y)
    };
    drag_tab(
        window,
        &mut app,
        &mut visual,
        &shown,
        "TAB-a",
        right_bar_end,
        None,
    );
    assert_eq!(
        lines_since(trace, before_bar_end),
        [
            "none: DEBUG message=drag started node=a",
            "layout-op extension=yard node=a op=move: DEBUG message=node moved index=2 node=a parent=right slot=children",
            "layout-op extension=yard node=a op=move: DEBUG message=recorded user_layer=1",
        ]
    );
    assert_eq!(shown_nodes(&shown), ["b", "c"]);
    assert!(
        visual.debug_bounds("TAB-d").unwrap().origin.x
            < visual.debug_bounds("TAB-a").unwrap().origin.x
    );

    // Clicking `TAB-a` in `right` reveals the exact same entity and state.
    let tab_a = visual.debug_bounds("TAB-a").unwrap().center();
    visual.simulate_click(tab_a, Default::default());
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["b", "a"]);
    assert_eq!(entities.borrow()["a"].entity_id(), a_id);
    assert_eq!(app.update(|cx| entities.borrow()["a"].read(cx).marker), 42);

    // 3. Drop `a` onto tab `c` (index 0 in `right`), and `b` onto tab `c` (index 1 in `right`).
    let before_tab_idx = line_mark(trace);
    let tab_c = visual.debug_bounds("TAB-c").unwrap().center();
    drag_tab(window, &mut app, &mut visual, &shown, "TAB-a", tab_c, None);
    assert!(
        visual.debug_bounds("TAB-a").unwrap().origin.x
            < visual.debug_bounds("TAB-c").unwrap().origin.x
    );
    let tab_c = visual.debug_bounds("TAB-c").unwrap().center();
    drag_tab(window, &mut app, &mut visual, &shown, "TAB-b", tab_c, None);
    assert_eq!(
        lines_since(trace, before_tab_idx),
        [
            "none: DEBUG message=drag started node=a",
            "layout-op extension=yard node=a op=move: DEBUG message=node moved index=0 node=a parent=right slot=children",
            "layout-op extension=yard node=a op=move: DEBUG message=recorded user_layer=2",
            "focus-change node=left: DEBUG message=focused",
            "none: DEBUG message=drag started node=b",
            "layout-op extension=yard node=b op=move: DEBUG message=node moved index=1 node=b parent=right slot=children",
            "layout-op extension=yard node=b op=move: DEBUG message=recorded user_layer=3",
        ]
    );
    assert!(
        visual.debug_bounds("TAB-a").unwrap().origin.x
            < visual.debug_bounds("TAB-b").unwrap().origin.x
    );
    assert!(
        visual.debug_bounds("TAB-b").unwrap().origin.x
            < visual.debug_bounds("TAB-c").unwrap().origin.x
    );

    // Put `d` back into `left`'s empty tab bar so both halves have cards.
    let left_bar = visual.debug_bounds("TABBAR-left").unwrap().center();
    drag_tab(
        window,
        &mut app,
        &mut visual,
        &shown,
        "TAB-d",
        left_bar,
        None,
    );
    assert_eq!(shown_nodes(&shown), ["d", "a"]);

    // 4. Hover `c` over `d`'s right edge, leave into `d`'s middle (the center
    // zone highlights the whole card), re-enter `d`'s right edge, and drop:
    // `d` is shown in `left`, a tabs container, so any of its edges splits a
    // `yard.row` around `left` with `c` in a new `yard.tabs` beside it.
    let before_after_edge = line_mark(trace);
    let d_rect = card_bounds(&shown, "d");
    let start_c = visual.debug_bounds("TAB-c").unwrap().center();
    visual.simulate_mouse_move(start_c, None, Default::default());
    visual.simulate_mouse_down(start_c, gpui::MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        gpui::point(start_c.x + px(5.), start_c.y),
        gpui::MouseButton::Left,
        Default::default(),
    );
    draw(window, &mut app, &shown);
    visual.simulate_mouse_move(
        gpui::point(px(580.), px(300.)),
        gpui::MouseButton::Left,
        Default::default(),
    );
    draw(window, &mut app, &shown);
    assert_eq!(
        visual.debug_bounds("DROP-OVERLAY-right"),
        Some(Bounds {
            origin: gpui::point(d_rect.origin.x + d_rect.size.width * 0.5, d_rect.origin.y,),
            size: gpui::size(d_rect.size.width * 0.5, d_rect.size.height),
        })
    );
    // The middle of `d` is a center drop zone: the whole card is highlighted.
    visual.simulate_mouse_move(
        gpui::point(px(300.), px(300.)),
        gpui::MouseButton::Left,
        Default::default(),
    );
    draw(window, &mut app, &shown);
    assert_eq!(visual.debug_bounds("DROP-OVERLAY-center"), Some(d_rect));
    // Re-enter `d`'s right edge and drop.
    visual.simulate_mouse_move(
        gpui::point(px(580.), px(300.)),
        gpui::MouseButton::Left,
        Default::default(),
    );
    draw(window, &mut app, &shown);
    assert!(visual.debug_bounds("DROP-OVERLAY-right").is_some());
    visual.simulate_mouse_up(
        gpui::point(px(580.), px(300.)),
        gpui::MouseButton::Left,
        Default::default(),
    );
    draw(window, &mut app, &shown);
    assert_no_overlays(&mut visual);
    assert_eq!(
        lines_since(trace, before_after_edge),
        [
            "none: DEBUG message=drag started node=c",
            "layout-op extension=yard node=split-1 op=add: DEBUG message=node added component=yard.row extension=yard index=0 node=split-1 parent=root slot=children",
            "layout-op extension=yard node=split-1 op=add: DEBUG message=recorded user_layer=5",
            "props-read component=yard.row node=split-1: DEBUG message=props read keys=shares",
            "component-create component=yard.row extension=yard node=split-1: DEBUG message=split created axis=row children=0",
            "layout-op extension=yard node=left op=move: DEBUG message=node moved index=0 node=left parent=split-1 slot=children",
            "layout-op extension=yard node=left op=move: DEBUG message=recorded user_layer=6",
            "layout-op extension=yard node=tabs-1 op=add: DEBUG message=node added component=yard.tabs extension=yard node=tabs-1 parent=split-1 slot=children",
            "layout-op extension=yard node=tabs-1 op=add: DEBUG message=recorded user_layer=7",
            "component-create component=yard.tabs extension=yard node=tabs-1: DEBUG message=tabs created tabs=0",
            "layout-op extension=yard node=c op=move: DEBUG message=node moved index=0 node=c parent=tabs-1 slot=children",
            "layout-op extension=yard node=c op=move: DEBUG message=recorded user_layer=8",
        ]
    );
    assert_eq!(shown_nodes(&shown), ["d", "c", "a"]);
    assert_eq!(entities.borrow()["c"].entity_id(), c_id);
    assert_eq!(card_bounds(&shown, "c").size.width, px(300.));

    // 5. Drop `b` onto `d`'s left edge: another split around `left`, with `b`'s
    // new tabs container before it (`left` is 300px wide inside `split-1`).
    let before_left_edge = line_mark(trace);
    let d_rect = card_bounds(&shown, "d");
    drag_tab(
        window,
        &mut app,
        &mut visual,
        &shown,
        "TAB-b",
        gpui::point(px(20.), px(300.)),
        Some((
            "DROP-OVERLAY-left",
            Bounds {
                origin: d_rect.origin,
                size: gpui::size(d_rect.size.width * 0.5, d_rect.size.height),
            },
        )),
    );
    assert_eq!(
        lines_since(trace, before_left_edge),
        [
            "none: DEBUG message=drag started node=b",
            "layout-op extension=yard node=split-2 op=add: DEBUG message=node added component=yard.row extension=yard index=0 node=split-2 parent=split-1 slot=children",
            "layout-op extension=yard node=split-2 op=add: DEBUG message=recorded user_layer=9",
            "props-read component=yard.row node=split-2: DEBUG message=props read keys=shares",
            "component-create component=yard.row extension=yard node=split-2: DEBUG message=split created axis=row children=0",
            "layout-op extension=yard node=left op=move: DEBUG message=node moved index=0 node=left parent=split-2 slot=children",
            "layout-op extension=yard node=left op=move: DEBUG message=recorded user_layer=10",
            "layout-op extension=yard node=tabs-2 op=add: DEBUG message=node added component=yard.tabs extension=yard index=0 node=tabs-2 parent=split-2 slot=children",
            "layout-op extension=yard node=tabs-2 op=add: DEBUG message=recorded user_layer=11",
            "component-create component=yard.tabs extension=yard node=tabs-2: DEBUG message=tabs created tabs=0",
            "layout-op extension=yard node=b op=move: DEBUG message=node moved index=0 node=b parent=tabs-2 slot=children",
            "layout-op extension=yard node=b op=move: DEBUG message=recorded user_layer=12",
        ]
    );
    assert_eq!(shown_nodes(&shown), ["b", "d", "c", "a"]);
    assert_eq!(card_bounds(&shown, "b").size.width, px(150.));

    // 6. The center of a tabs container's content moves the node into it and
    // selects it; dropping the selected tab on an edge of its own container
    // splits it out when another shown tab remains (`c` stays in `tabs-1`).
    let before_split = line_mark(trace);
    let c_rect = card_bounds(&shown, "c");
    drag_tab(
        window,
        &mut app,
        &mut visual,
        &shown,
        "TAB-a",
        c_rect.center(),
        Some(("DROP-OVERLAY-center", c_rect)),
    );
    // `a` is selected in `tabs-1` beside `c`: the top edge splits `tabs-1`
    // into `split-3` (`yard.column`) with `a` in `tabs-3` above `tabs-1` (`c`).
    drag_tab(
        window,
        &mut app,
        &mut visual,
        &shown,
        "TAB-a",
        gpui::point(c_rect.center().x, c_rect.origin.y + px(10.)),
        Some((
            "DROP-OVERLAY-top",
            Bounds {
                origin: c_rect.origin,
                size: gpui::size(c_rect.size.width, c_rect.size.height * 0.5),
            },
        )),
    );
    {
        let lines = lines_since(trace, before_split);
        assert_eq!(
            &lines[..6],
            [
                "none: DEBUG message=drag started node=a",
                "layout-op extension=yard node=a op=move: DEBUG message=node moved index=1 node=a parent=tabs-1 slot=children",
                "layout-op extension=yard node=a op=move: DEBUG message=recorded user_layer=13",
                "window id=4294967297: DEBUG message=tab selected tab=a tabs=tabs-1",
                "focus-change node=tabs-1: DEBUG message=focused",
                "none: DEBUG message=drag started node=a",
            ]
        );
        let tail = &lines[6..];
        assert!(
            !tail.iter().any(|line| line.contains(": INFO")),
            "unexpected refusal on splitting selected tab out: {tail:#?}"
        );
        for expected in [
            "node added component=yard.column extension=yard node=split-3 parent=split-1",
            "node moved node=tabs-1 parent=split-3 slot=children",
            "node added component=yard.tabs extension=yard node=tabs-3 parent=split-3",
            "node moved node=a parent=tabs-3 slot=children",
        ] {
            let parts: Vec<&str> = expected.split_whitespace().collect();
            assert!(
                tail.iter()
                    .any(|line| parts.iter().all(|part| line.contains(part))),
                "missing {expected:?} in self-edge split: {tail:#?}"
            );
        }
    }
    assert_eq!(shown_nodes(&shown), ["b", "d", "a", "c"]);
}

fn column_edges_and_cross_axis_drop(cx: &mut TestAppContext, trace: &Trace) {
    let mut app = cx.new_app();
    app.update(yard_ui::init);
    let shown = Shown::default();

    let host = app.update(|cx| {
        let host = yard_shell::Extension::new(cx, "tour").unwrap();
        let shown = shown.clone();
        host.register(cx, "tour.card", &["body"], move |node, slots, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
                marker: 0,
                shown: shown.clone(),
                slots,
            })
            .into()
        });
        host.place_root(cx, "root", "yard.column");
        host.place(cx, "tabs", "yard.tabs", "root", "children");
        for node in ["a", "b", "c"] {
            host.place(cx, node, "tour.card", "tabs", "children");
        }
        host.place(cx, "hidden", "tour.card", "root", "children");
        host.place(cx, "d", "tour.card", "root", "children");
        host.hide_at_start(cx, "hidden");
        host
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
    app.simulate_window_resize(window.into(), gpui::size(px(600.), px(600.)));
    draw(window, &mut app, &shown);
    let body = window
        .update(&mut app, |_, window, cx| {
            yard_shell::node_bounds(window, cx, "body").unwrap()
        })
        .unwrap();
    assert_eq!(shown_nodes(&shown), ["a", "d"]);

    let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);

    // Drop `b` onto `d`'s top edge (`Edge::Before` on shown index 1 `d`, slot index 2).
    let before = line_mark(trace);
    drag_tab(
        window,
        &mut app,
        &mut visual,
        &shown,
        "TAB-b",
        gpui::point(px(300.), body.top() + body.size.height / 2. + px(15.)),
        Some((
            "DROP-OVERLAY-top",
            Bounds {
                origin: gpui::point(px(0.), body.top() + body.size.height / 2.),
                size: gpui::size(px(600.), body.size.height / 4.),
            },
        )),
    );
    assert_eq!(shown_nodes(&shown), ["a", "b", "d"]);
    assert_eq!(
        card_bounds(&shown, "b").size.height,
        (body.size.height / 3.).round()
    );

    // Drop `c` onto `d`'s bottom edge (`Edge::After` on shown index 2 `d`, slot index 4).
    // `d` now fills the last third of the body; the overlay fills its bottom half.
    drag_tab(
        window,
        &mut app,
        &mut visual,
        &shown,
        "TAB-c",
        gpui::point(px(300.), px(585.)),
        Some((
            "DROP-OVERLAY-bottom",
            Bounds {
                origin: gpui::point(px(0.), body.top() + (body.size.height / 3.).round() * 2.5),
                size: gpui::size(px(600.), (body.size.height / 3.).round() / 2.),
            },
        )),
    );
    assert_eq!(shown_nodes(&shown), ["a", "b", "d", "c"]);
    assert_eq!(
        card_bounds(&shown, "c").size.height,
        (body.size.height / 4.).round()
    );

    // Dropping `a` onto `b`'s left edge (across `yard.column`'s vertical axis)
    // splits a `yard.row` around `b`, with `a` in a new `yard.tabs` before it.
    let b_rect = card_bounds(&shown, "b");
    drag_tab(
        window,
        &mut app,
        &mut visual,
        &shown,
        "TAB-a",
        gpui::point(px(10.), b_rect.center().y),
        Some((
            "DROP-OVERLAY-left",
            Bounds {
                origin: b_rect.origin,
                size: gpui::size(b_rect.size.width * 0.5, b_rect.size.height),
            },
        )),
    );
    assert_eq!(
        lines_since(trace, before),
        [
            "focus-change node=tabs: DEBUG message=focused",
            "none: DEBUG message=drag started node=b",
            "layout-op extension=yard node=b op=move: DEBUG message=node moved index=2 node=b parent=root slot=children",
            "layout-op extension=yard node=b op=move: DEBUG message=recorded user_layer=1",
            "none: DEBUG message=drag started node=c",
            "layout-op extension=yard node=c op=move: DEBUG message=node moved index=4 node=c parent=root slot=children",
            "layout-op extension=yard node=c op=move: DEBUG message=recorded user_layer=2",
            "none: DEBUG message=drag started node=a",
            "layout-op extension=yard node=split-1 op=add: DEBUG message=node added component=yard.row extension=yard index=2 node=split-1 parent=root slot=children",
            "layout-op extension=yard node=split-1 op=add: DEBUG message=recorded user_layer=3",
            "props-read component=yard.row node=split-1: DEBUG message=props read keys=shares",
            "component-create component=yard.row extension=yard node=split-1: DEBUG message=split created axis=row children=0",
            "layout-op extension=yard node=b op=move: DEBUG message=node moved index=0 node=b parent=split-1 slot=children",
            "layout-op extension=yard node=b op=move: DEBUG message=recorded user_layer=4",
            "layout-op extension=yard node=tabs-1 op=add: DEBUG message=node added component=yard.tabs extension=yard index=0 node=tabs-1 parent=split-1 slot=children",
            "layout-op extension=yard node=tabs-1 op=add: DEBUG message=recorded user_layer=5",
            "component-create component=yard.tabs extension=yard node=tabs-1: DEBUG message=tabs created tabs=0",
            "layout-op extension=yard node=a op=move: DEBUG message=node moved index=0 node=a parent=tabs-1 slot=children",
            "layout-op extension=yard node=a op=move: DEBUG message=recorded user_layer=6",
        ]
    );

    // Showing `hidden` confirms `b`'s split landed between `hidden` and `d`,
    // and `c` landed after `d`.
    window
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "hidden", false)
        })
        .unwrap();
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["hidden", "a", "b", "d", "c"]);
}

fn cycle_drop_is_refused(cx: &mut TestAppContext, trace: &Trace) {
    let mut app = cx.new_app();
    app.update(yard_ui::init);
    let shown = Shown::default();

    app.update(|cx| {
        let host = yard_shell::Extension::new(cx, "tour").unwrap();
        let shown = shown.clone();
        host.register(cx, "tour.card", &["body"], move |node, slots, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
                marker: 0,
                shown: shown.clone(),
                slots,
            })
            .into()
        });
        host.place_root(cx, "root", "yard.tabs");
        host.place(cx, "branch", "tour.card", "root", "children");
        host.place(cx, "other", "tour.card", "root", "children");
        host.place(cx, "inner", "yard.row", "branch", "body");
        host.place(cx, "leaf", "tour.card", "inner", "children");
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
    app.simulate_window_resize(window.into(), gpui::size(px(600.), px(600.)));
    draw(window, &mut app, &shown);
    assert_eq!(shown_nodes(&shown), ["branch", "leaf"]);

    let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
    let leaf_rect = card_bounds(&shown, "leaf");
    let before = line_mark(trace);
    drag_tab(
        window,
        &mut app,
        &mut visual,
        &shown,
        "TAB-branch",
        gpui::point(leaf_rect.origin.x + px(15.), leaf_rect.center().y),
        Some((
            "DROP-OVERLAY-left",
            Bounds {
                origin: leaf_rect.origin,
                size: gpui::size(leaf_rect.size.width * 0.5, leaf_rect.size.height),
            },
        )),
    );
    assert_eq!(
        lines_since(trace, before),
        [
            "focus-change node=root: DEBUG message=focused",
            "none: DEBUG message=drag started node=branch",
            "layout-op extension=yard node=branch op=move: INFO message=moving a node into itself or its subtree would make a cycle index=0 node=branch parent=inner slot=children",
        ]
    );
    assert_eq!(shown_nodes(&shown), ["branch", "leaf"]);
}

fn escape_cancel_logs_once_at_debug(cx: &mut TestAppContext, trace: &Trace) {
    let mut app = cx.new_app();
    app.update(yard_ui::init);
    let shown = Shown::default();

    app.update(|cx| {
        let host = yard_shell::Extension::new(cx, "tour").unwrap();
        let shown = shown.clone();
        host.register(cx, "tour.card", &["body"], move |node, slots, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
                marker: 0,
                shown: shown.clone(),
                slots,
            })
            .into()
        });
        host.place_root(cx, "root", "yard.row");
        host.place(cx, "left", "yard.tabs", "root", "children");
        host.place(cx, "right", "yard.tabs", "root", "children");
        host.place(cx, "a", "tour.card", "left", "children");
        host.place(cx, "b", "tour.card", "left", "children");
        host.place(cx, "c", "tour.card", "right", "children");
        host.place(cx, "d", "tour.card", "right", "children");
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
    app.simulate_window_resize(window.into(), gpui::size(px(1200.), px(600.)));
    draw(window, &mut app, &shown);

    let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
    let start = visual.debug_bounds("TAB-a").unwrap().center();
    let c_rect = card_bounds(&shown, "c");
    let target = gpui::point(c_rect.right() - px(10.), c_rect.center().y);
    let before = line_mark(trace);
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
    visual.simulate_keystrokes("escape");
    draw(window, &mut app, &shown);
    visual.simulate_mouse_up(target, gpui::MouseButton::Left, Default::default());
    draw(window, &mut app, &shown);

    let lines = lines_since(trace, before);
    let cancelled = lines
        .iter()
        .filter(|line| line.contains("DEBUG") && line.contains("drag cancelled"))
        .count();
    assert_eq!(
        cancelled, 1,
        "expected one `drag cancelled` at DEBUG, got {lines:#?}"
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.contains("node moved") || line.contains("drop ignored")),
        "a cancelled drag must not move or ignore a drop: {lines:#?}"
    );
}

fn center_drop_on_row_child_logs_drop_ignored(cx: &mut TestAppContext, trace: &Trace) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    app.update(yard_ui::init);
    let shown = Shown::default();

    app.update(|cx| {
        yard_shell::set_layout_file(cx, file.clone());
        let host = yard_shell::Extension::new(cx, "tour").unwrap();
        let shown = shown.clone();
        host.register(cx, "tour.card", &["body"], move |node, slots, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
                marker: 0,
                shown: shown.clone(),
                slots,
            })
            .into()
        });
        host.place_root(cx, "root", "yard.row");
        host.place(cx, "a", "tour.card", "root", "children");
        host.place(cx, "tabs", "yard.tabs", "root", "children");
        host.place(cx, "b", "tour.card", "tabs", "children");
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
    app.simulate_window_resize(window.into(), gpui::size(px(800.), px(600.)));
    draw(window, &mut app, &shown);
    app.executor()
        .advance_clock(std::time::Duration::from_millis(150));
    app.run_until_parked();

    let saved_before = std::fs::read(&file).ok();
    let len_before = window
        .update(&mut app, |_, window, cx| {
            yard_shell::user_layer_len(window, cx)
        })
        .unwrap();
    let shown_before = shown_nodes(&shown);
    let a_rect = card_bounds(&shown, "a");
    let b_rect = card_bounds(&shown, "b");
    let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
    let before = line_mark(trace);

    drag_tab(
        window,
        &mut app,
        &mut visual,
        &shown,
        "TAB-b",
        a_rect.center(),
        None,
    );
    app.executor()
        .advance_clock(std::time::Duration::from_millis(150));
    app.run_until_parked();

    let lines = lines_since(trace, before);
    let ignored = lines
        .iter()
        .filter(|line| {
            line.contains("DEBUG") && line.contains("drop ignored") && line.contains("node=b")
        })
        .count();
    assert_eq!(
        ignored, 1,
        "expected one `drop ignored` for b on center of row child a, got {lines:#?}"
    );
    for forbidden in ["node moved", "node added", "node removed", "saved"] {
        assert!(
            !lines.iter().any(|line| line.contains(forbidden)),
            "unexpected {forbidden:?} for ignored center drop: {lines:#?}"
        );
    }
    assert_eq!(shown_nodes(&shown), shown_before);
    assert_eq!(card_bounds(&shown, "a"), a_rect);
    assert_eq!(card_bounds(&shown, "b"), b_rect);
    assert_eq!(
        window
            .update(&mut app, |_, window, cx| {
                yard_shell::user_layer_len(window, cx)
            })
            .unwrap(),
        len_before
    );
    assert_eq!(std::fs::read(&file).ok(), saved_before);
}
