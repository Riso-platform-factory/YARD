use gpui::{
    App, Bounds, Div, Element, ElementId, FocusHandle, Global, GlobalElementId, InspectorElementId,
    InteractiveElement, IntoElement, LayoutId, Pixels, Role, Stateful, WeakFocusHandle, Window,
    WindowId, accesskit,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    panic::Location,
    rc::{Rc, Weak},
};

type Group = Rc<RefCell<ToolbarFocus>>;
type GroupsByPath = HashMap<(WindowId, GlobalElementId), Weak<RefCell<ToolbarFocus>>>;
const CONTROL_SCOPE: &str = "yard-toolbar-controls";

#[derive(Default)]
struct Toolbars {
    groups: RefCell<GroupsByPath>,
}

impl Global for Toolbars {}

// Cached views replay action listeners with their focus nodes. This private
// action lets us test whether a registered handle is in the drawn toolbar.
#[derive(Clone, Debug, Default, PartialEq, gpui::Action)]
#[action(namespace = yard_ui, no_json, no_register)]
struct ToolbarArrowScope;

struct Member {
    focus: WeakFocusHandle,
    order: Option<(Pixels, usize)>,
    layout_generation: Option<usize>,
}

#[derive(Default)]
struct ToolbarFocus {
    members: Vec<Member>,
    layout_generation: usize,
    laying_out: bool,
    next_member_order: usize,
}

impl ToolbarFocus {
    fn live_members(&mut self, window: &Window) -> Vec<FocusHandle> {
        let mut live = Vec::new();
        self.members.retain(|member| {
            let Some(focus) = member.focus.upgrade() else {
                return false;
            };
            if !window.is_action_available_in(&ToolbarArrowScope, &focus) {
                return false;
            }
            if let Some(order) = member.order {
                live.push((order, focus));
            }
            true
        });
        // A cached view can share its x coordinate with the next item.
        // Preserve their initial prepaint order when either view is replayed.
        live.sort_by_key(|(order, _)| *order);
        live.into_iter().map(|(_, focus)| focus).collect()
    }
}

/// The control registers against the toolbar's element path, which is also
/// present when a cached view first lays out during prepaint. Its weak handle
/// and last bounds remain usable when GPUI replays the view's focus tree.
pub(crate) fn toolbar_control(
    focus: FocusHandle,
    enabled: bool,
    window: &mut Window,
    cx: &App,
) -> (FocusHandle, ToolbarMember) {
    let group = cx.try_global::<Toolbars>().and_then(|toolbars| {
        window.with_global_id("toolbar-control".into(), |path, window| {
            toolbars
                .groups
                .borrow()
                .iter()
                .filter(|((window_id, id), _)| {
                    *window_id == window.window_handle().window_id() && path.starts_with(id)
                })
                .filter_map(|((_, id), weak)| Some((id.len(), weak.upgrade()?)))
                .max_by_key(|(depth, _)| *depth)
                .map(|(_, group)| group)
        })
    });
    let focus = focus.tab_stop(enabled);
    let member = ToolbarMember {
        registration: group.and_then(|group| {
            let mut group_state = group.borrow_mut();
            let layout_generation = group_state
                .laying_out
                .then_some(group_state.layout_generation);
            let existing = group_state
                .members
                .iter()
                .position(|member| member.focus.upgrade().is_some_and(|old| old == focus));
            match (enabled, existing) {
                (true, Some(index)) => {
                    group_state.members[index].layout_generation = layout_generation;
                }
                (true, None) => group_state.members.push(Member {
                    focus: focus.downgrade(),
                    order: None,
                    layout_generation,
                }),
                (false, Some(index)) => {
                    group_state.members.remove(index);
                }
                (false, None) => {}
            }
            drop(group_state);
            enabled.then(|| (group, focus.downgrade()))
        }),
    };
    (focus, member)
}

pub(crate) struct ToolbarMember {
    registration: Option<(Group, WeakFocusHandle)>,
}

impl ToolbarMember {
    pub(crate) fn position(&self, bounds: &[Bounds<Pixels>]) {
        let (Some((group, focus)), Some(bounds)) = (&self.registration, bounds.first()) else {
            return;
        };
        let Some(focus) = focus.upgrade() else {
            return;
        };
        let mut group = group.borrow_mut();
        if let Some(index) = group
            .members
            .iter()
            .position(|member| member.focus.upgrade().is_some_and(|old| old == focus))
        {
            let order = match group.members[index].order {
                Some((_, order)) => order,
                None => {
                    let order = group.next_member_order;
                    group.next_member_order += 1;
                    order
                }
            };
            group.members[index].order = Some((bounds.origin.x, order));
        }
    }

    pub(crate) fn wrap(self, div: Div) -> Div {
        if self.registration.is_some() {
            div.on_children_prepainted(move |bounds, _, _| self.position(&bounds))
        } else {
            div
        }
    }
}

pub(super) struct ToolbarElement {
    bar: Stateful<Div>,
    group: Option<Group>,
}

impl ToolbarElement {
    pub(super) fn new(bar: Stateful<Div>) -> Self {
        Self {
            bar: bar.on_action(|_: &ToolbarArrowScope, _, _| {}),
            group: None,
        }
    }
}

fn move_focus(group: &Group, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut App) {
    if event.keystroke.modifiers.modified() {
        return;
    }
    let forward = match event.keystroke.key.as_str() {
        "left" => false,
        "right" => true,
        _ => return,
    };
    let live = group.borrow_mut().live_members(window);
    let Some(index) = live.iter().position(|focus| focus.is_focused(window)) else {
        return;
    };
    cx.stop_propagation();
    let next = if forward {
        (index + 1).min(live.len() - 1)
    } else {
        index.saturating_sub(1)
    };
    if next != index {
        live[next].focus(window, cx);
        tracing::trace!(index = next, "roving focus");
    }
}

impl IntoElement for ToolbarElement {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for ToolbarElement {
    type RequestLayoutState = <Stateful<Div> as Element>::RequestLayoutState;
    type PrepaintState = <Stateful<Div> as Element>::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        Element::id(&self.bar)
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        self.bar.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let id = id.expect("a toolbar has an element ID");
        if !cx.has_global::<Toolbars>() {
            cx.set_global(Toolbars::default());
        }
        let group = window.with_element_state(id, |previous: Option<Group>, _| {
            let group = previous.unwrap_or_default();
            (group.clone(), group)
        });
        window.with_global_id(CONTROL_SCOPE.into(), |path, window| {
            let mut toolbars = cx.global::<Toolbars>().groups.borrow_mut();
            toolbars.retain(|_, group| group.strong_count() != 0);
            toolbars.insert(
                (window.window_handle().window_id(), path.clone()),
                Rc::downgrade(&group),
            );
        });
        self.group = Some(group.clone());
        self.bar.interactivity().on_key_down({
            let group = group.clone();
            move |event, window, cx| move_focus(&group, event, window, cx)
        });
        {
            let mut group = group.borrow_mut();
            group.layout_generation += 1;
            group.laying_out = true;
        }
        let layout = window.with_element_namespace(CONTROL_SCOPE, |window| {
            self.bar.request_layout(Some(id), inspector, window, cx)
        });
        group.borrow_mut().laying_out = false;
        layout
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        window.with_element_namespace(CONTROL_SCOPE, |window| {
            self.bar.prepaint(id, inspector, bounds, layout, window, cx)
        })
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut group = self.group.as_ref().unwrap().borrow_mut();
        let current = group.layout_generation;
        group.members.retain(|member| {
            member
                .layout_generation
                .is_none_or(|generation| generation == current)
                && member.focus.upgrade().is_some()
        });
        drop(group);
        window.with_element_namespace(CONTROL_SCOPE, |window| {
            self.bar
                .paint(id, inspector, bounds, layout, prepaint, window, cx);
        });
    }

    fn a11y_role(&self) -> Option<Role> {
        self.bar.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.bar.write_a11y_info(node);
    }
}
