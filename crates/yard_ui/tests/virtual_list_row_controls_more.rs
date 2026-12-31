#[path = "support/virtual_list.rs"]
mod base;
#[path = "support/virtual_list_interaction.rs"]
mod interaction;

use accesskit_consumer::Tree as ConsumerTree;
use base::{ScaleSettings, bounds, init_scale_settings, open, set_scale};
use gpui::{
    AppContext, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyBinding,
    KeyUpEvent, Keystroke, ParentElement, Render, Role, StyleRefinement, Styled, TestAppContext,
    VisualTestContext, Window,
    accesskit::{Node, NodeId, TreeUpdate},
    div, px, size,
};
use interaction::{click_selector, draw, focus_list, is_list_focused, press_key};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use yard_ui::{
    Button, Label, RadioGroup, Reveal, Space, VirtualList, VirtualListEvent, VirtualListRow,
    h_flex, v_flex,
};

gpui::actions!(
    virtual_list_row_controls_more_test,
    [NextStop, PreviousStop]
);

type ScaleConfig = (&'static str, f32);
type RecordedEvents = Rc<RefCell<Vec<VirtualListEvent>>>;
type RecordedActions = Rc<RefCell<Vec<String>>>;
type RenderCounter = Rc<Cell<usize>>;
type RowIds = Rc<RefCell<Vec<u64>>>;
type RadioSelection = Rc<Cell<Option<usize>>>;
type RadioCalls = Rc<RefCell<Vec<usize>>>;

const DENSITIES: [ScaleConfig; 2] = [("compact", 16.), ("comfortable", 16.)];

struct HostFixture {
    visual: VisualTestContext,
    before: FocusHandle,
    after: FocusHandle,
    _scale: ScaleSettings,
}

fn open_in_host(
    cx: &mut TestAppContext,
    list: Entity<VirtualList>,
    scale: ScaleSettings,
    width: f32,
    height: f32,
) -> HostFixture {
    let (before, after) = cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new("tab", NextStop, Some("Host")),
            KeyBinding::new("shift-tab", PreviousStop, Some("Host")),
        ]);
        (
            cx.focus_handle().tab_stop(true),
            cx.focus_handle().tab_stop(true),
        )
    });
    let visual = open(cx, width + 60., height + 160., {
        let (list, before, after) = (list.clone(), before.clone(), after.clone());
        move |_, cx| {
            v_flex()
                .size_full()
                .gap(Space::S8.rems(cx))
                .p(Space::S8.rems(cx))
                .key_context("Host")
                .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
                .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
                .child(
                    div().debug_selector(|| "HOST-BEFORE".into()).child(
                        Button::new("host-before", "Before")
                            .with_focus_handle(before.clone())
                            .on_click(|_, _| {}),
                    ),
                )
                .child(
                    div()
                        .debug_selector(|| "LIST".into())
                        .w(px(width))
                        .h(px(height))
                        .child(list.clone()),
                )
                .child(
                    div().debug_selector(|| "HOST-AFTER".into()).child(
                        Button::new("host-after", "After")
                            .with_focus_handle(after.clone())
                            .on_click(|_, _| {}),
                    ),
                )
                .into_any_element()
        }
    });
    HostFixture {
        visual,
        before,
        after,
        _scale: scale,
    }
}

fn focus_handle(visual: &mut VisualTestContext, handle: &FocusHandle) {
    visual.update(|window, cx| {
        window.activate_window();
        handle.focus(window, cx);
    });
    draw(visual);
}

fn is_focused(visual: &mut VisualTestContext, handle: &FocusHandle) -> bool {
    visual.update(|window, _| handle.is_focused(window))
}

fn focused_handle(visual: &mut VisualTestContext) -> Option<FocusHandle> {
    visual.update(|window, cx| window.focused(cx))
}

fn focus_in_list_control(visual: &mut VisualTestContext, list: &Entity<VirtualList>) -> bool {
    !is_list_focused(visual, list)
        && visual.update(|window, cx| list.read(cx).focus_handle(cx).contains_focused(window, cx))
}

fn has_focus_ring_on(visual: &mut VisualTestContext, selector: &'static str) -> bool {
    let rect = bounds(visual, selector);
    let outer = rect.dilate(px(8.));
    visual.update(|window, cx| {
        let color = yard_ui::palette(cx).border_focused;
        let scale = window.scale_factor();
        window.painted_quads().iter().any(|quad| {
            if quad.border_color != color || quad.border_widths.top.as_f32() <= 0. {
                return false;
            }
            let quad_rect = quad.bounds.map(|edge| px(edge.as_f32() / scale));
            outer.contains(&quad_rect.origin)
                && outer.contains(&quad_rect.bottom_right())
                && rect.contains(&quad_rect.center())
        })
    })
}

fn activated_events(events: &RecordedEvents) -> Vec<usize> {
    events
        .borrow()
        .iter()
        .filter_map(|event| match *event {
            VirtualListEvent::Activated { index } => Some(index),
            _ => None,
        })
        .collect()
}

fn node(tree: &TreeUpdate, id: NodeId) -> &Node {
    &tree
        .nodes
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .unwrap_or_else(|| panic!("missing AccessKit node {id:?}"))
        .1
}

fn list_node(tree: &TreeUpdate) -> (NodeId, &Node) {
    let (id, node) = tree
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::List)
        .expect("List root node");
    (*id, node)
}

// ---------------------------------------------------------------------------
// Case 1: Cached child views inside a virtual list row.
// ---------------------------------------------------------------------------

struct CachedRowButtons {
    renders: RenderCounter,
    actions: RecordedActions,
}

impl Render for CachedRowButtons {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        self.renders.set(self.renders.get() + 1);
        let a_first = self.actions.clone();
        let a_second = self.actions.clone();
        h_flex()
            .size_full()
            .items_center()
            .gap(Space::S8.rems(cx))
            .child(
                Button::new("cached-row-btn-a", "Cached A").on_click(move |_, _| {
                    a_first.borrow_mut().push("cached-a".into());
                }),
            )
            .child(
                Button::new("cached-row-btn-b", "Cached B").on_click(move |_, _| {
                    a_second.borrow_mut().push("cached-b".into());
                }),
            )
    }
}

struct CachedRowHost {
    tick: usize,
    host_renders: RenderCounter,
    before: FocusHandle,
    after: FocusHandle,
    list: Entity<VirtualList>,
}

impl Render for CachedRowHost {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        self.host_renders.set(self.host_renders.get() + 1);
        let _tick = self.tick;
        v_flex()
            .size_full()
            .gap(Space::S8.rems(cx))
            .p(Space::S8.rems(cx))
            .key_context("Host")
            .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
            .child(
                Button::new("cached-host-before", "Before")
                    .with_focus_handle(self.before.clone())
                    .on_click(|_, _| {}),
            )
            .child(
                div()
                    .debug_selector(|| "LIST".into())
                    .w(px(640.))
                    .h(px(260.))
                    .child(self.list.clone()),
            )
            .child(
                Button::new("cached-host-after", "After")
                    .with_focus_handle(self.after.clone())
                    .on_click(|_, _| {}),
            )
    }
}

fn replay_cached_frame(
    visual: &mut VisualTestContext,
    host_entity: &Entity<CachedRowHost>,
    host_renders: &RenderCounter,
    row_renders: &RenderCounter,
    cached_renders: &RenderCounter,
    context: &str,
) {
    // GPUI refreshes cached views after Window::focus; settle any pending refresh first.
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.run_until_parked();

    let host_before = host_renders.get();
    let row_before = row_renders.get();
    let cached_before = cached_renders.get();

    visual.update(|_, cx| {
        host_entity.update(cx, |host, cx| {
            host.tick += 1;
            cx.notify();
        });
    });
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.run_until_parked();

    assert!(
        host_renders.get() > host_before,
        "{context}: host view must re-render"
    );
    assert!(
        row_renders.get() > row_before,
        "{context}: list must re-render row 0"
    );
    assert_eq!(
        cached_renders.get(),
        cached_before,
        "{context}: GPUI must replay the cached child view without rendering it again"
    );
}

fn dispatch_key_without_refresh(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.run_until_parked();
}

#[gpui::test]
fn cached_child_view_controls_stay_in_reading_order_and_keep_focus_across_replayed_frames(
    cx: &mut TestAppContext,
) {
    let host_renders: RenderCounter = Rc::new(Cell::new(0));
    let row_renders: RenderCounter = Rc::new(Cell::new(0));
    let cached_renders: RenderCounter = Rc::new(Cell::new(0));
    let actions: RecordedActions = Rc::new(RefCell::new(Vec::new()));

    let (_scale, before, after, list, host_slot) = cx.update(|cx| {
        let scale = init_scale_settings(cx);
        cx.bind_keys([
            KeyBinding::new("tab", NextStop, Some("Host")),
            KeyBinding::new("shift-tab", PreviousStop, Some("Host")),
        ]);
        let before = cx.focus_handle().tab_stop(true);
        let after = cx.focus_handle().tab_stop(true);
        let cached = cx.new(|_| CachedRowButtons {
            renders: cached_renders.clone(),
            actions: actions.clone(),
        });
        let render_row_counter = row_renders.clone();
        let render_actions = actions.clone();
        let list = cx.new(|cx| {
            VirtualList::new(
                "cached-child-row-list",
                "Cached child row list",
                3,
                |index, _| gpui::ElementId::Integer(index as u64),
                move |index, _, _, cx| {
                    if index == 0 {
                        render_row_counter.set(render_row_counter.get() + 1);
                        let a_start = render_actions.clone();
                        let a_end = render_actions.clone();
                        VirtualListRow::new(
                            h_flex()
                                .w_full()
                                .items_center()
                                .p(Space::S6.rems(cx))
                                .gap(Space::S8.rems(cx))
                                .child(Button::new("cached-row-start", "Start").on_click(
                                    move |_, _| {
                                        a_start.borrow_mut().push("start".into());
                                    },
                                ))
                                .child(
                                    cached.clone().cached(
                                        StyleRefinement::default()
                                            .w(px(260.))
                                            .h(px(40.))
                                            .flex_none(),
                                    ),
                                )
                                .child(Button::new("cached-row-end", "End").on_click(
                                    move |_, _| {
                                        a_end.borrow_mut().push("end".into());
                                    },
                                )),
                        )
                        .aria_label("Cached row 0")
                    } else {
                        VirtualListRow::new(
                            div()
                                .w_full()
                                .p(Space::S6.rems(cx))
                                .child(Label::new(format!("Plain row {index}"))),
                        )
                    }
                },
                cx,
            )
        });
        let host_task = cx.open_window(
            gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                    gpui::Point::default(),
                    size(px(720.), px(420.)),
                ))),
                ..Default::default()
            },
            {
                let (host_renders, before, after, list) = (
                    host_renders.clone(),
                    before.clone(),
                    after.clone(),
                    list.clone(),
                );
                move |_, cx| {
                    cx.new(|_| CachedRowHost {
                        tick: 0,
                        host_renders,
                        before,
                        after,
                        list,
                    })
                }
            },
        );
        let host_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let host_out = host_slot.clone();
        cx.spawn(async move |_| {
            *host_out.borrow_mut() = Some(host_task.await);
        })
        .detach();
        (scale, before, after, list, host_slot)
    });
    cx.run_until_parked();
    let host_window = host_slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();

    let host_entity = host_window.entity(cx).unwrap();
    let mut visual = VisualTestContext::from_window(host_window.into(), cx);
    visual.update(|window, cx| {
        window.activate_window();
        list.read(cx).focus_handle(cx).focus(window, cx);
    });
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.run_until_parked();
    assert!(
        cached_renders.get() >= 1,
        "cached child view must render on the opening frame"
    );

    // Tab forward in reading order after cached-view replay frames:
    // list -> Start -> Cached A -> Cached B -> End -> After.
    let mut handles = Vec::new();
    for expected in ["start", "cached-a", "cached-b", "end"] {
        replay_cached_frame(
            &mut visual,
            &host_entity,
            &host_renders,
            &row_renders,
            &cached_renders,
            &format!("before Tab to {expected}"),
        );
        dispatch_key_without_refresh(&mut visual, "tab");
        assert!(
            focus_in_list_control(&mut visual, &list),
            "Tab after cached-view replay must keep focus inside row 0 controls ({expected})"
        );
        let focused = focused_handle(&mut visual).expect("focused row control");
        actions.borrow_mut().clear();
        dispatch_key_without_refresh(&mut visual, "space");
        assert_eq!(
            *actions.borrow(),
            vec![expected],
            "Tab after cached-view replay must reach {expected} in reading order"
        );
        handles.push(focused);

        // A focused control inside the cached view must survive a subsequent replayed frame
        // without being treated as gone.
        if expected == "cached-a" || expected == "cached-b" {
            let cached_focus = handles.last().unwrap().clone();
            replay_cached_frame(
                &mut visual,
                &host_entity,
                &host_renders,
                &row_renders,
                &cached_renders,
                &format!("while {expected} holds focus"),
            );
            assert_eq!(
                focused_handle(&mut visual),
                Some(cached_focus),
                "replaying the cached child view must not drop focus from {expected} back to the list"
            );
            assert!(
                !is_list_focused(&mut visual, &list),
                "list must not reclaim focus while {expected} inside cached view is still present"
            );
            actions.borrow_mut().clear();
            dispatch_key_without_refresh(&mut visual, "space");
            assert_eq!(
                *actions.borrow(),
                vec![expected],
                "{expected} must remain active after cached-view replay"
            );
        }
    }

    // Shift-Tab from End walks backwards across replayed frames:
    // End -> Cached B -> Cached A -> Start -> list.
    for (expected_name, expected_handle) in [
        ("cached-b", &handles[2]),
        ("cached-a", &handles[1]),
        ("start", &handles[0]),
    ] {
        replay_cached_frame(
            &mut visual,
            &host_entity,
            &host_renders,
            &row_renders,
            &cached_renders,
            &format!("before Shift-Tab to {expected_name}"),
        );
        dispatch_key_without_refresh(&mut visual, "shift-tab");
        assert_eq!(
            focused_handle(&mut visual).as_ref(),
            Some(expected_handle),
            "Shift-Tab after cached-view replay must reach {expected_name} in reverse reading order"
        );
    }
    replay_cached_frame(
        &mut visual,
        &host_entity,
        &host_renders,
        &row_renders,
        &cached_renders,
        "before Shift-Tab from Start back to list",
    );
    dispatch_key_without_refresh(&mut visual, "shift-tab");
    assert!(
        is_list_focused(&mut visual, &list),
        "Shift-Tab before Start on a replayed frame must return focus to the list"
    );
    assert!(!is_focused(&mut visual, &before));

    // Tab forward past End on a replayed frame leaves the list to After.
    for _ in 0..4 {
        dispatch_key_without_refresh(&mut visual, "tab");
    }
    assert_eq!(focused_handle(&mut visual).as_ref(), Some(&handles[3]));
    replay_cached_frame(
        &mut visual,
        &host_entity,
        &host_renders,
        &row_renders,
        &cached_renders,
        "before Tab past End",
    );
    dispatch_key_without_refresh(&mut visual, "tab");
    assert!(
        is_focused(&mut visual, &after),
        "Tab after End on a replayed frame must leave the list to After"
    );
}

// ---------------------------------------------------------------------------
// Case 2: Controlled RadioGroup with retained selection stays one Tab stop.
// ---------------------------------------------------------------------------

#[gpui::test]
fn controlled_radio_group_with_retained_selection_is_a_single_tab_stop(cx: &mut TestAppContext) {
    for (density, font) in DENSITIES {
        let mut app = cx.new_app();
        let row0_selected: RadioSelection = Rc::new(Cell::new(Some(2)));
        let row1_selected: RadioSelection = Rc::new(Cell::new(Some(2)));
        let row0_calls: RadioCalls = Rc::new(RefCell::new(Vec::new()));
        let row1_calls: RadioCalls = Rc::new(RefCell::new(Vec::new()));
        let actions: RecordedActions = Rc::new(RefCell::new(Vec::new()));

        let (scale, list) = app.update(|cx| {
            let scale = init_scale_settings(cx);
            let r0_sel = row0_selected.clone();
            let r1_sel = row1_selected.clone();
            let r0_calls = row0_calls.clone();
            let r1_calls = row1_calls.clone();
            let render_actions = actions.clone();
            let list = cx.new(|cx| {
                VirtualList::new(
                    "retained-radio-list",
                    "Retained radio list",
                    2,
                    |index, _| gpui::ElementId::Integer(index as u64),
                    move |index, _, _, cx| {
                        let body = if index == 0 {
                            let calls = r0_calls.clone();
                            let after_actions = render_actions.clone();
                            h_flex()
                                .w_full()
                                .items_center()
                                .p(Space::S6.rems(cx))
                                .gap(Space::S8.rems(cx))
                                .child(
                                    RadioGroup::new("rg0", "First choice")
                                        .horizontal()
                                        .option("rg0-opt-0", "Zero")
                                        .option("rg0-opt-1", "One")
                                        .option("rg0-opt-2", "Two")
                                        .selected(r0_sel.get())
                                        .on_change(move |choice, _, _| {
                                            // Controlled: records callback without mutating selection.
                                            calls.borrow_mut().push(choice);
                                        }),
                                )
                                .child(div().debug_selector(|| "RG0-AFTER".into()).child(
                                    Button::new("rg0-after", "Next").on_click(move |_, _| {
                                        after_actions.borrow_mut().push("rg0-after".into());
                                    }),
                                ))
                                .into_any_element()
                        } else {
                            let calls = r1_calls.clone();
                            let before_actions = render_actions.clone();
                            let after_actions = render_actions.clone();
                            h_flex()
                                .w_full()
                                .items_center()
                                .p(Space::S6.rems(cx))
                                .gap(Space::S8.rems(cx))
                                .child(div().debug_selector(|| "RG1-BEFORE".into()).child(
                                    Button::new("rg1-before", "Prev").on_click(move |_, _| {
                                        before_actions.borrow_mut().push("rg1-before".into());
                                    }),
                                ))
                                .child(
                                    RadioGroup::new("rg1", "Second choice")
                                        .horizontal()
                                        .option("rg1-opt-0", "Zero")
                                        .option("rg1-opt-1", "One")
                                        .option("rg1-opt-2", "Two")
                                        .selected(r1_sel.get())
                                        .on_change(move |choice, _, _| {
                                            // Controlled: records callback without mutating selection.
                                            calls.borrow_mut().push(choice);
                                        }),
                                )
                                .child(div().debug_selector(|| "RG1-AFTER".into()).child(
                                    Button::new("rg1-after", "Next").on_click(move |_, _| {
                                        after_actions.borrow_mut().push("rg1-after".into());
                                    }),
                                ))
                                .into_any_element()
                        };
                        VirtualListRow::new(body).aria_label(format!("Radio row {index}"))
                    },
                    cx,
                )
            });
            (scale, list)
        });

        let mut host = open_in_host(&mut app, list.clone(), scale, 640., 320.);
        set_scale(&mut host.visual, density, font);
        draw(&mut host.visual);
        focus_list(&mut host.visual, &list);

        // Row 0: [RadioGroup(selected=2), Button].
        // Tab into group lands on selected option 2.
        press_key(&mut host.visual, "tab");
        assert!(
            has_focus_ring_on(&mut host.visual, "rg0-opt-2"),
            "{density}: Tab must enter RadioGroup on selected option 2"
        );

        // Press Up: focus moves to option 1 while controlled selection remains 2.
        press_key(&mut host.visual, "up");
        assert_eq!(row0_selected.get(), Some(2));
        assert_eq!(*row0_calls.borrow(), vec![1]);
        assert!(
            has_focus_ring_on(&mut host.visual, "rg0-opt-1"),
            "{density}: Up inside RadioGroup must move focus to option 1"
        );
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(0));

        // Tab from option 1 must go to the following Button, NEVER to option 2.
        press_key(&mut host.visual, "tab");
        assert!(
            has_focus_ring_on(&mut host.visual, "RG0-AFTER"),
            "{density}: Tab from option 1 with retained selection 2 must move to the Button, not option 2"
        );
        assert!(!has_focus_ring_on(&mut host.visual, "rg0-opt-2"));

        // Shift-Tab from the Button enters the RadioGroup once, and Shift-Tab again returns to the list.
        press_key(&mut host.visual, "shift-tab");
        assert!(
            has_focus_ring_on(&mut host.visual, "rg0-opt-2"),
            "{density}: Shift-Tab from the Button must enter the RadioGroup once on its entry option"
        );
        press_key(&mut host.visual, "shift-tab");
        assert!(
            is_list_focused(&mut host.visual, &list),
            "{density}: second Shift-Tab must return to the list, never stepping to another radio option"
        );
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(0));

        // Shift-Tab while focused on option 1 (with retained selection 2) also returns to the list directly.
        press_key(&mut host.visual, "tab");
        assert!(has_focus_ring_on(&mut host.visual, "rg0-opt-2"));
        press_key(&mut host.visual, "up");
        assert!(has_focus_ring_on(&mut host.visual, "rg0-opt-1"));
        press_key(&mut host.visual, "shift-tab");
        assert!(
            is_list_focused(&mut host.visual, &list),
            "{density}: Shift-Tab from option 1 must return to the list, never stepping to another option"
        );

        // Row 1: [Before Button, RadioGroup(selected=2), After Button].
        press_key(&mut host.visual, "down");
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(1));

        press_key(&mut host.visual, "tab");
        assert!(has_focus_ring_on(&mut host.visual, "RG1-BEFORE"));

        press_key(&mut host.visual, "tab");
        assert!(
            has_focus_ring_on(&mut host.visual, "rg1-opt-2"),
            "{density}: Tab from Before must enter RadioGroup on selected option 2"
        );

        press_key(&mut host.visual, "up");
        assert_eq!(row1_selected.get(), Some(2));
        assert_eq!(*row1_calls.borrow(), vec![1]);
        assert!(has_focus_ring_on(&mut host.visual, "rg1-opt-1"));

        // Tab moves from option 1 to After Button, never to option 2.
        press_key(&mut host.visual, "tab");
        assert!(
            has_focus_ring_on(&mut host.visual, "RG1-AFTER"),
            "{density}: Tab from option 1 on row 1 must move to After Button, not option 2"
        );

        // Shift-Tab from After enters the RadioGroup once; Shift-Tab again goes to Before Button.
        press_key(&mut host.visual, "shift-tab");
        assert!(
            has_focus_ring_on(&mut host.visual, "rg1-opt-2"),
            "{density}: Shift-Tab from After must enter RadioGroup once"
        );
        press_key(&mut host.visual, "shift-tab");
        assert!(
            has_focus_ring_on(&mut host.visual, "RG1-BEFORE"),
            "{density}: second Shift-Tab must step to the previous control (Before), not another option"
        );

        // Shift-Tab from option 1 (retained selection 2) also goes straight to Before Button.
        press_key(&mut host.visual, "tab");
        assert!(has_focus_ring_on(&mut host.visual, "rg1-opt-2"));
        press_key(&mut host.visual, "up");
        assert!(has_focus_ring_on(&mut host.visual, "rg1-opt-1"));
        press_key(&mut host.visual, "shift-tab");
        assert!(
            has_focus_ring_on(&mut host.visual, "RG1-BEFORE"),
            "{density}: Shift-Tab from option 1 must step to Before Button, not another option"
        );
    }
}

// ---------------------------------------------------------------------------
// Case 3: Row control callback removes its own row and focuses an external handle.
// ---------------------------------------------------------------------------

#[gpui::test]
fn row_button_removing_own_row_and_focusing_external_dialog_keeps_external_focus(
    cx: &mut TestAppContext,
) {
    for (density, font) in DENSITIES {
        let mut app = cx.new_app();
        let row_ids: RowIds = Rc::new(RefCell::new(vec![0, 1, 2, 3, 4]));

        let (scale, dialog_focus, list) = app.update(|cx| {
            let scale = init_scale_settings(cx);
            let dialog_focus = cx.focus_handle().tab_stop(true);
            let ids_for_id = row_ids.clone();
            let ids_for_render = row_ids.clone();
            let dialog_for_render = dialog_focus.clone();
            let list =
                cx.new(|cx| {
                    let entity = cx.weak_entity();
                    VirtualList::new(
                        "remove-and-focus-dialog-list",
                        "Dialog handoff list",
                        5,
                        move |index, _| gpui::ElementId::Integer(ids_for_id.borrow()[index]),
                        move |index, _, _, cx| {
                            let row_id = ids_for_render.borrow()[index];
                            let ids_open = ids_for_render.clone();
                            let entity_open = entity.clone();
                            let dialog = dialog_for_render.clone();
                            let ids_plain = ids_for_render.clone();
                            let entity_plain = entity.clone();
                            VirtualListRow::new(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .p(Space::S6.rems(cx))
                                    .gap(Space::S8.rems(cx))
                                    .child(Label::new(format!("Item {row_id}")))
                                    .child(
                                        div()
                                            .debug_selector(move || format!("OPEN-DIALOG/{row_id}"))
                                            .child(
                                                Button::new(
                                                    ("open-dialog", row_id as usize),
                                                    "Open dialog",
                                                )
                                                .on_click(move |window, cx| {
                                                    let pos = ids_open
                                                        .borrow()
                                                        .iter()
                                                        .position(|&candidate| candidate == row_id);
                                                    if let Some(pos) = pos {
                                                        ids_open.borrow_mut().remove(pos);
                                                        let _ =
                                                            entity_open.update(cx, |list, cx| {
                                                                list.splice(pos..pos + 1, 0, cx)
                                                                    .unwrap();
                                                            });
                                                    }
                                                    dialog.focus(window, cx);
                                                }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .debug_selector(move || {
                                                format!("REMOVE-PLAIN/{row_id}")
                                            })
                                            .child(
                                                Button::new(
                                                    ("remove-plain", row_id as usize),
                                                    "Delete",
                                                )
                                                .on_click(move |_, cx| {
                                                    let pos = ids_plain
                                                        .borrow()
                                                        .iter()
                                                        .position(|&candidate| candidate == row_id);
                                                    if let Some(pos) = pos {
                                                        ids_plain.borrow_mut().remove(pos);
                                                        let _ =
                                                            entity_plain.update(cx, |list, cx| {
                                                                list.splice(pos..pos + 1, 0, cx)
                                                                    .unwrap();
                                                            });
                                                    }
                                                }),
                                            ),
                                    ),
                            )
                            .aria_label(format!("Item {row_id}"))
                        },
                        cx,
                    )
                });
            (scale, dialog_focus, list)
        });

        let mut visual = open(&mut app, 640., 460., {
            let (list, dialog_focus) = (list.clone(), dialog_focus.clone());
            move |_, cx| {
                v_flex()
                    .size_full()
                    .gap(Space::S8.rems(cx))
                    .p(Space::S8.rems(cx))
                    .child(
                        div()
                            .debug_selector(|| "LIST".into())
                            .w(px(560.))
                            .h(px(300.))
                            .child(list.clone()),
                    )
                    .child(
                        div()
                            .id("external-dialog")
                            .debug_selector(|| "EXTERNAL-DIALOG".into())
                            .track_focus(&dialog_focus)
                            .p(Space::S6.rems(cx))
                            .child(Label::new("External dialog")),
                    )
                    .into_any_element()
            }
        });
        let _scale = scale;
        set_scale(&mut visual, density, font);
        draw(&mut visual);
        focus_list(&mut visual, &list);

        // 1. Mouse click: removes row 1 and moves focus to external dialog in the same update.
        click_selector(&mut visual, "OPEN-DIALOG/1");
        draw(&mut visual);
        draw(&mut visual);
        assert_eq!(visual.read(|cx| list.read(cx).count()), 4);
        assert!(visual.debug_bounds("OPEN-DIALOG/1").is_none());
        assert!(
            is_focused(&mut visual, &dialog_focus),
            "{density}: after click removes row and focuses external dialog, dialog must keep focus"
        );
        assert!(
            !is_list_focused(&mut visual, &list) && !focus_in_list_control(&mut visual, &list),
            "{density}: list must not steal focus back from external dialog after click"
        );

        // 2. Enter key: focus row id=2's Open dialog button via Tab, then press Enter.
        focus_list(&mut visual, &list);
        visual.update(|_, cx| {
            list.update(cx, |list, cx| list.set_active(Some(1), Reveal::Nearest, cx))
        });
        draw(&mut visual);
        press_key(&mut visual, "tab");
        assert!(
            has_focus_ring_on(&mut visual, "OPEN-DIALOG/2"),
            "{density}: Tab must focus Open dialog on row id=2"
        );
        press_key(&mut visual, "enter");
        draw(&mut visual);
        draw(&mut visual);
        assert_eq!(visual.read(|cx| list.read(cx).count()), 3);
        assert!(visual.debug_bounds("OPEN-DIALOG/2").is_none());
        assert!(
            is_focused(&mut visual, &dialog_focus),
            "{density}: after Enter removes row and focuses external dialog, dialog must keep focus"
        );
        assert!(
            !is_list_focused(&mut visual, &list) && !focus_in_list_control(&mut visual, &list),
            "{density}: list must not steal focus back from external dialog after Enter"
        );

        // 3. Plain case: removing the row of a focused control without moving focus elsewhere
        //    still returns focus to the list.
        focus_list(&mut visual, &list);
        visual.update(|_, cx| {
            list.update(cx, |list, cx| list.set_active(Some(1), Reveal::Nearest, cx))
        });
        draw(&mut visual);
        press_key(&mut visual, "tab");
        press_key(&mut visual, "tab");
        assert!(
            has_focus_ring_on(&mut visual, "REMOVE-PLAIN/3"),
            "{density}: second Tab must focus Delete on row id=3"
        );
        press_key(&mut visual, "enter");
        draw(&mut visual);
        draw(&mut visual);
        assert_eq!(visual.read(|cx| list.read(cx).count()), 2);
        assert!(visual.debug_bounds("REMOVE-PLAIN/3").is_none());
        assert!(
            is_list_focused(&mut visual, &list),
            "{density}: removing the row of a focused control without moving focus elsewhere must return focus to the list"
        );
        assert!(!is_focused(&mut visual, &dialog_focus));
    }
}

// ---------------------------------------------------------------------------
// Case 6: A list whose rows have no controls keeps its a11y snapshot and Tab behavior.
// ---------------------------------------------------------------------------

#[gpui::test]
fn plain_list_without_controls_keeps_a11y_snapshot_and_tab_behavior(cx: &mut TestAppContext) {
    for (density, font) in DENSITIES {
        let mut app = cx.new_app();
        let events: RecordedEvents = Rc::new(RefCell::new(Vec::new()));

        let (scale, list, _sub) = app.update(|cx| {
            let scale = init_scale_settings(cx);
            let list = cx.new(|cx| {
                VirtualList::new(
                    "plain-no-controls-list",
                    "Plain messages",
                    5,
                    |index, _| gpui::ElementId::Name(format!("plain-row-{index}").into()),
                    |index, _, _, cx| {
                        let body = div()
                            .w_full()
                            .p(Space::S6.rems(cx))
                            .child(Label::new(format!("Plain row {index}")));
                        if index % 2 == 0 {
                            VirtualListRow::new(body).aria_label(format!("Plain item {index}"))
                        } else {
                            VirtualListRow::new(body)
                        }
                    },
                    cx,
                )
            });
            let recorded = events.clone();
            let sub = cx.subscribe(&list, move |_, event: &VirtualListEvent, _| {
                recorded.borrow_mut().push(*event);
            });
            (scale, list, sub)
        });

        let mut host = open_in_host(&mut app, list.clone(), scale, 480., 300.);
        set_scale(&mut host.visual, density, font);
        draw(&mut host.visual);

        // Tab from Before enters the list on row 0.
        focus_handle(&mut host.visual, &host.before);
        press_key(&mut host.visual, "tab");
        assert!(is_list_focused(&mut host.visual, &list));
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(0));

        // Accessibility snapshot has only the List root and its 5 ListItem rows (no extra nodes).
        let snap0 = host
            .visual
            .update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
        let (_, root0) = list_node(&snap0);
        assert_eq!(root0.role(), Role::List);
        assert_eq!(root0.label(), Some("Plain messages"));
        assert_eq!(root0.size_of_set(), Some(5));
        assert_eq!(root0.children().len(), 5);
        assert_eq!(
            snap0.nodes.len(),
            1 + root0.children().len(),
            "{density}: a list with no controls must not add extra accessibility nodes"
        );
        for (index, &row_id) in root0.children().iter().enumerate() {
            let item = node(&snap0, row_id);
            assert_eq!(item.role(), Role::ListItem);
            assert_eq!(item.position_in_set(), Some(index));
            assert!(
                item.children().is_empty(),
                "{density}: row {index} without controls must have no child accessibility nodes"
            );
            let expected_label = if index % 2 == 0 {
                format!("Plain item {index}")
            } else {
                format!("Item {} of 5", index + 1)
            };
            assert_eq!(item.label(), Some(expected_label.as_str()));
        }
        let row0_id = root0.children()[0];
        assert_eq!(root0.active_descendant(), Some(row0_id));
        assert_eq!(snap0.focus, row0_id);
        assert_eq!(node(&snap0, row0_id).description(), Some("Item 1 of 5"));
        let consumer0 = ConsumerTree::new(snap0, true);
        assert_eq!(consumer0.state().focus().unwrap().role(), Role::ListItem);

        // Tab leaves the list forwards directly to After; Shift-Tab returns to list, then to Before.
        press_key(&mut host.visual, "tab");
        assert!(
            is_focused(&mut host.visual, &host.after),
            "{density}: Tab on a list with no controls must leave the list forwards"
        );
        press_key(&mut host.visual, "shift-tab");
        assert!(is_list_focused(&mut host.visual, &list));
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(0));
        press_key(&mut host.visual, "shift-tab");
        assert!(
            is_focused(&mut host.visual, &host.before),
            "{density}: Shift-Tab on a list with no controls must leave the list backwards"
        );

        // Move down to row 2, verify snapshot still has no extra nodes and Tab still leaves.
        press_key(&mut host.visual, "tab");
        press_key(&mut host.visual, "down");
        press_key(&mut host.visual, "down");
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(2));

        let snap2 = host
            .visual
            .update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
        let (_, root2) = list_node(&snap2);
        assert_eq!(snap2.nodes.len(), 6);
        for &row_id in root2.children() {
            assert!(node(&snap2, row_id).children().is_empty());
        }
        let row2_id = root2.children()[2];
        assert_eq!(root2.active_descendant(), Some(row2_id));
        assert_eq!(snap2.focus, row2_id);
        assert_eq!(node(&snap2, row2_id).description(), Some("Item 3 of 5"));
        let _ = ConsumerTree::new(snap2, true);

        press_key(&mut host.visual, "tab");
        assert!(is_focused(&mut host.visual, &host.after));
        press_key(&mut host.visual, "shift-tab");
        assert!(is_list_focused(&mut host.visual, &list));
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(2));
        assert!(
            activated_events(&events).is_empty(),
            "{density}: Tab navigation on a plain list must never activate a row"
        );

        press_key(&mut host.visual, "enter");
        assert_eq!(activated_events(&events), vec![2]);
    }
}
