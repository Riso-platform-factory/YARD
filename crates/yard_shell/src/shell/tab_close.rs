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
    if pages::top(cx, window.window_handle().window_id()).is_some() {
        pages::close_selected(window, cx);
        return;
    }
    let Some(tabs) = focused_node(window, cx).and_then(|node| tabs_around(&node, cx)) else {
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
    let _scope = window_context(window, cx);
    let _group = tracing::info_span!("tab-close", node = node.as_str(), by).entered();
    let state = window_state(cx);
    let (view, guards) = {
        let state = state.borrow();
        let Some(view) = state.nodes.view(node) else {
            tracing::info!("tab is gone");
            return;
        };
        let view = view.entity_id();
        if state.closing_tabs.contains(&view) {
            tracing::info!("already closing");
            return;
        }
        let registry = cx.global::<Registry>();
        let layers = state.tree.borrow();
        let tree = layers.current();
        let remove = Operation::Remove { node: node.clone() };
        if let Err(error) = layout_rule(registry, &state, tree, "yard", &remove) {
            error.log(&remove);
            return;
        }
        let mut guards = Vec::new();
        if !registry.tab_guards.is_empty()
            && let Some(root) = node_of(tree, node)
        {
            collect_guards(registry, tree, root, &mut guards);
        }
        (view, guards)
    };
    Request {
        node: node.clone(),
        view,
        guards: guards.into_iter(),
    }
    .advance(window, cx);
}

fn collect_guards(registry: &Registry, tree: &Tree, node: &Node, out: &mut Vec<(NodeId, Guard)>) {
    if let Some(guard) = registry.tab_guards.get(&node.component) {
        out.push((node.id.clone(), guard.clone()));
    }
    for (_, children) in tree.slots(&node.id) {
        for child in children {
            collect_guards(registry, tree, child, out);
        }
    }
}

struct Request {
    node: NodeId,
    view: gpui::EntityId,
    guards: std::vec::IntoIter<(NodeId, Guard)>,
}

fn accepted(node: &NodeId, allowed: bool) -> bool {
    tracing::debug!(node = %node, allowed, "guard answered");
    if !allowed {
        tracing::info!(node = %node, "tab close refused");
    }
    allowed
}

impl Request {
    fn advance(mut self, window: &mut Window, cx: &mut App) {
        let state = window_state(cx);
        loop {
            if state
                .borrow()
                .nodes
                .view(&self.node)
                .is_none_or(|v| v.entity_id() != self.view)
            {
                tracing::info!("tab is gone or replaced");
                return;
            }
            let Some((node, guard)) = self.guards.next() else {
                tracing::debug!(node = %self.node, "tab close");
                tab_operation(cx, Some(window), Operation::Remove { node: self.node });
                return;
            };
            let handle = window.window_handle();
            let decision = (guard.callback)(node.as_str(), window, cx);
            match decision.answer(handle, guard.owner, cx.to_async(), None) {
                Answer::Now(allowed) => {
                    if !accepted(&node, allowed) {
                        return;
                    }
                }
                Answer::Later(answer) => {
                    state.borrow_mut().closing_tabs.insert(self.view);
                    let span = tracing::Span::current();
                    cx.spawn(async move |cx| {
                        async move {
                            let allowed = answer.await;
                            handle
                                .update(cx, |_, window, cx| {
                                    let _scope = window_context(window, cx);
                                    let pending = window_state(cx)
                                        .borrow_mut()
                                        .closing_tabs
                                        .remove(&self.view);
                                    if pending && accepted(&node, allowed) {
                                        self.advance(window, cx);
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
        }
    }
}
