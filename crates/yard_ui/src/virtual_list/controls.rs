use super::*;
use gpui::accesskit::{Node, NodeId};
use gpui::{EntityId, WeakFocusHandle};
use std::collections::HashSet;

#[derive(Clone)]
pub(super) struct Member {
    pub id: ElementId,
    pub focus: WeakFocusHandle,
    pub owner: EntityId,
    order: usize,
    pub enabled: bool,
    pub entry: bool,
    pub node: Node,
    pub group: Option<(ElementId, Rc<Node>)>,
    pub bounds: Rc<Cell<Bounds<Pixels>>>,
    pub drawn: Rc<Cell<bool>>,
}

#[derive(Default)]
pub(super) struct Controls {
    next_order: usize,
    pub rows: HashMap<usize, Vec<Member>>,
    pub focused: Option<(usize, FocusHandle)>,
    pub pending: bool,
    pub removed: bool,
    pub owned_focus_before_layout: bool,
    pub warned: bool,
    warning_frame: Option<Rc<Cell<bool>>>,
}

#[derive(Clone)]
pub(super) struct Scope {
    pub index: usize,
    pub controls: Rc<RefCell<Controls>>,
    pub entity: WeakEntity<VirtualList>,
    pub owners: Rc<RefCell<HashSet<EntityId>>>,
}

// A row builds its erased descendants during layout (and sometimes prepaint).
// Scope registration to that row, restoring the previous scope on every exit.
thread_local! {
    static ROW: RefCell<Option<Scope>> = const { RefCell::new(None) };
}

pub(super) fn scoped<T>(scope: Scope, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<Scope>);
    impl Drop for Restore {
        fn drop(&mut self) {
            ROW.replace(self.0.take());
        }
    }
    let _restore = Restore(ROW.replace(Some(scope)));
    run()
}

#[derive(Clone, Debug, Default, PartialEq, gpui::Action)]
#[action(namespace = yard_ui, no_json, no_register)]
struct RowControlScope;

pub(crate) fn in_row() -> bool {
    ROW.with_borrow(|row| row.is_some())
}

pub(crate) type WrapControl = Box<dyn FnOnce(gpui::Div) -> gpui::Div>;

pub(crate) fn register(
    id: &ElementId,
    focus: &FocusHandle,
    enabled: bool,
    entry: bool,
    window: &Window,
    payload: impl FnOnce() -> (Node, Option<(ElementId, Rc<Node>)>),
) -> Option<WrapControl> {
    // Ordinary controls do not build or allocate a row accessibility payload.
    let scope = ROW.with_borrow(Clone::clone)?;
    let (node, group) = payload();
    let mut controls = scope.controls.borrow_mut();
    let owner = window.current_view();
    if scope.owners.borrow_mut().insert(owner) {
        // A rebuilt view replaces its previous registrations for this row.
        // Replayed cached views never register and retain their membership.
        controls
            .rows
            .entry(scope.index)
            .or_default()
            .retain(|member| member.owner != owner);
    }
    let order = controls.next_order;
    controls.next_order += 1;
    let bounds = Rc::new(Cell::new(Bounds::default()));
    let drawn = Rc::new(Cell::new(false));
    controls.rows.entry(scope.index).or_default().push(Member {
        id: id.clone(),
        focus: focus.downgrade(),
        owner,
        enabled,
        entry,
        node,
        group,
        bounds: bounds.clone(),
        drawn: drawn.clone(),
        order,
    });
    drop(controls);
    let focus = focus.clone().tab_stop(false);
    Some(Box::new(move |element: gpui::Div| {
        let click_focus = focus.clone();
        element
            .on_action(|_: &RowControlScope, _, _| {})
            .on_children_prepainted(move |children, _, _| {
                drawn.set(true);
                if let Some(rect) = children.first() {
                    bounds.set(*rect);
                }
            })
            .capture_any_mouse_down(move |_, window, cx| {
                if enabled {
                    let _ = scope.entity.update(cx, |list, cx| {
                        let index = list
                            .controls
                            .borrow()
                            .rows
                            .iter()
                            .find_map(|(index, members)| {
                                members
                                    .iter()
                                    .any(|member| {
                                        member.focus.upgrade().as_ref() == Some(&click_focus)
                                    })
                                    .then_some(*index)
                            })
                            .unwrap_or(scope.index);
                        list.enter_control(index, click_focus.clone(), "click", window, cx);
                    });
                }
            })
            .on_mouse_up(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }))
}

pub(super) fn node_id(id: &ElementId) -> NodeId {
    use std::hash::{Hash, Hasher};
    let mut hash = std::hash::DefaultHasher::new();
    "virtual-list-control".hash(&mut hash);
    id.hash(&mut hash);
    NodeId(hash.finish().max(1))
}

impl VirtualList {
    pub(super) fn warn_duplicate_controls(&self, include_cached: bool, frame: &Rc<Cell<bool>>) {
        let built = self.built_range();
        let mut controls = self.controls.borrow_mut();
        if include_cached {
            // An older draw can still have a queued reconciliation callback.
            // Only the last frame actually painted owns the published tree.
            if !controls
                .warning_frame
                .as_ref()
                .is_some_and(|current| Rc::ptr_eq(current, frame))
            {
                return;
            }
        } else {
            controls.warning_frame = Some(frame.clone());
        }
        let mut ids = HashSet::new();
        let duplicate = controls
            .rows
            .iter()
            .filter(|(index, _)| built.contains(index))
            .flat_map(|(_, members)| members)
            .filter(|member| {
                (include_cached || member.drawn.get()) && member.focus.upgrade().is_some()
            })
            .any(|member| !ids.insert(member.id.clone()));
        // Paint and cached-view reconciliation share this frame-local guard.
        // A new drawn frame gets a fresh guard, even for the same duplicate.
        if duplicate && !frame.replace(true) {
            if !controls.warned {
                controls.warned = true;
                log::warn!("duplicate control id in virtual list");
            }
            tracing::warn!("duplicate control id in virtual list");
        }
    }

    fn enter_control(
        &mut self,
        index: usize,
        focus: FocusHandle,
        via: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _span = tracing::debug_span!("virtual-list-control-focus", index, via).entered();
        self.pause_following(cx);
        self.active_moved = true;
        self.change_active(Some(index), cx);
        self.controls.borrow_mut().focused = Some((index, focus.clone()));
        focus.focus(window, cx);
        tracing::debug!("list control focused");
        self.reveal_control(index, &focus);
        cx.notify();
    }

    fn reveal_control(&self, index: usize, focus: &FocusHandle) {
        let controls = self.controls.borrow();
        let Some(member) = controls
            .rows
            .get(&index)
            .into_iter()
            .flatten()
            .find(|m| m.focus.upgrade().as_ref() == Some(focus))
        else {
            return;
        };
        let bounds = member.bounds.get();
        let viewport = self.state.viewport_bounds();
        if bounds.size.height == Pixels::ZERO {
            return;
        }
        let delta = if bounds.top() < viewport.top() {
            bounds.top() - viewport.top()
        } else if bounds.bottom() > viewport.bottom() {
            bounds.bottom() - viewport.bottom()
        } else {
            return;
        };
        let mut top = self.state.logical_scroll_top();
        top.offset_in_item += delta;
        self.state.scroll_to(top);
        tracing::trace!(index, reveal = ?Reveal::Nearest, "virtual list control revealed");
    }

    pub(super) fn leave_control(
        &mut self,
        reason: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = self
            .controls
            .borrow_mut()
            .focused
            .take()
            .map(|(index, _)| index);
        let span =
            index.map(|index| tracing::debug_span!("virtual-list-control-leave", index, reason));
        let _entered = span.as_ref().map(tracing::Span::enter);
        // Returning after a wheel scroll must keep its viewport, rather than
        // treating this as keyboard entry and revealing the old active row.
        self.was_focused = true;
        self.focus.focus(window, cx);
        if index.is_some() {
            tracing::debug!("list control left");
        }
        cx.notify();
    }

    pub(super) fn control_tab(
        &mut self,
        backwards: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.active else {
            if backwards {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            return;
        };
        let members = self
            .controls
            .borrow()
            .rows
            .get(&index)
            .cloned()
            .unwrap_or_default();
        let mut eligible: Vec<&Member> = Vec::new();
        for member in members
            .iter()
            .filter(|m| m.enabled && m.focus.upgrade().is_some())
        {
            if let Some((id, _)) = &member.group {
                if eligible.iter().any(|candidate| {
                    candidate
                        .group
                        .as_ref()
                        .is_some_and(|(other, _)| other == id)
                }) {
                    continue;
                }
                // Reserve the group at its first option in reading order, even
                // when its selected/focused option is farther down the row.
                let candidates = || {
                    members.iter().filter(|candidate| {
                        candidate.enabled
                            && candidate
                                .group
                                .as_ref()
                                .is_some_and(|(other, _)| other == id)
                    })
                };
                let entry = candidates()
                    .find(|candidate| {
                        candidate
                            .focus
                            .upgrade()
                            .is_some_and(|focus| focus.is_focused(window))
                    })
                    .or_else(|| candidates().find(|candidate| candidate.entry));
                if let Some(entry) = entry {
                    eligible.push(entry);
                }
            } else {
                eligible.push(member);
            }
        }
        let focused = eligible.iter().position(|m| {
            m.focus
                .upgrade()
                .is_some_and(|focus| focus.is_focused(window))
        });
        let next = match (focused, backwards) {
            (Some(0), true) => {
                self.leave_control("shift-tab", window, cx);
                return;
            }
            (Some(position), true) => eligible.get(position - 1),
            (Some(position), false) => eligible.get(position + 1),
            (None, false) => eligible.first(),
            (None, true) => None,
        };
        if let Some(member) = next {
            self.enter_control(
                index,
                member.focus.upgrade().expect("live control"),
                if backwards { "shift-tab" } else { "tab" },
                window,
                cx,
            );
        } else if !backwards && !self.built_range().contains(&index) {
            self.controls.borrow_mut().pending = true;
            self.reveal_active(cx);
        } else {
            self.controls.borrow_mut().focused = None;
            self.focus.focus(window, cx);
            if backwards {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            cx.notify();
        }
    }

    pub(super) fn reconcile_controls(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        warning_frame: &Rc<Cell<bool>>,
    ) {
        {
            // Cached views replay their focus tree and action listeners. Keep
            // weak registrations only while that tree still contains them.
            let built = self.built_range();
            let mut controls = self.controls.borrow_mut();
            controls.rows.retain(|index, members| {
                if !built.contains(index) {
                    return false;
                }
                members.retain(|member| {
                    member.focus.upgrade().is_some_and(|focus| {
                        window.is_action_available_in(&RowControlScope, &focus, cx)
                    })
                });
                // Build reading lines first, then order controls along each line.
                // Retained order breaks ties when cached descendants share bounds.
                members.sort_by_key(|m| (m.bounds.get().top(), m.order));
                let mut start = 0;
                while start < members.len() {
                    let bottom = members[start].bounds.get().bottom();
                    let mut end = start + 1;
                    while end < members.len() && members[end].bounds.get().top() < bottom {
                        end += 1;
                    }
                    members[start..end].sort_by_key(|m| (m.bounds.get().left(), m.order));
                    start = end;
                }
                !members.is_empty()
            });
        }
        // The published tree is now complete, so replayed cache members and
        // controls that vanished during this draw have been checked for liveness.
        self.warn_duplicate_controls(true, warning_frame);
        // Radio arrows move focus within the control without going through Tab.
        let actual = self
            .controls
            .borrow()
            .rows
            .iter()
            .find_map(|(index, members)| {
                members
                    .iter()
                    .find(|member| {
                        member
                            .focus
                            .upgrade()
                            .is_some_and(|focus| focus.is_focused(window))
                    })
                    .and_then(|member| Some((*index, member.focus.upgrade()?)))
            });
        if let Some((index, focus)) = actual {
            let changed = self
                .controls
                .borrow()
                .focused
                .as_ref()
                .is_none_or(|(_, previous)| *previous != focus);
            if changed {
                self.controls.borrow_mut().focused = Some((index, focus.clone()));
                self.reveal_control(index, &focus);
                cx.notify();
            }
        }
        let focused = self.controls.borrow().focused.clone();
        if let Some((index, focus)) = focused {
            let reason = {
                let controls = self.controls.borrow();
                if controls.removed {
                    Some("removed")
                } else if !self.built_range().contains(&index) {
                    Some("scrolled-away")
                } else if !controls.rows.get(&index).is_some_and(|ms| {
                    ms.iter()
                        .any(|m| m.focus.upgrade().as_ref() == Some(&focus))
                }) {
                    Some("gone")
                } else {
                    None
                }
            };
            if let Some(reason) = reason {
                // GPUI can fall back to a list ancestor as a control vanishes.
                // Recover that fallback only if the control owned focus before
                // layout; preserve a callback that moved or cleared focus.
                if focus.is_focused(window)
                    || (self.controls.borrow().owned_focus_before_layout
                        && window
                            .focused(cx)
                            .is_none_or(|fallback| fallback.contains(&self.focus, window)))
                {
                    self.leave_control(reason, window, cx);
                } else {
                    self.controls.borrow_mut().focused = None;
                }
            } else if !focus.is_focused(window) && !self.focus.contains_focused(window, cx) {
                self.controls.borrow_mut().focused = None;
            }
        }
        self.controls.borrow_mut().removed = false;
        if std::mem::take(&mut self.controls.borrow_mut().pending) {
            self.control_tab(false, window, cx);
        }
    }
}
