use gpui::{
    AnyElement, App, Bounds, Div, Element, ElementId, FocusHandle, GlobalElementId,
    InspectorElementId, InteractiveElement, IntoElement, KeyDownEvent, LayoutId, Pixels, Role,
    Stateful, Window, accesskit,
};
use std::{cell::RefCell, panic::Location, rc::Rc};

pub(crate) type Activate = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RovingKind {
    Tabs,
    List,
    Radio,
}

struct Member {
    focus: FocusHandle,
    activate_on_move: Option<Activate>,
}

#[derive(Default)]
struct RovingState {
    members: Vec<Member>,
    active: Option<FocusHandle>,
    has_tab_stop: bool,
}

type GroupState = Rc<RefCell<RovingState>>;

#[derive(Clone)]
struct LayoutGroup {
    kind: RovingKind,
    state: GroupState,
}

thread_local! {
    // GPUI erases child types, and a child view can render its own controls.
    // Register controls during layout, while their nearest group is known.
    static LAYOUT_GROUP: RefCell<Option<LayoutGroup>> = const { RefCell::new(None) };
}

struct RestoreLayoutGroup(Option<LayoutGroup>);

impl Drop for RestoreLayoutGroup {
    fn drop(&mut self) {
        LAYOUT_GROUP.replace(self.0.take());
    }
}

/// Keeps a list's descendants out of an enclosing roving group without adding an ID.
pub(crate) struct WithoutRoving(pub(crate) AnyElement);

impl IntoElement for WithoutRoving {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for WithoutRoving {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let _scope = RestoreLayoutGroup(LAYOUT_GROUP.replace(None));
        (self.0.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let _scope = RestoreLayoutGroup(LAYOUT_GROUP.replace(None));
        self.0.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.paint(window, cx);
    }
}

pub(crate) fn roving_member(
    kind: RovingKind,
    focus: FocusHandle,
    enabled: bool,
    selected: bool,
    activate_on_move: Option<Activate>,
) -> FocusHandle {
    if !enabled {
        return focus.tab_stop(false);
    }
    LAYOUT_GROUP.with_borrow(|group| {
        let Some(group) = group.as_ref().filter(|group| group.kind == kind) else {
            return focus.tab_stop(true);
        };
        let mut state = group.state.borrow_mut();
        let tab_stop = match kind {
            RovingKind::Tabs => selected,
            RovingKind::Radio => state
                .active
                .as_ref()
                .map_or(selected, |active| active == &focus),
            _ => state
                .active
                .as_ref()
                .map_or(state.members.is_empty(), |active| active == &focus),
        };
        state.has_tab_stop |= tab_stop;
        state.members.push(Member {
            focus: focus.clone(),
            activate_on_move,
        });
        focus.tab_stop(tab_stop)
    })
}

/// A div that registers the controls rendered by its descendants.
pub(crate) struct RovingGroup {
    div: Stateful<Div>,
    kind: RovingKind,
    state: GroupState,
}

impl RovingGroup {
    pub(crate) fn new(div: Stateful<Div>, kind: RovingKind, activate_on_move: bool) -> Self {
        let state = GroupState::default();
        let div = div.on_key_down({
            let state = state.clone();
            move |event, window, cx| {
                Self::move_focus(kind, activate_on_move, &state, event, window, cx);
            }
        });
        let div = if kind == RovingKind::Radio && crate::virtual_list::controls::in_row() {
            let up = state.clone();
            let down = state.clone();
            div.on_action(
                move |_: &crate::theming::virtual_list_keys::MoveUp, window, cx| {
                    Self::move_focus_key(kind, activate_on_move, &up, "up", window, cx)
                },
            )
            .on_action(
                move |_: &crate::theming::virtual_list_keys::MoveDown, window, cx| {
                    Self::move_focus_key(kind, activate_on_move, &down, "down", window, cx)
                },
            )
        } else {
            div
        };
        Self { div, kind, state }
    }

    fn move_focus(
        kind: RovingKind,
        activate_on_move: bool,
        state: &GroupState,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut App,
    ) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        Self::move_focus_key(
            kind,
            activate_on_move,
            state,
            event.keystroke.key.as_str(),
            window,
            cx,
        );
    }

    fn move_focus_key(
        kind: RovingKind,
        activate_on_move: bool,
        state: &GroupState,
        key: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut state = state.borrow_mut();
        if kind == RovingKind::Tabs
            && state
                .members
                .iter()
                .all(|member| member.activate_on_move.is_none())
        {
            return;
        }
        let Some(index) = state
            .members
            .iter()
            .position(|member| member.focus.is_focused(window))
        else {
            return;
        };
        let eligible = |candidate: &usize| {
            kind == RovingKind::List || state.members[*candidate].activate_on_move.is_some()
        };
        let end = state.members.len();
        let next = match (kind, key) {
            (RovingKind::Tabs, "left") | (RovingKind::List, "up") => {
                (0..index).rev().find(eligible)
            }
            (RovingKind::Tabs, "right") | (RovingKind::List, "down") => {
                ((index + 1)..end).find(eligible)
            }
            (RovingKind::Radio, "left" | "up") => Some((index + end - 1) % end),
            (RovingKind::Radio, "right" | "down") => Some((index + 1) % end),
            (RovingKind::Radio, _) => return,
            (_, "home") => (0..end).find(eligible),
            (_, "end") => (0..end).rev().find(eligible),
            _ => return,
        };
        cx.stop_propagation();
        if let Some(next) = next.filter(|next| *next != index || kind == RovingKind::Radio) {
            let target = &state.members[next];
            let (focus, activate) = (target.focus.clone(), target.activate_on_move.clone());
            state.active = Some(focus.clone());
            drop(state);
            focus.focus(window, cx);
            tracing::trace!(index = next, "roving focus");
            if activate_on_move && let Some(activate) = activate {
                activate(window, cx);
            }
        }
    }
}

impl IntoElement for RovingGroup {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for RovingGroup {
    type RequestLayoutState = <Stateful<Div> as Element>::RequestLayoutState;
    type PrepaintState = <Stateful<Div> as Element>::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        Element::id(&self.div)
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        self.div.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let previous_members = id.and_then(|id| {
            window.with_element_state(id, |previous: Option<GroupState>, _| {
                (previous, self.state.clone())
            })
        });
        if let Some(previous) = previous_members {
            let previous = previous.borrow();
            let mut state = self.state.borrow_mut();
            state.active = previous
                .members
                .iter()
                .find(|member| member.focus.is_focused(window))
                .map(|member| member.focus.clone())
                .or_else(|| {
                    (self.kind != RovingKind::Radio)
                        .then(|| previous.active.clone())
                        .flatten()
                });
        }
        let _restore = RestoreLayoutGroup(LAYOUT_GROUP.replace(Some(LayoutGroup {
            kind: self.kind,
            state: self.state.clone(),
        })));
        let layout = self.div.request_layout(id, inspector, window, cx);
        let mut state = self.state.borrow_mut();
        if let Some(focused) = state
            .members
            .iter()
            .find(|member| member.focus.is_focused(window))
        {
            state.active = Some(focused.focus.clone());
        } else if !state.has_tab_stop {
            state.active = state.members.first().map(|member| member.focus.clone());
        }
        if self.kind != RovingKind::Tabs && !state.has_tab_stop && !state.members.is_empty() {
            // The remembered control was removed. Lay out again using the first live control.
            window.on_next_frame(|window, _| window.refresh());
        }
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
        self.div.prepaint(id, inspector, bounds, layout, window, cx)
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
        self.div
            .paint(id, inspector, bounds, layout, prepaint, window, cx);
    }

    fn a11y_role(&self) -> Option<Role> {
        self.div.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.div.write_a11y_info(node);
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut gpui::A11ySubtreeBuilder,
    ) {
        self.div.a11y_synthetic_children(prepaint, builder);
    }
}
