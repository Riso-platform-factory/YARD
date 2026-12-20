#[path = "support/virtual_list.rs"]
mod base;
#[path = "support/virtual_list_interaction.rs"]
mod interaction;

use accesskit_consumer::Tree as ConsumerTree;
use base::{ScaleSettings, bounds, init_scale_settings, open, set_scale, wheel};
use gpui::{
    AppContext, Bounds, ElementId, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement,
    KeyBinding, ParentElement, Pixels, Role, Styled, TestAppContext, VisualTestContext,
    accesskit::{Node, NodeId, TreeUpdate},
    div, px,
};
use interaction::{click_selector, draw, focus_list, is_list_focused, press_key};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{Arc, Mutex},
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_ui::{
    Button, CheckState, Checkbox, IconButton, IconName, Label, RadioGroup, Space, Switch,
    VirtualList, VirtualListEvent, VirtualListRow, h_flex, v_flex,
};

gpui::actions!(virtual_list_row_controls_test, [NextStop, PreviousStop]);

type ScaleConfig = (&'static str, f32);
type RecordedEvents = Rc<RefCell<Vec<VirtualListEvent>>>;
type RecordedActions = Rc<RefCell<Vec<String>>>;
type RowStates = Rc<RefCell<Vec<RowModel>>>;
type CapturedLines = Arc<Mutex<Vec<(Level, String, String)>>>;

const DENSITIES: [ScaleConfig; 2] = [("compact", 16.), ("comfortable", 16.)];
const GEOMETRY_SCALES: [ScaleConfig; 3] =
    [("compact", 16.), ("comfortable", 16.), ("comfortable", 24.)];

// Serialize this binary so `duplicate_control_ids_keep_drawing_and_log_warn_without_id`
// never races with non-capturing tests over `tracing` callsite interest caching.
static TEST_LOCK: Mutex<()> = Mutex::new(());

fn lock_test() -> std::sync::MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone)]
struct RowModel {
    id: u64,
    extra_lines: usize,
    checked: bool,
    pinned: bool,
    radio: Option<usize>,
    show_transient: bool,
    show_primary: bool,
}

impl RowModel {
    fn new(id: u64) -> Self {
        Self {
            id,
            extra_lines: 0,
            checked: false,
            pinned: false,
            radio: None,
            show_transient: true,
            show_primary: true,
        }
    }
}

struct HostFixture {
    visual: VisualTestContext,
    before: FocusHandle,
    after: FocusHandle,
    leaked_keys: Rc<Cell<usize>>,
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
    let leaked_keys = Rc::new(Cell::new(0));
    let visual = open(cx, width + 60., height + 160., {
        let (list, before, after, leaked_keys) = (
            list.clone(),
            before.clone(),
            after.clone(),
            leaked_keys.clone(),
        );
        move |_, cx| {
            let leaked_keys = leaked_keys.clone();
            v_flex()
                .size_full()
                .gap(Space::S8.rems(cx))
                .p(Space::S8.rems(cx))
                .key_context("Host")
                .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
                .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
                .on_key_down(move |_, _, _| leaked_keys.set(leaked_keys.get() + 1))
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
        leaked_keys,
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

fn assert_within_viewport(rect: Bounds<Pixels>, area: Bounds<Pixels>, context: &str) {
    assert!(
        rect.top() >= area.top() - px(1.5) && rect.bottom() <= area.bottom() + px(1.5),
        "{context}: control {rect:?} must sit within list viewport {area:?}"
    );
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

fn follow_events(events: &RecordedEvents) -> Vec<bool> {
    events
        .borrow()
        .iter()
        .filter_map(|event| match *event {
            VirtualListEvent::FollowChanged { following } => Some(following),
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

fn descendants(tree: &TreeUpdate, root: NodeId) -> Vec<(NodeId, &Node)> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = node(tree, root).children().iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        let current = node(tree, id);
        out.push((id, current));
        for &child in current.children().iter().rev() {
            stack.push(child);
        }
    }
    out
}

fn find_control<'a>(
    tree: &'a TreeUpdate,
    parent: NodeId,
    role: Role,
    label: &str,
) -> (NodeId, &'a Node) {
    descendants(tree, parent)
        .into_iter()
        .find(|(_, current)| current.role() == role && current.label() == Some(label))
        .unwrap_or_else(|| {
            panic!(
                "missing descendant ({role:?}, {label:?}) under {parent:?}; descendants={:?}",
                descendants(tree, parent)
                    .into_iter()
                    .map(|(id, n)| (id, n.role(), n.label()))
                    .collect::<Vec<_>>()
            )
        })
}

fn focus_has_ancestor(tree: &ConsumerTree, role: Role, label: &str) -> bool {
    let mut current = tree.state().focus();
    while let Some(node) = current {
        if node.role() == role && node.label().as_deref() == Some(label) {
            return true;
        }
        current = node.parent();
    }
    false
}

#[derive(Default)]
struct WarnFields(String);

impl Visit for WarnFields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write;
        let _ = write!(self.0, " {}={value:?}", field.name());
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        use std::fmt::Write;
        let _ = write!(self.0, " {}={value}", field.name());
    }
}

#[derive(Clone, Default)]
struct WarnCapture(CapturedLines);

impl Subscriber for WarnCapture {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = WarnFields::default();
        event.record(&mut fields);
        self.0.lock().unwrap().push((
            *event.metadata().level(),
            event.metadata().target().to_owned(),
            fields.0,
        ));
    }

    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

#[gpui::test]
fn tab_traversal_enters_active_row_skips_disabled_leaves_list_and_shift_tab_returns_to_list(
    cx: &mut TestAppContext,
) {
    let _serial = lock_test();
    for (density, font) in DENSITIES {
        let mut app = cx.new_app();
        let rows: RowStates = Rc::new(RefCell::new((0..5).map(RowModel::new).collect()));
        let actions: RecordedActions = Rc::new(RefCell::new(Vec::new()));
        let events: RecordedEvents = Rc::new(RefCell::new(Vec::new()));

        let (scale, list, _sub) = app.update(|cx| {
            let scale = init_scale_settings(cx);
            let render_rows = rows.clone();
            let render_actions = actions.clone();
            let list = cx.new(|cx| {
                let entity = cx.weak_entity();
                VirtualList::new(
                    "tab-row-controls-list",
                    "Tab controls list",
                    5,
                    |index, _| ElementId::Name(format!("tab-row-{index}").into()),
                    move |index, _, _, cx| {
                        let row_id = render_rows.borrow()[index].id;
                        let checked = render_rows.borrow()[index].checked;
                        let pinned = render_rows.borrow()[index].pinned;
                        let radio = render_rows.borrow()[index].radio;
                        let body = match index {
                            0 | 4 => h_flex()
                                .debug_selector(move || format!("ROW/{index}"))
                                .w_full()
                                .p(Space::S6.rems(cx))
                                .child(Label::new(format!("Plain row {index}")))
                                .into_any_element(),
                            1 => {
                                let a_approve = render_actions.clone();
                                let a_disabled = render_actions.clone();
                                let a_open = render_actions.clone();
                                let a_watch = render_actions.clone();
                                let r_watch = render_rows.clone();
                                let e_watch = entity.clone();
                                let a_pin = render_actions.clone();
                                let r_pin = render_rows.clone();
                                let e_pin = entity.clone();
                                let a_radio = render_actions.clone();
                                let r_radio = render_rows.clone();
                                let e_radio = entity.clone();
                                let a_send = render_actions.clone();
                                let row_elem = ElementId::Integer(row_id);
                                v_flex()
                                    .debug_selector(|| "ROW/1".into())
                                    .w_full()
                                    .gap(Space::S6.rems(cx))
                                    .p(Space::S6.rems(cx))
                                    .child(Label::new("Row 1 with all control types"))
                                    .child(
                                        h_flex()
                                            .gap(Space::S8.rems(cx))
                                            .child(
                                                div().debug_selector(|| "R1-APPROVE".into()).child(
                                                    Button::new(
                                                        (row_elem.clone(), "approve"),
                                                        "Approve",
                                                    )
                                                    .on_click(move |_, _| {
                                                        a_approve
                                                            .borrow_mut()
                                                            .push("r1-approve".into());
                                                    }),
                                                ),
                                            )
                                            .child(
                                                div()
                                                    .debug_selector(|| "R1-DISABLED".into())
                                                    .child(
                                                        Button::new(
                                                            (row_elem.clone(), "disabled"),
                                                            "Skip",
                                                        )
                                                        .disabled(true)
                                                        .on_click(move |_, _| {
                                                            a_disabled
                                                                .borrow_mut()
                                                                .push("r1-disabled".into());
                                                        }),
                                                    ),
                                            )
                                            .child(
                                                div().debug_selector(|| "R1-OPEN".into()).child(
                                                    IconButton::new(
                                                        (row_elem.clone(), "open"),
                                                        IconName::Info,
                                                    )
                                                    .aria_label("Open")
                                                    .on_click(move |_, _| {
                                                        a_open.borrow_mut().push("r1-open".into());
                                                    }),
                                                ),
                                            )
                                            .child(
                                                div().debug_selector(|| "R1-WATCH".into()).child(
                                                    Checkbox::new(
                                                        "r1-watch",
                                                        "Watch",
                                                        if checked {
                                                            CheckState::Checked
                                                        } else {
                                                            CheckState::Unchecked
                                                        },
                                                    )
                                                    .on_change(move |next, _, cx| {
                                                        r_watch.borrow_mut()[1].checked =
                                                            next == CheckState::Checked;
                                                        a_watch
                                                            .borrow_mut()
                                                            .push("r1-watch".into());
                                                        let _ =
                                                            e_watch.update(cx, |_, cx| cx.notify());
                                                    }),
                                                ),
                                            )
                                            .child(div().debug_selector(|| "R1-PIN".into()).child(
                                                Switch::new("r1-pin", "Pin", pinned).on_toggle(
                                                    move |on, _, cx| {
                                                        r_pin.borrow_mut()[1].pinned = on;
                                                        a_pin.borrow_mut().push("r1-pin".into());
                                                        let _ =
                                                            e_pin.update(cx, |_, cx| cx.notify());
                                                    },
                                                ),
                                            )),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(Space::S8.rems(cx))
                                            .child(
                                                RadioGroup::new("r1-priority", "Priority")
                                                    .horizontal()
                                                    .option("r1-radio-low", "Low")
                                                    .option("r1-radio-high", "High")
                                                    .selected(radio)
                                                    .on_change(move |choice, _, cx| {
                                                        r_radio.borrow_mut()[1].radio =
                                                            Some(choice);
                                                        a_radio
                                                            .borrow_mut()
                                                            .push(format!("r1-radio-{choice}"));
                                                        let _ =
                                                            e_radio.update(cx, |_, cx| cx.notify());
                                                    }),
                                            )
                                            .child(
                                                div().debug_selector(|| "R1-SEND".into()).child(
                                                    Button::new((row_elem, "send"), "Send")
                                                        .on_click(move |_, _| {
                                                            a_send
                                                                .borrow_mut()
                                                                .push("r1-send".into());
                                                        }),
                                                ),
                                            ),
                                    )
                                    .into_any_element()
                            }
                            2 => {
                                let a_only = render_actions.clone();
                                h_flex()
                                    .debug_selector(|| "ROW/2".into())
                                    .w_full()
                                    .gap(Space::S8.rems(cx))
                                    .p(Space::S6.rems(cx))
                                    .child(
                                        Button::new("r2-first-disabled", "First disabled")
                                            .disabled(true)
                                            .on_click(|_, _| {}),
                                    )
                                    .child(div().debug_selector(|| "R2-ONLY".into()).child(
                                        Button::new("r2-only", "Only enabled").on_click(
                                            move |_, _| {
                                                a_only.borrow_mut().push("r2-only".into());
                                            },
                                        ),
                                    ))
                                    .child(
                                        Button::new("r2-last-disabled", "Last disabled")
                                            .disabled(true)
                                            .on_click(|_, _| {}),
                                    )
                                    .into_any_element()
                            }
                            _ => h_flex()
                                .debug_selector(|| "ROW/3".into())
                                .w_full()
                                .gap(Space::S8.rems(cx))
                                .p(Space::S6.rems(cx))
                                .child(
                                    Button::new("r3-disabled-btn", "Disabled A")
                                        .disabled(true)
                                        .on_click(|_, _| {}),
                                )
                                .child(
                                    Checkbox::new(
                                        "r3-disabled-chk",
                                        "Disabled B",
                                        CheckState::Unchecked,
                                    )
                                    .disabled(true)
                                    .on_change(|_, _, _| {}),
                                )
                                .into_any_element(),
                        };
                        VirtualListRow::new(body).aria_label(format!("Row {index}"))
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

        let mut host = open_in_host(&mut app, list.clone(), scale, 640., 360.);
        set_scale(&mut host.visual, density, font);
        draw(&mut host.visual);

        // Start outside on the before button.
        focus_handle(&mut host.visual, &host.before);
        assert!(is_focused(&mut host.visual, &host.before));

        // Tab from outside enters the list on row 0 (no controls).
        press_key(&mut host.visual, "tab");
        assert!(
            is_list_focused(&mut host.visual, &list),
            "{density}: Tab from before must enter the list"
        );
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(0));

        // Shift-Tab from the list leaves backwards to before.
        press_key(&mut host.visual, "shift-tab");
        assert!(
            is_focused(&mut host.visual, &host.before),
            "{density}: Shift-Tab from list must leave backwards to before"
        );

        // Tab back into the list on plain row 0, then Tab again leaves forwards to after.
        press_key(&mut host.visual, "tab");
        assert!(is_list_focused(&mut host.visual, &list));
        press_key(&mut host.visual, "tab");
        assert!(
            is_focused(&mut host.visual, &host.after),
            "{density}: Tab on a row without controls must leave the list to after"
        );

        // Shift-Tab from after returns to the list on row 0.
        press_key(&mut host.visual, "shift-tab");
        assert!(is_list_focused(&mut host.visual, &list));
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(0));

        // Move down to row 1 (contains all 5 control types + a disabled button).
        press_key(&mut host.visual, "down");
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(1));
        assert!(is_list_focused(&mut host.visual, &list));

        // Tab steps through every enabled control of row 1 in reading order, skipping disabled.
        let forward_order = [
            "R1-APPROVE",
            "R1-OPEN",
            "R1-WATCH",
            "R1-PIN",
            "r1-radio-low",
            "R1-SEND",
        ];
        for selector in forward_order {
            press_key(&mut host.visual, "tab");
            assert!(
                focus_in_list_control(&mut host.visual, &list),
                "{density}: focus must sit on a control inside the list ({selector})"
            );
            assert!(
                has_focus_ring_on(&mut host.visual, selector),
                "{density}: expected focus ring on {selector}"
            );
        }

        // Tab after the last control leaves the list forwards to the button placed after the list.
        press_key(&mut host.visual, "tab");
        assert!(
            is_focused(&mut host.visual, &host.after),
            "{density}: Tab after last control must leave the list to the after button"
        );
        assert!(!is_list_focused(&mut host.visual, &list));

        // Shift-Tab from outside comes back to the list on its active row, NOT to a control.
        press_key(&mut host.visual, "shift-tab");
        assert!(
            is_list_focused(&mut host.visual, &list),
            "{density}: Shift-Tab from outside after leaving from a control must return to the list, not a control"
        );
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(1));

        // Tab forward to Watch, then Shift-Tab back through Open -> Approve -> list on row 1.
        press_key(&mut host.visual, "tab");
        assert!(has_focus_ring_on(&mut host.visual, "R1-APPROVE"));
        press_key(&mut host.visual, "tab");
        assert!(has_focus_ring_on(&mut host.visual, "R1-OPEN"));
        press_key(&mut host.visual, "tab");
        assert!(has_focus_ring_on(&mut host.visual, "R1-WATCH"));

        press_key(&mut host.visual, "shift-tab");
        assert!(
            has_focus_ring_on(&mut host.visual, "R1-OPEN"),
            "{density}: Shift-Tab must step backwards from Watch to Open"
        );
        press_key(&mut host.visual, "shift-tab");
        assert!(
            has_focus_ring_on(&mut host.visual, "R1-APPROVE"),
            "{density}: Shift-Tab must skip disabled control and step back to Approve"
        );
        press_key(&mut host.visual, "shift-tab");
        assert!(
            is_list_focused(&mut host.visual, &list),
            "{density}: Shift-Tab before the first control must return focus to the list"
        );
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(1));

        // Row 2 has disabled first and disabled last controls: Tab lands on Only enabled, then leaves.
        press_key(&mut host.visual, "down");
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(2));
        press_key(&mut host.visual, "tab");
        assert!(
            has_focus_ring_on(&mut host.visual, "R2-ONLY"),
            "{density}: Tab must skip a disabled first control"
        );
        press_key(&mut host.visual, "tab");
        assert!(
            is_focused(&mut host.visual, &host.after),
            "{density}: Tab must skip a disabled trailing control and leave the list"
        );
        press_key(&mut host.visual, "shift-tab");
        assert!(is_list_focused(&mut host.visual, &list));
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(2));
        press_key(&mut host.visual, "tab");
        assert!(has_focus_ring_on(&mut host.visual, "R2-ONLY"));
        press_key(&mut host.visual, "shift-tab");
        assert!(
            is_list_focused(&mut host.visual, &list),
            "{density}: Shift-Tab before first enabled control must return to the list"
        );

        // Row 3 has only disabled controls: Tab leaves the list directly.
        press_key(&mut host.visual, "down");
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(3));
        press_key(&mut host.visual, "tab");
        assert!(
            is_focused(&mut host.visual, &host.after),
            "{density}: Tab on a row whose controls are all disabled must leave the list"
        );

        assert!(
            activated_events(&events).is_empty(),
            "{density}: Tab traversal must never activate a row"
        );
    }
}

#[gpui::test]
fn escape_arrows_radio_group_and_activation_keys_in_row_controls(cx: &mut TestAppContext) {
    let _serial = lock_test();
    for (density, font) in DENSITIES {
        let mut app = cx.new_app();
        let rows: RowStates = Rc::new(RefCell::new((0..3).map(RowModel::new).collect()));
        let actions: RecordedActions = Rc::new(RefCell::new(Vec::new()));
        let events: RecordedEvents = Rc::new(RefCell::new(Vec::new()));

        let (scale, list, _sub) = app.update(|cx| {
            let scale = init_scale_settings(cx);
            let render_rows = rows.clone();
            let render_actions = actions.clone();
            let list = cx.new(|cx| {
                let entity = cx.weak_entity();
                VirtualList::new(
                    "keys-row-controls-list",
                    "Keys controls list",
                    3,
                    |index, _| ElementId::Integer(index as u64),
                    move |index, _, _, cx| {
                        let checked = render_rows.borrow()[index].checked;
                        let pinned = render_rows.borrow()[index].pinned;
                        let radio = render_rows.borrow()[index].radio;
                        let body = match index {
                            0 => {
                                let a_btn = render_actions.clone();
                                let a_icon = render_actions.clone();
                                let a_chk = render_actions.clone();
                                let r_chk = render_rows.clone();
                                let e_chk = entity.clone();
                                let a_sw = render_actions.clone();
                                let r_sw = render_rows.clone();
                                let e_sw = entity.clone();
                                h_flex()
                                    .debug_selector(|| "ROW/0".into())
                                    .w_full()
                                    .gap(Space::S8.rems(cx))
                                    .p(Space::S6.rems(cx))
                                    .child(div().debug_selector(|| "K0-BTN".into()).child(
                                        Button::new("k0-btn", "Approve").on_click(move |_, _| {
                                            a_btn.borrow_mut().push("k0-btn".into());
                                        }),
                                    ))
                                    .child(
                                        div().debug_selector(|| "K0-ICON".into()).child(
                                            IconButton::new("k0-icon", IconName::Info)
                                                .aria_label("Open")
                                                .on_click(move |_, _| {
                                                    a_icon.borrow_mut().push("k0-icon".into());
                                                }),
                                        ),
                                    )
                                    .child(
                                        div().debug_selector(|| "K0-CHK".into()).child(
                                            Checkbox::new(
                                                "k0-chk",
                                                "Check",
                                                if checked {
                                                    CheckState::Checked
                                                } else {
                                                    CheckState::Unchecked
                                                },
                                            )
                                            .on_change(move |next, _, cx| {
                                                r_chk.borrow_mut()[0].checked =
                                                    next == CheckState::Checked;
                                                a_chk.borrow_mut().push("k0-chk".into());
                                                let _ = e_chk.update(cx, |_, cx| cx.notify());
                                            }),
                                        ),
                                    )
                                    .child(div().debug_selector(|| "K0-SW".into()).child(
                                        Switch::new("k0-sw", "Pin", pinned).on_toggle(
                                            move |on, _, cx| {
                                                r_sw.borrow_mut()[0].pinned = on;
                                                a_sw.borrow_mut().push("k0-sw".into());
                                                let _ = e_sw.update(cx, |_, cx| cx.notify());
                                            },
                                        ),
                                    ))
                                    .into_any_element()
                            }
                            1 => {
                                let a_radio = render_actions.clone();
                                let r_radio = render_rows.clone();
                                let e_radio = entity.clone();
                                let a_send = render_actions.clone();
                                h_flex()
                                    .debug_selector(|| "ROW/1".into())
                                    .w_full()
                                    .gap(Space::S8.rems(cx))
                                    .p(Space::S6.rems(cx))
                                    .child(
                                        RadioGroup::new("k1-radio", "Choice")
                                            .option("k1-opt-0", "Alpha")
                                            .option_disabled("k1-opt-1", "Beta")
                                            .option("k1-opt-2", "Gamma")
                                            .selected(radio)
                                            .on_change(move |choice, _, cx| {
                                                r_radio.borrow_mut()[1].radio = Some(choice);
                                                a_radio
                                                    .borrow_mut()
                                                    .push(format!("k1-radio-{choice}"));
                                                let _ = e_radio.update(cx, |_, cx| cx.notify());
                                            }),
                                    )
                                    .child(
                                        div().debug_selector(|| "K1-SEND".into()).child(
                                            Button::new("k1-send", "Send")
                                                .disabled(radio.is_none())
                                                .on_click(move |_, _| {
                                                    a_send.borrow_mut().push("k1-send".into());
                                                }),
                                        ),
                                    )
                                    .into_any_element()
                            }
                            _ => {
                                let a_retry = render_actions.clone();
                                h_flex()
                                    .debug_selector(|| "ROW/2".into())
                                    .w_full()
                                    .gap(Space::S8.rems(cx))
                                    .p(Space::S6.rems(cx))
                                    .child(div().debug_selector(|| "K2-RETRY".into()).child(
                                        Button::new("k2-retry", "Retry").on_click(move |_, _| {
                                            a_retry.borrow_mut().push("k2-retry".into());
                                        }),
                                    ))
                                    .into_any_element()
                            }
                        };
                        VirtualListRow::new(body).aria_label(format!("Row {index}"))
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

        let mut host = open_in_host(&mut app, list.clone(), scale, 560., 360.);
        set_scale(&mut host.visual, density, font);
        draw(&mut host.visual);
        focus_list(&mut host.visual, &list);

        // Enter/Space on Button, IconButton, Checkbox, Switch act on the control and never emit Activated.
        press_key(&mut host.visual, "tab");
        assert!(has_focus_ring_on(&mut host.visual, "K0-BTN"));
        press_key(&mut host.visual, "enter");
        press_key(&mut host.visual, "space");
        assert_eq!(*actions.borrow(), vec!["k0-btn", "k0-btn"]);
        assert!(
            activated_events(&events).is_empty(),
            "{density}: Enter/Space on a Button in a row must never emit Activated"
        );

        // Escape returns focus to the list on the same row; Enter/Space on the list then activate the row.
        press_key(&mut host.visual, "escape");
        assert!(
            is_list_focused(&mut host.visual, &list),
            "{density}: Escape from a control must return focus to the list"
        );
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(0));
        press_key(&mut host.visual, "enter");
        assert_eq!(activated_events(&events), vec![0]);
        assert_eq!(
            actions.borrow().len(),
            2,
            "{density}: Enter on the list must not trigger the row's button"
        );

        events.borrow_mut().clear();
        actions.borrow_mut().clear();

        // Tab through IconButton, Checkbox, Switch and activate each with Enter and Space.
        press_key(&mut host.visual, "tab"); // K0-BTN
        press_key(&mut host.visual, "tab"); // K0-ICON
        assert!(has_focus_ring_on(&mut host.visual, "K0-ICON"));
        press_key(&mut host.visual, "enter");
        press_key(&mut host.visual, "space");

        press_key(&mut host.visual, "tab"); // K0-CHK
        assert!(has_focus_ring_on(&mut host.visual, "K0-CHK"));
        press_key(&mut host.visual, "enter");
        press_key(&mut host.visual, "space");

        press_key(&mut host.visual, "tab"); // K0-SW
        assert!(has_focus_ring_on(&mut host.visual, "K0-SW"));
        press_key(&mut host.visual, "enter");
        press_key(&mut host.visual, "space");

        assert_eq!(
            *actions.borrow(),
            vec!["k0-icon", "k0-icon", "k0-chk", "k0-chk", "k0-sw", "k0-sw"]
        );
        assert!(
            activated_events(&events).is_empty(),
            "{density}: Enter/Space on IconButton, Checkbox, or Switch must never emit Activated"
        );

        // Up from a control on row 0 returns focus to the list without wrapping.
        press_key(&mut host.visual, "up");
        assert!(
            is_list_focused(&mut host.visual, &list),
            "{density}: Up from a control must return focus to the list"
        );
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(0));

        // Down from a control on row 0 returns focus to the list and moves active row to row 1.
        press_key(&mut host.visual, "tab");
        assert!(focus_in_list_control(&mut host.visual, &list));
        press_key(&mut host.visual, "down");
        assert!(
            is_list_focused(&mut host.visual, &list),
            "{density}: Down from a control must return focus to the list"
        );
        assert_eq!(
            host.visual.read(|cx| list.read(cx).active_index()),
            Some(1),
            "{density}: Down from a control must move the active row down"
        );

        // RadioGroup in row 1 keeps its own arrows (up/down/left/right) and Space/Enter never emit Activated.
        actions.borrow_mut().clear();
        events.borrow_mut().clear();
        press_key(&mut host.visual, "tab");
        assert!(
            has_focus_ring_on(&mut host.visual, "k1-opt-0"),
            "{density}: Tab must enter RadioGroup on its first enabled option"
        );

        // Space selects option 0 without emitting Activated.
        press_key(&mut host.visual, "space");
        assert_eq!(rows.borrow()[1].radio, Some(0));
        assert!(
            activated_events(&events).is_empty(),
            "{density}: Space on RadioGroup must not emit Activated"
        );

        // Down/Up/Right/Left move within RadioGroup (skipping disabled Beta) and keep active row at 1.
        press_key(&mut host.visual, "down");
        assert!(
            focus_in_list_control(&mut host.visual, &list),
            "{density}: Down in RadioGroup must stay inside RadioGroup"
        );
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(1));
        assert_eq!(rows.borrow()[1].radio, Some(2));
        assert!(has_focus_ring_on(&mut host.visual, "k1-opt-2"));

        press_key(&mut host.visual, "up");
        assert!(focus_in_list_control(&mut host.visual, &list));
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(1));
        assert_eq!(rows.borrow()[1].radio, Some(0));
        assert!(has_focus_ring_on(&mut host.visual, "k1-opt-0"));

        press_key(&mut host.visual, "right");
        assert_eq!(rows.borrow()[1].radio, Some(2));
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(1));

        press_key(&mut host.visual, "left");
        assert_eq!(rows.borrow()[1].radio, Some(0));
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(1));

        // Escape leaves RadioGroup back to the list on row 1.
        press_key(&mut host.visual, "escape");
        assert!(
            is_list_focused(&mut host.visual, &list),
            "{density}: Escape must leave RadioGroup back to the list"
        );
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(1));

        // Send is now enabled; Tab into RadioGroup -> Tab to Send -> Enter activates Send -> Down moves to row 2.
        press_key(&mut host.visual, "tab");
        assert!(has_focus_ring_on(&mut host.visual, "k1-opt-0"));
        press_key(&mut host.visual, "tab");
        assert!(has_focus_ring_on(&mut host.visual, "K1-SEND"));
        press_key(&mut host.visual, "enter");
        assert!(actions.borrow().iter().any(|entry| entry == "k1-send"));
        assert!(activated_events(&events).is_empty());

        press_key(&mut host.visual, "down");
        assert!(is_list_focused(&mut host.visual, &list));
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(2));

        // Up from Retry on row 2 returns focus to the list and moves active row to row 1.
        press_key(&mut host.visual, "tab");
        assert!(has_focus_ring_on(&mut host.visual, "K2-RETRY"));
        press_key(&mut host.visual, "up");
        assert!(is_list_focused(&mut host.visual, &list));
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(1));

        assert_eq!(
            host.leaked_keys.get(),
            0,
            "{density}: no key handled by list or row controls may leak to the host window"
        );
    }
}

#[gpui::test]
fn mouse_click_on_control_acts_without_activating_row_and_click_elsewhere_activates(
    cx: &mut TestAppContext,
) {
    let _serial = lock_test();
    for (density, font) in DENSITIES {
        let mut app = cx.new_app();
        let rows: RowStates = Rc::new(RefCell::new((0..5).map(RowModel::new).collect()));
        let actions: RecordedActions = Rc::new(RefCell::new(Vec::new()));
        let events: RecordedEvents = Rc::new(RefCell::new(Vec::new()));

        let (scale, list, _sub) = app.update(|cx| {
            let scale = init_scale_settings(cx);
            let render_rows = rows.clone();
            let render_actions = actions.clone();
            let list = cx.new(|cx| {
                let entity = cx.weak_entity();
                VirtualList::new(
                    "mouse-row-controls-list",
                    "Mouse controls list",
                    5,
                    |index, _| ElementId::Integer(index as u64),
                    move |index, _, _, cx| {
                        let checked = render_rows.borrow()[index].checked;
                        let pinned = render_rows.borrow()[index].pinned;
                        let radio = render_rows.borrow()[index].radio;
                        let header = div()
                            .debug_selector(move || format!("ROW-BODY/{index}"))
                            .w_full()
                            .p(Space::S6.rems(cx))
                            .child(Label::new(format!("Message {index}")));
                        let content = match index {
                            1 => {
                                let a_app = render_actions.clone();
                                let a_ico = render_actions.clone();
                                let a_dis = render_actions.clone();
                                v_flex()
                                    .w_full()
                                    .gap(Space::S4.rems(cx))
                                    .child(header)
                                    .child(
                                        h_flex()
                                            .gap(Space::S8.rems(cx))
                                            .px(Space::S6.rems(cx))
                                            .pb(Space::S6.rems(cx))
                                            .child(
                                                div().debug_selector(|| "M1-APPROVE".into()).child(
                                                    Button::new("m1-approve", "Approve").on_click(
                                                        move |_, _| {
                                                            a_app
                                                                .borrow_mut()
                                                                .push("m1-approve".into());
                                                        },
                                                    ),
                                                ),
                                            )
                                            .child(
                                                div().debug_selector(|| "M1-OPEN".into()).child(
                                                    IconButton::new("m1-open", IconName::Info)
                                                        .aria_label("Open")
                                                        .on_click(move |_, _| {
                                                            a_ico
                                                                .borrow_mut()
                                                                .push("m1-open".into());
                                                        }),
                                                ),
                                            )
                                            .child(
                                                div()
                                                    .debug_selector(|| "M1-DISABLED".into())
                                                    .child(
                                                        Button::new("m1-disabled", "Disabled")
                                                            .disabled(true)
                                                            .on_click(move |_, _| {
                                                                a_dis
                                                                    .borrow_mut()
                                                                    .push("m1-disabled".into());
                                                            }),
                                                    ),
                                            ),
                                    )
                                    .into_any_element()
                            }
                            2 => {
                                let a_chk = render_actions.clone();
                                let r_chk = render_rows.clone();
                                let e_chk = entity.clone();
                                let a_sw = render_actions.clone();
                                let r_sw = render_rows.clone();
                                let e_sw = entity.clone();
                                v_flex()
                                    .w_full()
                                    .gap(Space::S4.rems(cx))
                                    .child(header)
                                    .child(
                                        h_flex()
                                            .gap(Space::S8.rems(cx))
                                            .px(Space::S6.rems(cx))
                                            .pb(Space::S6.rems(cx))
                                            .child(
                                                div().debug_selector(|| "M2-CHK".into()).child(
                                                    Checkbox::new(
                                                        "m2-chk",
                                                        "Watch",
                                                        if checked {
                                                            CheckState::Checked
                                                        } else {
                                                            CheckState::Unchecked
                                                        },
                                                    )
                                                    .on_change(move |next, _, cx| {
                                                        r_chk.borrow_mut()[2].checked =
                                                            next == CheckState::Checked;
                                                        a_chk.borrow_mut().push("m2-chk".into());
                                                        let _ =
                                                            e_chk.update(cx, |_, cx| cx.notify());
                                                    }),
                                                ),
                                            )
                                            .child(div().debug_selector(|| "M2-SW".into()).child(
                                                Switch::new("m2-sw", "Pin", pinned).on_toggle(
                                                    move |on, _, cx| {
                                                        r_sw.borrow_mut()[2].pinned = on;
                                                        a_sw.borrow_mut().push("m2-sw".into());
                                                        let _ =
                                                            e_sw.update(cx, |_, cx| cx.notify());
                                                    },
                                                ),
                                            )),
                                    )
                                    .into_any_element()
                            }
                            3 => {
                                let a_rad = render_actions.clone();
                                let r_rad = render_rows.clone();
                                let e_rad = entity.clone();
                                v_flex()
                                    .w_full()
                                    .gap(Space::S4.rems(cx))
                                    .child(header)
                                    .child(
                                        div().px(Space::S6.rems(cx)).pb(Space::S6.rems(cx)).child(
                                            RadioGroup::new("m3-radio", "Option")
                                                .horizontal()
                                                .option("m3-opt-0", "One")
                                                .option("m3-opt-1", "Two")
                                                .selected(radio)
                                                .on_change(move |choice, _, cx| {
                                                    r_rad.borrow_mut()[3].radio = Some(choice);
                                                    a_rad
                                                        .borrow_mut()
                                                        .push(format!("m3-opt-{choice}"));
                                                    let _ = e_rad.update(cx, |_, cx| cx.notify());
                                                }),
                                        ),
                                    )
                                    .into_any_element()
                            }
                            _ => header.into_any_element(),
                        };
                        VirtualListRow::new(content).aria_label(format!("Row {index}"))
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

        let mut host = open_in_host(&mut app, list.clone(), scale, 520., 460.);
        set_scale(&mut host.visual, density, font);
        draw(&mut host.visual);
        focus_handle(&mut host.visual, &host.before);

        // Clicking Approve on row 1 acts on Approve, makes row 1 active, focuses Approve, and does not emit Activated.
        click_selector(&mut host.visual, "M1-APPROVE");
        assert_eq!(*actions.borrow(), vec!["m1-approve"]);
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(1));
        assert!(
            activated_events(&events).is_empty(),
            "{density}: clicking a Button in a row must not activate the row"
        );
        assert!(
            focus_in_list_control(&mut host.visual, &list),
            "{density}: clicking a Button in a row must give focus to that control"
        );
        // Pressing Space proves Approve itself has focus; Tab moves to the next control in row 1 (Open).
        press_key(&mut host.visual, "space");
        assert_eq!(*actions.borrow(), vec!["m1-approve", "m1-approve"]);
        press_key(&mut host.visual, "tab");
        assert!(
            has_focus_ring_on(&mut host.visual, "M1-OPEN"),
            "{density}: Tab after clicking Approve must move to Open"
        );

        // Clicking IconButton acts on it, focuses it, and never activates row 1.
        actions.borrow_mut().clear();
        events.borrow_mut().clear();
        click_selector(&mut host.visual, "M1-OPEN");
        assert_eq!(*actions.borrow(), vec!["m1-open"]);
        assert!(activated_events(&events).is_empty());
        assert!(focus_in_list_control(&mut host.visual, &list));
        press_key(&mut host.visual, "space");
        assert_eq!(*actions.borrow(), vec!["m1-open", "m1-open"]);

        // Clicking Checkbox on row 2 toggles it, makes row 2 active, focuses it, and never activates row 2.
        actions.borrow_mut().clear();
        events.borrow_mut().clear();
        click_selector(&mut host.visual, "M2-CHK");
        assert_eq!(*actions.borrow(), vec!["m2-chk"]);
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(2));
        assert!(activated_events(&events).is_empty());
        assert!(focus_in_list_control(&mut host.visual, &list));
        press_key(&mut host.visual, "tab");
        assert!(has_focus_ring_on(&mut host.visual, "M2-SW"));

        // Clicking Switch on row 2 toggles it, focuses it, and never activates row 2.
        actions.borrow_mut().clear();
        events.borrow_mut().clear();
        click_selector(&mut host.visual, "M2-SW");
        assert_eq!(*actions.borrow(), vec!["m2-sw"]);
        assert!(activated_events(&events).is_empty());
        assert!(focus_in_list_control(&mut host.visual, &list));

        // Clicking a RadioGroup option on row 3 selects it, makes row 3 active, focuses it, and never activates row 3.
        actions.borrow_mut().clear();
        events.borrow_mut().clear();
        click_selector(&mut host.visual, "m3-opt-1");
        assert_eq!(*actions.borrow(), vec!["m3-opt-1"]);
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(3));
        assert!(activated_events(&events).is_empty());
        assert!(focus_in_list_control(&mut host.visual, &list));
        press_key(&mut host.visual, "up");
        assert_eq!(rows.borrow()[3].radio, Some(0));
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(3));

        // Clicking a disabled button never triggers its callback.
        actions.borrow_mut().clear();
        click_selector(&mut host.visual, "M1-DISABLED");
        assert!(
            actions.borrow().is_empty(),
            "{density}: clicking a disabled button must not run its callback"
        );

        // Clicking elsewhere in row 1 (outside controls) focuses the list, sets row 1 active, and emits Activated.
        actions.borrow_mut().clear();
        events.borrow_mut().clear();
        click_selector(&mut host.visual, "ROW-BODY/1");
        assert!(
            is_list_focused(&mut host.visual, &list),
            "{density}: clicking elsewhere in a row must focus the list"
        );
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(1));
        assert_eq!(activated_events(&events), vec![1]);
        assert!(
            actions.borrow().is_empty(),
            "{density}: clicking elsewhere in a row must not fire any control"
        );

        // Clicking a plain row activates it as before.
        events.borrow_mut().clear();
        click_selector(&mut host.visual, "ROW-BODY/4");
        assert!(is_list_focused(&mut host.visual, &list));
        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(4));
        assert_eq!(activated_events(&events), vec![4]);
    }
}

#[gpui::test]
fn focused_control_scrolls_into_view_including_tall_row_and_stops_following(
    cx: &mut TestAppContext,
) {
    let _serial = lock_test();
    for (density, font) in GEOMETRY_SCALES {
        // 1. A row taller than the viewport: Tab to bottom control scrolls it into view;
        //    Shift-Tab back to top control scrolls top control back into view.
        {
            let mut app = cx.new_app();
            let (scale, list) = app.update(|cx| {
                let scale = init_scale_settings(cx);
                let list = cx.new(|cx| {
                    VirtualList::new(
                        "tall-row-controls-list",
                        "Tall row list",
                        4,
                        |index, _| ElementId::Integer(index as u64),
                        |index, _, _, cx| {
                            if index == 1 {
                                VirtualListRow::new(
                                    v_flex()
                                        .debug_selector(|| "TALL-ROW".into())
                                        .w_full()
                                        .p(Space::S6.rems(cx))
                                        .gap(Space::S8.rems(cx))
                                        .child(
                                            div().debug_selector(|| "TALL-TOP".into()).child(
                                                Button::new("tall-top", "Top action")
                                                    .on_click(|_, _| {}),
                                            ),
                                        )
                                        .child(div().h(Space::S48.rems(cx) * 10.))
                                        .child(
                                            div().debug_selector(|| "TALL-BOTTOM".into()).child(
                                                Button::new("tall-bottom", "Bottom action")
                                                    .on_click(|_, _| {}),
                                            ),
                                        ),
                                )
                                .aria_label("Tall row")
                            } else {
                                VirtualListRow::new(
                                    div()
                                        .w_full()
                                        .p(Space::S6.rems(cx))
                                        .child(Label::new(format!("Short row {index}"))),
                                )
                            }
                        },
                        cx,
                    )
                });
                (scale, list)
            });

            let mut host = open_in_host(&mut app, list.clone(), scale, 480., 220.);
            set_scale(&mut host.visual, density, font);
            draw(&mut host.visual);
            focus_list(&mut host.visual, &list);

            let area = bounds(&mut host.visual, "LIST");
            press_key(&mut host.visual, "down");
            assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(1));

            let tall_row = bounds(&mut host.visual, "TALL-ROW");
            assert!(
                tall_row.size.height > area.size.height * 1.5,
                "{density}/{font}: row 1 must be taller than the viewport: row={tall_row:?}, area={area:?}"
            );
            let bottom_before = bounds(&mut host.visual, "TALL-BOTTOM");
            assert!(
                bottom_before.bottom() > area.bottom(),
                "{density}/{font}: bottom control must initially sit below the viewport"
            );

            press_key(&mut host.visual, "tab");
            assert!(has_focus_ring_on(&mut host.visual, "TALL-TOP"));
            assert_within_viewport(
                bounds(&mut host.visual, "TALL-TOP"),
                area,
                &format!("{density}/{font}: top control on tab"),
            );

            press_key(&mut host.visual, "tab");
            assert!(has_focus_ring_on(&mut host.visual, "TALL-BOTTOM"));
            assert_within_viewport(
                bounds(&mut host.visual, "TALL-BOTTOM"),
                area,
                &format!("{density}/{font}: bottom control in tall row must scroll into view"),
            );

            press_key(&mut host.visual, "shift-tab");
            assert!(has_focus_ring_on(&mut host.visual, "TALL-TOP"));
            assert_within_viewport(
                bounds(&mut host.visual, "TALL-TOP"),
                area,
                &format!("{density}/{font}: top control must scroll back into view on shift-tab"),
            );
        }

        // 2. Active row scrolled off-screen: Tab scrolls the row and control into view.
        {
            let mut app = cx.new_app();
            let (scale, list) = app.update(|cx| {
                let scale = init_scale_settings(cx);
                let list = cx.new(|cx| {
                    VirtualList::new(
                        "offscreen-row-controls-list",
                        "Offscreen row list",
                        80,
                        |index, _| ElementId::Integer(index as u64),
                        |index, _, _, cx| {
                            VirtualListRow::new(
                                h_flex()
                                    .w_full()
                                    .p(Space::S6.rems(cx))
                                    .gap(Space::S8.rems(cx))
                                    .child(Label::new(format!("Row {index}")))
                                    .child(
                                        div()
                                            .debug_selector(move || format!("OFF-BTN/{index}"))
                                            .child(
                                                Button::new(("off-btn", index), "Act")
                                                    .on_click(|_, _| {}),
                                            ),
                                    ),
                            )
                        },
                        cx,
                    )
                });
                (scale, list)
            });

            let mut host = open_in_host(&mut app, list.clone(), scale, 480., 220.);
            set_scale(&mut host.visual, density, font);
            draw(&mut host.visual);
            focus_list(&mut host.visual, &list);

            let area = bounds(&mut host.visual, "LIST");
            assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(0));

            host.visual
                .update(|_, cx| list.update(cx, |list, cx| list.scroll_to_item(60, cx)));
            draw(&mut host.visual);
            assert!(
                !host
                    .visual
                    .read(|cx| list.read(cx).built_range().contains(&0)),
                "{density}/{font}: row 0 must be scrolled out of built range"
            );

            press_key(&mut host.visual, "tab");
            assert!(
                focus_in_list_control(&mut host.visual, &list),
                "{density}/{font}: Tab must focus row 0's control after scrolling it into view"
            );
            assert!(has_focus_ring_on(&mut host.visual, "OFF-BTN/0"));
            assert_within_viewport(
                bounds(&mut host.visual, "OFF-BTN/0"),
                area,
                &format!("{density}/{font}: off-screen row 0 control must scroll into view"),
            );
        }

        // 3. Keeping to the bottom stops following when a control takes focus (via Tab or click).
        {
            let mut app = cx.new_app();
            let count = Rc::new(Cell::new(40usize));
            let events: RecordedEvents = Rc::new(RefCell::new(Vec::new()));
            let (scale, list, _sub) = app.update(|cx| {
                let scale = init_scale_settings(cx);
                let list = cx.new(|cx| {
                    let mut list = VirtualList::new(
                        "follow-row-controls-list",
                        "Follow controls list",
                        count.get(),
                        |index, _| ElementId::Integer(index as u64),
                        |index, _, _, cx| {
                            VirtualListRow::new(
                                h_flex()
                                    .w_full()
                                    .p(Space::S6.rems(cx))
                                    .gap(Space::S8.rems(cx))
                                    .child(Label::new(format!("Msg {index}")))
                                    .child(
                                        div()
                                            .debug_selector(move || format!("FOL-BTN/{index}"))
                                            .child(
                                                Button::new(("fol-btn", index), "Approve")
                                                    .on_click(|_, _| {}),
                                            ),
                                    ),
                            )
                        },
                        cx,
                    );
                    list.set_keep_at_bottom(true, cx);
                    list
                });
                let recorded = events.clone();
                let sub = cx.subscribe(&list, move |_, event: &VirtualListEvent, _| {
                    recorded.borrow_mut().push(*event);
                });
                (scale, list, sub)
            });

            let mut host = open_in_host(&mut app, list.clone(), scale, 480., 220.);
            set_scale(&mut host.visual, density, font);
            draw(&mut host.visual);
            assert!(host.visual.read(|cx| list.read(cx).is_following_bottom()));

            // Tabbing from before onto the list keeps following; tabbing into the row's control stops following.
            focus_handle(&mut host.visual, &host.before);
            press_key(&mut host.visual, "tab");
            assert!(is_list_focused(&mut host.visual, &list));
            assert_eq!(
                host.visual.read(|cx| list.read(cx).active_index()),
                Some(39)
            );
            assert!(
                host.visual.read(|cx| list.read(cx).is_following_bottom()),
                "{density}/{font}: entering the list keeps following"
            );

            events.borrow_mut().clear();
            press_key(&mut host.visual, "tab");
            assert!(focus_in_list_control(&mut host.visual, &list));
            assert!(
                !host.visual.read(|cx| list.read(cx).is_following_bottom()),
                "{density}/{font}: focusing a row control via Tab must stop following"
            );
            assert_eq!(follow_events(&events), vec![false]);

            // Appending rows while stopped does not snap back to the new end.
            count.set(count.get() + 5);
            host.visual
                .update(|_, cx| list.update(cx, |list, cx| list.push(5, cx)));
            draw(&mut host.visual);
            assert!(!host.visual.read(|cx| list.read(cx).is_following_bottom()));
            assert_eq!(
                host.visual.read(|cx| list.read(cx).active_index()),
                Some(39)
            );

            // Resume following via Escape + End, then clicking a control on the last row stops following too.
            press_key(&mut host.visual, "escape");
            press_key(&mut host.visual, "end");
            assert!(host.visual.read(|cx| list.read(cx).is_following_bottom()));
            assert_eq!(
                host.visual.read(|cx| list.read(cx).active_index()),
                Some(44)
            );

            events.borrow_mut().clear();
            click_selector(&mut host.visual, "FOL-BTN/44");
            assert!(focus_in_list_control(&mut host.visual, &list));
            assert!(
                !host.visual.read(|cx| list.read(cx).is_following_bottom()),
                "{density}/{font}: clicking a row control must stop following"
            );
            assert_eq!(follow_events(&events), vec![false]);
        }
    }
}

#[gpui::test]
fn row_removed_scrolled_away_rebuilt_and_control_gone_handle_focus(cx: &mut TestAppContext) {
    let _serial = lock_test();
    for (density, font) in DENSITIES {
        // 1. Row removed (middle, last, only) via splice while its control is focused.
        {
            let mut app = cx.new_app();
            let rows: RowStates = Rc::new(RefCell::new((0..6).map(RowModel::new).collect()));
            let actions: RecordedActions = Rc::new(RefCell::new(Vec::new()));
            let (scale, list) = app.update(|cx| {
                let scale = init_scale_settings(cx);
                let render_rows = rows.clone();
                let render_actions = actions.clone();
                let list = cx.new(|cx| {
                    let id_rows = render_rows.clone();
                    VirtualList::new(
                        "remove-row-controls-list",
                        "Remove controls list",
                        6,
                        move |index, _| ElementId::Integer(id_rows.borrow()[index].id),
                        move |index, _, _, cx| {
                            let id = render_rows.borrow()[index].id;
                            let a = render_actions.clone();
                            VirtualListRow::new(
                                h_flex()
                                    .w_full()
                                    .p(Space::S6.rems(cx))
                                    .gap(Space::S8.rems(cx))
                                    .child(Label::new(format!("Item {id}")))
                                    .child(
                                        div()
                                            .debug_selector(move || format!("REM-BTN/{id}"))
                                            .child(
                                                Button::new(("rem-btn", id as usize), "Act")
                                                    .on_click(move |_, _| {
                                                        a.borrow_mut().push(format!("act-{id}"));
                                                    }),
                                            ),
                                    ),
                            )
                        },
                        cx,
                    )
                });
                (scale, list)
            });

            let mut host = open_in_host(&mut app, list.clone(), scale, 480., 300.);
            set_scale(&mut host.visual, density, font);
            draw(&mut host.visual);
            focus_list(&mut host.visual, &list);

            // Remove middle row (index 2, id 2) while its control is focused.
            press_key(&mut host.visual, "down");
            press_key(&mut host.visual, "down");
            assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(2));
            press_key(&mut host.visual, "tab");
            assert!(has_focus_ring_on(&mut host.visual, "REM-BTN/2"));

            rows.borrow_mut().remove(2);
            host.visual
                .update(|_, cx| list.update(cx, |list, cx| list.splice(2..3, 0, cx).unwrap()));
            draw(&mut host.visual);
            assert!(
                is_list_focused(&mut host.visual, &list),
                "{density}: removing the middle row with focused control must return focus to the list"
            );
            assert_eq!(
                host.visual.read(|cx| list.read(cx).active_index()),
                Some(2),
                "{density}: nearest remaining row (index 2, id 3) becomes active"
            );
            // Tab now enters the new active row's control (id 3).
            press_key(&mut host.visual, "tab");
            assert!(has_focus_ring_on(&mut host.visual, "REM-BTN/3"));

            // Remove the last row (index 4 of 5, id 5) while its control is focused.
            press_key(&mut host.visual, "escape");
            press_key(&mut host.visual, "end");
            assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(4));
            press_key(&mut host.visual, "tab");
            assert!(has_focus_ring_on(&mut host.visual, "REM-BTN/5"));

            rows.borrow_mut().pop();
            host.visual
                .update(|_, cx| list.update(cx, |list, cx| list.splice(4..5, 0, cx).unwrap()));
            draw(&mut host.visual);
            assert!(
                is_list_focused(&mut host.visual, &list),
                "{density}: removing the last row with focused control must return focus to the list"
            );
            assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(3));

            // Remove down to 1 row, focus its control, then remove the sole remaining row.
            rows.borrow_mut().drain(1..);
            host.visual
                .update(|_, cx| list.update(cx, |list, cx| list.splice(1..4, 0, cx).unwrap()));
            draw(&mut host.visual);
            assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(0));
            press_key(&mut host.visual, "tab");
            assert!(focus_in_list_control(&mut host.visual, &list));

            rows.borrow_mut().clear();
            host.visual
                .update(|_, cx| list.update(cx, |list, cx| list.splice(0..1, 0, cx).unwrap()));
            draw(&mut host.visual);
            assert!(
                is_list_focused(&mut host.visual, &list),
                "{density}: removing the sole row with focused control must return focus to the list"
            );
            assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), None);
        }

        // 2. Row scrolled far away (via scroll_to_item AND via wheel scroll) while its control is focused.
        {
            let mut app = cx.new_app();
            let actions: RecordedActions = Rc::new(RefCell::new(Vec::new()));
            let (scale, list) = app.update(|cx| {
                let scale = init_scale_settings(cx);
                let render_actions = actions.clone();
                let list = cx.new(|cx| {
                    VirtualList::new(
                        "scroll-away-controls-list",
                        "Scroll away list",
                        120,
                        |index, _| ElementId::Integer(index as u64),
                        move |index, _, _, cx| {
                            let a = render_actions.clone();
                            VirtualListRow::new(
                                h_flex()
                                    .w_full()
                                    .p(Space::S6.rems(cx))
                                    .gap(Space::S8.rems(cx))
                                    .child(Label::new(format!("Row {index}")))
                                    .child(
                                        div()
                                            .debug_selector(move || format!("SA-BTN/{index}"))
                                            .child(
                                                Button::new(("sa-btn", index), "First").on_click(
                                                    move |_, _| {
                                                        a.borrow_mut()
                                                            .push(format!("first-{index}"));
                                                    },
                                                ),
                                            ),
                                    ),
                            )
                        },
                        cx,
                    )
                });
                (scale, list)
            });

            let mut host = open_in_host(&mut app, list.clone(), scale, 480., 220.);
            set_scale(&mut host.visual, density, font);
            draw(&mut host.visual);
            focus_list(&mut host.visual, &list);
            let area = bounds(&mut host.visual, "LIST");

            // 2a. scroll_to_item of a far row moves row 0 out of built range.
            press_key(&mut host.visual, "tab");
            assert!(has_focus_ring_on(&mut host.visual, "SA-BTN/0"));

            host.visual
                .update(|_, cx| list.update(cx, |list, cx| list.scroll_to_item(90, cx)));
            draw(&mut host.visual);
            assert!(
                !host
                    .visual
                    .read(|cx| list.read(cx).built_range().contains(&0)),
                "{density}: row 0 must leave the built range after scroll_to_item(90)"
            );
            assert!(
                is_list_focused(&mut host.visual, &list),
                "{density}: scrolling focused row out of built range via scroll_to_item must return focus to the list"
            );
            assert_eq!(
                host.visual.read(|cx| list.read(cx).active_index()),
                Some(0),
                "{density}: active row must stay row 0 after scrolling away"
            );

            // Tab brings row 0 back into view and focuses its first control.
            actions.borrow_mut().clear();
            press_key(&mut host.visual, "tab");
            assert!(focus_in_list_control(&mut host.visual, &list));
            assert!(has_focus_ring_on(&mut host.visual, "SA-BTN/0"));
            assert_within_viewport(
                bounds(&mut host.visual, "SA-BTN/0"),
                area,
                &format!("{density}: Tab after scroll_to_item must reveal row 0's first control"),
            );
            press_key(&mut host.visual, "space");
            assert_eq!(*actions.borrow(), vec!["first-0"]);

            // 2b. Wheel scroll moves row 0 out of built range while its control is focused.
            for _ in 0..20 {
                if !host
                    .visual
                    .read(|cx| list.read(cx).built_range().contains(&0))
                {
                    break;
                }
                wheel(&mut host.visual, area.center(), 0., -360.);
            }
            assert!(
                !host
                    .visual
                    .read(|cx| list.read(cx).built_range().contains(&0)),
                "{density}: wheel scroll must move row 0 out of the built range"
            );
            assert!(
                is_list_focused(&mut host.visual, &list),
                "{density}: scrolling focused row out of built range via wheel must return focus to the list"
            );
            assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(0));

            actions.borrow_mut().clear();
            press_key(&mut host.visual, "tab");
            assert!(focus_in_list_control(&mut host.visual, &list));
            assert!(has_focus_ring_on(&mut host.visual, "SA-BTN/0"));
            assert_within_viewport(
                bounds(&mut host.visual, "SA-BTN/0"),
                area,
                &format!(
                    "{density}: Tab after wheel scroll-away must reveal row 0's first control"
                ),
            );
            press_key(&mut host.visual, "space");
            assert_eq!(*actions.borrow(), vec!["first-0"]);
        }

        // 3. Row rebuilt/remeasured with control still present keeps focus;
        //    control disappearing from a row that stays returns focus to the list on that row.
        {
            let mut app = cx.new_app();
            let rows: RowStates = Rc::new(RefCell::new((0..5).map(RowModel::new).collect()));
            let next_id = Rc::new(Cell::new(5u64));
            let actions: RecordedActions = Rc::new(RefCell::new(Vec::new()));
            let (scale, list) = app.update(|cx| {
                let scale = init_scale_settings(cx);
                let render_rows = rows.clone();
                let render_actions = actions.clone();
                let list = cx.new(|cx| {
                    let id_rows = render_rows.clone();
                    VirtualList::new(
                        "rebuild-gone-controls-list",
                        "Rebuild and gone list",
                        5,
                        move |index, _| ElementId::Integer(id_rows.borrow()[index].id),
                        move |index, _, _, cx| {
                            let row = render_rows.borrow()[index].clone();
                            let id = row.id;
                            let a_keep = render_actions.clone();
                            let a_hold = render_actions.clone();
                            let mut controls = h_flex().gap(Space::S8.rems(cx));
                            if row.show_primary {
                                controls = controls.child(
                                    div().debug_selector(move || format!("RB-KEEP/{id}")).child(
                                        Button::new(("rb-keep", id as usize), "Keep").on_click(
                                            move |_, _| {
                                                a_keep.borrow_mut().push(format!("keep-{id}"));
                                            },
                                        ),
                                    ),
                                );
                            }
                            if row.show_transient {
                                controls = controls.child(
                                    div().debug_selector(move || format!("RB-HOLD/{id}")).child(
                                        Button::new(("rb-hold", id as usize), "Hold").on_click(
                                            move |_, _| {
                                                a_hold.borrow_mut().push(format!("hold-{id}"));
                                            },
                                        ),
                                    ),
                                );
                            }
                            VirtualListRow::new(
                                v_flex()
                                    .debug_selector(move || format!("RB-ROW/{id}"))
                                    .w_full()
                                    .p(Space::S6.rems(cx))
                                    .gap(Space::S4.rems(cx))
                                    .child(Label::new(format!("Row {id}")))
                                    .children((0..row.extra_lines).map(|line| {
                                        Label::new(format!("Extra line {line} of row {id}"))
                                    }))
                                    .child(controls),
                            )
                        },
                        cx,
                    )
                });
                (scale, list)
            });

            let mut host = open_in_host(&mut app, list.clone(), scale, 480., 360.);
            set_scale(&mut host.visual, density, font);
            draw(&mut host.visual);
            focus_list(&mut host.visual, &list);

            // Focus Hold (second control) on row 1.
            press_key(&mut host.visual, "down");
            assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(1));
            press_key(&mut host.visual, "tab");
            press_key(&mut host.visual, "tab");
            assert!(has_focus_ring_on(&mut host.visual, "RB-HOLD/1"));
            let focused_before = focused_handle(&mut host.visual).expect("focused Hold control");
            let height_before = bounds(&mut host.visual, "RB-ROW/1").size.height;

            // Grow row 1's content and remeasure it: Hold keeps the focus.
            rows.borrow_mut()[1].extra_lines = 4;
            host.visual
                .update(|_, cx| list.update(cx, |list, cx| list.remeasure_item(1, cx)));
            draw(&mut host.visual);
            let height_after = bounds(&mut host.visual, "RB-ROW/1").size.height;
            assert!(
                height_after > height_before,
                "{density}: row 1 must grow after rebuild/remeasure ({height_before:?} -> {height_after:?})"
            );
            assert!(
                focus_in_list_control(&mut host.visual, &list),
                "{density}: rebuilding/remeasuring a row with its focused control still present must keep focus on that control"
            );
            assert_eq!(
                focused_handle(&mut host.visual),
                Some(focused_before.clone())
            );
            assert!(has_focus_ring_on(&mut host.visual, "RB-HOLD/1"));
            actions.borrow_mut().clear();
            press_key(&mut host.visual, "space");
            assert_eq!(*actions.borrow(), vec!["hold-1"]);

            // Prepending rows above shifts row id=1 from index 1 to index 4; its control keeps focus.
            let added = (0..3)
                .map(|_| {
                    let id = next_id.get();
                    next_id.set(id + 1);
                    RowModel::new(id)
                })
                .collect::<Vec<_>>();
            rows.borrow_mut().splice(0..0, added);
            host.visual
                .update(|_, cx| list.update(cx, |list, cx| list.prepend_keeping_position(3, cx)));
            draw(&mut host.visual);
            assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(4));
            assert_eq!(focused_handle(&mut host.visual), Some(focused_before));
            actions.borrow_mut().clear();
            press_key(&mut host.visual, "space");
            assert_eq!(*actions.borrow(), vec!["hold-1"]);

            // Remove the focused control (Hold) from row id=1 while row id=1 stays (Keep remains).
            rows.borrow_mut()[4].show_transient = false;
            host.visual
                .update(|_, cx| list.update(cx, |list, cx| list.remeasure_item(4, cx)));
            draw(&mut host.visual);
            assert!(
                is_list_focused(&mut host.visual, &list),
                "{density}: when the focused control disappears from a row that stays, focus must return to the list"
            );
            assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(4));

            // Focus Keep (the sole remaining control on row id=1), then remove Keep too.
            press_key(&mut host.visual, "tab");
            assert!(has_focus_ring_on(&mut host.visual, "RB-KEEP/1"));
            rows.borrow_mut()[4].show_primary = false;
            host.visual
                .update(|_, cx| list.update(cx, |list, cx| list.remeasure_item(4, cx)));
            draw(&mut host.visual);
            assert!(
                is_list_focused(&mut host.visual, &list),
                "{density}: when the last control disappears from a row that stays, focus must return to the list"
            );
            assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(4));
        }
    }
}

#[gpui::test]
fn duplicate_control_ids_keep_drawing_and_log_warn_without_id(cx: &mut TestAppContext) {
    let _serial = lock_test();
    const SECRET_DUP_CTRL_ID: &str = "secret-duplicate-row-control-id";
    const SECRET_DUP_CTRL_LABEL: &str = "Secret Duplicate Button Label";
    const SECRET_DUP_ROW_TEXT: &str = "Secret Duplicate Row Body";

    let capture = WarnCapture::default();
    tracing::subscriber::with_default(capture.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        let (scale, list) = cx.update(|cx| {
            let scale = init_scale_settings(cx);
            let list = cx.new(|cx| {
                VirtualList::new(
                    "dup-ctrl-list",
                    "Duplicate controls list",
                    4,
                    |index, _| ElementId::Integer(index as u64),
                    |index, _, _, cx| {
                        let content = if index == 0 || index == 2 {
                            h_flex()
                                .debug_selector(move || format!("DUP-ROW/{index}"))
                                .w_full()
                                .p(Space::S6.rems(cx))
                                .gap(Space::S8.rems(cx))
                                .child(Label::new(format!("{SECRET_DUP_ROW_TEXT} {index}")))
                                .child(
                                    div()
                                        .debug_selector(move || format!("DUP-BTN/{index}"))
                                        .child(
                                            Button::new(SECRET_DUP_CTRL_ID, SECRET_DUP_CTRL_LABEL)
                                                .on_click(|_, _| {}),
                                        ),
                                )
                                .into_any_element()
                        } else {
                            div()
                                .debug_selector(move || format!("DUP-ROW/{index}"))
                                .w_full()
                                .p(Space::S6.rems(cx))
                                .child(Label::new(format!("Plain {index}")))
                                .into_any_element()
                        };
                        VirtualListRow::new(content)
                    },
                    cx,
                )
            });
            (scale, list)
        });

        let mut host = open_in_host(cx, list, scale, 480., 300.);
        draw(&mut host.visual);
        draw(&mut host.visual);

        for selector in [
            "DUP-ROW/0",
            "DUP-ROW/1",
            "DUP-ROW/2",
            "DUP-ROW/3",
            "DUP-BTN/0",
            "DUP-BTN/2",
        ] {
            assert!(
                host.visual.debug_bounds(selector).is_some(),
                "list with duplicate control ids must keep drawing {selector}"
            );
        }
    });

    let lines = capture.0.lock().unwrap();
    let vlist_warns: Vec<_> = lines
        .iter()
        .filter(|(level, target, _)| *level == Level::WARN && target.contains("virtual_list"))
        .collect();
    assert!(
        !vlist_warns.is_empty(),
        "two controls with the same id in one frame must log a WARN from virtual_list; lines={lines:?}"
    );
    let vlist_errors: Vec<_> = lines
        .iter()
        .filter(|(level, target, _)| *level == Level::ERROR && target.contains("virtual_list"))
        .collect();
    assert!(
        vlist_errors.is_empty(),
        "duplicate control ids must be WARN, not ERROR: {vlist_errors:?}"
    );
    for (_, target, fields) in lines.iter() {
        if target.contains("virtual_list") {
            for secret in [
                SECRET_DUP_CTRL_ID,
                SECRET_DUP_CTRL_LABEL,
                SECRET_DUP_ROW_TEXT,
            ] {
                assert!(
                    !fields.contains(secret),
                    "virtual_list log leaked {secret:?}: {fields}"
                );
            }
        }
    }
}

#[gpui::test]
fn accessibility_exposes_row_controls_focuses_control_and_restores_active_descendant(
    cx: &mut TestAppContext,
) {
    let _serial = lock_test();
    let rows: RowStates = Rc::new(RefCell::new((0..4).map(RowModel::new).collect()));
    let (scale, list) = cx.update(|cx| {
        let scale = init_scale_settings(cx);
        let render_rows = rows.clone();
        let list = cx.new(|cx| {
            let entity = cx.weak_entity();
            VirtualList::new(
                "a11y-row-controls-list",
                "Review feed",
                4,
                |index, _| ElementId::Name(format!("a11y-row-{index}").into()),
                move |index, _, _, cx| {
                    let row = render_rows.borrow()[index].clone();
                    let body = match index {
                        0 => h_flex()
                            .w_full()
                            .gap(Space::S8.rems(cx))
                            .p(Space::S6.rems(cx))
                            .child(Button::new("a0-approve", "Approve").on_click(|_, _| {}))
                            .child(
                                Button::new("a0-reject", "Reject")
                                    .disabled(true)
                                    .on_click(|_, _| {}),
                            )
                            .child(
                                IconButton::new("a0-evidence", IconName::Info)
                                    .aria_label("Open evidence")
                                    .on_click(|_, _| {}),
                            )
                            .into_any_element(),
                        1 => {
                            let r_chk = render_rows.clone();
                            let e_chk = entity.clone();
                            let r_sw = render_rows.clone();
                            let e_sw = entity.clone();
                            h_flex()
                                .w_full()
                                .gap(Space::S8.rems(cx))
                                .p(Space::S6.rems(cx))
                                .child(
                                    Checkbox::new(
                                        "a1-sub",
                                        "Subscribe",
                                        if row.checked {
                                            CheckState::Checked
                                        } else {
                                            CheckState::Unchecked
                                        },
                                    )
                                    .on_change(
                                        move |next, _, cx| {
                                            r_chk.borrow_mut()[1].checked =
                                                next == CheckState::Checked;
                                            let _ = e_chk.update(cx, |_, cx| cx.notify());
                                        },
                                    ),
                                )
                                .child(Switch::new("a1-pin", "Pin", row.pinned).on_toggle(
                                    move |on, _, cx| {
                                        r_sw.borrow_mut()[1].pinned = on;
                                        let _ = e_sw.update(cx, |_, cx| cx.notify());
                                    },
                                ))
                                .into_any_element()
                        }
                        2 => {
                            let r_rad = render_rows.clone();
                            let e_rad = entity.clone();
                            h_flex()
                                .w_full()
                                .gap(Space::S8.rems(cx))
                                .p(Space::S6.rems(cx))
                                .child(
                                    RadioGroup::new("a2-priority", "Priority")
                                        .horizontal()
                                        .option("a2-low", "Low")
                                        .option("a2-medium", "Medium")
                                        .option("a2-high", "High")
                                        .selected(row.radio)
                                        .on_change(move |choice, _, cx| {
                                            r_rad.borrow_mut()[2].radio = Some(choice);
                                            let _ = e_rad.update(cx, |_, cx| cx.notify());
                                        }),
                                )
                                .child(Button::new("a2-send", "Send").on_click(|_, _| {}))
                                .into_any_element()
                        }
                        _ => div()
                            .w_full()
                            .p(Space::S6.rems(cx))
                            .child(Label::new("Plain message"))
                            .into_any_element(),
                    };
                    VirtualListRow::new(body).aria_label(format!("Item label {index}"))
                },
                cx,
            )
        });
        (scale, list)
    });

    let mut host = open_in_host(cx, list.clone(), scale, 600., 400.);
    draw(&mut host.visual);
    focus_list(&mut host.visual, &list);

    // 1. Initial tree while list has focus: rows are ListItems with their controls as children,
    //    and active_descendant points to row 0 with its position description.
    let initial = host
        .visual
        .update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
    let (_, root) = list_node(&initial);
    assert_eq!(root.role(), Role::List);
    assert_eq!(root.label(), Some("Review feed"));
    assert_eq!(root.size_of_set(), Some(4));
    assert_eq!(root.children().len(), 4);

    let row_ids: Vec<NodeId> = root.children().to_vec();
    for (index, &row_id) in row_ids.iter().enumerate() {
        let item = node(&initial, row_id);
        assert_eq!(item.role(), Role::ListItem);
        assert_eq!(item.position_in_set(), Some(index));
        assert_eq!(item.label(), Some(format!("Item label {index}").as_str()));
    }
    assert_eq!(root.active_descendant(), Some(row_ids[0]));
    assert_eq!(initial.focus, row_ids[0]);
    assert_eq!(
        node(&initial, row_ids[0]).description(),
        Some("Item 1 of 4")
    );

    // Controls appear inside their row's ListItem with their roles, names, and disabled states.
    let (_, approve) = find_control(&initial, row_ids[0], Role::Button, "Approve");
    assert!(!approve.is_disabled());
    let (_, reject) = find_control(&initial, row_ids[0], Role::Button, "Reject");
    assert!(reject.is_disabled());
    find_control(&initial, row_ids[0], Role::Button, "Open evidence");
    find_control(&initial, row_ids[1], Role::CheckBox, "Subscribe");
    find_control(&initial, row_ids[1], Role::Switch, "Pin");
    let (radio_group_id, _) = find_control(&initial, row_ids[2], Role::RadioGroup, "Priority");
    for option_label in ["Low", "Medium", "High"] {
        find_control(&initial, radio_group_id, Role::RadioButton, option_label);
    }
    find_control(&initial, row_ids[2], Role::Button, "Send");

    let consumer = ConsumerTree::new(initial, true);
    let initial_focus = consumer.state().focus().expect("focused active row");
    assert_eq!(initial_focus.role(), Role::ListItem);
    assert_eq!(initial_focus.label().as_deref(), Some("Item label 0"));

    // 2. Tab into Approve on row 0: focus moves to the Approve button node, not active_descendant.
    press_key(&mut host.visual, "tab");
    let on_approve = host
        .visual
        .update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
    let (_, approve_root) = list_node(&on_approve);
    let row0_id = approve_root.children()[0];
    let (approve_id, _) = find_control(&on_approve, row0_id, Role::Button, "Approve");
    assert_eq!(
        on_approve.focus, approve_id,
        "while Approve has focus, AccessKit focus must be the Approve button node"
    );
    assert_eq!(
        approve_root.active_descendant(),
        None,
        "while a control has focus, focus must be on that control rather than the list's active descendant"
    );
    let consumer = ConsumerTree::new(on_approve, true);
    let focused = consumer.state().focus().expect("focused Approve node");
    assert_eq!(focused.role(), Role::Button);
    assert_eq!(focused.label().as_deref(), Some("Approve"));
    assert!(
        focus_has_ancestor(&consumer, Role::ListItem, "Item label 0"),
        "focused control must remain a descendant of its row's ListItem"
    );

    // 3. Tab skips disabled Reject and focuses Open evidence IconButton.
    press_key(&mut host.visual, "tab");
    let on_evidence = host
        .visual
        .update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
    let (_, evidence_root) = list_node(&on_evidence);
    let row0_id = evidence_root.children()[0];
    let (evidence_id, _) = find_control(&on_evidence, row0_id, Role::Button, "Open evidence");
    assert_eq!(on_evidence.focus, evidence_id);
    assert_eq!(evidence_root.active_descendant(), None);
    let _ = ConsumerTree::new(on_evidence, true);

    // 4. Escape returns focus to the list on row 0: active_descendant and position description come back.
    press_key(&mut host.visual, "escape");
    let back_to_list = host
        .visual
        .update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
    let (_, back_root) = list_node(&back_to_list);
    let row0_id = back_root.children()[0];
    assert_eq!(back_root.active_descendant(), Some(row0_id));
    assert_eq!(back_to_list.focus, row0_id);
    assert_eq!(
        node(&back_to_list, row0_id).description(),
        Some("Item 1 of 4"),
        "active row description must return when focus comes back to the list"
    );
    let consumer = ConsumerTree::new(back_to_list, true);
    let back_focus = consumer.state().focus().expect("focused row 0");
    assert_eq!(back_focus.role(), Role::ListItem);
    assert_eq!(back_focus.label().as_deref(), Some("Item label 0"));

    // 5. Move down to row 1 and verify Checkbox and Switch focus nodes.
    press_key(&mut host.visual, "down");
    press_key(&mut host.visual, "tab");
    let on_checkbox = host
        .visual
        .update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
    let (_, chk_root) = list_node(&on_checkbox);
    let row1_id = chk_root.children()[1];
    let (sub_id, _) = find_control(&on_checkbox, row1_id, Role::CheckBox, "Subscribe");
    assert_eq!(on_checkbox.focus, sub_id);
    assert_eq!(chk_root.active_descendant(), None);
    let _ = ConsumerTree::new(on_checkbox, true);

    press_key(&mut host.visual, "tab");
    let on_switch = host
        .visual
        .update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
    let (_, sw_root) = list_node(&on_switch);
    let row1_id = sw_root.children()[1];
    let (pin_id, _) = find_control(&on_switch, row1_id, Role::Switch, "Pin");
    assert_eq!(on_switch.focus, pin_id);
    assert_eq!(sw_root.active_descendant(), None);
    let _ = ConsumerTree::new(on_switch, true);

    // 6. Down from Switch returns focus to list on row 2 with its active_descendant and description.
    press_key(&mut host.visual, "down");
    let on_row2 = host
        .visual
        .update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
    let (_, row2_root) = list_node(&on_row2);
    let row2_id = row2_root.children()[2];
    assert_eq!(row2_root.active_descendant(), Some(row2_id));
    assert_eq!(on_row2.focus, row2_id);
    assert_eq!(node(&on_row2, row2_id).description(), Some("Item 3 of 4"));

    // 7. Tab into RadioGroup on row 2 focuses the RadioButton inside the RadioGroup,
    //    and Down moves focus to Medium RadioButton; Escape restores active_descendant on row 2.
    press_key(&mut host.visual, "tab");
    let on_low = host
        .visual
        .update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
    let (_, low_root) = list_node(&on_low);
    let row2_id = low_root.children()[2];
    let (group_id, _) = find_control(&on_low, row2_id, Role::RadioGroup, "Priority");
    let (low_id, _) = find_control(&on_low, group_id, Role::RadioButton, "Low");
    assert_eq!(on_low.focus, low_id);
    assert_eq!(low_root.active_descendant(), None);
    let consumer = ConsumerTree::new(on_low, true);
    let low_focus = consumer.state().focus().expect("focused Low radio");
    assert_eq!(low_focus.role(), Role::RadioButton);
    assert_eq!(low_focus.label().as_deref(), Some("Low"));
    assert!(focus_has_ancestor(&consumer, Role::RadioGroup, "Priority"));
    assert!(focus_has_ancestor(
        &consumer,
        Role::ListItem,
        "Item label 2"
    ));

    press_key(&mut host.visual, "down");
    let on_medium = host
        .visual
        .update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
    let (_, med_root) = list_node(&on_medium);
    let row2_id = med_root.children()[2];
    let (group_id, _) = find_control(&on_medium, row2_id, Role::RadioGroup, "Priority");
    let (medium_id, _) = find_control(&on_medium, group_id, Role::RadioButton, "Medium");
    assert_eq!(on_medium.focus, medium_id);
    assert_eq!(med_root.active_descendant(), None);
    let _ = ConsumerTree::new(on_medium, true);

    press_key(&mut host.visual, "escape");
    let back_row2 = host
        .visual
        .update(|window, cx| list.read(cx).debug_a11y_snapshot(window, cx));
    let (_, back2_root) = list_node(&back_row2);
    let row2_id = back2_root.children()[2];
    assert_eq!(back2_root.active_descendant(), Some(row2_id));
    assert_eq!(back_row2.focus, row2_id);
    assert_eq!(node(&back_row2, row2_id).description(), Some("Item 3 of 4"));
    let _ = ConsumerTree::new(back_row2, true);
}
