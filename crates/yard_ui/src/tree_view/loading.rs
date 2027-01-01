use super::{TreeChildren, TreeNode, TreeView, TreeViewEvent};
use crate::Reveal;
use gpui::{App, Context, SharedString, Subscription, Task};
use std::{hash::Hash, rc::Rc};
use tracing::{Instrument, Span};

type LoadResult<Id, Data> = Result<Vec<TreeNode<Id, Data>>, SharedString>;

const MAX_RUNNING_LOADS: usize = 8;

pub(super) struct CompletedLoad<Id, Data> {
    id: Id,
    generation: u64,
    result: LoadResult<Id, Data>,
}

/// Requests a lazy branch's children on the UI executor.
pub type TreeLoader<Id, Data> = Rc<dyn Fn(&Id, &mut App) -> Task<LoadResult<Id, Data>>>;

pub(super) enum LoadState {
    Reload,
    Queued {
        generation: u64,
    },
    Loading {
        generation: u64,
        span: Span,
        _task: Task<()>,
    },
    Failed(SharedString),
}

impl<Id: Clone + Eq + Hash + 'static, Data: 'static> TreeView<Id, Data> {
    pub fn with_loader(mut self, loader: TreeLoader<Id, Data>) -> Self {
        self.loader = Some(loader);
        self
    }

    /// Refreshes a lazy branch. A closed branch requests its children next time it opens.
    pub fn reload_children(&mut self, id: &Id, cx: &mut Context<Self>) {
        if self.loader.is_none() || !self.locations.get(id).is_some_and(|node| node.is_lazy) {
            return;
        }
        self.remove_load(id);
        self.loads.insert(id.clone(), LoadState::Reload);
        if self.is_expanded(id) {
            self.request_load(id, cx);
            if self.visible_indices.contains_key(id) {
                self.rebuild_visible(Some(id), Reveal::Keep, cx);
            }
        }
    }

    pub(super) fn needs_load(&self, id: &Id) -> bool {
        match self.loads.get(id) {
            Some(LoadState::Reload) => true,
            None => matches!(
                self.node_at_path(&self.node_path(id)).children,
                TreeChildren::Lazy
            ),
            _ => false,
        }
    }

    pub(super) fn request_load(&mut self, id: &Id, cx: &mut Context<Self>) {
        if self.loader.is_none() {
            return;
        }
        let generation = self.next_generation;
        self.next_generation += 1;
        self.queued_loads.insert(generation, id.clone());
        self.loads
            .insert(id.clone(), LoadState::Queued { generation });
        self.pump_loads(cx);
    }

    pub(super) fn pump_loads(&mut self, cx: &mut Context<Self>) {
        while self.running_loads < MAX_RUNNING_LOADS {
            let Some((generation, id)) = self.queued_loads.pop_first() else {
                return;
            };
            self.start_load(id, generation, cx);
        }
    }

    fn start_load(&mut self, id: Id, generation: u64, cx: &mut Context<Self>) {
        let loader = self.loader.as_ref().expect("queued loads have a loader");
        let span = tracing::info_span!("tree-load-children", depth = self.locations[&id].depth);
        let branch = id.clone();
        let task_span = span.clone();
        let task = span.in_scope(|| {
            tracing::debug!("loader invoked");
            let load = loader(&id, cx);
            cx.spawn(async move |tree, cx| {
                async move {
                    let result = load.await;
                    // Fails only when the view or window has gone.
                    tree.update(cx, |tree, cx| {
                        tree.queue_completion(
                            CompletedLoad {
                                id: branch,
                                generation,
                                result,
                            },
                            cx,
                        );
                    })
                    .ok();
                }
                .instrument(task_span)
                .await;
            })
        });
        self.loads.insert(
            id,
            LoadState::Loading {
                generation,
                span,
                _task: task,
            },
        );
        self.running_loads += 1;
    }

    fn queue_completion(&mut self, load: CompletedLoad<Id, Data>, cx: &mut Context<Self>) {
        let generation = load.generation;
        self.completed_loads.push(load);
        if self.load_frame.is_some() {
            return;
        }

        let entity = cx.entity_id();
        let tree = cx.weak_entity();
        // Request a frame without invalidating the view. The frame callback commits
        // every result ready by then, and an explicit draw can consume them too.
        self.load_frame = cx
            .with_window(entity, |window, cx| {
                if !window.is_visible() {
                    return None;
                }
                let window_id = window.window_handle().window_id();
                let on_close = tree.clone();
                let closed = cx.on_window_closed(move |cx, closed_id| {
                    if closed_id == window_id {
                        // Fails only when the view or window has gone.
                        on_close
                            .update(cx, |tree, cx| tree.finish_load_frame(generation, cx))
                            .ok();
                    }
                });
                let on_hidden = tree.clone();
                let hidden = window.observe_window_visibility(move |visibility, _, cx| {
                    if !visibility.is_visible() {
                        // Fails only when the view or window has gone.
                        on_hidden
                            .update(cx, |tree, cx| tree.finish_load_frame(generation, cx))
                            .ok();
                    }
                });
                window.on_next_frame(move |_, cx| {
                    // Fails only when the view or window has gone.
                    tree.update(cx, |tree, cx| tree.finish_load_frame(generation, cx))
                        .ok();
                });
                Some((generation, Subscription::join(closed, hidden)))
            })
            .flatten();
        if self.load_frame.is_none() {
            self.flush_completed_loads(cx);
        }
    }

    fn finish_load_frame(&mut self, generation: u64, cx: &mut Context<Self>) {
        if self
            .load_frame
            .as_ref()
            .is_some_and(|(scheduled, _)| *scheduled == generation)
        {
            self.load_frame.take();
            self.flush_completed_loads(cx);
        }
    }

    fn active_node_exists(&self) -> bool {
        self.selection
            .active
            .as_ref()
            .is_some_and(|row| self.locations.contains_key(row.owner()))
    }

    pub(super) fn flush_completed_loads(&mut self, cx: &mut Context<Self>) {
        if self.completed_loads.is_empty() {
            return;
        }
        let mut rebuild = false;
        let mut fallback = None;
        for CompletedLoad {
            id,
            generation,
            result,
        } in std::mem::take(&mut self.completed_loads)
        {
            let Some(LoadState::Loading {
                generation: current,
                span,
                ..
            }) = self.loads.get(&id)
            else {
                continue;
            };
            if *current != generation {
                continue;
            }
            let span = span.clone();
            self.loads.remove(&id);
            self.running_loads -= 1;
            let had_active = self.active_node_exists();
            span.in_scope(|| self.apply_load(&id, result, cx));
            rebuild |= self.visible_indices.contains_key(&id) && self.is_expanded(&id);
            if had_active && !self.active_node_exists() {
                fallback = Some(id);
            }
        }
        if rebuild {
            self.rebuild_visible(fallback.as_ref(), Reveal::Keep, cx);
        }
        self.pump_loads(cx);
    }

    fn apply_load(&mut self, id: &Id, result: LoadResult<Id, Data>, cx: &mut Context<Self>) {
        let error = match result {
            Ok(children) => {
                let count = children.len();
                match self.replace_children(Some(id), children) {
                    Ok(()) => {
                        tracing::debug!(children = count, "children loaded");
                        cx.emit(TreeViewEvent::ChildrenLoaded {
                            id: id.clone(),
                            count,
                        });
                        return;
                    }
                    Err(_)
                        if !matches!(
                            self.node_at_path(&self.node_path(id)).children,
                            TreeChildren::Lazy
                        ) =>
                    {
                        None
                    } // The rejected refresh leaves the committed children visible.
                    Err(_) => Some(yard_i18n::t(cx, "yard_ui.tree_load_failed")),
                }
            }
            Err(message) => Some(message),
        };
        tracing::warn!("children load failed");
        log::warn!("tree children load failed");
        if let Some(message) = error {
            self.loads.insert(id.clone(), LoadState::Failed(message));
        }
        cx.emit(TreeViewEvent::LoadFailed { id: id.clone() });
    }

    pub(super) fn remove_load(&mut self, id: &Id) {
        match self.loads.remove(id) {
            Some(LoadState::Queued { generation }) => {
                self.queued_loads.remove(&generation);
            }
            Some(LoadState::Loading {
                generation,
                span,
                _task,
            }) => {
                self.running_loads -= 1;
                self.completed_loads
                    .retain(|load| load.generation != generation);
                span.in_scope(|| {
                    drop(_task);
                    tracing::debug!("children load cancelled");
                });
            }
            _ => {}
        }
    }

    pub(super) fn cancel_all_loads(&mut self) {
        let loading = self.pending_load_ids();
        for id in loading {
            self.cancel_load(&id);
        }
    }

    pub(super) fn cancel_branch_loads(&mut self, id: &Id) {
        let loading = self.pending_load_ids();
        for branch in loading {
            let mut ancestor = Some(&branch);
            while let Some(candidate) = ancestor {
                if candidate == id {
                    self.cancel_load(&branch);
                    break;
                }
                ancestor = self.locations[candidate].parent.as_ref();
            }
        }
    }

    fn pending_load_ids(&self) -> Vec<Id> {
        self.loads
            .iter()
            .filter(|(_, state)| {
                matches!(state, LoadState::Queued { .. } | LoadState::Loading { .. })
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    fn cancel_load(&mut self, id: &Id) {
        self.remove_load(id);
        if !matches!(
            self.node_at_path(&self.node_path(id)).children,
            TreeChildren::Lazy
        ) {
            self.loads.insert(id.clone(), LoadState::Reload);
        }
    }
}
