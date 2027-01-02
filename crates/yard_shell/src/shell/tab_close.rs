use super::*;
use crate::{CloseDecision, close_guard::Answer};

type Callback = Rc<dyn Fn(&str, &mut Window, &mut App) -> CloseDecision>;

#[derive(Clone)]
pub(super) struct Guard {
    owner: Extension,
    callback: Callback,
}

impl Extension {
    /// Asks before a user closes a layout tab containing this component.
    pub fn on_tab_close(
        &self,
        cx: &mut App,
        component: &str,
        guard: impl Fn(&str, &mut Window, &mut App) -> CloseDecision + 'static,
    ) {
        let _group = tracing::info_span!("tab-close-register", component).entered();
        let Ok(id) = ComponentId::parse(component) else {
            log::error!("invalid component ID {component:?}");
            return;
        };
        if component.split('.').next() != Some(self.name.as_str()) {
            log::error!("extension {} cannot guard component {component}", self.name);
            return;
        }
        match cx.default_global::<Registry>().tab_guards.entry(id) {
            Entry::Vacant(entry) => {
                entry.insert(Guard {
                    owner: self.clone(),
                    callback: Rc::new(guard),
                });
                tracing::debug!("registered");
            }
            Entry::Occupied(_) => {
                log::error!("component {component} already has a tab close guard")
            }
        }
    }
}

pub(super) fn close_selected(window: &mut Window, cx: &mut App) {
    let _scope = window_scope(window, cx);
    if has_modal(window, cx) {
        tracing::info!("modal keeps tab keys");
        return;
    }
    let window_id = window.window_handle().window_id();
    if pages::top(cx, window_id).is_some() {
        pages::close_selected(window, cx);
        return;
    }
    let Some(tabs) = state_of(window_id, cx).and_then(|state| {
        let node = focused_node(window, cx)?;
        tabs_around(&state.borrow(), &node, cx)
    }) else {
        tracing::info!("no focused tabs container");
        return;
    };
    let tabs = tabs.read(cx);
    let Some(node) = tabs.selected.clone() else {
        tracing::info!("no selected tab");
        return;
    };
    if is_copy_id(node.as_str()) {
        let parent = tabs.node.clone();
        if cx.global::<Registry>().item_tabs.contains_key(&parent) {
            close_item_clicked(&parent, &node, window, cx);
        }
    } else {
        request(&node, "key", window, cx);
    }
}

pub(super) fn request(node: &NodeId, by: &'static str, window: &mut Window, cx: &mut App) {
    request_many(VecDeque::from([node.clone()]), by, window, cx);
}

pub(super) fn request_many(
    mut following: VecDeque<NodeId>,
    by: &'static str,
    window: &mut Window,
    cx: &mut App,
) {
    let _scope = window_context(window, cx);
    let Some(state) = state_of(window.window_handle().window_id(), cx) else {
        return;
    };
    while let Some(node) = following.pop_front() {
        let _group = tracing::info_span!("tab-close", node = node.as_str(), by).entered();
        let (view, mark) = {
            let mut state = state.borrow_mut();
            let Some(view) = state.nodes.view(&node) else {
                tracing::info!("tab is gone");
                continue;
            };
            let view = view.entity_id();
            let Entry::Vacant(entry) = state.closing_tabs.entry(view) else {
                tracing::info!("already closing");
                continue;
            };
            (view, Rc::downgrade(entry.insert(Rc::new(()))))
        };
        return Request {
            node,
            view,
            mark,
            asked: BTreeSet::new(),
            following,
            by,
        }
        .advance(&state, window, cx);
    }
}

struct Request {
    node: NodeId,
    view: gpui::EntityId,
    // Only the layout owns the mark. A later request can reuse the same view.
    mark: Weak<()>,
    asked: BTreeSet<NodeId>,
    following: VecDeque<NodeId>,
    by: &'static str,
}

fn accepted(node: &NodeId, allowed: bool) -> bool {
    tracing::debug!(node = %node, allowed, "guard answered");
    if !allowed {
        tracing::info!(node = %node, "tab close refused");
    }
    allowed
}

impl Request {
    fn current(&self, state: &WindowState) -> bool {
        self.mark.upgrade().is_some()
            && state
                .nodes
                .view(&self.node)
                .is_some_and(|view| view.entity_id() == self.view)
    }

    fn finish(&self, state: &mut WindowState) {
        if self.mark.upgrade().is_some() {
            state.closing_tabs.remove(&self.view);
        }
    }

    fn next_guard(&self, registry: &Registry, tree: &Tree, node: &Node) -> Option<(NodeId, Guard)> {
        if !self.asked.contains(&node.id)
            && let Some(guard) = registry.tab_guards.get(&node.component)
        {
            return Some((node.id.clone(), guard.clone()));
        }
        tree.slots(&node.id)
            .flat_map(|(_, children)| children)
            .find_map(|child| self.next_guard(registry, tree, child))
    }

    fn advance(mut self, state: &Rc<RefCell<WindowState>>, window: &mut Window, cx: &mut App) {
        let remove = Operation::Remove {
            node: self.node.clone(),
        };
        let proceed = loop {
            let next = {
                let state = state.borrow();
                if !self.current(&state) {
                    tracing::info!("layout changed or tab is gone");
                    break self.mark.upgrade().is_some();
                }
                let registry = cx.global::<Registry>();
                let layers = state.tree.borrow();
                let tree = layers.current();
                if let Err(error) = layout_rule(registry, &state, tree, "yard", &remove) {
                    error.log(&remove);
                    break false;
                }
                if registry.tab_guards.is_empty() {
                    None
                } else {
                    node_of(tree, &self.node).and_then(|root| self.next_guard(registry, tree, root))
                }
            };
            let Some((node, guard)) = next else {
                tracing::debug!(node = %self.node, "tab close");
                break tab_operation(state, cx, Some(window), remove);
            };
            self.asked.insert(node.clone());
            let handle = window.window_handle();
            let decision = (guard.callback)(node.as_str(), window, cx);
            if !self.current(&state.borrow()) {
                // The extension may already be saving, even though this close has ended.
                if let CloseDecision::Wait(task) = decision {
                    task.detach();
                }
                tracing::info!("layout changed or tab is gone");
                break self.mark.upgrade().is_some();
            }
            match decision.answer(handle, guard.owner, cx.to_async(), None) {
                Answer::Now(allowed) => {
                    if !accepted(&node, allowed) {
                        break false;
                    }
                }
                Answer::Later(answer) => {
                    let span = tracing::Span::current();
                    cx.spawn(async move |cx| {
                        async move {
                            let allowed = answer.await;
                            handle
                                .update(cx, |_, window, cx| {
                                    let _scope = window_context(window, cx);
                                    let Some(state) = state_of(handle.window_id(), cx) else {
                                        return;
                                    };
                                    if self.mark.upgrade().is_none() {
                                        tracing::info!("layout changed while waiting");
                                    } else if accepted(&node, allowed) {
                                        self.advance(&state, window, cx);
                                    } else {
                                        self.finish(&mut state.borrow_mut());
                                    }
                                })
                                .ok(); // The window can close while a guard is waiting.
                        }
                        .instrument(span)
                        .await
                    })
                    .detach();
                    return;
                }
            }
        };
        self.finish(&mut state.borrow_mut());
        if proceed && !self.following.is_empty() {
            // Start the next tab outside this one's span, without growing the call stack.
            window.defer(cx, move |window, cx| {
                request_many(self.following, self.by, window, cx)
            });
        }
    }
}

const CLOSED_TAB_LIMIT: usize = 20;

pub(super) struct ClosedTab {
    root: Node,
    parent: NodeId,
    index: usize,
    contents: Vec<Operation>,
    states: WindowStates,
}

impl ClosedTab {
    pub(super) fn capture(id: &NodeId, state: &WindowState, cx: &App) -> Option<Self> {
        let layers = state.tree.borrow();
        let tree = layers.current();
        let (parent, _, index, _) = current_location(tree, id)?;
        let root = node_of(tree, id)?;
        let mut tab = Self {
            root: root.clone(),
            parent,
            index,
            contents: Vec::new(),
            states: WindowStates::new(),
        };
        tab.capture_contents(root, tree, state, cx);
        Some(tab)
    }

    fn capture_contents(&mut self, node: &Node, tree: &Tree, state: &WindowState, cx: &App) {
        if let Some(saved) = state.pending_states.get(node.id.as_str()) {
            self.states.insert(node.id.to_string(), saved.clone());
        } else if let Some(registration) = cx.global::<Registry>().states.get(&node.component)
            && let Some(view) = state.nodes.view(&node.id)
        {
            let wrapper = view
                .downcast::<NodeView>()
                .expect("the registry stores node views");
            let view = &wrapper.read(cx).view;
            if view.entity_type() == registration.view_type {
                self.states.insert(
                    node.id.to_string(),
                    yard_state::SavedNode {
                        component: node.component.to_string(),
                        state: (registration.save)(view, cx),
                    },
                );
            }
        }
        if node.id != self.root.id && tree.is_hidden(&node.id) {
            self.contents.push(Operation::SetHidden {
                node: node.id.clone(),
                hidden: true,
            });
        }
        for (slot, children) in tree.slots(&node.id) {
            for child in children {
                self.contents.push(Operation::Add {
                    node: child.clone(),
                    parent: node.id.clone(),
                    slot: slot.clone(),
                    at: Position::Last,
                });
                self.capture_contents(child, tree, state, cx);
            }
        }
    }

    pub(super) fn remember(self, state: &mut WindowState) {
        state.closed_tabs.push_front(self);
        state.closed_tabs.truncate(CLOSED_TAB_LIMIT);
    }

    fn destinations(
        &self,
        window: &Window,
        state: &WindowState,
        cx: &App,
    ) -> Vec<(NodeId, Position)> {
        let layers = state.tree.borrow();
        let tree = layers.current();
        let registry = cx.global::<Registry>();
        let accepts_tabs = |id: &NodeId| {
            component_of(tree, id).is_some_and(|component| component.as_str() == "yard.tabs")
                && !registry
                    .item_slots
                    .contains_key(&(id.clone(), "children".into()))
                && !is_copy_id(id.as_str())
                && is_shown(tree, id)
        };
        if accepts_tabs(&self.parent) {
            return vec![(self.parent.clone(), Position::Index(self.index))];
        }
        let mut targets = Vec::new();
        if let Some(tabs) = focused_node(window, cx).and_then(|node| tabs_around(state, &node, cx))
        {
            let id = &tabs.read(cx).node;
            if accepts_tabs(id) {
                targets.push((id.clone(), Position::Last));
            }
        }
        find_in_drawn(registry, state, cx, |id| {
            if accepts_tabs(id) && targets.first().is_none_or(|(first, _)| first != id) {
                targets.push((id.clone(), Position::Last));
            }
            None::<()>
        });
        targets
    }

    fn restore(
        self,
        state: &Rc<RefCell<WindowState>>,
        window: &mut Window,
        cx: &mut App,
        span: &tracing::Span,
    ) -> bool {
        let destinations = self.destinations(window, &state.borrow(), cx);
        for (parent, at) in destinations {
            let mut operations = vec![Operation::Add {
                node: self.root.clone(),
                parent: parent.clone(),
                slot: SlotName::parse("children").unwrap(),
                at,
            }];
            operations.extend_from_slice(&self.contents);
            let applied = {
                let state = state.borrow();
                state
                    .tree
                    .borrow_mut()
                    .apply_all(operations, |tree, operation| {
                        let actor = match operation {
                            Operation::Add { node, .. } => &node.extension,
                            Operation::SetHidden { node, .. } => {
                                &node_of(tree, node).expect("just added").extension
                            }
                            _ => unreachable!("reopen only adds nodes and restores visibility"),
                        };
                        layout_rule(cx.global::<Registry>(), &state, tree, actor, operation)
                            .inspect_err(|error| error.log(operation))
                    })
            };
            let Ok(applied) = applied else {
                continue;
            };
            state.borrow_mut().pending_states.extend(self.states);
            layout_changed(
                state,
                LayoutChange::Tabs {
                    applied,
                    closed: None,
                    focus: None,
                },
                Some(window),
                cx,
                span,
            );
            tracing::debug!(node = %self.root.id, %parent, "tab reopened");
            select_tab(state, window, cx, &parent, self.root.id);
            return true;
        }
        tracing::info!(node = %self.root.id, "cannot reopen tab");
        false
    }
}

pub(super) fn reopen(window: &mut Window, cx: &mut App) {
    let _scope = window_scope(window, cx);
    let span = tracing::info_span!("tab-reopen");
    let _group = span.enter();
    let window_id = window.window_handle().window_id();
    if has_modal(window, cx) || pages::top(cx, window_id).is_some() {
        tracing::info!("a modal or page is open");
        return;
    }
    let Some(state) = state_of(window_id, cx) else {
        return;
    };
    loop {
        let Some(tab) = state.borrow_mut().closed_tabs.pop_front() else {
            tracing::info!("no closed tabs");
            return;
        };
        if tab.restore(&state, window, cx, &span) {
            return;
        }
    }
}
